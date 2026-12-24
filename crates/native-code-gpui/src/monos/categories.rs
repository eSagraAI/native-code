//! Bot categories: the inline name editor and the category context menu
//! (rename, reorder, delete). Membership helpers live on `Roster`.
use super::panels::OpenPicker;
use super::*;
use crate::popover::{MenuAction, MenuItem, MenuStyle};
use gpui::{AnyView, Render, Window};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CategoryEdit {
    Create { assign: Option<String> },
    Rename { id: String },
}

pub(super) enum CategoryEditorEvent {
    Submit(String),
    Cancel,
}

pub(super) struct CategoryEditor {
    input: Entity<Input>,
    error: Option<String>,
    _events: Vec<Subscription>,
}
impl EventEmitter<CategoryEditorEvent> for CategoryEditor {}

impl CategoryEditor {
    pub(super) fn new(initial: &str, edit: &CategoryEdit, cx: &mut Context<Self>) -> Self {
        let placeholder = match edit {
            CategoryEdit::Create { .. } => "New category",
            CategoryEdit::Rename { .. } => "Category name",
        };
        Self::named(initial, "Category name", placeholder, cx)
    }
    /// The same field for anything else named inline.
    pub(super) fn named(
        initial: &str,
        label: &'static str,
        placeholder: &'static str,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut field = Input::field(label, placeholder, content(0.45), cx);
            field.set_text(initial.to_owned(), cx);
            field
        });
        let events = vec![
            cx.subscribe(&input, |_, _, _: &input::Changed, cx| cx.notify()),
            cx.subscribe(&input, |_, input, _: &input::Submitted, cx| {
                cx.emit(CategoryEditorEvent::Submit(
                    input.read(cx).content.trim().to_owned(),
                ));
            }),
        ];
        Self {
            input,
            error: None,
            _events: events,
        }
    }
    pub(super) fn input_focus(&self, cx: &App) -> gpui::FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
    pub(super) fn set_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }
}

impl Render for CategoryEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "mono-category-editor".into())
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .px_1()
            .pb_1()
            .child(
                div()
                    .rounded_lg()
                    .border_1()
                    .border_color(content(if self.error.is_some() { 0.4 } else { 0.14 }))
                    .bg(content(0.05))
                    .px_2p5()
                    .py_1p5()
                    .text_size(px(13.))
                    .child(self.input.clone()),
            )
            .when_some(self.error.clone(), |d, error| {
                d.child(
                    div()
                        .debug_selector(|| "mono-category-error".into())
                        .px_1()
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .text_color(rgb(0xf87171))
                        .child(error),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_1p5()
                    .child(
                        div()
                            .id("mono-category-cancel")
                            .debug_selector(|| "mono-category-cancel".into())
                            .role(Role::Button)
                            .aria_label("Cancel")
                            .focusable()
                            .tab_stop(true)
                            .cursor_pointer()
                            .h(px(28.))
                            .px_2p5()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.65))
                            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(CategoryEditorEvent::Cancel)),
                            )
                            .child("Cancel"),
                    )
                    .child(
                        div()
                            .id("mono-category-save")
                            .debug_selector(|| "mono-category-save".into())
                            .role(Role::Button)
                            .aria_label("Save category")
                            .focusable()
                            .tab_stop(true)
                            .cursor_pointer()
                            .h(px(28.))
                            .px_2p5()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .bg(content(0.9))
                            .text_color(background_base())
                            .hover(|s| s.bg(content(1.)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let name = this.input.read(cx).content.trim().to_owned();
                                cx.emit(CategoryEditorEvent::Submit(name));
                            }))
                            .child("Save"),
                    ),
            )
    }
}

impl Monos {
    /// Creates a Bot in `category` from that section's trailing add action.
    pub(super) fn create_in_category(
        &mut self,
        category: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.roster.create(Vec::new()).id.clone();
        if let Some(mono) = self.roster.get_mut(&id) {
            mono.category = Some(category.to_owned());
        }
        self.save(cx);
        self.open(&id, window, cx);
        self.settings = Some(SettingsSection::General);
        window.focus(&self.settings_focus, cx);
        self.changed(cx);
    }
    pub(super) fn toggle_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(mono) = self.roster.get_mut(id) else {
            return;
        };
        mono.pinned = !mono.pinned;
        self.save(cx);
        self.changed(cx);
    }

    pub(super) fn toggle_category_collapsed(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(category) = self.roster.category(id) else {
            return;
        };
        let collapsed = !category.collapsed;
        if self.roster.set_category_collapsed(id, collapsed) {
            self.save(cx);
            self.changed(cx);
        }
    }

    pub(super) fn assign_category(
        &mut self,
        mono_id: &str,
        category: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.roster.assign_category(mono_id, category).is_ok() {
            self.save(cx);
            self.changed(cx);
        }
    }

    pub(super) fn move_category(&mut self, id: &str, delta: isize, cx: &mut Context<Self>) {
        if matches!(self.roster.move_category(id, delta), Ok(true)) {
            self.save(cx);
            self.changed(cx);
        }
    }

    pub(super) fn delete_category(&mut self, target: &str, cx: &mut Context<Self>) {
        if let Ok((_, _)) = self.roster.delete_category(target) {
            self.save(cx);
            self.changed(cx);
        }
    }

    /// Opens the New/Rename category editor anchored where its menu was.
    pub(super) fn open_category_editor(
        &mut self,
        edit: CategoryEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial = match &edit {
            CategoryEdit::Create { .. } => String::new(),
            CategoryEdit::Rename { id } => self
                .roster
                .category(id)
                .map(|category| category.name.clone())
                .unwrap_or_default(),
        };
        let title = match &edit {
            CategoryEdit::Create { .. } => "New category",
            CategoryEdit::Rename { .. } => "Rename category",
        };
        let editor = cx.new(|cx| CategoryEditor::new(&initial, &edit, cx));
        let focus = editor.read(cx).input_focus(cx);
        let submitted = cx.subscribe(&editor, {
            let edit = edit.clone();
            move |this, editor, event: &CategoryEditorEvent, cx| match event {
                CategoryEditorEvent::Cancel => {
                    this.picker = None;
                    cx.notify();
                }
                CategoryEditorEvent::Submit(name) => {
                    let result = match &edit {
                        CategoryEdit::Create { assign } => {
                            this.roster.create_category(name).inspect(|category| {
                                if let Some(mono) = assign
                                    && let Some(target) = this.roster.get_mut(mono)
                                {
                                    target.category = Some(category.id.clone());
                                }
                            })
                        }
                        CategoryEdit::Rename { id } => this.roster.rename_category(id, name),
                    };
                    match result {
                        Ok(_) => {
                            this.picker = None;
                            this.save(cx);
                            this.changed(cx);
                        }
                        Err(error) => editor.update(cx, |editor, cx| editor.set_error(error, cx)),
                    }
                }
            }
        });
        let anchor = match &self.menu_anchor {
            Anchor::Point(point) => Anchor::Point(*point),
            _ => match &edit {
                CategoryEdit::Rename { id } => self.category_bounds.get(id).cloned(),
                CategoryEdit::Create { .. } => None,
            }
            .map(Anchor::Slot)
            .unwrap_or_else(|| self.menu_anchor.clone()),
        };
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
            anchor,
            width: 260.,
            align: crate::popover::Align::Start,
            _events: vec![submitted, closed],
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    /// The contextual menu of a category header: rename, reorder, delete.
    pub(super) fn open_category_menu(
        &mut self,
        id: &str,
        at: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self
            .roster
            .categories
            .iter()
            .position(|category| category.id == id)
        else {
            return;
        };
        let total = self.roster.categories.len();
        let category = self.roster.categories[index].clone();
        let menu_anchor = self.menu_anchor.clone();
        let category_anchor = self.category_bounds.get(id).cloned();
        let menu = cx.new(|cx| {
            Menu::new(
                "Category options",
                vec![
                    MenuAction::new("rename-category", "Rename category…")
                        .icon("pencil-edit")
                        .into(),
                    MenuAction::new("move-category-up", "Move up")
                        .icon("arrow-up")
                        .disabled(index == 0)
                        .into(),
                    MenuAction::new("move-category-down", "Move down")
                        .icon("arrow-down")
                        .disabled(index + 1 >= total)
                        .into(),
                    MenuItem::Separator,
                    MenuAction::new("export-category", "Export team template…")
                        .icon("share")
                        .into(),
                    MenuItem::Separator,
                    MenuAction::new("delete-category", "Delete category")
                        .description("Its Bots move to Uncategorized")
                        .icon("trash")
                        .danger()
                        .into(),
                ],
                window,
                cx,
            )
            .width(240.)
            .style(MenuStyle::Group)
        });
        let target = category.id.clone();
        let picked = cx.subscribe_in(&menu, window, move |this, _, event: &MenuEvent, w, cx| {
            let MenuEvent::Picked(action, _) = event else {
                return;
            };
            match action.as_ref() {
                "rename-category" => {
                    this.open_category_editor(CategoryEdit::Rename { id: target.clone() }, w, cx);
                    return;
                }
                "move-category-up" => this.move_category(&target, -1, cx),
                "move-category-down" => this.move_category(&target, 1, cx),
                "export-category" => {
                    let ids: Vec<String> = this
                        .roster
                        .monos
                        .iter()
                        .filter(|mono| {
                            !mono.archived && mono.category.as_deref() == Some(target.as_str())
                        })
                        .map(|mono| mono.id.clone())
                        .collect();
                    this.export_template_ids(ids, cx);
                }
                "delete-category" => this.delete_category(&target, cx),
                _ => {}
            }
            this.menu = None;
            cx.notify();
        });
        self.profile = None;
        self.picker = None;
        self.menu_anchor = match at {
            Some(at) => Anchor::Point(at),
            None => category_anchor.map(Anchor::Slot).unwrap_or(menu_anchor),
        };
        self.menu = Some((format!("category:{id}"), menu, vec![picked]));
        cx.notify();
    }

    /// Category menu items for a Bot's context menu: move to a category,
    /// uncategorize, create a new one, and rename/delete its current category.
    pub(super) fn category_menu_items(&self, mono: &Mono) -> Vec<MenuItem> {
        let mut moves: Vec<MenuAction> = self
            .roster
            .categories
            .iter()
            .map(|category| {
                MenuAction::new(format!("category:{}", category.id), category.name.clone())
                    .checked(mono.category.as_deref() == Some(category.id.as_str()))
            })
            .collect();
        moves.push(
            MenuAction::new("category:none", "Uncategorized").checked(mono.category.is_none()),
        );
        moves.push(MenuAction::new("category:new", "New category…").icon("folder-add"));
        let mut items: Vec<MenuItem> = vec![
            MenuAction::new("move-category", "Move to category")
                .icon("folder-tree")
                .submenu(moves)
                .into(),
        ];
        if mono.category.is_some() {
            items.push(MenuAction::new("rename-category", "Rename category…").into());
            items.push(
                MenuAction::new("delete-category", "Delete category")
                    .description("Its Bots move to Uncategorized")
                    .danger()
                    .into(),
            );
        }
        items
    }
}
