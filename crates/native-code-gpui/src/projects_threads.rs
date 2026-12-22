//! The full-page Projects & threads destination: cards per project with its
//! threads, live state, model/effort, branch/worktree, last activity and a
//! plain-text snippet. Search and filters are local to this view; Shell pushes
//! a fresh snapshot when sessions or projects change and owns the thread and
//! project context menus.
use crate::{
    input::{self, Input},
    popover::AnchorSlot,
    runtime::{Database, locked},
    theme::*,
};
use gpui::{
    AnyElement, App, BoxShadow, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    Hsla, KeyBinding, MouseButton, Pixels, Point, Role, SharedString, Subscription, Window,
    actions, div, prelude::*, px,
};
use native_code_core::project_appearance::ProjectAppearance;
use native_code_core::session_groups::WorkItem;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

actions!(
    projects_threads,
    [
        RenameFocusedThread,
        OpenFocusedThreadMenu,
        DeleteFocusedThread
    ]
);

/// Keyboard actions for a focused thread row. Their `ProjectsThreadRow`
/// context outranks the shell's global F2/Delete sidebar bindings.
pub(crate) fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("f2", RenameFocusedThread, Some("ProjectsThreadRow")),
        KeyBinding::new("f10", OpenFocusedThreadMenu, Some("ProjectsThreadRow")),
        KeyBinding::new(
            "contextmenu",
            OpenFocusedThreadMenu,
            Some("ProjectsThreadRow"),
        ),
        KeyBinding::new("delete", DeleteFocusedThread, Some("ProjectsThreadRow")),
        KeyBinding::new("backspace", DeleteFocusedThread, Some("ProjectsThreadRow")),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Filter {
    All,
    Running,
    Changed,
    Archived,
}

impl Filter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Running => "Running",
            Self::Changed => "With changes",
            Self::Archived => "Archived",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThreadState {
    Working,
    Waiting,
    Error,
    Idle,
}

impl ThreadState {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Working => "Running",
            Self::Waiting => "Needs input",
            Self::Error => "Error",
            Self::Idle => "Idle",
        }
    }
    fn slug(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Error => "error",
            Self::Idle => "idle",
        }
    }
    fn running(self) -> bool {
        matches!(self, Self::Working | Self::Waiting)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThreadRow {
    pub id: i64,
    pub title: String,
    pub state: ThreadState,
    pub detail: Option<String>,
    pub model: String,
    pub effort: Option<String>,
    pub harness: String,
    pub branch: Option<String>,
    pub worktree: bool,
    /// Working folder for "Copy path": the thread's worktree or its project.
    pub location: String,
    pub updated_at: u64,
    /// Last reply for sessions whose live view is loaded; the view fills the
    /// rest from saved history in the background.
    pub snippet: Option<String>,
    pub archived: bool,
    pub pinned: bool,
    pub changed: bool,
    pub active: bool,
    pub work_item: Option<WorkItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ProjectGroup {
    pub path: String,
    pub label: String,
    pub appearance: ProjectAppearance,
    pub threads: Vec<ThreadRow>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Snapshot {
    pub projects: Vec<ProjectGroup>,
    pub current_project: String,
    pub collapsed: HashSet<String>,
    /// False until Shell pushes the first snapshot, so the view can show its
    /// skeleton instead of flashing an empty-projects state.
    pub loaded: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub projects: usize,
    pub threads: usize,
    pub running: usize,
    pub changed: usize,
    pub archived: usize,
}

/// Where a thread's context menu should open: at the pointer, or against the
/// row when it was opened from the keyboard.
#[derive(Clone)]
pub(crate) enum ThreadMenuAnchor {
    Point(Point<Pixels>),
    Slot(AnchorSlot),
}

pub(crate) enum Event {
    OpenThread(i64),
    NewThread(String),
    ProjectMenu { path: String, at: Point<Pixels> },
    ThreadMenu { id: i64, anchor: ThreadMenuAnchor },
    ProjectCollapsed { path: String, collapsed: bool },
    OpenProject,
    RenameThread { id: i64, title: String },
    DeleteThread(i64),
}
impl EventEmitter<Event> for ProjectsThreads {}

struct Renaming {
    id: i64,
    input: Entity<Input>,
    _events: Vec<Subscription>,
}

pub(crate) struct ProjectsThreads {
    store: Database,
    focus: FocusHandle,
    search: Entity<Input>,
    query: String,
    filter: Filter,
    snapshot: Snapshot,
    snippets: HashMap<i64, String>,
    snippets_pending: HashSet<i64>,
    snippets_attempted: HashMap<i64, u64>,
    renaming: Option<Renaming>,
    row_slots: HashMap<i64, AnchorSlot>,
    row_focus: HashMap<i64, FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

impl ProjectsThreads {
    pub(crate) fn new(store: Database, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            Input::field(
                "Search projects & threads",
                "Search projects & threads…",
                content(0.4),
                cx,
            )
        });
        let changed = cx.subscribe(&search, |this, input, _: &input::Changed, cx| {
            let next = input.read(cx).content.trim().to_lowercase();
            if this.query != next {
                this.query = next;
                cx.notify();
            }
        });
        Self {
            store,
            focus: cx.focus_handle(),
            search,
            query: String::new(),
            filter: Filter::All,
            snapshot: Snapshot::default(),
            snippets: HashMap::new(),
            snippets_pending: HashSet::new(),
            snippets_attempted: HashMap::new(),
            renaming: None,
            row_slots: HashMap::new(),
            row_focus: HashMap::new(),
            _subscriptions: vec![changed],
        }
    }

    pub(crate) fn set_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        if self.snapshot == snapshot {
            return;
        }
        let ids: HashSet<i64> = snapshot
            .projects
            .iter()
            .flat_map(|group| group.threads.iter().map(|thread| thread.id))
            .collect();
        self.snippets.retain(|id, _| ids.contains(id));
        self.snippets_attempted.retain(|id, _| ids.contains(id));
        self.row_slots.retain(|id, _| ids.contains(id));
        self.row_focus.retain(|id, _| ids.contains(id));
        if self
            .renaming
            .as_ref()
            .is_some_and(|renaming| !ids.contains(&renaming.id))
        {
            self.renaming = None;
        }
        self.snapshot = snapshot;
        self.queue_snippets(cx);
        cx.notify();
    }

    /// Reads saved history for threads whose live view is not loaded, bounded
    /// to the most recent missing snippets and cached by `updated_at`.
    fn queue_snippets(&mut self, cx: &mut Context<Self>) {
        let mut wanted: Vec<(i64, u64)> = Vec::new();
        for group in &self.snapshot.projects {
            for thread in &group.threads {
                if thread.snippet.is_some()
                    || self.snippets.contains_key(&thread.id)
                    || self.snippets_pending.contains(&thread.id)
                    || self.snippets_attempted.get(&thread.id) == Some(&thread.updated_at)
                {
                    continue;
                }
                wanted.push((thread.id, thread.updated_at));
            }
        }
        if wanted.is_empty() {
            return;
        }
        wanted.truncate(120);
        for (id, _) in &wanted {
            self.snippets_pending.insert(*id);
        }
        let store = self.store.clone();
        let task_wanted = wanted.clone();
        cx.spawn(async move |this, cx| {
            let work = cx.background_executor().spawn(async move {
                let db = locked(&store).ok()?;
                let mut found = Vec::new();
                for (id, _) in &task_wanted {
                    let Ok(history) = db.load(*id) else {
                        continue;
                    };
                    if let Some(snippet) =
                        crate::preview_text::last_assistant_text(&history.rows, 140)
                    {
                        found.push((*id, snippet));
                    }
                }
                Some(found)
            });
            let found = work.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                for (id, _) in &wanted {
                    this.snippets_pending.remove(id);
                }
                for (id, updated) in wanted {
                    this.snippets_attempted.insert(id, updated);
                }
                for (id, snippet) in found {
                    this.snippets.insert(id, snippet);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.query.clear();
        self.filter = Filter::All;
        self.search
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn set_query_for_test(&mut self, query: &str, cx: &mut Context<Self>) {
        self.query = query.trim().to_lowercase();
        self.search
            .update(cx, |input, cx| input.set_text(query.to_owned(), cx));
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn counts_for_test(&self) -> Counts {
        self.counts()
    }

    #[cfg(test)]
    pub(crate) fn visible_thread_ids_for_test(&self) -> Vec<i64> {
        self.visible_groups()
            .iter()
            .flat_map(|(_, threads)| threads.iter().map(|thread| thread.id))
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn filter_for_test(&self) -> Filter {
        self.filter
    }

    #[cfg(test)]
    pub(crate) fn renaming_for_test(&self) -> Option<i64> {
        self.renaming.as_ref().map(|renaming| renaming.id)
    }

    fn counts(&self) -> Counts {
        let mut counts = Counts::default();
        for group in &self.snapshot.projects {
            let mut active = false;
            let mut archived = false;
            for thread in &group.threads {
                if thread.archived {
                    counts.archived += 1;
                    archived = true;
                    continue;
                }
                counts.threads += 1;
                active = true;
                if thread.state.running() {
                    counts.running += 1;
                }
                if thread.changed {
                    counts.changed += 1;
                }
            }
            let counted = if self.filter == Filter::Archived {
                archived
            } else {
                active
            };
            if counted {
                counts.projects += 1;
            }
        }
        counts
    }

    fn query_matches(&self, group: &ProjectGroup, thread: &ThreadRow, snippet: &str) -> bool {
        if self.query.is_empty() {
            return true;
        }
        let mut haystack = format!(
            "{} {} {} {} {} {} {} {} {}",
            group.label,
            group.path,
            thread.title,
            snippet,
            thread.model,
            thread.effort.as_deref().unwrap_or_default(),
            thread.harness,
            thread.branch.as_deref().unwrap_or_default(),
            thread.state.label(),
        );
        if let Some(item) = &thread.work_item {
            haystack.push_str(&format!(
                " {} {} #{} {}",
                item.kind, item.repo, item.number, item.url
            ));
        }
        let haystack = haystack.to_lowercase();
        self.query
            .split_whitespace()
            .all(|term| haystack.contains(term))
    }

    fn filter_matches(&self, thread: &ThreadRow) -> bool {
        match self.filter {
            Filter::All => !thread.archived,
            Filter::Running => !thread.archived && thread.state.running(),
            Filter::Changed => !thread.archived && thread.changed,
            Filter::Archived => thread.archived,
        }
    }

    fn thread_snippet(&self, thread: &ThreadRow) -> String {
        thread
            .snippet
            .clone()
            .or_else(|| self.snippets.get(&thread.id).cloned())
            .unwrap_or_default()
    }

    fn thread_title(&self, id: i64) -> Option<String> {
        self.snapshot
            .projects
            .iter()
            .flat_map(|group| group.threads.iter())
            .find(|thread| thread.id == id)
            .map(|thread| thread.title.clone())
    }

    /// Project groups that should be drawn for the active filter and search.
    /// A plain `All` view always keeps every project so an empty project can
    /// offer its own "New thread" action.
    fn visible_groups(&self) -> Vec<(ProjectGroup, Vec<ThreadRow>)> {
        let mut visible = Vec::new();
        for group in &self.snapshot.projects {
            let matching: Vec<ThreadRow> = group
                .threads
                .iter()
                .filter(|thread| self.filter_matches(thread))
                .filter(|thread| self.query_matches(group, thread, &self.thread_snippet(thread)))
                .cloned()
                .collect();
            if (self.filter == Filter::All && self.query.is_empty()) || !matching.is_empty() {
                visible.push((group.clone(), matching));
            }
        }
        visible
    }

    fn row_slot(&mut self, id: i64) -> AnchorSlot {
        self.row_slots.entry(id).or_default().clone()
    }

    fn row_focus(&mut self, id: i64, cx: &App) -> FocusHandle {
        self.row_focus
            .entry(id)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    #[cfg(test)]
    pub(crate) fn focus_thread_for_test(
        &self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(handle) = self.row_focus.get(&id) else {
            return false;
        };
        window.focus(handle, cx);
        true
    }

    pub(crate) fn begin_rename(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = self.thread_title(id) else {
            return;
        };
        if self
            .renaming
            .as_ref()
            .is_some_and(|renaming| renaming.id == id)
        {
            return;
        }
        self.renaming = None;
        let input = cx.new(|cx| {
            let mut input = Input::field(
                "Rename thread. Press Enter to confirm or Escape to cancel.",
                "",
                content(0.35),
                cx,
            );
            input.set_font_size(14.);
            input
        });
        let len = title.len();
        input.update(cx, |input, cx| {
            input.set_text(title, cx);
            input.select_range(0..len, cx);
        });
        let focus = input.read(cx).focus_handle(cx);
        let events = vec![
            cx.subscribe_in(
                &input,
                window,
                |this, _, _: &input::Submitted, window, cx| this.finish_rename(true, window, cx),
            ),
            cx.on_blur(&focus, window, |this, window, cx| {
                this.finish_rename(true, window, cx)
            }),
        ];
        window.focus(&focus, cx);
        self.renaming = Some(Renaming {
            id,
            input,
            _events: events,
        });
        cx.notify();
    }

    fn finish_rename(&mut self, commit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        let title = renaming.input.read(cx).content.trim().to_string();
        if commit && !title.is_empty() && self.thread_title(renaming.id).as_deref() != Some(&title)
        {
            cx.emit(Event::RenameThread {
                id: renaming.id,
                title,
            });
        }
        if renaming.input.read(cx).focus_handle(cx).is_focused(window) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn chip(
        &self,
        id: &'static str,
        label: &'static str,
        count: usize,
        filter: Filter,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.filter == filter;
        let count_selector = match filter {
            Filter::All => "projects-filter-count-all",
            Filter::Running => "projects-filter-count-running",
            Filter::Changed => "projects-filter-count-changed",
            Filter::Archived => "projects-filter-count-archived",
        };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Tab)
            .aria_label(format!("{label}, {count}"))
            .aria_selected(active)
            .focusable()
            .tab_stop(true)
            .focus(view_focus_ring)
            .cursor_pointer()
            .h(px(30.))
            .px(px(10.))
            .rounded_full()
            .border_1()
            .border_color(content(if active { 0.12 } else { 0. }))
            .bg(content(if active { 0.11 } else { 0. }))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.5))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(if active { 0.98 } else { 0.55 }))
            .hover(|s| {
                s.bg(content(if active { 0.13 } else { 0.06 }))
                    .text_color(content(0.95))
            })
            .when(filter == Filter::Running, |d| {
                d.child(div().size(px(6.)).rounded_full().bg(content(if active {
                    0.9
                } else {
                    0.45
                })))
            })
            .when(filter == Filter::Changed, |d| {
                d.child(icon("git-compare", 12.).text_color(content(if active {
                    0.85
                } else {
                    0.45
                })))
            })
            .when(filter == Filter::Archived, |d| {
                d.child(icon("archive", 12.).text_color(content(if active { 0.85 } else { 0.45 })))
            })
            .child(label)
            .child(
                div()
                    .debug_selector(move || count_selector.into())
                    .h(px(18.))
                    .min_w(px(18.))
                    .px(px(5.))
                    .rounded_full()
                    .bg(content(if active { 0.14 } else { 0.06 }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(if active { 0.8 } else { 0.45 }))
                    .child(count.to_string()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.filter = filter;
                cx.notify();
            }))
            .into_any_element()
    }

    fn search_field(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("projects-search")
            .debug_selector(|| "projects-search".into())
            .relative()
            .h(px(34.))
            .flex_1()
            .min_w(px(200.))
            .max_w(px(400.))
            .rounded_full()
            .bg(content(0.05))
            .border_1()
            .border_color(content(0.07))
            .hover(|s| s.border_color(content(0.12)))
            .flex()
            .items_center()
            .child(
                icon("search", 14.)
                    .absolute()
                    .left(px(11.))
                    .top(px(10.))
                    .text_color(content(0.5)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(31.))
                    .pr(px(8.))
                    .child(self.search.clone()),
            )
            .when(!self.query.is_empty(), |d| {
                d.child(
                    div()
                        .id("projects-search-clear")
                        .debug_selector(|| "projects-search-clear".into())
                        .role(Role::Button)
                        .aria_label("Clear search")
                        .focusable()
                        .tab_stop(true)
                        .focus(view_focus_ring)
                        .cursor_pointer()
                        .mr(px(6.))
                        .size(px(22.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(content(0.1)))
                        .child(icon("close", 11.).text_color(content(0.55)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.query.clear();
                            this.search
                                .update(cx, |input, cx| input.set_text(String::new(), cx));
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }

    fn header(&mut self, counts: Counts, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let current = self.snapshot.current_project.clone();
        let mut subtitle = format!(
            "{} {} · {} {}",
            counts.projects,
            if counts.projects == 1 {
                "project"
            } else {
                "projects"
            },
            counts.threads,
            if counts.threads == 1 {
                "thread"
            } else {
                "threads"
            },
        );
        if counts.archived > 0 {
            subtitle.push_str(&format!(" · {} archived", counts.archived));
        }
        let pad = if compact { 14. } else { 24. };
        div()
            .flex_shrink_0()
            .w_full()
            .border_b_1()
            .border_color(content(0.06))
            .bg(content(0.012))
            .child(
                div()
                    .w_full()
                    .max_w(px(1240.))
                    .mx_auto()
                    .px(px(pad))
                    .pt(px(if compact { 14. } else { 20. }))
                    .pb(px(if compact { 12. } else { 16. }))
                    .flex()
                    .flex_col()
                    .gap(px(if compact { 12. } else { 14. }))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(180.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .debug_selector(|| "projects-title".into())
                                            .text_size(px(20.))
                                            .line_height(px(26.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(content(0.95))
                                            .child("Projects & threads"),
                                    )
                                    .child(
                                        div()
                                            .debug_selector(|| "projects-count".into())
                                            .text_size(px(12.))
                                            .line_height(px(16.))
                                            .text_color(content(0.45))
                                            .child(subtitle),
                                    ),
                            )
                            .child(
                                div()
                                    .id("projects-open-project")
                                    .debug_selector(|| "projects-open-project".into())
                                    .role(Role::Button)
                                    .aria_label("Open project")
                                    .focusable()
                                    .tab_stop(true)
                                    .focus(view_focus_ring)
                                    .cursor_pointer()
                                    .h(px(34.))
                                    .px_3()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(content(0.1))
                                    .bg(content(0.02))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(content(0.78))
                                    .hover(|s| {
                                        s.bg(content(0.07))
                                            .border_color(content(0.14))
                                            .text_color(content(1.))
                                    })
                                    .child(icon("folder-add", 14.).text_color(content(0.55)))
                                    .child("Open project")
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(Event::OpenProject);
                                    })),
                            )
                            .child(
                                div()
                                    .id("projects-new-thread")
                                    .debug_selector(|| "projects-new-thread".into())
                                    .role(Role::Button)
                                    .aria_label("New thread")
                                    .focusable()
                                    .tab_stop(true)
                                    .focus(view_focus_ring)
                                    .cursor_pointer()
                                    .h(px(34.))
                                    .px(px(14.))
                                    .rounded_full()
                                    .bg(content(0.92))
                                    .text_color(background_base())
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .hover(|s| s.bg(content(1.)))
                                    .child(icon("square-plus", 14.).text_color(background_base()))
                                    .child("New thread")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(Event::NewThread(current.clone()))
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(self.search_field(cx))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(self.chip(
                                        "projects-filter-all",
                                        "All",
                                        counts.threads,
                                        Filter::All,
                                        cx,
                                    ))
                                    .child(self.chip(
                                        "projects-filter-running",
                                        "Running",
                                        counts.running,
                                        Filter::Running,
                                        cx,
                                    ))
                                    .child(self.chip(
                                        "projects-filter-changed",
                                        "With changes",
                                        counts.changed,
                                        Filter::Changed,
                                        cx,
                                    ))
                                    .child(self.chip(
                                        "projects-filter-archived",
                                        "Archived",
                                        counts.archived,
                                        Filter::Archived,
                                        cx,
                                    )),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn state_ink(state: ThreadState) -> Hsla {
        match state {
            ThreadState::Error => status_fail(),
            ThreadState::Waiting => status_warn(),
            ThreadState::Working => content(0.8),
            ThreadState::Idle => content(0.42),
        }
    }

    fn state_mark(&self, row: &ThreadRow, reduced: bool) -> AnyElement {
        let id = row.id;
        let status_ink = Self::state_ink(row.state);
        match row.state {
            ThreadState::Working | ThreadState::Waiting if !reduced => div()
                .size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .child(crate::session_mark::spinner(
                    ("project-thread-spinner", id as usize),
                    crate::pulse::Rate::Smooth,
                ))
                .into_any_element(),
            ThreadState::Working => icon("circle-dashed", 13.)
                .text_color(status_ink)
                .into_any_element(),
            ThreadState::Waiting => icon("clock", 13.).text_color(status_ink).into_any_element(),
            ThreadState::Error => icon("alert-circle", 14.)
                .text_color(status_ink)
                .into_any_element(),
            ThreadState::Idle => provider_icon(&row.harness, 14.0).into_any_element(),
        }
    }

    fn state_chip(&self, state: ThreadState, id: i64, reduced: bool) -> AnyElement {
        let ink = Self::state_ink(state);
        let dot: AnyElement = if state == ThreadState::Working && !reduced {
            crate::pulse::looping(
                ("project-thread-state-pulse", id as usize),
                Duration::from_millis(1_400),
                crate::pulse::Rate::Half,
                move |phase| {
                    let alpha = 0.4 + 0.6 * (0.5 - 0.5 * (phase * std::f32::consts::TAU).cos());
                    div()
                        .size(px(6.))
                        .rounded_full()
                        .bg(content(alpha))
                        .into_any_element()
                },
            )
            .into_any_element()
        } else {
            div().size(px(6.)).rounded_full().bg(ink).into_any_element()
        };
        div()
            .debug_selector(move || format!("project-thread-chip-state-{id}"))
            .h(px(20.))
            .px(px(7.))
            .rounded_full()
            .border_1()
            .border_color(content(0.07))
            .bg(content(0.04))
            .flex()
            .items_center()
            .gap(px(5.))
            .flex_shrink_0()
            .text_size(px(11.))
            .line_height(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(if state == ThreadState::Idle {
                0.5
            } else {
                0.75
            }))
            .child(dot)
            .child(state.label())
            .into_any_element()
    }

    fn tag_chip(
        &self,
        id: i64,
        kind: &'static str,
        glyph: &'static str,
        label: &'static str,
    ) -> AnyElement {
        div()
            .debug_selector(move || format!("project-thread-chip-{kind}-{id}"))
            .h(px(20.))
            .px(px(7.))
            .rounded_full()
            .border_1()
            .border_color(content(0.07))
            .bg(content(0.04))
            .flex()
            .items_center()
            .gap(px(4.))
            .flex_shrink_0()
            .text_size(px(11.))
            .line_height(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(0.55))
            .child(icon(glyph, 11.).text_color(content(0.45)))
            .child(label)
            .into_any_element()
    }

    fn work_item_chip(&self, item: WorkItem, id: i64) -> AnyElement {
        let is_pr = item.kind == "pr";
        let label = if is_pr {
            format!("PR #{}", item.number)
        } else {
            format!("Issue #{}", item.number)
        };
        let url = item.url.clone();
        div()
            .id(SharedString::from(format!("project-thread-pr-{id}")))
            .debug_selector(move || format!("project-thread-pr-{id}"))
            .role(Role::Link)
            .aria_label(format!("Open {label} in browser"))
            .focusable()
            .tab_stop(true)
            .focus(view_focus_ring)
            .flex_shrink_0()
            .h(px(20.))
            .px(px(7.))
            .rounded_full()
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.04))
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(11.))
            .line_height(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(0.75))
            .cursor_pointer()
            .hover(|s| s.bg(content(0.09)).text_color(content(1.)))
            .child(
                icon(
                    if is_pr {
                        "git-pull-request"
                    } else {
                        "circle-dot"
                    },
                    11.,
                )
                .text_color(content(0.6)),
            )
            .child(label)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&url);
            })
            .into_any_element()
    }

    fn rename_row(&self, row: &ThreadRow, reduced: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(renaming) = self
            .renaming
            .as_ref()
            .filter(|renaming| renaming.id == row.id)
        else {
            return div().into_any_element();
        };
        let id = row.id;
        div()
            .id(SharedString::from(format!("project-thread-rename-{id}")))
            .debug_selector(move || format!("project-thread-rename-{id}"))
            .w_full()
            .min_w_0()
            .px(px(12.))
            .py(px(10.))
            .rounded(px(10.))
            .border_1()
            .border_color(content(0.14))
            .bg(content(0.06))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .size(px(22.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(self.state_mark(row, reduced)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .key_context("SessionRename")
                    .on_action(
                        cx.listener(|this, _: &crate::shell::CancelRename, window, cx| {
                            this.finish_rename(false, window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .h(px(28.))
                            .px_2()
                            .rounded(px(7.))
                            .bg(content(0.08))
                            .border_1()
                            .border_color(accent_color().opacity(0.45))
                            .flex()
                            .items_center()
                            .child(renaming.input.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(content(0.4))
                            .child("Enter to save · Esc to cancel"),
                    ),
            )
            .into_any_element()
    }

    fn thread_row(
        &self,
        row: &ThreadRow,
        slot: AnchorSlot,
        focus: FocusHandle,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.renaming.as_ref().is_some_and(|r| r.id == row.id) {
            return self.rename_row(row, reduced, cx);
        }
        let id = row.id;
        let snippet = self.thread_snippet(row);
        let line = if matches!(row.state, ThreadState::Error | ThreadState::Waiting) {
            row.detail
                .clone()
                .filter(|detail| !detail.trim().is_empty())
                .unwrap_or(snippet)
        } else {
            snippet
        };
        let line_color = if row.state == ThreadState::Error {
            status_fail()
        } else if line.is_empty() {
            content(0.32)
        } else {
            content(0.52)
        };
        let model_text = if row.model.is_empty() {
            row.harness.clone()
        } else {
            row.model.clone()
        };
        let label = format!(
            "{}, {}, {}{}{}",
            row.title,
            row.state.label(),
            if row.model.is_empty() {
                row.harness.clone()
            } else {
                format!("{} {}", row.harness, row.model)
            },
            if row.archived { ", archived" } else { "" },
            if row.changed { ", changed" } else { "" },
        );
        let state_selector = format!("project-thread-state-{id}-{}", row.state.slug());
        let row_group: SharedString = format!("project-thread-row-{id}").into();
        let hover_group = row_group.clone();
        let context_id = id;
        let menu_id = id;
        let open_id = id;
        let action_slot = slot.clone();
        let key_slot = slot.clone();
        div()
            .id(SharedString::from(format!("project-thread-{id}")))
            .debug_selector(move || format!("project-thread-{id}"))
            .key_context("ProjectsThreadRow")
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(row.active)
            .track_focus(&focus)
            .focusable()
            .tab_stop(true)
            .focus(view_focus_ring)
            .cursor_pointer()
            .group(row_group)
            .relative()
            .w_full()
            .min_w_0()
            .px(px(12.))
            .py(px(10.))
            .rounded(px(10.))
            .border_1()
            .border_color(if row.active {
                content(0.12)
            } else {
                content(0.)
            })
            .when(row.active, |d| d.bg(content(0.065)))
            .hover(|s| s.bg(content(if row.active { 0.075 } else { 0.045 })))
            .flex()
            .items_start()
            .gap(px(10.))
            .child(slot.probe())
            .when(row.active, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(0.))
                        .top(px(10.))
                        .bottom(px(10.))
                        .w(px(2.))
                        .rounded_full()
                        .bg(content(0.85)),
                )
            })
            .child(
                div()
                    .debug_selector(move || state_selector.clone())
                    .w(px(20.))
                    .h(px(20.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(self.state_mark(row, reduced)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w_0()
                            .child(
                                div()
                                    .debug_selector(move || format!("project-thread-title-{id}"))
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(14.5))
                                    .line_height(px(20.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(if row.archived { 0.55 } else { 0.95 }))
                                    .child(row.title.clone()),
                            )
                            .when(row.pinned, |d| {
                                d.child(icon("pin", 12.).text_color(content(0.5)))
                            })
                            .when(row.changed, |d| {
                                d.child(self.tag_chip(id, "changed", "git-compare", "Changed"))
                            })
                            .when(row.archived, |d| {
                                d.child(self.tag_chip(id, "archived", "archive", "Archived"))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w_0()
                            .when_some(row.work_item.clone(), |d, item| {
                                d.child(self.work_item_chip(item, id))
                            })
                            .child(
                                div()
                                    .debug_selector(move || format!("project-thread-snippet-{id}"))
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.5))
                                    .line_height(px(18.))
                                    .text_color(line_color)
                                    .child(if line.is_empty() {
                                        "No messages yet".to_owned()
                                    } else {
                                        line
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("project-thread-meta-{id}"))
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_x(px(10.))
                            .gap_y(px(4.))
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(content(0.42))
                            .child(self.state_chip(row.state, id, reduced))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .min_w_0()
                                    .child(provider_icon(&row.harness, 12.0))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(content(0.55))
                                            .child(model_text),
                                    ),
                            )
                            .when_some(row.effort.clone(), |d, effort| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_color(content(0.48))
                                        .child(icon("gauge", 11.).text_color(content(0.4)))
                                        .child(effort),
                                )
                            })
                            .when_some(row.branch.clone(), |d, branch| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "project-thread-branch-{id}"
                                        )))
                                        .debug_selector(move || {
                                            format!("project-thread-branch-{id}")
                                        })
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .rounded(px(5.))
                                        .bg(content(0.055))
                                        .px_1p5()
                                        .py(px(1.))
                                        .text_color(content(0.55))
                                        .child(icon("git-branch", 11.).text_color(content(0.45)))
                                        .child(
                                            div().max_w(px(180.)).truncate().child(branch.clone()),
                                        )
                                        .tooltip({
                                            let branch = branch.clone();
                                            move |_, cx| {
                                                cx.new(|_| {
                                                    crate::shell::icon_rail::RailTooltip(
                                                        branch.clone(),
                                                    )
                                                })
                                                .into()
                                            }
                                        }),
                                )
                            })
                            .when(row.worktree, |d| {
                                let location = project_path_label(&row.location);
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "project-thread-worktree-{id}"
                                        )))
                                        .debug_selector(move || {
                                            format!("project-thread-worktree-{id}")
                                        })
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_color(content(0.42))
                                        .child(icon("folder-tree", 11.).text_color(content(0.4)))
                                        .child("Worktree")
                                        .tooltip(move |_, cx| {
                                            cx.new(|_| {
                                                crate::shell::icon_rail::RailTooltip(
                                                    location.clone(),
                                                )
                                            })
                                            .into()
                                        }),
                                )
                            })
                            .when(row.updated_at > 0, |d| {
                                d.child(
                                    div()
                                        .text_color(content(0.35))
                                        .child(crate::artifacts::relative_time(row.updated_at)),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .flex_shrink_0()
                    .child(
                        div()
                            .id(SharedString::from(format!("project-thread-menu-{id}")))
                            .debug_selector(move || format!("project-thread-menu-{id}"))
                            .role(Role::Button)
                            .aria_label(format!("Thread actions for {}", row.title))
                            .focusable()
                            .tab_stop(true)
                            .focus(|style| view_focus_ring(style).opacity(1.))
                            .cursor_pointer()
                            .size(px(26.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.)
                            .group_hover(hover_group, |s| s.opacity(1.))
                            .hover(|s| s.bg(content(0.1)))
                            .child(icon("more-horizontal", 14.).text_color(content(0.6)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |_, event: &gpui::ClickEvent, _, cx| {
                                cx.stop_propagation();
                                cx.emit(Event::ThreadMenu {
                                    id: menu_id,
                                    anchor: ThreadMenuAnchor::Point(event.position()),
                                });
                            })),
                    )
                    .child(
                        icon("chevron-right", 13.)
                            .text_color(content(0.25))
                            .mt(px(5.)),
                    ),
            )
            .on_action(
                cx.listener(move |this, _: &RenameFocusedThread, window, cx| {
                    this.begin_rename(open_id, window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_action(cx.listener(move |_, _: &OpenFocusedThreadMenu, _, cx| {
                cx.emit(Event::ThreadMenu {
                    id: open_id,
                    anchor: ThreadMenuAnchor::Slot(action_slot.clone()),
                });
                cx.stop_propagation();
            }))
            .on_action(cx.listener(move |_, _: &DeleteFocusedThread, _, cx| {
                cx.emit(Event::DeleteThread(open_id));
                cx.stop_propagation();
            }))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    let key = event.keystroke.key.to_ascii_lowercase();
                    match key.as_str() {
                        "f2" => {
                            this.begin_rename(open_id, window, cx);
                            cx.stop_propagation();
                        }
                        "f10" | "contextmenu" => {
                            cx.emit(Event::ThreadMenu {
                                id: open_id,
                                anchor: ThreadMenuAnchor::Slot(key_slot.clone()),
                            });
                            cx.stop_propagation();
                        }
                        "delete" | "backspace" => {
                            cx.emit(Event::DeleteThread(open_id));
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, event: &gpui::MouseDownEvent, _, cx| {
                    cx.emit(Event::ThreadMenu {
                        id: context_id,
                        anchor: ThreadMenuAnchor::Point(event.position),
                    });
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Event::OpenThread(open_id))))
            .into_any_element()
    }

    fn project_empty_state(
        &self,
        path: &str,
        archived_only: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selector_path = path.to_owned();
        let new_path = path.to_owned();
        let button_selector = if archived_only {
            format!("project-empty-view-archived-{path}")
        } else {
            format!("project-empty-new-{path}")
        };
        let label = if archived_only {
            "View archived"
        } else {
            "New thread"
        };
        div()
            .debug_selector(move || format!("project-empty-{selector_path}"))
            .px(px(12.))
            .py(px(22.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .size(px(32.))
                    .rounded(px(10.))
                    .bg(content(0.04))
                    .border_1()
                    .border_color(content(0.06))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        icon(
                            if archived_only {
                                "archive"
                            } else {
                                "message-square"
                            },
                            15.,
                        )
                        .text_color(content(0.42)),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(17.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.62))
                    .child(if archived_only {
                        "No active threads"
                    } else {
                        "No threads yet"
                    }),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(content(0.38))
                    .child(if archived_only {
                        "Archived threads are kept in the Archived tab."
                    } else {
                        "Start a new thread in this project."
                    }),
            )
            .child(
                div()
                    .id(SharedString::from(format!("project-empty-action-{path}")))
                    .debug_selector(move || button_selector.clone())
                    .role(Role::Button)
                    .aria_label(label)
                    .focusable()
                    .tab_stop(true)
                    .focus(view_focus_ring)
                    .cursor_pointer()
                    .mt(px(4.))
                    .h(px(28.))
                    .px_2p5()
                    .rounded_full()
                    .border_1()
                    .border_color(content(0.12))
                    .bg(content(0.04))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.8))
                    .hover(|s| s.bg(content(0.09)).text_color(content(1.)))
                    .child(
                        icon(if archived_only { "archive" } else { "plus" }, 12.)
                            .text_color(content(0.55)),
                    )
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if archived_only {
                            this.filter = Filter::Archived;
                            cx.notify();
                        } else {
                            cx.emit(Event::NewThread(new_path.clone()));
                        }
                    })),
            )
            .into_any_element()
    }

    fn project_card(
        &mut self,
        group: &ProjectGroup,
        visible: &[ThreadRow],
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = group.path.clone();
        let collapsed = self.snapshot.collapsed.contains(&group.path);
        let label = group.label.clone();
        let mark = crate::project_settings::project_icon(&group.appearance, &group.path, 18.);
        let running = group
            .threads
            .iter()
            .filter(|thread| !thread.archived && thread.state.running())
            .count();
        let changed = group
            .threads
            .iter()
            .filter(|thread| !thread.archived && thread.changed)
            .count();
        let archived = group
            .threads
            .iter()
            .filter(|thread| thread.archived)
            .count();
        let active = self.snapshot.current_project == group.path;
        let count = visible.len();
        let new_path = path.clone();
        let menu_path = path.clone();
        let toggle_path = path.clone();
        let new_selector = format!("project-new-{path}");
        let menu_selector = format!("project-menu-{path}");
        let count_selector = format!("project-count-{path}");
        let toggle_selector = format!("project-toggle-{path}");
        let path_selector = format!("project-path-{path}");
        let running_selector = format!("project-chip-running-{path}");
        let changed_selector = format!("project-chip-changed-{path}");
        let archived_selector = format!("project-chip-archived-{path}");
        let mut summary: Vec<AnyElement> = Vec::new();
        if running > 0 {
            summary.push(
                div()
                    .debug_selector(move || running_selector.clone())
                    .h(px(20.))
                    .px(px(7.))
                    .rounded_full()
                    .border_1()
                    .border_color(content(0.07))
                    .bg(content(0.04))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.6))
                    .child(div().size(px(5.)).rounded_full().bg(content(0.8)))
                    .child(format!("{running} running"))
                    .into_any_element(),
            );
        }
        if changed > 0 {
            summary.push(
                div()
                    .debug_selector(move || changed_selector.clone())
                    .h(px(20.))
                    .px(px(7.))
                    .rounded_full()
                    .border_1()
                    .border_color(content(0.07))
                    .bg(content(0.04))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.55))
                    .child(icon("git-compare", 11.).text_color(content(0.45)))
                    .child(format!("{changed} changed"))
                    .into_any_element(),
            );
        }
        if archived > 0 {
            summary.push(
                div()
                    .debug_selector(move || archived_selector.clone())
                    .h(px(20.))
                    .px(px(7.))
                    .rounded_full()
                    .border_1()
                    .border_color(content(0.07))
                    .bg(content(0.04))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.5))
                    .child(icon("archive", 11.).text_color(content(0.4)))
                    .child(format!("{archived} archived"))
                    .into_any_element(),
            );
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        if visible.is_empty() {
            let archived_only = !group.threads.is_empty();
            rows.push(self.project_empty_state(&path, archived_only, cx));
        } else {
            for (ix, thread) in visible.iter().enumerate() {
                if ix > 0 {
                    rows.push(
                        div()
                            .h(px(1.))
                            .mx(px(12.))
                            .bg(content(0.05))
                            .into_any_element(),
                    );
                }
                let slot = self.row_slot(thread.id);
                let focus = self.row_focus(thread.id, cx);
                rows.push(self.thread_row(thread, slot, focus, reduced, cx));
            }
        }
        div()
            .id(SharedString::from(format!("project-card-{path}")))
            .debug_selector({
                let path = path.clone();
                move || format!("project-card-{path}")
            })
            .group("project-card")
            .w_full()
            .min_w_0()
            .rounded(px(16.))
            .border_1()
            .border_color(content(if active { 0.13 } else { 0.08 }))
            .bg(card_fill())
            .shadow(card_shadow())
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .group("project-card-header")
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pl(px(12.))
                    .pr(px(10.))
                    .py(px(11.))
                    .child(
                        div()
                            .id(SharedString::from(format!("project-toggle-{path}")))
                            .debug_selector(move || toggle_selector.clone())
                            .role(Role::Button)
                            .aria_label(format!(
                                "{label}, {count} {}",
                                if count == 1 { "thread" } else { "threads" }
                            ))
                            .aria_expanded(!collapsed)
                            .focusable()
                            .tab_stop(true)
                            .focus(view_focus_ring)
                            .cursor_pointer()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                icon(
                                    if collapsed {
                                        "chevron-right"
                                    } else {
                                        "chevron-down"
                                    },
                                    13.,
                                )
                                .text_color(content(0.4)),
                            )
                            .child(
                                div()
                                    .size(px(28.))
                                    .flex_shrink_0()
                                    .rounded(px(8.))
                                    .bg(content(0.05))
                                    .border_1()
                                    .border_color(content(0.06))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(mark),
                            )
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
                                            .text_size(px(14.))
                                            .line_height(px(19.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(content(if active { 0.98 } else { 0.88 }))
                                            .child(label.clone()),
                                    )
                                    .when(!group.path.is_empty(), |d| {
                                        let path_id = path_selector.clone();
                                        let shown = project_path_label(&group.path);
                                        d.child(
                                            div()
                                                .id(SharedString::from(path_id))
                                                .truncate()
                                                .font_family(crate::fonts::mono())
                                                .text_size(px(11.))
                                                .line_height(px(15.))
                                                .text_color(content(0.38))
                                                .child(shown.clone())
                                                .tooltip({
                                                    let shown = shown.clone();
                                                    move |_, cx| {
                                                        cx.new(|_| {
                                                            crate::shell::icon_rail::RailTooltip(
                                                                shown.clone(),
                                                            )
                                                        })
                                                        .into()
                                                    }
                                                }),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .debug_selector(move || count_selector.clone())
                                    .flex_shrink_0()
                                    .h(px(20.))
                                    .min_w(px(24.))
                                    .px(px(6.))
                                    .rounded_full()
                                    .bg(content(0.06))
                                    .border_1()
                                    .border_color(content(0.06))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .line_height(px(15.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(content(0.62))
                                    .child(count.to_string()),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = !this.snapshot.collapsed.contains(&toggle_path);
                                if next {
                                    this.snapshot.collapsed.insert(toggle_path.clone());
                                } else {
                                    this.snapshot.collapsed.remove(&toggle_path);
                                }
                                cx.emit(Event::ProjectCollapsed {
                                    path: toggle_path.clone(),
                                    collapsed: next,
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("project-new-{path}")))
                            .debug_selector(move || new_selector.clone())
                            .role(Role::Button)
                            .aria_label(format!("New thread in {label}"))
                            .focusable()
                            .tab_stop(true)
                            .focus(|style| view_focus_ring(style).opacity(1.))
                            .cursor_pointer()
                            .size(px(28.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.6)
                            .group_hover("project-card-header", |s| s.opacity(1.))
                            .hover(|s| s.bg(content(0.1)))
                            .child(icon("square-plus", 14.).text_color(content(0.55)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.stop_propagation();
                                cx.emit(Event::NewThread(new_path.clone()));
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("project-menu-{path}")))
                            .debug_selector(move || menu_selector.clone())
                            .role(Role::Button)
                            .aria_label(format!("Project actions for {label}"))
                            .focusable()
                            .tab_stop(true)
                            .focus(|style| view_focus_ring(style).opacity(1.))
                            .cursor_pointer()
                            .size(px(28.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.6)
                            .group_hover("project-card-header", |s| s.opacity(1.))
                            .hover(|s| s.bg(content(0.1)))
                            .child(icon("more-horizontal", 15.).text_color(content(0.55)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |_, event: &gpui::ClickEvent, _, cx| {
                                cx.stop_propagation();
                                cx.emit(Event::ProjectMenu {
                                    path: menu_path.clone(),
                                    at: event.position(),
                                });
                            })),
                    ),
            )
            .when(!summary.is_empty(), move |d| {
                d.child(
                    div()
                        .px(px(14.))
                        .pb(px(10.))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .children(summary),
                )
            })
            .when(!collapsed, move |d| {
                d.child(
                    div()
                        .border_t_1()
                        .border_color(content(0.06))
                        .p(px(6.))
                        .flex()
                        .flex_col()
                        .children(rows),
                )
            })
            .into_any_element()
    }

    fn skeleton(&self) -> AnyElement {
        let bar = |id: (&'static str, usize), height: f32, width: Option<f32>| -> AnyElement {
            crate::pulse::looping(
                id,
                Duration::from_millis(1_600),
                crate::pulse::Rate::Half,
                move |phase| {
                    let alpha = 0.045 + 0.035 * (0.5 - 0.5 * (phase * std::f32::consts::TAU).cos());
                    let block = div().h(px(height)).rounded(px(6.)).bg(content(alpha));
                    match width {
                        Some(width) => block.w(px(width)).into_any_element(),
                        None => block.w_full().into_any_element(),
                    }
                },
            )
            .into_any_element()
        };
        div()
            .debug_selector(|| "projects-skeleton".into())
            .w_full()
            .max_w(px(1240.))
            .mx_auto()
            .px(px(24.))
            .py(px(20.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .children((0..3).map(|ix| {
                div()
                    .w_full()
                    .rounded(px(16.))
                    .border_1()
                    .border_color(content(0.07))
                    .bg(card_fill())
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(bar(("projects-skeleton-icon", ix), 30., Some(30.)))
                            .child(bar(("projects-skeleton-title", ix), 14., Some(180.))),
                    )
                    .child(bar(("projects-skeleton-row-a", ix), 54., None))
                    .child(bar(("projects-skeleton-row-b", ix), 54., None))
            }))
            .into_any_element()
    }
}

impl Focusable for ProjectsThreads {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

enum EmptyAction {
    OpenProject,
    ClearFilters,
    ShowAll,
}

impl Render for ProjectsThreads {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reduced = cx.reduce_motion();
        let viewport = window.viewport_size().width.as_f32();
        let compact = viewport < 760.;
        let two_columns = viewport >= 1280.;
        let counts = self.counts();
        let header = self.header(counts, compact, cx);
        let loading = !self.snapshot.loaded;
        let empty_projects = self.snapshot.projects.is_empty();
        let visible = self.visible_groups();
        let empty_matches = !loading && !empty_projects && visible.is_empty();
        let body: AnyElement = if loading {
            self.skeleton()
        } else if empty_projects {
            self.empty_state(
                "folder-add",
                "No projects yet",
                "Open a folder to start your first thread.",
                "Open project",
                EmptyAction::OpenProject,
                cx,
            )
        } else if empty_matches {
            let (glyph, title, message, action_label, action) = if !self.query.is_empty() {
                let filter_note = if self.filter != Filter::All {
                    format!(" in {}", self.filter.label())
                } else {
                    String::new()
                };
                (
                    "search-01",
                    "No matches".to_owned(),
                    format!("No threads match “{}”{}.", self.query, filter_note),
                    if self.filter != Filter::All {
                        "Clear filters"
                    } else {
                        "Clear search"
                    },
                    EmptyAction::ClearFilters,
                )
            } else {
                match self.filter {
                    Filter::Running => (
                        "circle-dashed",
                        "Nothing running".to_owned(),
                        "No threads are running right now.".to_owned(),
                        "Show all threads",
                        EmptyAction::ShowAll,
                    ),
                    Filter::Changed => (
                        "git-compare",
                        "No changes".to_owned(),
                        "No threads have uncommitted changes.".to_owned(),
                        "Show all threads",
                        EmptyAction::ShowAll,
                    ),
                    Filter::Archived => (
                        "archive",
                        "No archived threads".to_owned(),
                        "Threads you archive leave the active list and show up here. Restore them or delete them for good.".to_owned(),
                        "Back to all threads",
                        EmptyAction::ShowAll,
                    ),
                    Filter::All => (
                        "message-square",
                        "No threads yet".to_owned(),
                        "Create a thread to get started.".to_owned(),
                        "Show all threads",
                        EmptyAction::ShowAll,
                    ),
                }
            };
            self.empty_state(glyph, title, message, action_label, action, cx)
        } else {
            let cards: Vec<AnyElement> = visible
                .iter()
                .map(|(group, threads)| self.project_card(group, threads, reduced, cx))
                .collect();
            let grid: AnyElement = if two_columns && cards.len() > 1 {
                let weights: Vec<usize> = visible
                    .iter()
                    .map(|(group, threads)| {
                        let collapsed = self.snapshot.collapsed.contains(&group.path);
                        66 + if collapsed { 0 } else { threads.len() * 84 }
                    })
                    .collect();
                let (left, right) = split_columns(cards, &weights);
                div()
                    .debug_selector(|| "projects-grid".into())
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .children(left),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .children(right),
                    )
                    .into_any_element()
            } else {
                div()
                    .debug_selector(|| "projects-grid".into())
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .children(cards)
                    .into_any_element()
            };
            div()
                .w_full()
                .max_w(px(1240.))
                .mx_auto()
                .px(px(if compact { 14. } else { 24. }))
                .py(px(if compact { 14. } else { 20. }))
                .child(grid)
                .into_any_element()
        };
        div()
            .id("projects-view")
            .debug_selector(|| "projects-view".into())
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && this.renaming.is_none()
                    && (!this.query.is_empty() || this.filter != Filter::All)
                {
                    this.clear_filters(cx);
                    cx.stop_propagation();
                }
            }))
            .child(header)
            .child(
                div()
                    .id("projects-scroll")
                    .debug_selector(|| "projects-scroll".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
    }
}

fn split_columns(cards: Vec<AnyElement>, weights: &[usize]) -> (Vec<AnyElement>, Vec<AnyElement>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut left_height = 0usize;
    let mut right_height = 0usize;
    for (ix, card) in cards.into_iter().enumerate() {
        let weight = weights.get(ix).copied().unwrap_or(1);
        if left_height <= right_height {
            left.push(card);
            left_height += weight;
        } else {
            right.push(card);
            right_height += weight;
        }
    }
    (left, right)
}

/// A visible keyboard focus ring that stays crisp over the translucent
/// surfaces of this view: an inset shadow paints inside the element instead
/// of showing through its background as a white wash.
fn view_focus_ring(style: gpui::StyleRefinement) -> gpui::StyleRefinement {
    let ring = accent_color();
    style.border_color(ring).shadow(vec![
        BoxShadow::new(px(0.), px(0.), ring.opacity(0.95))
            .blur_radius(px(0.))
            .spread_radius(px(1.5))
            .inset(),
    ])
}

fn card_fill() -> Hsla {
    if is_light() {
        white(0.72)
    } else {
        content(0.028)
    }
}

/// Windows canonical paths arrive with the verbatim `\\?\` prefix; it is an
/// implementation detail, not something to show beside a project name.
fn project_path_label(path: &str) -> String {
    path.strip_prefix("\\\\?\\")
        .or_else(|| path.strip_prefix("//?/"))
        .unwrap_or(path)
        .to_owned()
}

fn card_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(1.), black(if is_light() { 0.05 } else { 0.22 }))
            .blur_radius(px(2.)),
    ]
}

impl ProjectsThreads {
    fn empty_state(
        &self,
        glyph: &'static str,
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        action: &'static str,
        kind: EmptyAction,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let action_owned = action.to_owned();
        let clear = matches!(kind, EmptyAction::ClearFilters);
        let show_all = matches!(kind, EmptyAction::ShowAll);
        div()
            .debug_selector(|| "projects-empty".into())
            .w_full()
            .max_w(px(520.))
            .mx_auto()
            .px_6()
            .py(px(64.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .text_center()
            .child(
                div()
                    .size(px(44.))
                    .rounded(px(14.))
                    .bg(content(0.04))
                    .border_1()
                    .border_color(content(0.08))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(glyph, 20.).text_color(content(0.5))),
            )
            .child(
                div()
                    .text_size(px(15.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.9))
                    .child(title.into()),
            )
            .child(
                div()
                    .max_w(px(340.))
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .text_color(content(0.45))
                    .child(message.into()),
            )
            .child(
                div()
                    .id("projects-empty-action")
                    .debug_selector(|| "projects-empty-action".into())
                    .role(Role::Button)
                    .aria_label(action_owned.clone())
                    .focusable()
                    .tab_stop(true)
                    .focus(view_focus_ring)
                    .cursor_pointer()
                    .mt(px(6.))
                    .h(px(32.))
                    .px(px(14.))
                    .rounded_full()
                    .bg(content(0.92))
                    .flex()
                    .items_center()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(background_base())
                    .hover(|s| s.bg(content(1.)))
                    .child(action_owned)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if clear {
                            this.clear_filters(cx);
                        } else if show_all {
                            this.filter = Filter::All;
                            cx.notify();
                        } else {
                            cx.emit(Event::OpenProject);
                        }
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, Bounds, TestAppContext, VisualTestContext, point, size};
    use native_code_core::store::Store;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    struct Host(Entity<ProjectsThreads>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    fn open(cx: &mut TestAppContext) -> (Entity<ProjectsThreads>, VisualTestContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let store: Database = Arc::new(Mutex::new(
            Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        let view = cx.update(|cx| cx.new(|cx| ProjectsThreads::new(store, cx)));
        let window = cx.update(|cx| {
            cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(1100.), px(760.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| Host(view.clone())),
            )
            .unwrap()
        });
        let visual = VisualTestContext::from_window(window.into(), cx);
        (view, visual)
    }

    fn settle(visual: &mut VisualTestContext) {
        visual.run_until_parked();
        visual.refresh().unwrap();
    }

    fn thread(
        id: i64,
        title: &str,
        archived: bool,
        state: ThreadState,
        changed: bool,
    ) -> ThreadRow {
        ThreadRow {
            id,
            title: title.into(),
            state,
            detail: None,
            model: "gpt-6.1-sol".into(),
            effort: Some("High".into()),
            harness: "codex".into(),
            branch: Some("feature/projects".into()),
            worktree: changed,
            location: "/work/atlas".into(),
            updated_at: 1,
            snippet: Some("Ready to review".into()),
            archived,
            pinned: false,
            changed,
            active: false,
            work_item: None,
        }
    }

    fn snapshot(threads: Vec<ThreadRow>) -> Snapshot {
        Snapshot {
            projects: vec![ProjectGroup {
                path: "/work/atlas".into(),
                label: "Atlas".into(),
                appearance: ProjectAppearance::default(),
                threads,
            }],
            current_project: "/work/atlas".into(),
            collapsed: HashSet::new(),
            loaded: true,
        }
    }

    #[test]
    fn windows_verbatim_prefix_is_hidden_from_project_paths() {
        assert_eq!(project_path_label("\\\\?\\C:\\work\\app"), "C:\\work\\app");
        assert_eq!(project_path_label("//?/C:/work/app"), "C:/work/app");
        assert_eq!(project_path_label("/work/app"), "/work/app");
    }

    #[gpui::test]
    fn skeleton_shows_before_the_first_snapshot_and_empty_projects_offer_open(
        cx: &mut TestAppContext,
    ) {
        let (view, mut visual) = open(cx);
        assert!(visual.debug_bounds("projects-skeleton").is_some());
        assert!(visual.debug_bounds("projects-empty").is_none());

        let opened = Rc::new(Cell::new(0));
        let opened_events = opened.clone();
        let _sub = cx.update(|cx| {
            view.update(cx, |_, cx| {
                cx.subscribe_self(move |_, event: &Event, _| {
                    if matches!(event, Event::OpenProject) {
                        opened_events.set(opened_events.get() + 1);
                    }
                })
            })
        });
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.set_snapshot(
                    Snapshot {
                        loaded: true,
                        ..Default::default()
                    },
                    cx,
                )
            })
        });
        settle(&mut visual);
        assert!(visual.debug_bounds("projects-skeleton").is_none());
        assert!(visual.debug_bounds("projects-empty").is_some());
        let action = visual.debug_bounds("projects-empty-action").unwrap();
        visual.simulate_click(action.center(), Default::default());
        settle(&mut visual);
        assert_eq!(opened.get(), 1);
    }

    #[gpui::test]
    fn empty_project_offers_new_thread_and_archived_only_points_to_archived(
        cx: &mut TestAppContext,
    ) {
        let (view, mut visual) = open(cx);
        let created = Rc::new(RefCell::new(Vec::new()));
        let created_events = created.clone();
        let _sub = cx.update(|cx| {
            view.update(cx, |_, cx| {
                cx.subscribe_self(move |_, event: &Event, _| {
                    if let Event::NewThread(path) = event {
                        created_events.borrow_mut().push(path.clone());
                    }
                })
            })
        });
        cx.update(|cx| {
            view.update(cx, |view, cx| view.set_snapshot(snapshot(Vec::new()), cx));
        });
        settle(&mut visual);
        assert!(visual.debug_bounds("project-empty-/work/atlas").is_some());
        let new_thread = visual
            .debug_bounds("project-empty-new-/work/atlas")
            .unwrap();
        visual.simulate_click(new_thread.center(), Default::default());
        settle(&mut visual);
        assert_eq!(*created.borrow(), vec!["/work/atlas".to_string()]);

        // A project whose only threads are archived says so and links to Archived.
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.set_snapshot(
                    snapshot(vec![thread(7, "Old work", true, ThreadState::Idle, false)]),
                    cx,
                )
            })
        });
        settle(&mut visual);
        assert!(visual.debug_bounds("project-empty-/work/atlas").is_some());
        let view_archived = visual
            .debug_bounds("project-empty-view-archived-/work/atlas")
            .unwrap();
        visual.simulate_click(view_archived.center(), Default::default());
        settle(&mut visual);
        assert!(visual.debug_bounds("project-thread-7").is_some());
        assert!(
            visual
                .debug_bounds("project-thread-chip-archived-7")
                .is_some()
        );
    }

    #[gpui::test]
    fn filters_counts_search_and_empty_states_follow_the_snapshot(cx: &mut TestAppContext) {
        let (view, mut visual) = open(cx);
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.set_snapshot(
                    snapshot(vec![
                        thread(1, "Running build", false, ThreadState::Working, true),
                        thread(2, "Idle notes", false, ThreadState::Idle, false),
                        thread(3, "Archived spike", true, ThreadState::Idle, false),
                    ]),
                    cx,
                )
            })
        });
        settle(&mut visual);
        assert_eq!(
            view.read_with(&visual, |view, _| view.counts_for_test()),
            Counts {
                projects: 1,
                threads: 2,
                running: 1,
                changed: 1,
                archived: 1,
            }
        );
        assert_eq!(
            view.read_with(&visual, |view, _| view.visible_thread_ids_for_test()),
            vec![1, 2]
        );
        assert!(
            visual
                .debug_bounds("project-thread-chip-changed-1")
                .is_some()
        );
        assert!(
            visual
                .debug_bounds("project-chip-running-/work/atlas")
                .is_some()
        );
        assert!(
            visual
                .debug_bounds("project-chip-changed-/work/atlas")
                .is_some()
        );
        assert!(
            visual
                .debug_bounds("project-chip-archived-/work/atlas")
                .is_some()
        );

        // Running filter and search compose; no matches show the search state.
        let running = visual.debug_bounds("projects-filter-running").unwrap();
        visual.simulate_click(running.center(), Default::default());
        settle(&mut visual);
        assert_eq!(
            view.read_with(&visual, |view, _| view.visible_thread_ids_for_test()),
            vec![1]
        );
        cx.update(|cx| {
            view.update(cx, |view, cx| view.set_query_for_test("no-such-term", cx));
        });
        settle(&mut visual);
        assert!(visual.debug_bounds("projects-empty").is_some());
        assert_eq!(
            view.read_with(&visual, |view, _| view.visible_thread_ids_for_test()),
            Vec::<i64>::new()
        );
        let clear = visual.debug_bounds("projects-empty-action").unwrap();
        visual.simulate_click(clear.center(), Default::default());
        settle(&mut visual);
        assert_eq!(
            view.read_with(&visual, |view, _| view.filter_for_test()),
            Filter::All
        );
        assert_eq!(
            view.read_with(&visual, |view, _| view.visible_thread_ids_for_test()),
            vec![1, 2]
        );

        // Archived filter lists only archived rows; without any, the empty state
        // explains what goes there and its CTA returns to All.
        let archived = visual.debug_bounds("projects-filter-archived").unwrap();
        visual.simulate_click(archived.center(), Default::default());
        settle(&mut visual);
        assert_eq!(
            view.read_with(&visual, |view, _| view.visible_thread_ids_for_test()),
            vec![3]
        );
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.set_snapshot(
                    snapshot(vec![thread(
                        1,
                        "Running build",
                        false,
                        ThreadState::Idle,
                        false,
                    )]),
                    cx,
                )
            })
        });
        settle(&mut visual);
        assert!(visual.debug_bounds("projects-empty").is_some());
        let back = visual.debug_bounds("projects-empty-action").unwrap();
        visual.simulate_click(back.center(), Default::default());
        settle(&mut visual);
        assert_eq!(
            view.read_with(&visual, |view, _| view.filter_for_test()),
            Filter::All
        );
        assert_eq!(
            view.read_with(&visual, |view, _| view.visible_thread_ids_for_test()),
            vec![1]
        );
    }
}
