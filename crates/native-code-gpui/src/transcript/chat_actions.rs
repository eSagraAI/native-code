//! Message reactions, pins, copy, export and branch actions for the transcript.
use super::*;
use crate::popover::{
    Anchor, AnchorSlot, Menu, MenuAction, MenuEvent, MenuItem, Side, menu_popover, popover,
};
use crate::response_actions::Request as ResponseRequest;
use gpui::{AnyElement, MouseButton, Point, Subscription};
use native_code_core::transcript::{ChatMeta, LOCAL_AUTHOR, REACTION_PALETTE, Row, reaction_name};
use std::time::{Duration, Instant};

/// Reserved height of a message's decoration row, so hover controls never
/// move the rows below.
pub(super) const DECORATIONS_RESERVED_HEIGHT: f32 = 30.;

pub(crate) struct ChatMetaChanged(pub(crate) ChatMeta);
impl gpui::EventEmitter<ChatMetaChanged> for TranscriptView {}

pub(super) struct ReactionPalette {
    pub(super) message: usize,
    pub(super) anchor: AnchorSlot,
}

pub(super) struct MessageMenu {
    pub(super) message: usize,
    pub(super) position: Point<Pixels>,
    pub(super) menu: Entity<Menu>,
    pub(super) _events: Subscription,
}

impl TranscriptView {
    pub(crate) fn set_chat_meta(&mut self, meta: ChatMeta, cx: &mut Context<Self>) {
        if self.chat_meta == meta {
            return;
        }
        self.chat_meta = meta;
        if !self.rows.is_empty() {
            self.list.remeasure_items(0..self.rows.len());
        }
        cx.notify();
    }

    pub(crate) fn highlighted_message(&self) -> Option<usize> {
        self.highlighted_message
            .filter(|(_, born)| born.elapsed() < HIGHLIGHT_DURATION)
            .map(|(start, _)| start)
    }

    fn update_chat_meta(&mut self, meta: ChatMeta, cx: &mut Context<Self>) {
        self.chat_meta = meta.clone();
        if !self.rows.is_empty() {
            self.list.remeasure_items(0..self.rows.len());
        }
        cx.emit(ChatMetaChanged(meta));
        cx.notify();
    }

    pub(crate) fn toggle_reaction(&mut self, message: usize, emoji: &str, cx: &mut Context<Self>) {
        let mut meta = self.chat_meta.clone();
        meta.toggle_reaction(message, emoji, LOCAL_AUTHOR);
        self.update_chat_meta(meta, cx);
    }

    pub(crate) fn toggle_pin(&mut self, message: usize, cx: &mut Context<Self>) {
        let mut meta = self.chat_meta.clone();
        meta.toggle_pin(message);
        self.update_chat_meta(meta, cx);
    }

    fn open_reaction_palette(
        &mut self,
        message: usize,
        anchor: AnchorSlot,
        cx: &mut Context<Self>,
    ) {
        self.message_menu = None;
        self.links.open = None;
        self.selection.hide_menu();
        if self
            .reaction_palette
            .as_ref()
            .is_some_and(|palette| palette.message == message)
        {
            self.reaction_palette = None;
        } else {
            self.reaction_palette = Some(ReactionPalette { message, anchor });
        }
        cx.notify();
    }

    pub(crate) fn open_message_menu(
        &mut self,
        message_start: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document || self.inline_activity {
            return;
        }
        let exists = self.messages.iter().any(|message| {
            message.start == message_start && matches!(message.role.as_str(), "user" | "assistant")
        });
        if !exists {
            return;
        }
        self.reaction_palette = None;
        self.links.open = None;
        self.selection.hide_menu();

        let pinned = self.chat_meta.is_pinned(message_start);
        let text = self.message_copy_text(message_start).unwrap_or_default();
        let reactions: Vec<MenuAction> = REACTION_PALETTE
            .iter()
            .map(|emoji| {
                MenuAction::new(
                    format!("react:{emoji}"),
                    format!("{emoji}  {}", reaction_name(emoji)),
                )
                .checked(self.chat_meta.has_reaction(
                    message_start,
                    emoji,
                    LOCAL_AUTHOR,
                ))
            })
            .collect();
        let items = vec![
            MenuItem::Header("Message".into()),
            MenuAction::new("react", "Add reaction")
                .icon("smile")
                .submenu(reactions)
                .into(),
            MenuItem::Separator,
            MenuAction::new(
                "pin",
                if pinned {
                    "Unpin message"
                } else {
                    "Pin message"
                },
            )
            .icon(if pinned { "pin-off" } else { "pin" })
            .into(),
            MenuAction::new("copy", "Copy message")
                .icon("response-copy")
                .disabled(text.trim().is_empty())
                .into(),
            MenuItem::Separator,
            MenuAction::new("branch", "Branch conversation from here")
                .icon("git-branch")
                .into(),
        ];
        let menu = cx.new(|cx| Menu::new("Message actions", items, window, cx));
        let events = cx.subscribe_in(
            &menu,
            window,
            move |this, _, event: &MenuEvent, _window, cx| {
                this.message_menu = None;
                if let MenuEvent::Picked(id, _) = event {
                    this.run_message_action(message_start, id, cx);
                }
                cx.notify();
            },
        );
        self.message_menu = Some(MessageMenu {
            message: message_start,
            position,
            menu,
            _events: events,
        });
        cx.stop_propagation();
        cx.notify();
    }

    fn run_message_action(&mut self, message: usize, action: &str, cx: &mut Context<Self>) {
        if let Some(emoji) = action.strip_prefix("react:") {
            self.toggle_reaction(message, emoji, cx);
        } else if action == "pin" {
            self.toggle_pin(message, cx);
        } else if action == "copy" {
            if let Some(text) = self.message_copy_text(message) {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        } else if action == "branch"
            && let Some(through) = self.message_branch_point(message)
        {
            cx.emit(ResponseRequest::Branch { message, through });
        }
    }

    fn message_block_end(&self, start: usize) -> Option<usize> {
        if start >= self.source.len() {
            return None;
        }
        let mut end = start + 1;
        while end < self.source.len() && !self.source[end].first {
            end += 1;
        }
        while end < self.source.len()
            && self.source[end].role == native_code_core::transcript::attachments::ROLE
        {
            end += 1;
            while end < self.source.len() && !self.source[end].first {
                end += 1;
            }
        }
        Some(end)
    }

    fn message_branch_point(&self, message: usize) -> Option<usize> {
        let exists = self.messages.iter().any(|entry| {
            entry.start == message && matches!(entry.role.as_str(), "user" | "assistant")
        });
        exists.then(|| self.message_block_end(message)).flatten()
    }

    fn message_copy_text(&self, start: usize) -> Option<String> {
        let end = self.message_block_end(start)?;
        let rows: Vec<&Row> = self.source[start..end]
            .iter()
            .filter(|row| {
                row.role != native_code_core::transcript::attachments::ROLE
                    && row.role != "mono-system"
            })
            .collect();
        let text: String = rows.iter().map(|row| row.text.as_str()).collect();
        Some(text)
    }

    /// Move the list to the first displayed row of a message, expanding its
    /// source page first if history has not been loaded that far yet.
    pub(crate) fn jump_to_message(&mut self, start: usize, cx: &mut Context<Self>) {
        self.list.pause_following_tail();
        if self.messages.iter().any(|message| message.start == start) {
            self.scroll_to_message(start, cx);
            return;
        }
        self.pending_jump = Some(start);
        if self.history_before.is_some() {
            if !self.history_loading {
                self.load_older_page(true, cx);
            }
        } else if self.history_start > 0 && !self.history_loading {
            self.load_older_history(cx);
        }
    }

    pub(super) fn settle_pending_jump(&mut self, cx: &mut Context<Self>) {
        let Some(start) = self.pending_jump else {
            return;
        };
        if self.messages.iter().any(|message| message.start == start) {
            self.pending_jump = None;
            self.scroll_to_message(start, cx);
        } else if self.history_before.is_some() && !self.history_loading {
            self.load_older_page(true, cx);
        } else if self.history_start > 0 && !self.history_loading {
            self.load_older_history(cx);
        }
    }

    fn scroll_to_message(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(message_ix) = self
            .messages
            .iter()
            .position(|message| message.start == start)
        else {
            return;
        };
        let Some(item_ix) = self
            .rows
            .iter()
            .position(|row| row.message == message_ix && !row.work)
            .or_else(|| self.rows.iter().position(|row| row.message == message_ix))
        else {
            return;
        };
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(0.),
        });
        let born = Instant::now();
        self.highlighted_message = Some((start, born));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HIGHLIGHT_DURATION).await;
            let _ = this.update(cx, |this, cx| {
                if this.highlighted_message.is_some_and(|(_, at)| at == born) {
                    this.highlighted_message = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Whether an open reaction palette or message menu still anchors to this
    /// message, so its hover controls must stay mounted after hover ends.
    pub(super) fn controls_keep_open(&self, message_start: usize) -> bool {
        self.reaction_palette
            .as_ref()
            .is_some_and(|palette| palette.message == message_start)
            || self
                .message_menu
                .as_ref()
                .is_some_and(|menu| menu.message == message_start)
    }

    /// The circular add-reaction and pin controls revealed on hover. Mono
    /// mounts them in the message's own action strip (same band, same row) so
    /// they never draw on top of its icons; classic keeps them in the floating
    /// decorations row.
    pub(super) fn decoration_controls(
        &self,
        message_start: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pinned = self.chat_meta.is_pinned(message_start);
        let anchor = self
            .reaction_anchors
            .get(&message_start)
            .cloned()
            .unwrap_or_default();
        let palette_open = self
            .reaction_palette
            .as_ref()
            .is_some_and(|palette| palette.message == message_start);
        let pin_icon = if pinned { "pin-off" } else { "pin" };
        let pin_label = if pinned {
            "Unpin message"
        } else {
            "Pin message"
        };
        let reaction_trigger = div()
            .id(("message-reaction-add", message_start))
            .debug_selector({
                let selector = format!("message-reaction-add-{message_start}");
                move || selector.clone()
            })
            .role(Role::Button)
            .aria_label("Add reaction")
            .aria_expanded(palette_open)
            .flex()
            .items_center()
            .justify_center()
            .size(px(24.))
            .rounded_full()
            .border_1()
            .border_color(content(0.12))
            .bg(content(if palette_open { 0.12 } else { 0.04 }))
            .text_color(content(0.62))
            .cursor_pointer()
            .hover(|style| style.bg(content(0.12)).text_color(content(1.)))
            .focus_visible(|style| style.border_2().border_color(content(0.65)))
            .child(anchor.probe())
            .child(icon("smile", 13.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_reaction_palette(message_start, anchor.clone(), cx)
            }));
        let pin_trigger = div()
            .id(("message-pin-toggle", message_start))
            .debug_selector({
                let selector = format!("message-pin-toggle-{message_start}");
                move || selector.clone()
            })
            .role(Role::Button)
            .aria_label(pin_label)
            .aria_selected(pinned)
            .flex()
            .items_center()
            .justify_center()
            .size(px(24.))
            .rounded_full()
            .border_1()
            .border_color(content(if pinned { 0.28 } else { 0.12 }))
            .bg(content(if pinned { 0.12 } else { 0.04 }))
            .text_color(content(if pinned { 0.92 } else { 0.62 }))
            .cursor_pointer()
            .hover(|style| style.bg(content(0.12)).text_color(content(1.)))
            .focus_visible(|style| style.border_2().border_color(content(0.65)))
            .child(icon(pin_icon, 12.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_pin(message_start, cx)));
        div()
            .debug_selector({
                let selector = format!("decoration-controls-{message_start}");
                move || selector.clone()
            })
            .flex()
            .items_center()
            .gap(px(4.))
            .child(reaction_trigger)
            .child(pin_trigger)
            .into_any_element()
    }

    /// Chips, pin state, reaction trigger and pin toggle below a message.
    pub(super) fn message_decorations(
        &self,
        message_start: usize,
        user: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let reactions = self.chat_meta.reactions_for(message_start);
        let mut groups: Vec<(String, usize, bool)> = Vec::new();
        for reaction in reactions {
            if let Some((_, count, active)) = groups
                .iter_mut()
                .find(|(emoji, _, _)| *emoji == reaction.emoji)
            {
                *count += 1;
                *active |= reaction.author == LOCAL_AUTHOR;
            } else {
                groups.push((reaction.emoji.clone(), 1, reaction.author == LOCAL_AUTHOR));
            }
        }
        let pinned = self.chat_meta.is_pinned(message_start);
        // The circular controls appear while the message is hovered. An open
        // palette or context menu keeps them mounted so the popover keeps its
        // reaction anchor even after the pointer moves onto it.
        let keep_open = self.controls_keep_open(message_start);
        let show_controls = self.message_hovered(message_start) || keep_open;
        let has_visible = !groups.is_empty() || pinned;
        let stacked_prompt = user && self.mono && self.stacks_on_next(message_start);
        // Mono mounts the hover controls inside the message's own action
        // strip. The decorations row then only carries always-visible chips
        // and the pinned badge; without those it has nothing to draw. A
        // stacked prompt has no prompt actions strip, so it keeps floating
        // controls below its bubble.
        if self.mono && !has_visible && !stacked_prompt {
            return None;
        }
        // Only mount the row when it has something to show. An empty reserved
        // row added 30px between messages and changed their height on delivery.
        if !has_visible && !keep_open && !self.decorations_owner_hovered(message_start) {
            return None;
        }
        // Controls with no chips or pinned badge float below the message so
        // hovering never changes row heights or moves the chat.
        let overlay = !has_visible;
        let carries_controls = !self.mono || stacked_prompt;
        let chips = groups
            .into_iter()
            .enumerate()
            .map(|(ix, (emoji, count, active))| {
                let selector = format!("reaction-chip-{message_start}-{ix}");
                let emoji_for_click = emoji.clone();
                let label = format!(
                    "{emoji} reaction, {count}{}",
                    if active { ", remove" } else { ", add" }
                );
                div()
                    .id(SharedString::from(format!(
                        "reaction-chip-{message_start}-{ix}"
                    )))
                    .debug_selector({
                        let selector = selector.clone();
                        move || selector.clone()
                    })
                    .role(Role::Button)
                    .aria_label(label)
                    .aria_selected(active)
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(px(24.))
                    .px(px(7.))
                    .rounded_full()
                    .border_1()
                    .border_color(content(if active { 0.28 } else { 0.12 }))
                    .bg(content(if active { 0.12 } else { 0.04 }))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(content(if active { 0.95 } else { 0.7 }))
                    .cursor_pointer()
                    .hover(|style| style.bg(content(0.12)).text_color(content(1.)))
                    .focus_visible(|style| style.border_2().border_color(content(0.65)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().text_size(px(13.)).child(emoji.clone()))
                    .child(div().child(count.to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_reaction(message_start, &emoji_for_click, cx);
                    }))
            });
        let base = div()
            .id(("message-decorations", message_start))
            .debug_selector({
                let selector = format!("message-decorations-{message_start}");
                move || selector.clone()
            })
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .pt(px(6.))
            // Keep the row's height while the controls wait for hover.
            .min_h(px(DECORATIONS_RESERVED_HEIGHT))
            .when(overlay, |d| {
                // Clear of the message's action strip that shares this band:
                // classic replies put their actions on the left and prompts on
                // the right, so the floating controls go on the opposite side.
                // A stacked Mono prompt has no action strip; stay under its
                // right-aligned bubble.
                let mono = self.mono;
                d.absolute()
                    .top_full()
                    .when(mono, |d| d.right_0())
                    .when(!mono, |d| {
                        d.when(user, |d| d.left_0()).when(!user, |d| d.right_0())
                    })
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.hovered_decorations = Some(message_start);
                        } else if this.hovered_decorations == Some(message_start) {
                            this.hovered_decorations = None;
                        }
                        cx.notify();
                    }))
            })
            .when(user, |d| d.justify_end())
            .when(pinned, |d| {
                d.child(
                    div()
                        .id(("message-pinned-badge", message_start))
                        .debug_selector({
                            let selector = format!("message-pinned-{message_start}");
                            move || selector.clone()
                        })
                        .role(Role::Label)
                        .aria_label("Pinned message")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .h(px(24.))
                        .px(px(7.))
                        .rounded_full()
                        .border_1()
                        .border_color(content(0.22))
                        .bg(content(0.08))
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(content(0.8))
                        .child(icon("pin", 11.))
                        .child("Pinned"),
                )
            })
            .children(chips)
            .when(show_controls && carries_controls, |d| {
                d.child(self.decoration_controls(message_start, cx))
            })
            .into_any_element();
        Some(base)
    }

    pub(super) fn chat_overlays(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut overlay = div().id("transcript-chat-overlays").absolute().inset_0();
        if let Some(open) = self.message_menu.as_ref() {
            overlay = overlay.child(
                menu_popover(&open.menu, Anchor::Point(open.position), cx).allow_outside_press(),
            );
        }
        if let Some(palette) = self.reaction_palette.as_ref() {
            let message = palette.message;
            let panel = div()
                .id("message-reaction-palette")
                .debug_selector(|| "message-reaction-palette".into())
                .role(Role::Toolbar)
                .aria_label("Message reactions")
                .flex()
                .items_center()
                .gap(px(2.))
                .p(px(4.))
                .children(REACTION_PALETTE.into_iter().map(|emoji| {
                    let active = self.chat_meta.has_reaction(message, emoji, LOCAL_AUTHOR);
                    div()
                        .id(SharedString::from(format!("message-react-option-{emoji}")))
                        .debug_selector({
                            let selector = format!("message-react-option-{emoji}");
                            move || selector.clone()
                        })
                        .role(Role::Button)
                        .aria_label(format!("React with {}", reaction_name(emoji)))
                        .aria_selected(active)
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(32.))
                        .rounded(px(8.))
                        .text_size(px(18.))
                        .line_height(px(24.))
                        .when(active, |d| d.bg(content(0.14)))
                        .hover(|style| style.bg(content(0.12)))
                        .focus_visible(|style| style.border_2().border_color(content(0.65)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(emoji)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_reaction(message, emoji, cx)
                        }))
                }));
            let weak = cx.weak_entity();
            overlay = overlay.child(
                popover(
                    "message-reaction-palette-popover",
                    Anchor::Slot(palette.anchor.clone()),
                )
                .side(Side::Top)
                .allow_outside_press()
                .padding(0.)
                .on_dismiss(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.reaction_palette = None;
                        cx.notify();
                    });
                })
                .child(panel),
            );
        }
        overlay.into_any_element()
    }
}

const HIGHLIGHT_DURATION: Duration = Duration::from_millis(1_800);
