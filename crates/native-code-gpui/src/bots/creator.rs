//! Bot creation flows: "Describe your Bot" turns a free-text description into
//! an editable draft review card (nothing is created until the user
//! confirms), and "Team packs" previews a ready-made team (Bots + room)
//! before applying it. Both reuse the core template importer and room service.

use super::*;
use native_code_core::bot::COLORS_BOT;
use native_code_core::bot::describe::{self, BotDraft};
use native_code_core::bot::packs::{self, PackPreview};
use native_code_core::bot::template::{BotImportAction, ImportOptions};
use native_code_core::project_appearance::MASCOTS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CreatorTab {
    Describe,
    Packs,
}

pub(super) struct Creator {
    pub(super) tab: CreatorTab,
    pub(super) describe: DescribeFlow,
    pub(super) packs: PackFlow,
    pub(super) focus: gpui::FocusHandle,
}

pub(super) struct DescribeFlow {
    pub(super) prompt: Entity<Input>,
    pub(super) prompt_error: Option<String>,
    pub(super) draft: Option<DraftCard>,
    _subs: Vec<Subscription>,
}

pub(super) struct DraftCard {
    pub(super) name: Entity<Input>,
    pub(super) role: Entity<Input>,
    pub(super) instructions: Entity<Input>,
    pub(super) mascot: String,
    pub(super) color: u32,
    pub(super) error: Option<String>,
    _subs: Vec<Subscription>,
}

pub(super) struct PackFlow {
    pub(super) selected: &'static str,
    pub(super) preview: Option<PackPreview>,
    pub(super) error: Option<String>,
}

impl PackFlow {
    fn refresh(&mut self, roster: &Roster, root: &std::path::Path) {
        let Some(pack) = packs::pack(self.selected) else {
            self.preview = None;
            self.error = Some("Unknown team pack".into());
            return;
        };
        match packs::preview_pack(roster, pack, &ImportOptions::default(), root) {
            Ok(preview) => {
                self.preview = Some(preview);
                self.error = None;
            }
            Err(error) => {
                self.preview = None;
                self.error = Some(error);
            }
        }
    }
}

fn section_label(text: &'static str) -> AnyElement {
    div()
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(content(0.42))
        .child(text)
        .into_any_element()
}

fn error_banner(selector: &'static str, message: String) -> AnyElement {
    div()
        .debug_selector(move || selector.to_string())
        .rounded_md()
        .border_1()
        .border_color(status_fail().opacity(0.35))
        .bg(status_fail().opacity(0.08))
        .px_3()
        .py_2()
        .text_size(px(11.5))
        .line_height(px(16.))
        .text_color(status_fail())
        .child(message)
        .into_any_element()
}

fn field_box(id: &'static str, label: &'static str, input: Entity<Input>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(section_label(label))
        .child(
            div()
                .debug_selector(move || id.to_string())
                .px_2p5()
                .py_1p5()
                .rounded_lg()
                .border_1()
                .border_color(content(0.1))
                .bg(content(0.05))
                .text_size(px(13.))
                .child(input),
        )
        .into_any_element()
}

fn action_tint(action: &BotImportAction) -> gpui::Hsla {
    match action {
        BotImportAction::Create => status_ok(),
        BotImportAction::Rename { .. } => status_warn(),
        BotImportAction::Replace { .. } => status_fail(),
    }
}

fn action_chip(label: String, tint: gpui::Hsla) -> AnyElement {
    div()
        .flex_shrink_0()
        .rounded_full()
        .border_1()
        .border_color(tint.opacity(0.35))
        .px(px(6.))
        .py(px(1.))
        .text_size(px(9.5))
        .text_color(tint)
        .child(label)
        .into_any_element()
}

impl Bots {
    /// Opens the creation flows. "Describe" starts on the free-text prompt;
    /// "Packs" starts on the first team pack preview. Nothing is created by
    /// opening.
    pub(crate) fn open_creator(
        &mut self,
        tab: CreatorTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.template_import = None;
        self.profile = None;
        self.profile_restore = None;
        let prompt = cx.new(|cx| {
            let mut field = Input::multiline_field(
                "Describe your Bot",
                "Describe what your Bot should do, who it helps and how it should work…",
                cx,
            );
            field.set_max_chars(describe::MAX_DESCRIPTION_CHARS);
            field
        });
        let prompt_subs = vec![
            cx.subscribe(&prompt, |_, _, _: &input::Changed, cx| cx.notify()),
            cx.subscribe_in(
                &prompt,
                window,
                |this, _, _: &input::AlternateSubmitted, window, cx| {
                    this.generate_describe_draft(Some(window), cx);
                },
            ),
        ];
        let prompt_focus = prompt.read(cx).focus_handle(cx);
        let selected = packs::packs().first().map_or("", |pack| pack.id);
        let mut packs = PackFlow {
            selected,
            preview: None,
            error: None,
        };
        packs.refresh(&self.roster, &self.root);
        let focus = cx.focus_handle();
        self.creator = Some(Creator {
            tab,
            describe: DescribeFlow {
                prompt,
                prompt_error: None,
                draft: None,
                _subs: prompt_subs,
            },
            packs,
            focus,
        });
        match tab {
            CreatorTab::Describe => window.focus(&prompt_focus, cx),
            CreatorTab::Packs => {
                if let Some(creator) = self.creator.as_ref() {
                    window.focus(&creator.focus, cx);
                }
            }
        }
        cx.notify();
    }

    /// Closes whichever creation flow is open. Returns true when it closed
    /// one, so Escape and scrim presses can stop there.
    pub(crate) fn dismiss_creator(&mut self, cx: &mut Context<Self>) -> bool {
        if self.creator.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    fn set_creator_tab(&mut self, tab: CreatorTab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(creator) = self.creator.as_mut() else {
            return;
        };
        if creator.tab != tab {
            creator.tab = tab;
            if tab == CreatorTab::Packs {
                creator.packs.refresh(&self.roster, &self.root);
            }
        }
        let focus = match tab {
            CreatorTab::Describe => creator.describe.prompt.read(cx).focus_handle(cx),
            CreatorTab::Packs => creator.focus.clone(),
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    fn generate_describe_draft(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(creator) = self.creator.as_ref() else {
            return;
        };
        if creator.describe.draft.is_some() {
            return;
        }
        let text = creator.describe.prompt.read(cx).content.to_string();
        let draft = match describe::describe(&text) {
            Ok(draft) => draft,
            Err(error) => {
                if let Some(creator) = self.creator.as_mut() {
                    creator.describe.prompt_error = Some(error.to_string());
                }
                cx.notify();
                return;
            }
        };
        let name = cx.new(|cx| {
            let mut field = Input::field("Bot name", "Bot name", content(0.45), cx);
            field.set_max_chars(native_code_core::bot::template::MAX_NAME_CHARS);
            field.set_text(draft.name.clone(), cx);
            field
        });
        let role = cx.new(|cx| {
            let mut field = Input::field("Bot role", "What this Bot does", content(0.4), cx);
            field.set_max_chars(native_code_core::bot::MAX_ROLE_CHARS);
            field.set_text(draft.role.clone(), cx);
            field
        });
        let instructions = cx.new(|cx| {
            let mut field =
                Input::multiline_field("Standing instructions", "How this Bot should behave…", cx);
            field.set_text(draft.instructions.clone(), cx);
            field
        });
        let draft_subs = vec![
            cx.subscribe(&name, |this, _, _: &input::Changed, cx| {
                if let Some(card) = this
                    .creator
                    .as_mut()
                    .and_then(|creator| creator.describe.draft.as_mut())
                {
                    card.error = None;
                }
                cx.notify();
            }),
            cx.subscribe(&role, |this, _, _: &input::Changed, cx| {
                if let Some(card) = this
                    .creator
                    .as_mut()
                    .and_then(|creator| creator.describe.draft.as_mut())
                {
                    card.error = None;
                }
                cx.notify();
            }),
            cx.subscribe(&instructions, |this, _, _: &input::Changed, cx| {
                if let Some(card) = this
                    .creator
                    .as_mut()
                    .and_then(|creator| creator.describe.draft.as_mut())
                {
                    card.error = None;
                }
                cx.notify();
            }),
        ];
        let name_focus = name.read(cx).focus_handle(cx);
        if let Some(creator) = self.creator.as_mut() {
            creator.describe.prompt_error = None;
            creator.describe.draft = Some(DraftCard {
                name,
                role,
                instructions,
                mascot: draft.mascot,
                color: draft.color,
                error: None,
                _subs: draft_subs,
            });
        }
        if let Some(window) = window {
            window.focus(&name_focus, cx);
        }
        cx.notify();
    }

    fn back_to_describe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = match self.creator.as_mut() {
            Some(creator) => {
                creator.describe.draft = None;
                creator.describe.prompt_error = None;
                Some(creator.describe.prompt.read(cx).focus_handle(cx))
            }
            None => None,
        };
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn set_describe_mascot(&mut self, mascot: &str, cx: &mut Context<Self>) {
        if let Some(card) = self
            .creator
            .as_mut()
            .and_then(|creator| creator.describe.draft.as_mut())
        {
            card.mascot = mascot.to_string();
            card.error = None;
        }
        cx.notify();
    }

    fn set_describe_color(&mut self, color: u32, cx: &mut Context<Self>) {
        if let Some(card) = self
            .creator
            .as_mut()
            .and_then(|creator| creator.describe.draft.as_mut())
        {
            card.color = color;
            card.error = None;
        }
        cx.notify();
    }

    fn confirm_describe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self
            .creator
            .as_ref()
            .and_then(|creator| creator.describe.draft.as_ref())
        else {
            return;
        };
        let draft = BotDraft {
            name: card.name.read(cx).content.to_string(),
            role: card.role.read(cx).content.to_string(),
            mascot: card.mascot.clone(),
            color: card.color,
            instructions: card.instructions.read(cx).content.to_string(),
        }
        .normalized();
        if let Err(error) = draft.to_template().validate() {
            if let Some(card) = self
                .creator
                .as_mut()
                .and_then(|creator| creator.describe.draft.as_mut())
            {
                card.error = Some(error.to_string());
            }
            cx.notify();
            return;
        }
        let mut roster = self.roster.clone();
        match describe::apply_draft(&self.root, &mut roster, &draft) {
            Ok(outcome) => {
                let Some(created) = outcome.bots.first().map(|bot| bot.id.clone()) else {
                    return;
                };
                self.roster = roster;
                self.creator = None;
                self.save(cx);
                self.refresh_skill_library();
                self.open(&created, window, cx);
                self.changed(cx);
                cx.notify();
            }
            Err(error) => {
                if let Some(card) = self
                    .creator
                    .as_mut()
                    .and_then(|creator| creator.describe.draft.as_mut())
                {
                    card.error = Some(error);
                }
                cx.notify();
            }
        }
    }

    fn select_pack(&mut self, id: &'static str, cx: &mut Context<Self>) {
        let preview = packs::pack(id).map(|pack| {
            packs::preview_pack(&self.roster, pack, &ImportOptions::default(), &self.root)
        });
        let Some(creator) = self.creator.as_mut() else {
            return;
        };
        creator.packs.selected = id;
        match preview {
            Some(Ok(preview)) => {
                creator.packs.preview = Some(preview);
                creator.packs.error = None;
            }
            Some(Err(error)) => {
                creator.packs.preview = None;
                creator.packs.error = Some(error);
            }
            None => {
                creator.packs.preview = None;
                creator.packs.error = Some("Unknown team pack".into());
            }
        }
        cx.notify();
    }

    fn apply_selected_pack(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.creator.as_ref().map(|creator| &creator.packs) else {
            return;
        };
        let Some(pack) = packs::pack(state.selected) else {
            return;
        };
        let mut roster = self.roster.clone();
        match packs::apply_pack(&self.root, &mut roster, pack, &ImportOptions::default()) {
            Ok(outcome) => {
                let room_id = outcome.room.id.clone();
                self.roster = roster;
                self.creator = None;
                self.save(cx);
                self.refresh_skill_library();
                self.open_room(&room_id, window, cx);
                self.changed(cx);
                cx.notify();
            }
            Err(error) => {
                if let Some(creator) = self.creator.as_mut() {
                    creator.packs.error = Some(error);
                }
                cx.notify();
            }
        }
    }

    pub(crate) fn create_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let creator = self.creator.as_ref()?;
        let tab = creator.tab;
        let size = window.viewport_size();
        let width = 740f32.min(size.width.as_f32() - 24.);
        let height = 640f32.min(size.height.as_f32() - 32.);
        let focus = creator.focus.clone();

        let header = div()
            .flex_shrink_0()
            .flex()
            .items_start()
            .gap_2()
            .px(px(20.))
            .pt(px(16.))
            .pb(px(10.))
            .child(
                div()
                    .size(px(30.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(9.))
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.05))
                    .child(icon("sparkles", 15.).text_color(content(0.75))),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .line_height(px(20.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(content(1.))
                            .child("Create a Bot"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(content(0.48))
                            .child(
                                "Describe it in your own words or start from a ready-made team. Nothing is saved until you confirm.",
                            ),
                    ),
            )
            .child(
                div()
                    .id("creator-close")
                    .debug_selector(|| "creator-close".into())
                    .role(Role::Button)
                    .aria_label("Close")
                    .tab_index(0)
                    .focus(crate::primitives::focus_ring)
                    .cursor_pointer()
                    .size(px(26.))
                    .flex_shrink_0()
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(content(0.08)))
                    .child(icon("close", 13.).text_color(content(0.5)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dismiss_creator(cx);
                    })),
            );

        let tab_button = |target: CreatorTab,
                          debug: &'static str,
                          label: &'static str,
                          glyph: &'static str|
         -> AnyElement {
            let selected = tab == target;
            div()
                .id(debug)
                .debug_selector(move || debug.to_string())
                .role(Role::Button)
                .aria_label(label)
                .aria_selected(selected)
                .tab_index(0)
                .focus(crate::primitives::focus_ring)
                .cursor_pointer()
                .h(px(28.))
                .px_3()
                .rounded_full()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .when(selected, |d| d.bg(content(0.12)).text_color(content(1.)))
                .when(!selected, |d| {
                    d.text_color(content(0.55))
                        .hover(|s| s.bg(content(0.06)).text_color(content(0.9)))
                })
                .child(icon(glyph, 13.))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_creator_tab(target, window, cx);
                }))
                .into_any_element()
        };
        let tabs = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(20.))
            .pb(px(10.))
            .child(tab_button(
                CreatorTab::Describe,
                "creator-tab-describe",
                "Describe your Bot",
                "sparkles",
            ))
            .child(tab_button(
                CreatorTab::Packs,
                "creator-tab-packs",
                "Team packs",
                "package",
            ));

        let cancel = |cx: &mut Context<Bots>| {
            crate::modal::ghost_button("creator-cancel", "Cancel")
                .debug_selector(|| "creator-cancel".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dismiss_creator(cx);
                }))
        };

        let frame = match tab {
            CreatorTab::Describe => {
                let flow = &creator.describe;
                if let Some(card) = flow.draft.as_ref() {
                    let mascot = card.mascot.clone();
                    let color = card.color;
                    let mut review = div()
                        .debug_selector(|| "describe-review".into())
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .size(px(54.))
                                        .flex_shrink_0()
                                        .rounded(px(14.))
                                        .border_1()
                                        .border_color(content(0.08))
                                        .bg(content(0.04))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(avatar::avatar(&mascot, color, "idle", 42., false)),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .text_size(px(13.5))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(content(0.95))
                                                .child("Review your Bot"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .line_height(px(16.))
                                                .text_color(content(0.48))
                                                .child(
                                                    "Edit the name, role, look or standing instructions. Nothing is saved until you choose Create Bot.",
                                                ),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(field_box(
                                            "describe-name",
                                            "NAME",
                                            card.name.clone(),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(field_box(
                                            "describe-role",
                                            "ROLE",
                                            card.role.clone(),
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(section_label("AVATAR"))
                                .child(
                                    div()
                                        .id("describe-mascots")
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(4.))
                                        .children(MASCOTS.into_iter().map(|mascot_id| {
                                            let selected = mascot_id == mascot;
                                            div()
                                                .id(SharedString::from(format!(
                                                    "describe-mascot-{mascot_id}"
                                                )))
                                                .debug_selector(move || {
                                                    format!("describe-mascot-{mascot_id}")
                                                })
                                                .role(Role::Button)
                                                .aria_label(format!(
                                                    "Use the {mascot_id} avatar"
                                                ))
                                                .aria_selected(selected)
                                                .tab_index(0)
                                                .focus(crate::primitives::focus_ring)
                                                .cursor_pointer()
                                                .size(px(30.))
                                                .rounded(px(8.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .border_1()
                                                .border_color(if selected {
                                                    accent_color()
                                                } else {
                                                    gpui::transparent_black()
                                                })
                                                .when(selected, |d| d.bg(content(0.1)))
                                                .hover(|s| s.bg(content(0.08)))
                                                .child(avatar::avatar(
                                                    mascot_id,
                                                    card.color,
                                                    "idle",
                                                    22.,
                                                    true,
                                                ))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.set_describe_mascot(mascot_id, cx)
                                                }))
                                                .into_any_element()
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(section_label("COLOR"))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.))
                                        .children(COLORS_BOT.into_iter().map(|swatch| {
                                            let selected = swatch == card.color;
                                            let hex = format!("#{swatch:06x}");
                                            div()
                                                .id(SharedString::from(format!(
                                                    "describe-color-{swatch:06x}"
                                                )))
                                                .debug_selector(move || {
                                                    format!("describe-color-{swatch:06x}")
                                                })
                                                .role(Role::Button)
                                                .aria_label(format!("Use color {hex}"))
                                                .aria_selected(selected)
                                                .tab_index(0)
                                                .focus(crate::primitives::focus_ring)
                                                .cursor_pointer()
                                                .size(px(22.))
                                                .rounded_full()
                                                .bg(gpui::rgb(swatch))
                                                .border_2()
                                                .border_color(if selected {
                                                    content(0.9)
                                                } else {
                                                    gpui::transparent_black()
                                                })
                                                .hover(|s| s.border_color(content(0.4)))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.set_describe_color(swatch, cx)
                                                }))
                                                .into_any_element()
                                        })),
                                ),
                        )
                        .child(field_box(
                            "describe-instructions",
                            "STANDING INSTRUCTIONS",
                            card.instructions.clone(),
                        ))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .line_height(px(15.))
                                .text_color(content(0.4))
                                .child(
                                    "If the name already exists, a number is added automatically instead of overwriting that Bot.",
                                ),
                        );
                    if let Some(error) = card.error.clone() {
                        review = review.child(error_banner("describe-error", error));
                    }
                    let body = div()
                        .id("creator-describe-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(20.))
                        .py(px(14.))
                        .flex()
                        .flex_col()
                        .child(review);
                    let footer = div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .border_t_1()
                        .border_color(content(0.07))
                        .px(px(20.))
                        .py(px(12.))
                        .child(
                            crate::modal::ghost_button("describe-back", "Back")
                                .debug_selector(|| "describe-back".into())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.back_to_describe(window, cx)
                                })),
                        )
                        .child(
                            div().flex().items_center().gap_2().child(cancel(cx)).child(
                                crate::modal::primary_button("describe-create", "Create Bot")
                                    .debug_selector(|| "describe-create".into())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_describe(window, cx)
                                    })),
                            ),
                        );
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(body)
                        .child(footer)
                        .into_any_element()
                } else {
                    let prompt_empty = flow.prompt.read(cx).content.trim().is_empty();
                    let mut body = div()
                        .id("creator-describe-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(20.))
                        .py(px(14.))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(section_label("WHAT SHOULD THIS BOT DO?"))
                                .child(
                                    div()
                                        .debug_selector(|| "describe-prompt".into())
                                        .px_2p5()
                                        .py_2()
                                        .rounded(px(10.))
                                        .border_1()
                                        .border_color(content(0.1))
                                        .bg(content(0.05))
                                        .text_size(px(13.))
                                        .child(flow.prompt.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .line_height(px(16.))
                                        .text_color(content(0.42))
                                        .child(
                                            "Plain words are enough: its job, who it helps and how it should behave. The draft is built locally without any network call, and you can edit every field before creating anything.",
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(section_label("EXAMPLE"))
                                .child(
                                    div()
                                        .rounded(px(10.))
                                        .border_1()
                                        .border_color(content(0.06))
                                        .bg(content(0.025))
                                        .px_3()
                                        .py_2()
                                        .text_size(px(11.5))
                                        .line_height(px(17.))
                                        .text_color(content(0.5))
                                        .child(
                                            "A release manager named Nova who drafts changelogs, verifies versions and flags risks before anything ships.",
                                        ),
                                ),
                        );
                    if let Some(error) = flow.prompt_error.clone() {
                        body = body.child(error_banner("describe-error", error));
                    }
                    let footer = div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .border_t_1()
                        .border_color(content(0.07))
                        .px(px(20.))
                        .py(px(12.))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .line_height(px(15.))
                                .text_color(content(0.4))
                                .child(
                                    "Nothing is created until you review and confirm the draft.",
                                ),
                        )
                        .child(
                            div().flex().items_center().gap_2().child(cancel(cx)).child(
                                crate::modal::disabled(
                                    crate::modal::primary_button(
                                        "describe-generate",
                                        "Generate draft",
                                    ),
                                    prompt_empty,
                                )
                                .debug_selector(|| "describe-generate".into())
                                .when(!prompt_empty, |d| {
                                    d.on_click(cx.listener(|this, _, window, cx| {
                                        this.generate_describe_draft(Some(window), cx)
                                    }))
                                }),
                            ),
                        );
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(body)
                        .child(footer)
                        .into_any_element()
                }
            }
            CreatorTab::Packs => {
                let selected_id = creator.packs.selected;
                let pack_list = div()
                    .id("creator-pack-list")
                    .w(px(204.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children(packs::packs().iter().map(|pack| {
                        let selected = pack.id == selected_id;
                        let id = pack.id;
                        let name = pack.name;
                        div()
                            .id(SharedString::from(format!("team-pack-{id}")))
                            .debug_selector(move || format!("team-pack-{id}"))
                            .role(Role::Button)
                            .aria_label(format!("Preview the {name} team pack"))
                            .aria_selected(selected)
                            .tab_index(0)
                            .focus(crate::primitives::focus_ring)
                            .cursor_pointer()
                            .w_full()
                            .px_2p5()
                            .py_2()
                            .rounded_lg()
                            .border_1()
                            .border_color(if selected {
                                accent_color().opacity(0.55)
                            } else {
                                content(0.07)
                            })
                            .when(selected, |d| d.bg(content(0.08)))
                            .when(!selected, |d| d.hover(|s| s.bg(content(0.05))))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .size(px(26.))
                                    .flex_shrink_0()
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(content(0.08))
                                    .bg(content(0.04))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(pack.icon, 14.).text_color(content(0.65))),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(content(if selected { 0.95 } else { 0.78 }))
                                            .child(name),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(content(0.4))
                                            .child(format!("{} Bots + room", pack.bots.len())),
                                    ),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.select_pack(id, cx)))
                            .into_any_element()
                    }));

                let mut preview_pane = div()
                    .id("creator-pack-preview")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3();
                if let Some(preview) = creator.packs.preview.as_ref() {
                    let mut bots = Vec::new();
                    for bot in &preview.template.bots {
                        let tint = action_tint(&bot.action);
                        bots.push(
                            div()
                                .id(SharedString::from(format!("pack-bot-{}", bot.index)))
                                .debug_selector({
                                    let index = bot.index;
                                    move || format!("pack-bot-{index}")
                                })
                                .flex()
                                .items_start()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .when(bot.index + 1 < preview.template.bots.len(), |d| {
                                    d.border_b_1().border_color(content(0.05))
                                })
                                .child(
                                    div()
                                        .mt(px(4.))
                                        .size(px(10.))
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .bg(gpui::rgb(bot.color)),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(12.5))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(content(0.95))
                                                        .child(
                                                            if bot.final_name == bot.template_name {
                                                                bot.final_name.clone()
                                                            } else {
                                                                format!(
                                                                    "{} → {}",
                                                                    bot.template_name,
                                                                    bot.final_name
                                                                )
                                                            },
                                                        ),
                                                )
                                                .child(action_chip(bot.action.label(), tint)),
                                        )
                                        .when(!bot.role.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .text_color(content(0.55))
                                                    .child(bot.role.clone()),
                                            )
                                        })
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(content(0.4))
                                                .child(format!(
                                                    "{} · SOUL {} B · {} seed{}",
                                                    bot.mascot,
                                                    bot.soul_bytes,
                                                    bot.seed_count,
                                                    if bot.seed_count == 1 { "" } else { "s" },
                                                )),
                                        ),
                                )
                                .into_any_element(),
                        );
                    }
                    let count = preview.template.bots.len();
                    let lead = preview.room.lead.clone();
                    let instructions = preview.room.instructions.clone();
                    let room_name = preview.room.name.clone();
                    preview_pane = preview_pane.child(
                        div()
                            .debug_selector(|| "pack-preview".into())
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(content(0.97))
                                            .child(preview.name),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .line_height(px(16.))
                                            .text_color(content(0.5))
                                            .child(preview.summary),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.))
                                    .child(section_label("BOTS TO CREATE"))
                                    .child(
                                        div()
                                            .rounded_lg()
                                            .border_1()
                                            .border_color(content(0.07))
                                            .bg(content(0.025))
                                            .children(bots),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.))
                                    .child(section_label("ROOM"))
                                    .child(
                                        div()
                                            .rounded_lg()
                                            .border_1()
                                            .border_color(content(0.08))
                                            .bg(content(0.03))
                                            .p_3()
                                            .flex()
                                            .flex_col()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        icon("folder", 13.)
                                                            .text_color(content(0.5)),
                                                    )
                                                    .child(
                                                        div()
                                                            .debug_selector(|| {
                                                                "pack-room-name".into()
                                                            })
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(px(12.5))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(content(0.95))
                                                            .child(room_name),
                                                    )
                                                    .child(
                                                        div()
                                                            .ml_auto()
                                                            .flex_shrink_0()
                                                            .text_size(px(10.5))
                                                            .text_color(content(0.42))
                                                            .child(format!(
                                                                "{count} member{} · lead: {lead}",
                                                                if count == 1 { "" } else { "s" }
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .debug_selector(|| {
                                                        "pack-room-instructions".into()
                                                    })
                                                    .text_size(px(11.))
                                                    .line_height(px(16.))
                                                    .text_color(content(0.52))
                                                    .child(instructions),
                                            ),
                                    ),
                            ),
                    );
                }
                if let Some(error) = creator.packs.error.clone() {
                    preview_pane = preview_pane.child(error_banner("pack-error", error));
                }
                let body = div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_3()
                    .px(px(16.))
                    .py(px(12.))
                    .child(pack_list)
                    .child(preview_pane);

                let preview_ready = creator.packs.preview.is_some();
                let action_label = match creator.packs.preview.as_ref() {
                    Some(preview) if preview.template.replace_count > 0 => {
                        format!("Replace {} & create room", preview.template.replace_count)
                    }
                    Some(preview) if preview.template.bots.len() == 1 => {
                        "Create 1 Bot + room".to_string()
                    }
                    Some(preview) => format!("Create {} Bots + room", preview.template.bots.len()),
                    None => "Create team".to_string(),
                };
                let footer = div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .border_t_1()
                    .border_color(content(0.07))
                    .px(px(20.))
                    .py(px(12.))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(10.5))
                            .line_height(px(15.))
                            .text_color(content(0.4))
                            .child(
                                "Applying creates new Bots and a room. Existing names get a numeric suffix, so nothing is overwritten.",
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .child(cancel(cx))
                            .child(
                                crate::modal::disabled(
                                    crate::modal::primary_button("pack-apply", action_label),
                                    !preview_ready,
                                )
                                .debug_selector(|| "pack-apply".into())
                                .when(preview_ready, |d| {
                                    d.on_click(cx.listener(|this, _, window, cx| {
                                        this.apply_selected_pack(window, cx)
                                    }))
                                }),
                            ),
                    );
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(body)
                    .child(footer)
                    .into_any_element()
            }
        };

        let dialog = div()
            .size_full()
            .debug_selector(|| "bot-creator-dialog".into())
            .track_focus(&focus)
            .flex()
            .flex_col()
            .child(header)
            .child(tabs)
            .child(frame);
        let weak = cx.weak_entity();
        Some(
            div()
                .absolute()
                .size_full()
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" && this.dismiss_creator(cx) {
                        cx.stop_propagation();
                    }
                }))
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
                    .with_priority(99),
                )
                .child(
                    popover(
                        "bot-creator",
                        Anchor::Point(gpui::point(
                            px((size.width.as_f32() - width) / 2.),
                            px((size.height.as_f32() - height) / 2.),
                        )),
                    )
                    .ignore(self.notice_region.clone())
                    .modal_surface(true)
                    .without_animation()
                    .priority(100)
                    .width(width)
                    .height(height)
                    .gap(0.)
                    .on_dismiss(move |_, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.dismiss_creator(cx);
                        });
                    })
                    .child(dialog),
                )
                .into_any_element(),
        )
    }
}
