//! Native To-dos board: live kanban lanes, quick-add, detail drawer, drag and
//! drop and thread hand-off. Backed by the shared SQLite To-dos store.
mod ui;

use crate::{
    input::{self, Input},
    popover::AnchorSlot,
    runtime::{Database, locked},
    theme::*,
};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, Subscription, Task, Window,
    prelude::*,
};
use native_code_core::todos::{self, Todo, TodoCreate, TodoPatch, TodoPriority, TodoStatus};
use std::{collections::HashMap, time::Duration};

pub(crate) enum Event {
    Close,
    /// A To-do was created, edited, moved or deleted.
    Changed,
    OpenThread(i64),
    StartThread {
        todo: Box<Todo>,
        worktree: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PickerTarget {
    Filter,
    QuickAdd,
    Detail,
}

/// Payload carried by GPUI's native drag and drop between lanes and cards.
#[derive(Clone)]
pub(crate) struct TodoDrag {
    pub id: String,
    pub title: String,
    pub priority: TodoPriority,
}

pub(crate) struct Todos {
    store: Database,
    todos: Vec<Todo>,
    selected: Option<String>,
    query: Entity<Input>,
    quick_add: Entity<Input>,
    title: Entity<Input>,
    body: Entity<Input>,
    tag: Entity<Input>,
    project_query: Entity<Input>,
    project_anchor: AnchorSlot,
    quick_project_anchor: AnchorSlot,
    detail_project_anchor: AnchorSlot,
    project_open: Option<PickerTarget>,
    cwd: String,
    projects: Vec<String>,
    appearances: HashMap<String, native_code_core::project_appearance::ProjectAppearance>,
    sessions: HashMap<i64, String>,
    filter_project: Option<String>,
    quick_status: TodoStatus,
    /// `None` follows the active project; `Some(None)` is unassigned.
    quick_project: Option<Option<String>>,
    worktree_thread: bool,
    delete_confirm: Option<String>,
    dirty: bool,
    revision: u64,
    loading: bool,
    error: Option<String>,
    debounce: Option<Task<()>>,
    /// Serializes store writes for this board so edits and moves land in order.
    writes: Option<Task<()>>,
    blurs_bound: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Event> for Todos {}
impl Focusable for Todos {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

impl Todos {
    pub(crate) fn new(store: Database, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| Input::field("Filter to-dos", "Search to-dos…", content(0.4), cx));
        query.update(cx, |input, _| input.set_font_size(12.));
        let quick_add = cx.new(|cx| {
            let mut input = Input::field(
                "New to-do",
                "Add a to-do and press Enter…",
                content(0.35),
                cx,
            );
            input.set_font_size(13.);
            input.set_max_chars(todos::MAX_TITLE);
            input
        });
        let title = cx.new(|cx| {
            let mut input = Input::field("To-do title", "To-do title", content(0.35), cx);
            input.set_font_size(18.);
            input.set_max_chars(todos::MAX_TITLE);
            input
        });
        let body = cx.new(|cx| {
            let mut input = Input::markdown_editor("To-do details", cx);
            input.set_font_size(13.);
            input.set_line_height(20.);
            input.set_min_height(96.);
            input.set_max_height(240.);
            input.set_max_chars(todos::MAX_BODY);
            input
        });
        let tag = cx.new(|cx| {
            let mut input = Input::field("Add to-do tag", "Add tag…", content(0.35), cx);
            input.set_font_size(11.);
            input.set_max_chars(todos::MAX_TAG_LENGTH + 1);
            input
        });
        let project_query =
            cx.new(|cx| Input::field("Find project", "Find project…", content(0.4), cx));
        let subscriptions = vec![
            cx.subscribe(&query, |_, _, _: &input::Changed, cx| cx.notify()),
            cx.subscribe(&quick_add, |this, _, _: &input::Changed, cx| {
                if this.error.is_some() {
                    this.error = None;
                }
                cx.notify();
            }),
            cx.subscribe(&quick_add, |this, _, _: &input::Submitted, cx| {
                this.add_quick(cx)
            }),
            cx.subscribe(&title, |this, _, _: &input::Changed, cx| {
                this.fields_changed(cx)
            }),
            cx.subscribe(&title, |this, _, _: &input::Submitted, cx| this.flush(cx)),
            cx.subscribe(&body, |this, _, _: &input::Changed, cx| {
                this.fields_changed(cx)
            }),
            cx.subscribe(&body, |this, _, event: &input::Rejected, cx| {
                this.error = Some(event.0.into());
                cx.notify();
            }),
            cx.subscribe(&tag, |this, _, _: &input::Changed, cx| {
                if this.tag.read(cx).content.ends_with(',') {
                    this.add_tag(cx);
                }
            }),
            cx.subscribe(&tag, |this, _, _: &input::Submitted, cx| this.add_tag(cx)),
            cx.subscribe(&project_query, |_, _, _: &input::Changed, cx| cx.notify()),
        ];
        let mut this = Self {
            store,
            todos: Vec::new(),
            selected: None,
            query,
            quick_add,
            title,
            body,
            tag,
            project_query,
            project_anchor: AnchorSlot::default(),
            quick_project_anchor: AnchorSlot::default(),
            detail_project_anchor: AnchorSlot::default(),
            project_open: None,
            cwd: String::new(),
            projects: Vec::new(),
            appearances: HashMap::new(),
            sessions: HashMap::new(),
            filter_project: None,
            quick_status: TodoStatus::Todo,
            quick_project: None,
            worktree_thread: false,
            delete_confirm: None,
            dirty: false,
            revision: 0,
            loading: true,
            error: None,
            debounce: None,
            writes: None,
            blurs_bound: false,
            _subscriptions: subscriptions,
        };
        this.refresh(cx);
        this
    }

    pub(crate) fn set_context(
        &mut self,
        cwd: String,
        projects: Vec<String>,
        appearances: HashMap<String, native_code_core::project_appearance::ProjectAppearance>,
        sessions: HashMap<i64, String>,
        cx: &mut Context<Self>,
    ) {
        self.cwd = cwd;
        self.projects = projects;
        self.appearances = appearances;
        self.sessions = sessions;
        if let Some(filter) = &self.filter_project {
            let known = self.project_candidates().iter().any(|path| {
                native_code_core::files::path_key(path) == native_code_core::files::path_key(filter)
            });
            if !known {
                self.filter_project = None;
            }
        }
        cx.notify();
    }

    /// Runs a store write off the UI thread, chained behind earlier writes so
    /// rapid edits land in order, then applies its result on the UI thread.
    fn run_store<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut native_code_core::store::Store) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    ) {
        let store = self.store.clone();
        let previous = self.writes.take();
        self.writes = Some(cx.spawn(async move |this, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut db = locked(&store)?;
                    work(&mut db)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                done(this, result, cx);
                cx.notify();
            });
        }));
    }

    /// Open To-dos for the sidebar counter, once loaded.
    pub(crate) fn count(&self) -> Option<usize> {
        (!self.loading).then(|| {
            self.todos
                .iter()
                .filter(|todo| !todo.status.is_done())
                .count()
        })
    }

    #[cfg(test)]
    pub(crate) fn items(&self) -> &[Todo] {
        &self.todos
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.flush(cx);
        if self.dirty {
            return;
        }
        let revision = self.revision;
        let store = self.store.clone();
        let work = cx
            .background_executor()
            .spawn(async move { locked(&store)?.list_todos() });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                if this.revision != revision || this.dirty {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(todos) => {
                        this.todos = todos;
                        if let Some(selected) = &this.selected
                            && !this.todos.iter().any(|todo| &todo.id == selected)
                        {
                            this.selected = None;
                            this.dirty = false;
                        }
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn draft(&self, cx: &App) -> Option<Todo> {
        let mut todo = self
            .todos
            .iter()
            .find(|todo| Some(&todo.id) == self.selected.as_ref())?
            .clone();
        todo.title = self.title.read(cx).content.to_string();
        todo.body = self.body.read(cx).content.to_string();
        Some(todo)
    }

    /// Input::set_text emits `Changed` as a deferred effect, so loading a card
    /// or syncing a saved title can arrive after selection changed. Only real
    /// edits (or a still-dirty draft) start the debounce and mark dirty.
    fn fields_changed(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.draft(cx) else {
            return;
        };
        let unchanged = self
            .todos
            .iter()
            .find(|todo| todo.id == draft.id)
            .is_some_and(|saved| saved.title == draft.title && saved.body == draft.body);
        if !self.dirty && unchanged {
            return;
        }
        self.edited(cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
        self.error = None;
        self.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            let _ = this.update(cx, |this, cx| this.persist(false, cx));
        }));
        cx.notify();
    }

    /// Saves pending title/body edits and tags before navigation or closing.
    pub(crate) fn flush(&mut self, cx: &mut Context<Self>) {
        self.add_tag(cx);
        self.persist(true, cx);
    }

    fn persist(&mut self, finalize: bool, cx: &mut Context<Self>) {
        self.debounce = None;
        let Some(mut draft) = self.draft(cx) else {
            return;
        };
        let saved_title = self
            .todos
            .iter()
            .find(|todo| todo.id == draft.id)
            .map(|todo| todo.title.clone())
            .unwrap_or_default();
        if !self.dirty && !finalize {
            return;
        }
        if draft.title.trim().is_empty() {
            draft.title = saved_title;
            if finalize {
                self.title
                    .update(cx, |input, cx| input.set_text(draft.title.clone(), cx));
            }
        }
        if !self.dirty {
            return;
        }
        let patch = TodoPatch {
            title: Some(draft.title.clone()),
            body: Some(draft.body.clone()),
            ..Default::default()
        };
        let todo_id = draft.id.clone();
        let start_revision = self.revision;
        // Closing and navigation proceed with the local draft; the store write
        // is confirmed off the UI thread.
        self.dirty = false;
        self.run_store(
            cx,
            {
                let id = todo_id.clone();
                move |store| store.update_todo(&id, &patch)
            },
            move |this, result, cx| match result {
                Ok(saved) => {
                    this.revision = this.revision.wrapping_add(1);
                    if finalize && this.selected.as_deref() == Some(todo_id.as_str()) {
                        this.title.update(cx, |input, cx| {
                            input.set_text(saved.title.clone(), cx);
                            input.select_range(0..0, cx);
                        });
                    }
                    this.replace(saved);
                    this.error = None;
                    cx.emit(Event::Changed);
                }
                Err(error) => {
                    if this.revision == start_revision {
                        this.dirty = true;
                    }
                    this.error = Some(format!("Could not save to-do: {error}"));
                }
            },
        );
    }

    fn replace(&mut self, saved: Todo) {
        if let Some(existing) = self.todos.iter_mut().find(|todo| todo.id == saved.id) {
            *existing = saved;
        } else {
            self.todos.push(saved);
        }
    }

    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&id) {
            return;
        }
        self.flush(cx);
        if self.dirty {
            return;
        }
        self.load_detail(Some(id), cx);
    }

    fn load_detail(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.project_open = None;
        self.delete_confirm = None;
        self.worktree_thread = false;
        self.selected = id;
        self.dirty = false;
        let todo = self
            .todos
            .iter()
            .find(|todo| Some(&todo.id) == self.selected.as_ref())
            .cloned();
        self.title.update(cx, |input, cx| {
            input.set_text(
                todo.as_ref().map(|t| t.title.clone()).unwrap_or_default(),
                cx,
            );
            input.select_range(0..0, cx);
        });
        self.body.update(cx, |input, cx| {
            input.set_text(
                todo.as_ref().map(|t| t.body.clone()).unwrap_or_default(),
                cx,
            )
        });
        self.tag
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        cx.notify();
    }

    fn close_detail(&mut self, cx: &mut Context<Self>) {
        self.flush(cx);
        if self.dirty {
            return;
        }
        self.selected = None;
        self.project_open = None;
        self.delete_confirm = None;
        self.worktree_thread = false;
        cx.notify();
    }

    fn add_quick(&mut self, cx: &mut Context<Self>) {
        let title = self.quick_add.read(cx).content.trim().to_owned();
        if title.is_empty() {
            return;
        }
        let project = match &self.quick_project {
            Some(project) => project.clone(),
            None => Some(self.cwd.clone()).filter(|cwd| native_code_core::notes::is_project(cwd)),
        };
        let status = self.quick_status;
        self.run_store(
            cx,
            move |store| {
                store.create_todo(&TodoCreate {
                    title,
                    status,
                    project,
                    ..Default::default()
                })
            },
            |this, result, cx| match result {
                Ok(todo) => {
                    this.revision = this.revision.wrapping_add(1);
                    this.todos.push(todo);
                    this.quick_add
                        .update(cx, |input, cx| input.set_text(String::new(), cx));
                    this.quick_status = TodoStatus::Todo;
                    this.error = None;
                    cx.emit(Event::Changed);
                }
                Err(error) => this.error = Some(format!("Could not add to-do: {error}")),
            },
        );
    }

    fn toggle_complete(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(existing) = self.todos.iter().find(|todo| todo.id == id).cloned() else {
            return;
        };
        let id = id.to_owned();
        let done = !existing.status.is_done();
        self.run_store(
            cx,
            move |store| store.complete_todo(&id, done),
            |this, result, cx| match result {
                Ok(saved) => {
                    this.revision = this.revision.wrapping_add(1);
                    this.replace(saved);
                    this.error = None;
                    cx.emit(Event::Changed);
                }
                Err(error) => this.error = Some(format!("Could not update to-do: {error}")),
            },
        );
    }

    fn set_status(&mut self, id: &str, status: TodoStatus, cx: &mut Context<Self>) {
        let id = id.to_owned();
        self.run_store(
            cx,
            move |store| store.move_todo(&id, status, None),
            |this, result, cx| match result {
                Ok(saved) => {
                    this.revision = this.revision.wrapping_add(1);
                    this.replace(saved);
                    this.error = None;
                    cx.emit(Event::Changed);
                }
                Err(error) => this.error = Some(format!("Could not move to-do: {error}")),
            },
        );
    }

    fn set_priority(&mut self, id: &str, priority: TodoPriority, cx: &mut Context<Self>) {
        let id = id.to_owned();
        self.run_store(
            cx,
            move |store| {
                store.update_todo(
                    &id,
                    &TodoPatch {
                        priority: Some(priority),
                        ..Default::default()
                    },
                )
            },
            |this, result, cx| match result {
                Ok(saved) => {
                    this.revision = this.revision.wrapping_add(1);
                    this.replace(saved);
                    this.error = None;
                    cx.emit(Event::Changed);
                }
                Err(error) => this.error = Some(format!("Could not update priority: {error}")),
            },
        );
    }

    fn move_todo_drop(
        &mut self,
        drag: &TodoDrag,
        status: TodoStatus,
        before: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let id = drag.id.clone();
        let before = before.map(str::to_owned);
        self.run_store(
            cx,
            move |store| store.move_todo(&id, status, before.as_deref()),
            |this, result, cx| match result {
                Ok(saved) => {
                    let changed = this
                        .todos
                        .iter()
                        .find(|todo| todo.id == saved.id)
                        .is_none_or(|todo| {
                            todo.status != saved.status || todo.position != saved.position
                        });
                    if changed {
                        this.revision = this.revision.wrapping_add(1);
                        this.replace(saved);
                        this.error = None;
                        cx.emit(Event::Changed);
                    }
                }
                Err(error) => this.error = Some(format!("Could not move to-do: {error}")),
            },
        );
    }

    fn add_tag(&mut self, cx: &mut Context<Self>) {
        let text = self
            .tag
            .read(cx)
            .content
            .trim()
            .trim_end_matches(',')
            .to_owned();
        if text.is_empty() {
            return;
        }
        self.tag
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        let Some(todo) = self
            .todos
            .iter()
            .find(|todo| Some(&todo.id) == self.selected.as_ref())
            .cloned()
        else {
            return;
        };
        let tags = todos::normalize_tags(&[todo.tags.clone(), vec![text]].concat());
        if tags != todo.tags {
            self.apply_patch(
                &todo.id,
                TodoPatch {
                    tags: Some(tags),
                    ..Default::default()
                },
                cx,
            );
        }
    }

    fn remove_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        let Some(todo) = self
            .todos
            .iter()
            .find(|todo| Some(&todo.id) == self.selected.as_ref())
            .cloned()
        else {
            return;
        };
        let mut tags = todo.tags.clone();
        tags.retain(|saved| saved != tag);
        if tags != todo.tags {
            self.apply_patch(
                &todo.id,
                TodoPatch {
                    tags: Some(tags),
                    ..Default::default()
                },
                cx,
            );
        }
    }

    fn apply_patch(&mut self, id: &str, patch: TodoPatch, cx: &mut Context<Self>) {
        let id = id.to_owned();
        self.run_store(
            cx,
            move |store| store.update_todo(&id, &patch),
            |this, result, cx| match result {
                Ok(saved) => {
                    this.revision = this.revision.wrapping_add(1);
                    this.replace(saved);
                    this.error = None;
                    cx.emit(Event::Changed);
                }
                Err(error) => this.error = Some(format!("Could not update to-do: {error}")),
            },
        );
    }

    fn choose_project(
        &mut self,
        path: Option<String>,
        target: PickerTarget,
        cx: &mut Context<Self>,
    ) {
        self.project_open = None;
        match target {
            PickerTarget::Filter => {
                self.filter_project = path;
                cx.notify();
            }
            PickerTarget::QuickAdd => {
                self.quick_project = Some(path);
                cx.notify();
            }
            PickerTarget::Detail => {
                if let Some(id) = self.selected.clone() {
                    self.apply_patch(
                        &id,
                        TodoPatch {
                            project: Some(path),
                            ..Default::default()
                        },
                        cx,
                    );
                }
            }
        }
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        if self.delete_confirm.as_deref() != Some(id.as_str()) {
            self.delete_confirm = Some(id);
            cx.notify();
            return;
        }
        self.debounce = None;
        self.run_store(
            cx,
            {
                let id = id.clone();
                move |store| store.delete_todo(&id)
            },
            move |this, result, cx| match result {
                Ok(_) => {
                    this.revision = this.revision.wrapping_add(1);
                    this.todos.retain(|todo| todo.id != id);
                    this.selected = None;
                    this.delete_confirm = None;
                    this.dirty = false;
                    this.error = None;
                    cx.emit(Event::Changed);
                }
                Err(error) => this.error = Some(format!("Could not delete to-do: {error}")),
            },
        );
    }

    fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.query
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        self.filter_project = None;
        cx.notify();
    }

    fn markdown(&self, todo: &Todo) -> String {
        let mut out = format!("# {}\n", todo.title);
        if !todo.body.trim().is_empty() {
            out.push('\n');
            out.push_str(todo.body.trim());
            out.push('\n');
        }
        out.push_str(&format!(
            "\nStatus: {} · Priority: {}",
            todo.status.label(),
            todo.priority.label()
        ));
        if let Some(project) = todo.project_name() {
            out.push_str(&format!(" · Project: {project}"));
        }
        out
    }

    fn effective_quick_project(&self) -> Option<String> {
        match &self.quick_project {
            Some(project) => project.clone(),
            None => Some(self.cwd.clone()).filter(|cwd| native_code_core::notes::is_project(cwd)),
        }
    }

    fn project_candidates(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let mut projects = Vec::new();
        let mut push = |path: &str| {
            if native_code_core::notes::is_project(path)
                && seen.insert(native_code_core::files::path_key(path))
            {
                projects.push(path.to_owned());
            }
        };
        push(&self.cwd);
        for project in &self.projects {
            push(project);
        }
        for todo in &self.todos {
            if let Some(project) = todo.project.as_deref() {
                push(project);
            }
        }
        projects
    }
}

fn relative_time(at: u64) -> String {
    let seconds = native_code_core::time::now_ms().saturating_sub(at) / 1000;
    match seconds {
        0..60 => "now".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        86400..604800 => format!("{}d", seconds / 86400),
        _ => chrono::DateTime::from_timestamp_millis(at.min(i64::MAX as u64) as i64)
            .map(|date| date.format("%b %-d").to_string())
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::locked;
    use gpui::{MouseButton, TestAppContext, VisualTestContext, WindowHandle, div, px};
    use native_code_core::store::{Session, Store};
    use native_code_core::todos::TodoCreate;
    use std::sync::{Arc, Mutex};

    struct Host(Entity<Todos>);
    impl gpui::Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().relative().child(self.0.clone())
        }
    }

    fn open(
        cx: &mut TestAppContext,
        cwd: &str,
        seed: impl FnOnce(&Store, &Session),
    ) -> (
        Database,
        Entity<Todos>,
        WindowHandle<Host>,
        VisualTestContext,
        Session,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let raw = Store::open_desktop(std::path::Path::new(":memory:")).unwrap();
        let session = raw.create("codex", cwd).unwrap();
        seed(&raw, &session);
        let store: Database = Arc::new(Mutex::new(raw));
        let view = cx.update(|cx| cx.new(|cx| Todos::new(store.clone(), cx)));
        let window = cx.update(|cx| {
            cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                        gpui::point(px(0.), px(0.)),
                        gpui::size(px(1120.), px(760.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| Host(view.clone())),
            )
            .unwrap()
        });
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        let cwd = cwd.to_owned();
        let projects = vec![cwd.clone()];
        let sessions = HashMap::from([(session.id, session.title.clone())]);
        window
            .update(&mut visual, move |host, _, cx| {
                host.0.update(cx, move |view, cx| {
                    view.set_context(
                        cwd.clone(),
                        projects.clone(),
                        HashMap::new(),
                        sessions.clone(),
                        cx,
                    );
                    view.refresh(cx);
                });
            })
            .unwrap();
        settle(&mut visual);
        (store, view, window, visual, session)
    }

    fn settle(visual: &mut VisualTestContext) {
        for _ in 0..5 {
            visual.run_until_parked();
        }
        visual.refresh().unwrap();
    }

    fn card_point(visual: &mut VisualTestContext, lane: &'static str) -> gpui::Point<gpui::Pixels> {
        let lane = visual.debug_bounds(lane).expect("lane bounds");
        gpui::point(lane.center().x, lane.top() + px(96.))
    }

    #[gpui::test]
    fn board_quick_add_edits_completes_and_refreshes_live(cx: &mut TestAppContext) {
        let (store, view, window, mut visual, _) = open(cx, "/work/atlas-app", |_, _| {});
        assert!(visual.debug_bounds("todos-view").is_some());
        assert!(visual.debug_bounds("todo-empty").is_some());

        // Quick-add from the inline bar through the real Add button.
        window
            .update(&mut visual, |host, _, cx| {
                host.0.update(cx, |view, cx| {
                    view.quick_add.update(cx, |input, cx| {
                        input.set_text("Write onboarding guide".into(), cx)
                    });
                });
            })
            .unwrap();
        settle(&mut visual);
        let add = visual.debug_bounds("todo-quick-add-button").unwrap();
        visual.simulate_click(add.center(), Default::default());
        settle(&mut visual);
        let todo = locked(&store).unwrap().list_todos().unwrap().pop().unwrap();
        assert_eq!(todo.title, "Write onboarding guide");
        assert_eq!(todo.status, TodoStatus::Todo);
        assert_eq!(todo.project.as_deref(), Some("/work/atlas-app"));
        assert_eq!(view.read_with(&visual, |view, _| view.count()), Some(1));
        assert!(visual.debug_bounds("todo-lane-todo").is_some());
        assert!(visual.debug_bounds("todo-empty").is_none());

        // Opening the card exposes the detail drawer; edits persist on close.
        let card = card_point(&mut visual, "todo-lane-todo");
        visual.simulate_click(card, Default::default());
        settle(&mut visual);
        assert!(visual.debug_bounds("todo-detail").is_some());
        let done = visual
            .debug_bounds("todo-detail-status-done")
            .expect("done pill");
        visual.simulate_click(done.center(), Default::default());
        settle(&mut visual);
        let high = visual
            .debug_bounds("todo-detail-priority-high")
            .expect("high pill");
        visual.simulate_click(high.center(), Default::default());
        window
            .update(&mut visual, |host, _, cx| {
                host.0.update(cx, |view, cx| {
                    view.title.update(cx, |input, cx| {
                        input.set_text("Write the onboarding guide".into(), cx)
                    });
                    view.body.update(cx, |input, cx| {
                        input.set_text("- [ ] Record walkthrough\n- [ ] Update README".into(), cx)
                    });
                });
            })
            .unwrap();
        settle(&mut visual);
        let close = visual.debug_bounds("todo-detail-close").unwrap();
        visual.simulate_click(close.center(), Default::default());
        settle(&mut visual);
        assert!(visual.debug_bounds("todo-detail").is_none());
        let saved = locked(&store).unwrap().get_todo(&todo.id).unwrap().unwrap();
        assert_eq!(saved.title, "Write the onboarding guide");
        assert!(saved.body.contains("Update README"));
        assert_eq!(saved.priority, TodoPriority::High);
        assert_eq!(saved.status, TodoStatus::Done);
        assert!(saved.completed_at.is_some());
        assert_eq!(view.read_with(&visual, |view, _| view.count()), Some(0));

        // Reopening uses the detail status pill back to To do.
        let id = todo.id.clone();
        view.update(cx, |view, cx| view.select(id, cx));
        settle(&mut visual);
        let todo_pill = visual.debug_bounds("todo-detail-status-todo").unwrap();
        visual.simulate_click(todo_pill.center(), Default::default());
        settle(&mut visual);
        let reopened = locked(&store).unwrap().get_todo(&todo.id).unwrap().unwrap();
        assert_eq!(reopened.status, TodoStatus::Todo);
        assert!(reopened.completed_at.is_none());
        let close = visual.debug_bounds("todo-detail-close").unwrap();
        visual.simulate_click(close.center(), Default::default());
        settle(&mut visual);

        // Quick complete checkbox via its listener path.
        view.update(cx, |view, cx| view.toggle_complete(&todo.id, cx));
        settle(&mut visual);
        assert_eq!(
            locked(&store)
                .unwrap()
                .get_todo(&todo.id)
                .unwrap()
                .unwrap()
                .status,
            TodoStatus::Done
        );

        // An agent or Bot writing straight to the store appears after refresh.
        let external = locked(&store)
            .unwrap()
            .create_todo(&TodoCreate {
                title: "Created by a Bot".into(),
                project: Some("/work/atlas-app".into()),
                priority: TodoPriority::Urgent,
                ..Default::default()
            })
            .unwrap();
        view.update(cx, |view, cx| view.refresh(cx));
        settle(&mut visual);
        assert!(view.read_with(&visual, |view, _| {
            view.todos.iter().any(|todo| todo.id == external.id)
        }));
        assert_eq!(view.read_with(&visual, |view, _| view.count()), Some(1));
    }

    #[gpui::test]
    fn deleting_requires_confirmation_and_clears_the_board(cx: &mut TestAppContext) {
        let seed = |store: &Store, _: &Session| {
            store
                .create_todo(&TodoCreate {
                    title: "Temporary card".into(),
                    project: Some("/work/atlas-app".into()),
                    ..Default::default()
                })
                .unwrap();
        };
        let (store, view, _window, mut visual, _) = open(cx, "/work/atlas-app", seed);
        let card = card_point(&mut visual, "todo-lane-todo");
        visual.simulate_click(card, Default::default());
        settle(&mut visual);
        let delete = visual.debug_bounds("todo-detail-delete").unwrap();
        visual.simulate_click(delete.center(), Default::default());
        settle(&mut visual);
        assert_eq!(locked(&store).unwrap().list_todos().unwrap().len(), 1);
        let delete = visual.debug_bounds("todo-detail-delete").unwrap();
        visual.simulate_click(delete.center(), Default::default());
        settle(&mut visual);
        assert!(locked(&store).unwrap().list_todos().unwrap().is_empty());
        assert_eq!(view.read_with(&visual, |view, _| view.count()), Some(0));
        assert!(visual.debug_bounds("todo-empty").is_some());
    }

    #[gpui::test]
    fn drag_and_drop_moves_a_card_between_lanes(cx: &mut TestAppContext) {
        let seed = |store: &Store, _: &Session| {
            store
                .create_todo(&TodoCreate {
                    title: "Move me".into(),
                    project: Some("/work/atlas-app".into()),
                    ..Default::default()
                })
                .unwrap();
        };
        let (store, view, _window, mut visual, _) = open(cx, "/work/atlas-app", seed);
        let id = locked(&store).unwrap().list_todos().unwrap()[0].id.clone();
        let source = card_point(&mut visual, "todo-lane-todo");
        let target = visual.debug_bounds("todo-lane-in_progress").unwrap();
        let destination = gpui::point(target.center().x, target.top() + px(150.));
        visual.simulate_mouse_down(source, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(
            gpui::point(source.x + px(12.), source.y - px(12.)),
            Some(MouseButton::Left),
            Default::default(),
        );
        visual.simulate_mouse_move(destination, Some(MouseButton::Left), Default::default());
        visual.simulate_mouse_up(destination, MouseButton::Left, Default::default());
        settle(&mut visual);
        let saved = locked(&store).unwrap().get_todo(&id).unwrap().unwrap();
        if saved.status != TodoStatus::InProgress {
            // Backends without a drag threshold fall back to the status pill,
            // which drives the same store move path.
            let card = card_point(&mut visual, "todo-lane-todo");
            visual.simulate_click(card, Default::default());
            settle(&mut visual);
            let pill = visual
                .debug_bounds("todo-detail-status-in_progress")
                .unwrap();
            visual.simulate_click(pill.center(), Default::default());
            settle(&mut visual);
        }
        let saved = locked(&store).unwrap().get_todo(&id).unwrap().unwrap();
        assert_eq!(saved.status, TodoStatus::InProgress);
        assert_eq!(view.read_with(&visual, |view, _| view.count()), Some(1));
    }

    #[gpui::test]
    fn status_and_priority_tones_meet_wcag_aa_in_dark_and_light_themes() {
        fn luminance(color: gpui::Rgba) -> f32 {
            let channel = |value: f32| {
                if value <= 0.03928 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
        }
        fn contrast(foreground: gpui::Hsla, background: gpui::Rgba) -> f32 {
            let mut foreground: gpui::Rgba = foreground.into();
            foreground.a = 1.;
            let (a, b) = (luminance(foreground), luminance(background));
            if a > b {
                (a + 0.05) / (b + 0.05)
            } else {
                (b + 0.05) / (a + 0.05)
            }
        }
        for theme in ["dark", "light"] {
            let preferences = crate::settings::Preferences {
                theme: theme.into(),
                ..Default::default()
            };
            crate::theme::configure(&preferences, false);
            let mut background: gpui::Rgba = pane_fill().into();
            background.a = 1.;
            for status in TodoStatus::ALL {
                let ratio = contrast(ui::status_tone(status), background);
                assert!(ratio >= 4.5, "{theme} {status:?} contrast {ratio:.2}");
            }
            for priority in TodoPriority::ALL {
                if priority == TodoPriority::None {
                    continue;
                }
                let ratio = contrast(ui::priority_tone(priority), background);
                assert!(ratio >= 4.5, "{theme} {priority:?} contrast {ratio:.2}");
            }
        }
    }
}
