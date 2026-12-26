//! A Bot's conversation threads on screen: the header selector, the sidebar
//! list with collapsible folders, the profile section and their menus. The UI
//! calls them "chats", since a "thread" elsewhere in the app is a session.
use super::categories::{CategoryEditor, CategoryEditorEvent};
use super::panels::OpenPicker;
use super::*;
use crate::popover::{MenuAction, MenuItem, MenuStyle};
use gpui::AnyView;
use native_code_core::bot::threads::{BotThread, ThreadFolder};

/// What an inline name field creates or renames.
#[derive(Clone)]
enum NameEdit {
    Chat {
        thread: String,
    },
    /// A new folder, filing `file` in it when given.
    NewFolder {
        global: bool,
        file: Option<String>,
    },
    Folder {
        folder: String,
    },
}

/// A menu opened at a click point or anchored to the settings slot.
struct MenuRequest {
    key: String,
    title: &'static str,
    items: Vec<MenuItem>,
    at: Option<gpui::Point<gpui::Pixels>>,
}

fn matches_query(thread: &BotThread, query: &str) -> bool {
    thread.label().to_lowercase().contains(query)
}

fn unread_badge(unread: usize, selector: String) -> gpui::Div {
    div()
        .debug_selector(move || selector.clone())
        .flex_shrink_0()
        .h(px(15.))
        .min_w(px(15.))
        .px_1()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(10.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(background_base())
        .bg(content(0.85))
        .child(if unread > 99 {
            "99+".to_owned()
        } else {
            unread.to_string()
        })
}

impl Bots {
    /// Whether a Bot has anything to list under its row: a second chat or a
    /// folder. A Bot with one chat keeps its plain row.
    pub(super) fn has_chat_list(&self, bot: &Bot) -> bool {
        bot.live_threads().count() > 1
            || bot.live_threads().any(|thread| thread.folder.is_some())
            || self
                .roster
                .thread_folders
                .iter()
                .any(|folder| folder.bot_id.as_deref() == Some(bot.id.as_str()))
    }

    /// Whether a search matches one of the Bot's chat titles.
    pub(super) fn chat_matches(bot: &Bot, query: &str) -> bool {
        bot.live_threads()
            .any(|thread| !thread.title.is_empty() && matches_query(thread, query))
    }

    fn toggle_chats_collapsed(&mut self, bot: &str, cx: &mut Context<Self>) {
        if let Some(bot) = self.roster.get_mut(bot) {
            bot.threads_collapsed = !bot.threads_collapsed;
            self.save(cx);
            self.changed(cx);
        }
    }

    fn toggle_folder_collapsed(&mut self, bot: &str, folder: &str, cx: &mut Context<Self>) {
        if let Some(bot) = self.roster.get_mut(bot) {
            if let Some(index) = bot.collapsed_folders.iter().position(|id| id == folder) {
                bot.collapsed_folders.remove(index);
            } else {
                bot.collapsed_folders.push(folder.to_owned());
            }
            self.save(cx);
            self.changed(cx);
        }
    }

    /// One chat in a list: title, latest line, unread count and activity.
    fn chat_row(
        &self,
        bot: &Bot,
        thread: &BotThread,
        scope: &'static str,
        indent: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bot_id = bot.id.clone();
        let id = thread.id.clone();
        let selected =
            self.active.as_deref() == Some(bot_id.as_str()) && bot.selected_thread() == id;
        let state = self.thread_state(bot, &id, cx);
        let unread = self.thread_unread(bot, &id, cx);
        let busy = matches!(state, "thinking" | "working" | "waiting" | "blocked");
        let reduced = cx.reduce_motion();
        let time = (thread.updated_at > 0).then(|| {
            crate::status::relative_time(thread.updated_at, native_code_core::time::now_ms())
        });
        let preview = match state {
            "thinking" => "Thinking…".to_owned(),
            "working" => "Responding…".to_owned(),
            "waiting" => "Needs your approval".to_owned(),
            "blocked" => "Usage limit reached".to_owned(),
            _ if thread.preview.is_empty() => "No messages yet".to_owned(),
            _ => crate::preview_text::plain_preview(&thread.preview, 80),
        };
        let mut label = format!("{}, {}", thread.label(), bot.label());
        if busy {
            label.push_str(&format!(", {state}"));
        }
        if unread > 0 {
            label.push_str(&format!(", {unread} unread"));
        }
        let selector = format!("{scope}-{bot_id}-{id}");
        let badge = format!("{scope}-unread-{bot_id}-{id}");
        let status = format!("{scope}-status-{bot_id}-{id}");
        let time_selector = format!("{scope}-time-{bot_id}-{id}");
        let dot_id = SharedString::from(format!("{scope}-status-dot-{bot_id}-{id}"));
        let dot_color = floating::status_fill(state, bot.color);
        let (click_bot, click_id) = (bot_id.clone(), id.clone());
        let (key_bot, key_id) = (bot_id.clone(), id.clone());
        let (menu_bot, menu_id) = (bot_id.clone(), id.clone());
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(selected)
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .w_full()
            .h(px(36.))
            .pl(px(indent))
            .pr_2()
            .rounded_md()
            .flex()
            .items_center()
            .gap(px(8.))
            .when(selected, |d| d.bg(content(0.09)))
            .hover(|s| s.bg(content(if selected { 0.11 } else { 0.05 })))
            .child(
                div()
                    .size(px(10.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(busy, |d| {
                        d.debug_selector(move || status.clone())
                            .child(crate::status::pulse_dot(
                                dot_id, dot_color, true, reduced, 6.,
                            ))
                    })
                    .when(!busy, |d| {
                        d.child(div().size(px(6.)).rounded_full().bg(content(0.14)))
                    }),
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
                            .line_height(px(16.))
                            .font_weight(if unread > 0 {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::MEDIUM
                            })
                            .text_color(content(if selected || unread > 0 { 0.95 } else { 0.75 }))
                            .child(thread.label().to_owned()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .line_height(px(14.))
                            .text_color(content(0.42))
                            .child(preview),
                    ),
            )
            .when_some(time, |d, time| {
                d.child(
                    div()
                        .debug_selector(move || time_selector.clone())
                        .flex_shrink_0()
                        .text_size(px(10.5))
                        .line_height(px(14.))
                        .font_features(crate::status::tabular())
                        .text_color(content(0.32))
                        .child(time),
                )
            })
            .when(unread > 0, |d| d.child(unread_badge(unread, badge)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_thread(&click_bot, &click_id, window, cx);
            }))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    let key = event.keystroke.key.to_ascii_lowercase();
                    if key == "enter" || key == "space" {
                        this.select_thread(&key_bot, &key_id, window, cx);
                        cx.stop_propagation();
                    } else if key == "f10" || key == "contextmenu" {
                        this.open_chat_menu(&key_bot, &key_id, None, window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    this.open_chat_menu(&menu_bot, &menu_id, Some(event.position), window, cx);
                }),
            )
            .into_any_element()
    }

    fn folder_header(
        &self,
        bot: &Bot,
        folder: &ThreadFolder,
        count: usize,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bot_id = bot.id.clone();
        let id = folder.id.clone();
        let selector = format!("bot-chat-folder-{bot_id}-{id}");
        let add = format!("bot-chat-folder-add-{bot_id}-{id}");
        let label = format!(
            "{} folder, {count} {}{}",
            folder.name,
            if count == 1 { "chat" } else { "chats" },
            if folder.global() { ", shared" } else { "" }
        );
        let (toggle_bot, toggle_id) = (bot_id.clone(), id.clone());
        let (key_bot, key_id) = (bot_id.clone(), id.clone());
        let (menu_bot, menu_id) = (bot_id.clone(), id.clone());
        let (add_bot, add_id) = (bot_id.clone(), id.clone());
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .group("bot-chat-folder")
            .role(Role::Button)
            .aria_label(label)
            .aria_expanded(!collapsed)
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .w_full()
            .h(px(24.))
            .pl(px(4.))
            .pr(px(2.))
            .rounded_md()
            .flex()
            .items_center()
            .gap(px(5.))
            .text_size(px(11.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(content(0.55))
            .hover(|s| s.bg(content(0.05)))
            .child(
                icon(
                    if collapsed {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    },
                    11.,
                )
                .text_color(content(0.4)),
            )
            .child(icon("folder-01", 12.).text_color(content(0.45)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(folder.name.clone()),
            )
            .child(
                div()
                    .font_weight(gpui::FontWeight::NORMAL)
                    .text_color(content(0.35))
                    .child(count.to_string()),
            )
            .child(
                div()
                    .id(SharedString::from(add.clone()))
                    .debug_selector(move || add.clone())
                    .role(Role::Button)
                    .aria_label(format!("New chat in {}", folder.name))
                    .size(px(20.))
                    .flex_shrink_0()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .invisible()
                    .group_hover("bot-chat-folder", |s| s.visible())
                    .hover(|s| s.bg(content(0.1)))
                    .child(icon("plus", 11.).text_color(content(0.5)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.new_thread(&add_bot, Some(&add_id), window, cx);
                    })),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_folder_collapsed(&toggle_bot, &toggle_id, cx);
            }))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    let key = event.keystroke.key.to_ascii_lowercase();
                    if key == "enter" || key == "space" {
                        this.toggle_folder_collapsed(&key_bot, &key_id, cx);
                        cx.stop_propagation();
                    } else if key == "f10" || key == "contextmenu" {
                        this.open_folder_menu(&key_bot, &key_id, None, window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    this.open_folder_menu(&menu_bot, &menu_id, Some(event.position), window, cx);
                }),
            )
            .into_any_element()
    }

    /// The chats under a Bot's sidebar row: unfiled ones, then each folder.
    /// A search that matches chat titles narrows the list to them.
    pub(super) fn chat_list(
        &mut self,
        bot: &Bot,
        query: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.has_chat_list(bot) {
            return None;
        }
        let searching = !query.is_empty() && Self::chat_matches(bot, query);
        let collapsed = bot.threads_collapsed && !searching;
        let bot_id = bot.id.clone();
        let live: Vec<&BotThread> = bot.live_threads().collect();
        let unread: usize = live
            .iter()
            .map(|thread| self.thread_unread(bot, &thread.id, cx))
            .sum();
        let selector = format!("bot-chats-{bot_id}");
        let toggle = format!("bot-chats-toggle-{bot_id}");
        let add = format!("bot-chats-add-{bot_id}");
        let options = format!("bot-chats-options-{bot_id}");
        let (toggle_bot, add_bot, options_bot) = (bot_id.clone(), bot_id.clone(), bot_id.clone());
        let header = div()
            .w_full()
            .h(px(22.))
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                div()
                    .id(SharedString::from(toggle.clone()))
                    .debug_selector(move || toggle.clone())
                    .role(Role::Button)
                    .aria_label(format!("Chats of {}, {}", bot.label(), live.len()))
                    .aria_expanded(!collapsed)
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pl(px(4.))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(px(11.))
                    .text_color(content(0.45))
                    .hover(|s| s.text_color(content(0.9)))
                    .child(
                        icon(
                            if collapsed {
                                "chevron-right"
                            } else {
                                "chevron-down"
                            },
                            11.,
                        )
                        .text_color(content(0.4)),
                    )
                    .child(format!("Chats · {}", live.len()))
                    .when(collapsed && unread > 0, |d| {
                        d.child(unread_badge(unread, format!("bot-chats-unread-{bot_id}")))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_chats_collapsed(&toggle_bot, cx);
                    })),
            )
            .child(
                icon_button("bot-chats-add", "New chat", "plus")
                    .debug_selector(move || add.clone())
                    .size(px(20.))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.new_thread(&add_bot, None, window, cx);
                    })),
            )
            .child(
                icon_button("bot-chats-options", "Chat options", "more-horizontal")
                    .debug_selector(move || options.clone())
                    .size(px(20.))
                    .on_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            let selected = this
                                .roster
                                .get(&options_bot)
                                .map(|bot| bot.selected_thread().to_owned())
                                .unwrap_or_default();
                            let at = Some(event.position());
                            this.open_chat_menu(&options_bot, &selected, at, window, cx);
                        }),
                    ),
            );
        let mut list = div()
            .debug_selector(move || selector.clone())
            .w_full()
            .min_w_0()
            .pl(px(20.))
            .mb(px(6.))
            .flex()
            .flex_col()
            .child(header);
        if collapsed {
            return Some(list.into_any_element());
        }
        let shown = |thread: &&BotThread| !searching || matches_query(thread, query);
        for thread in live
            .iter()
            .filter(|t| t.folder.is_none())
            .filter(|t| shown(t))
        {
            list = list.child(self.chat_row(bot, thread, "bot-chat", 6., cx));
        }
        let folders: Vec<ThreadFolder> = self.roster.folders_for(&bot.id).cloned().collect();
        for folder in folders {
            let members: Vec<&BotThread> = live
                .iter()
                .copied()
                .filter(|thread| thread.folder.as_deref() == Some(folder.id.as_str()))
                .collect();
            if searching && !members.iter().any(shown) {
                continue;
            }
            let folded = !searching && bot.collapsed_folders.contains(&folder.id);
            list = list.child(self.folder_header(bot, &folder, members.len(), folded, cx));
            if folded {
                continue;
            }
            if members.is_empty() {
                let empty = format!("bot-chat-folder-empty-{}-{}", bot.id, folder.id);
                list = list.child(
                    div()
                        .debug_selector(move || empty.clone())
                        .pl(px(20.))
                        .h(px(22.))
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .text_color(content(0.35))
                        .child("Empty folder"),
                );
            }
            for thread in members.iter().filter(|t| shown(t)) {
                list = list.child(self.chat_row(bot, thread, "bot-chat", 16., cx));
            }
        }
        Some(list.into_any_element())
    }

    /// The chat switcher next to the Bot's name in the header.
    pub(super) fn chat_selector(&mut self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let bot_id = bot.id.clone();
        let selected = bot.selected_thread().to_owned();
        let label = bot
            .thread(&selected)
            .map_or("Main chat", BotThread::label)
            .to_owned();
        let elsewhere = bot
            .live_threads()
            .any(|thread| thread.id != selected && self.thread_unread(bot, &thread.id, cx) > 0);
        let slot = self.thread_anchor.clone();
        div()
            .id("bot-chat-selector")
            .debug_selector(|| "bot-chat-selector".into())
            .role(Role::Button)
            .aria_label(format!("Chat: {label}"))
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .relative()
            .h(px(26.))
            .min_w_0()
            .flex_shrink_1()
            .px(px(8.))
            .rounded_full()
            .flex()
            .items_center()
            .gap(px(5.))
            .bg(content(0.05))
            .hover(|s| s.bg(content(0.1)))
            .child(
                div()
                    .min_w_0()
                    .max_w(px(160.))
                    .truncate()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(content(0.75))
                    .child(label),
            )
            .child(icon("chevron-down", 10.).text_color(content(0.45)))
            .when(elsewhere, |d| {
                d.child(
                    div()
                        .debug_selector(|| "bot-chat-selector-unread".into())
                        .size(px(6.))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(content(0.85)),
                )
            })
            .child(slot.probe())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_chat_switcher(&bot_id, window, cx);
            }))
            .into_any_element()
    }

    /// The profile's chat list, with the archived ones to restore.
    pub(super) fn profile_chats(&self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let bot_id = bot.id.clone();
        let archived: Vec<&BotThread> = bot.threads.iter().filter(|t| t.archived).collect();
        let add_bot = bot_id.clone();
        div()
            .debug_selector(|| "bot-profile-chats".into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(content(0.45))
                    .child("CHATS"),
            )
            .children(
                bot.live_threads()
                    .map(|thread| self.chat_row(bot, thread, "bot-profile-chat", 6., cx)),
            )
            .children(archived.into_iter().map(|thread| {
                let selector = format!("bot-profile-chat-restore-{}", thread.id);
                let (bot_id, id) = (bot_id.clone(), thread.id.clone());
                div()
                    .h(px(28.))
                    .pl(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(content(0.45))
                            .child(format!("{} · archived", thread.label())),
                    )
                    .child(
                        div()
                            .id(SharedString::from(selector.clone()))
                            .debug_selector(move || selector.clone())
                            .role(Role::Button)
                            .aria_label(format!("Restore {}", thread.label()))
                            .focusable()
                            .tab_stop(true)
                            .cursor_pointer()
                            .px_2()
                            .rounded_md()
                            .text_size(px(11.))
                            .text_color(content(0.65))
                            .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
                            .child("Restore")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.run_archive(&bot_id, &id, false, cx);
                            })),
                    )
            }))
            .when(!bot.archived, |d| {
                d.child(
                    div().flex().child(
                        crate::settings::widgets::secondary_button(
                            "bot-profile-new-chat",
                            "New chat",
                            false,
                            false,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.profile = None;
                                this.new_thread(&add_bot, None, window, cx);
                            },
                        )),
                    ),
                )
            })
            .into_any_element()
    }

    fn run_archive(&mut self, bot: &str, thread: &str, archived: bool, cx: &mut Context<Self>) {
        if let Err(error) = self.archive_thread(bot, thread, archived, cx) {
            self.error = Some(error);
            cx.notify();
        }
    }

    /// "Move to folder" choices for one chat.
    fn folder_choices(&self, bot: &Bot, thread: &BotThread) -> Vec<MenuAction> {
        let mut choices: Vec<MenuAction> = self
            .roster
            .folders_for(&bot.id)
            .map(|folder| {
                let action = MenuAction::new(format!("move:{}", folder.id), folder.name.clone())
                    .checked(thread.folder.as_deref() == Some(folder.id.as_str()));
                if folder.global() {
                    action.description("Shared by every bot")
                } else {
                    action
                }
            })
            .collect();
        choices.push(MenuAction::new("move:", "No folder").checked(thread.folder.is_none()));
        choices.push(MenuAction::new("folder-new-file", "New folder…").icon("folder-add"));
        choices.push(MenuAction::new("folder-new-shared", "New shared folder…").icon("folder-add"));
        choices
    }

    /// The actions on one chat, shared by its menu and the switcher.
    fn chat_actions(&self, bot: &Bot, thread: &BotThread) -> Vec<MenuItem> {
        vec![
            MenuAction::new("rename", "Rename chat…")
                .icon("pencil-edit")
                .into(),
            MenuAction::new("move", "Move to folder")
                .icon("folder-tree")
                .submenu(self.folder_choices(bot, thread))
                .into(),
            MenuAction::new("archive", "Archive chat")
                .icon("archive")
                .description(if thread.is_main() {
                    "The main chat always stays"
                } else {
                    "Its history is kept"
                })
                .disabled(thread.is_main())
                .into(),
        ]
    }

    /// The header's menu: pick a chat, act on the current one, or restore.
    fn open_chat_switcher(&mut self, bot_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bot) = self.roster.get(bot_id).cloned() else {
            return;
        };
        let selected = bot.selected_thread().to_owned();
        let mut items = vec![MenuItem::Header("Chats".into())];
        for thread in bot.live_threads() {
            let unread = self.thread_unread(&bot, &thread.id, cx);
            let state = self.thread_state(&bot, &thread.id, cx);
            let folder = thread.folder.as_deref().and_then(|id| {
                self.roster
                    .folders_for(&bot.id)
                    .find(|folder| folder.id == id)
                    .map(|folder| folder.name.clone())
            });
            let mut about: Vec<String> = folder.into_iter().collect();
            if matches!(state, "thinking" | "working") {
                about.push("Working".into());
            } else if state == "waiting" {
                about.push("Needs your approval".into());
            }
            if unread > 0 {
                about.push(format!("{unread} unread"));
            }
            let action =
                MenuAction::new(format!("select:{}", thread.id), thread.label().to_owned())
                    .checked(thread.id == selected);
            items.push(
                if about.is_empty() {
                    action
                } else {
                    action.description(about.join(" · "))
                }
                .into(),
            );
        }
        items.push(MenuItem::Separator);
        items.push(MenuAction::new("new", "New chat").icon("plus").into());
        if let Some(thread) = bot.thread(&selected) {
            items.extend(self.chat_actions(&bot, thread));
        }
        items.push(MenuItem::Separator);
        items.push(
            MenuAction::new("folder-new", "New folder…")
                .icon("folder-add")
                .into(),
        );
        let archived: Vec<MenuAction> = bot
            .threads
            .iter()
            .filter(|thread| thread.archived)
            .map(|thread| {
                MenuAction::new(format!("restore:{}", thread.id), thread.label().to_owned())
                    .description("Restore")
            })
            .collect();
        let none = archived.is_empty();
        let restore = MenuAction::new("archived", "Archived chats").icon("archive");
        items.push(if none {
            restore
                .description("No archived chats")
                .disabled(true)
                .into()
        } else {
            restore.submenu(archived).into()
        });
        let menu = cx.new(|cx| {
            Menu::new("Chats", items, window, cx)
                .width(260.)
                .style(MenuStyle::Group)
        });
        let target = bot_id.to_owned();
        let picked = cx.subscribe_in(&menu, window, move |this, _, event: &MenuEvent, w, cx| {
            this.picker = None;
            this.menu_anchor = Anchor::Slot(this.thread_anchor.clone());
            if let MenuEvent::Picked(action, _) = event {
                this.run_chat_action(&target, &selected, action, w, cx);
            }
            cx.notify();
        });
        self.menu = None;
        self.profile = None;
        self.picker = Some(OpenPicker {
            menu,
            anchor: Anchor::Slot(self.thread_anchor.clone()),
            width: 260.,
            align: crate::popover::Align::Start,
            _events: vec![picked],
        });
        cx.notify();
    }

    fn open_menu_at(
        &mut self,
        request: MenuRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &str, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let MenuRequest {
            key,
            title,
            items,
            at,
        } = request;
        let menu = cx.new(|cx| {
            Menu::new(title, items, window, cx)
                .width(240.)
                .style(MenuStyle::Group)
        });
        let picked = cx.subscribe_in(&menu, window, move |this, _, event: &MenuEvent, w, cx| {
            this.menu = None;
            if let MenuEvent::Picked(action, _) = event {
                run(this, action, w, cx);
            }
            cx.notify();
        });
        self.profile = None;
        self.picker = None;
        self.menu_anchor = match at {
            Some(at) => Anchor::Point(at),
            None => Anchor::Slot(self.settings_anchor.clone()),
        };
        self.menu = Some((key, menu, vec![picked]));
        cx.notify();
    }

    pub(super) fn open_chat_menu(
        &mut self,
        bot_id: &str,
        thread: &str,
        at: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bot) = self.roster.get(bot_id).cloned() else {
            return;
        };
        let Some(found) = bot.thread(thread) else {
            return;
        };
        let mut items = vec![
            MenuItem::Header(found.label().to_owned().into()),
            MenuAction::new("new", "New chat").icon("plus").into(),
        ];
        items.extend(self.chat_actions(&bot, found));
        let (bot_id, thread_id) = (bot_id.to_owned(), thread.to_owned());
        self.open_menu_at(
            MenuRequest {
                key: format!("chat:{bot_id}:{thread}"),
                title: "Chat options",
                items,
                at,
            },
            window,
            cx,
            move |this, action, window, cx| {
                this.run_chat_action(&bot_id, &thread_id, action, window, cx)
            },
        );
    }

    fn open_folder_menu(
        &mut self,
        bot: &str,
        folder: &str,
        at: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = self.roster.folders_for(bot).find(|f| f.id == folder) else {
            return;
        };
        let shared = found.global();
        let items = vec![
            MenuItem::Header(found.name.clone().into()),
            MenuAction::new("new-here", "New chat here")
                .icon("plus")
                .into(),
            MenuAction::new("folder-rename", "Rename folder…")
                .icon("pencil-edit")
                .into(),
            MenuItem::Separator,
            MenuAction::new("folder-delete", "Delete folder")
                .description(if shared {
                    "Shared: every bot's chats stay, unfiled"
                } else {
                    "Its chats stay, unfiled"
                })
                .icon("trash")
                .danger()
                .into(),
        ];
        let (bot_id, folder_id) = (bot.to_owned(), folder.to_owned());
        self.open_menu_at(
            MenuRequest {
                key: format!("folder:{bot}:{folder}"),
                title: "Folder options",
                items,
                at,
            },
            window,
            cx,
            move |this, action, window, cx| match action {
                "new-here" => this.new_thread(&bot_id, Some(&folder_id), window, cx),
                "folder-rename" => this.open_name_editor(
                    &bot_id,
                    NameEdit::Folder {
                        folder: folder_id.clone(),
                    },
                    window,
                    cx,
                ),
                "folder-delete" => {
                    match this.roster.delete_folder(&bot_id, &folder_id) {
                        Ok(_) => this.save(cx),
                        Err(error) => this.error = Some(error),
                    }
                    this.changed(cx);
                }
                _ => {}
            },
        );
    }

    fn run_chat_action(
        &mut self,
        bot: &str,
        thread: &str,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = action.strip_prefix("select:") {
            self.select_thread(bot, id, window, cx);
        } else if let Some(id) = action.strip_prefix("restore:") {
            self.run_archive(bot, id, false, cx);
            self.select_thread(bot, id, window, cx);
        } else if let Some(folder) = action.strip_prefix("move:") {
            if let Err(error) = self.file_thread(bot, thread, Some(folder), cx) {
                self.error = Some(error);
            }
            self.changed(cx);
        } else {
            match action {
                "new" => self.new_thread(bot, None, window, cx),
                "archive" => self.run_archive(bot, thread, true, cx),
                "rename" => self.open_name_editor(
                    bot,
                    NameEdit::Chat {
                        thread: thread.to_owned(),
                    },
                    window,
                    cx,
                ),
                "folder-new" | "folder-new-file" | "folder-new-shared" => self.open_name_editor(
                    bot,
                    NameEdit::NewFolder {
                        global: action == "folder-new-shared",
                        file: (action != "folder-new").then(|| thread.to_owned()),
                    },
                    window,
                    cx,
                ),
                _ => {}
            }
        }
    }

    fn submit_name(
        &mut self,
        bot: &str,
        edit: &NameEdit,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match edit {
            NameEdit::Chat { thread } => {
                self.retitle_thread(bot, thread, name, cx)?;
            }
            NameEdit::NewFolder { global, file } => {
                let folder = self.roster.create_folder((!global).then_some(bot), name)?;
                if let Some(thread) = file {
                    self.roster.move_thread(bot, thread, Some(&folder.id))?;
                }
                self.save(cx);
            }
            NameEdit::Folder { folder } => {
                self.roster.rename_folder(bot, folder, name)?;
                self.save(cx);
            }
        }
        self.changed(cx);
        Ok(())
    }

    /// The inline name field, anchored where its menu was.
    fn open_name_editor(
        &mut self,
        bot: &str,
        edit: NameEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, placeholder, initial) = match &edit {
            NameEdit::Chat { thread } => (
                "Rename chat",
                "Chat name",
                self.roster
                    .get(bot)
                    .and_then(|bot| bot.thread(thread))
                    .map(|thread| thread.label().to_owned())
                    .unwrap_or_default(),
            ),
            NameEdit::NewFolder { global, .. } => (
                if *global {
                    "New shared folder"
                } else {
                    "New folder"
                },
                "Folder name",
                String::new(),
            ),
            NameEdit::Folder { folder } => (
                "Rename folder",
                "Folder name",
                self.roster
                    .folders_for(bot)
                    .find(|found| &found.id == folder)
                    .map(|found| found.name.clone())
                    .unwrap_or_default(),
            ),
        };
        let editor = cx.new(|cx| CategoryEditor::named(&initial, title, placeholder, cx));
        let focus = editor.read(cx).input_focus(cx);
        let target = bot.to_owned();
        let submitted = cx.subscribe(
            &editor,
            move |this, editor, event: &CategoryEditorEvent, cx| match event {
                CategoryEditorEvent::Cancel => {
                    this.picker = None;
                    cx.notify();
                }
                CategoryEditorEvent::Submit(name) => {
                    match this.submit_name(&target, &edit, name, cx) {
                        Ok(()) => this.picker = None,
                        Err(error) => editor.update(cx, |editor, cx| editor.set_error(error, cx)),
                    }
                    cx.notify();
                }
            },
        );
        self.menu = None;
        self.profile = None;
        let menu = cx.new(|cx| {
            Menu::new(
                title,
                vec![MenuItem::Custom(AnyView::from(editor), focus.clone())],
                window,
                cx,
            )
            .width(260.)
        });
        let closed = cx.subscribe(&menu, |this, _, _: &MenuEvent, cx| {
            if this.picker.is_some() {
                this.picker = None;
                cx.notify();
            }
        });
        self.picker = Some(OpenPicker {
            menu,
            anchor: self.menu_anchor.clone(),
            width: 260.,
            align: crate::popover::Align::Start,
            _events: vec![submitted, closed],
        });
        window.focus(&focus, cx);
        cx.notify();
    }
}
