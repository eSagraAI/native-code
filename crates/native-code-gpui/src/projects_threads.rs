//! The full-page Projects & threads destination: cards per project with its
//! threads, live state, model/harness, branch/worktree, last activity and a
//! plain-text snippet. Search and filters are local to this view; Shell pushes
//! a fresh snapshot when sessions or projects change.
use crate::{
    input::{self, Input},
    runtime::{Database, locked},
    theme::*,
};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseButton, Render,
    Role, SharedString, Subscription, Window, div, prelude::*, px,
};
use native_code_core::project_appearance::ProjectAppearance;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Filter {
    All,
    Running,
    Changed,
    Archived,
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
            Self::Working => "Working",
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
    pub harness: String,
    pub branch: Option<String>,
    pub worktree: bool,
    pub updated_at: u64,
    /// Last reply for sessions whose live view is loaded; the view fills the
    /// rest from saved history in the background.
    pub snippet: Option<String>,
    pub archived: bool,
    pub pinned: bool,
    pub changed: bool,
    pub active: bool,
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
}

pub(crate) enum Event {
    OpenThread(i64),
    NewThread(String),
    ProjectMenu {
        path: String,
        at: gpui::Point<gpui::Pixels>,
    },
    ProjectCollapsed {
        path: String,
        collapsed: bool,
    },
    OpenProject,
}
impl EventEmitter<Event> for ProjectsThreads {}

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
            _subscriptions: vec![changed],
        }
    }

    pub(crate) fn set_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        if self.snapshot != snapshot {
            self.snapshot = snapshot;
            self.queue_snippets(cx);
            cx.notify();
        }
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

    fn counts(&self) -> (usize, usize, usize, usize, usize) {
        let threads = self
            .snapshot
            .projects
            .iter()
            .flat_map(|group| group.threads.iter());
        let mut all = 0;
        let mut running = 0;
        let mut changed = 0;
        let mut archived = 0;
        let mut projects = 0usize;
        for group in &self.snapshot.projects {
            if group
                .threads
                .iter()
                .any(|thread| !thread.archived || self.filter == Filter::Archived)
            {
                projects += 1;
            }
        }
        for thread in threads {
            if thread.archived {
                archived += 1;
                continue;
            }
            all += 1;
            if thread.state.running() {
                running += 1;
            }
            if thread.changed {
                changed += 1;
            }
        }
        (projects, all, running, changed, archived)
    }

    fn query_matches(&self, group: &ProjectGroup, thread: &ThreadRow, snippet: &str) -> bool {
        if self.query.is_empty() {
            return true;
        }
        let haystack = format!(
            "{} {} {} {} {} {} {} {}",
            group.label,
            group.path,
            thread.title,
            snippet,
            thread.model,
            thread.harness,
            thread.branch.as_deref().unwrap_or_default(),
            thread.state.label(),
        )
        .to_lowercase();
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

    fn chip(
        &self,
        id: &'static str,
        label: &'static str,
        count: usize,
        filter: Filter,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.filter == filter;
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Tab)
            .aria_label(format!("{label}, {count}"))
            .aria_selected(active)
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .h(px(28.))
            .px(px(10.))
            .rounded_md()
            .flex()
            .items_center()
            .gap_1p5()
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(content(if active { 1. } else { 0.55 }))
            .when(active, |d| d.bg(content(0.11)))
            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
            .child(label)
            .child(
                div()
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::NORMAL)
                    .text_color(content(if active { 0.6 } else { 0.35 }))
                    .child(count.to_string()),
            )
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.filter = filter;
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.filter = filter;
                cx.notify();
            }))
            .into_any_element()
    }

    fn header(
        &mut self,
        counts: (usize, usize, usize, usize, usize),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (projects, all, running, changed, archived) = counts;
        let current = self.snapshot.current_project.clone();
        div()
            .flex_shrink_0()
            .w_full()
            .border_b_1()
            .border_color(content(0.07))
            .child(
                div()
                    .w_full()
                    .max_w(px(1180.))
                    .mx_auto()
                    .px_6()
                    .pt_5()
                    .pb_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .debug_selector(|| "projects-title".into())
                                            .text_size(px(20.))
                                            .line_height(px(26.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(content(0.95))
                                            .child("Projects & threads"),
                                    )
                                    .child(
                                        div()
                                            .debug_selector(|| "projects-count".into())
                                            .text_size(px(12.))
                                            .text_color(content(0.45))
                                            .child(format!(
                                                "{projects} {} · {all} {}",
                                                if projects == 1 { "project" } else { "projects" },
                                                if all == 1 { "thread" } else { "threads" },
                                            )),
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
                                    .cursor_pointer()
                                    .h(px(30.))
                                    .px_2p5()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(content(0.12))
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(content(0.75))
                                    .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                                    .child(icon("folder-add", 13.).text_color(content(0.5)))
                                    .child("Open project")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.emit(Event::OpenProject);
                                        let _ = this;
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
                                    .cursor_pointer()
                                    .h(px(30.))
                                    .px_2p5()
                                    .rounded_md()
                                    .bg(content(0.9))
                                    .text_color(background_base())
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .hover(|s| s.bg(content(1.)))
                                    .child(icon("square-plus", 13.).text_color(background_base()))
                                    .child("New thread")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(Event::NewThread(current.clone()))
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .id("projects-search")
                                    .debug_selector(|| "projects-search".into())
                                    .h(px(30.))
                                    .min_w(px(180.))
                                    .flex_1()
                                    .max_w(px(360.))
                                    .px_2p5()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(content(0.1))
                                    .bg(content(0.03))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(icon("search", 13.).text_color(content(0.45)))
                                    .child(div().flex_1().min_w_0().child(self.search.clone()))
                                    .when(!self.query.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .id("projects-search-clear")
                                                .debug_selector(|| "projects-search-clear".into())
                                                .role(Role::Button)
                                                .aria_label("Clear search")
                                                .cursor_pointer()
                                                .size(px(18.))
                                                .rounded_md()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .hover(|s| s.bg(content(0.1)))
                                                .child(icon("close", 10.).text_color(content(0.5)))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.query.clear();
                                                    this.search.update(cx, |input, cx| {
                                                        input.set_text(String::new(), cx)
                                                    });
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(self.chip(
                                        "projects-filter-all",
                                        "All",
                                        all,
                                        Filter::All,
                                        cx,
                                    ))
                                    .child(self.chip(
                                        "projects-filter-running",
                                        "Running",
                                        running,
                                        Filter::Running,
                                        cx,
                                    ))
                                    .child(self.chip(
                                        "projects-filter-changed",
                                        "With changes",
                                        changed,
                                        Filter::Changed,
                                        cx,
                                    ))
                                    .child(self.chip(
                                        "projects-filter-archived",
                                        "Archived",
                                        archived,
                                        Filter::Archived,
                                        cx,
                                    )),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn thread_row(&self, row: &ThreadRow, reduced: bool, cx: &mut Context<Self>) -> AnyElement {
        let snippet = self.thread_snippet(row);
        let label = format!(
            "{}, {}, {}{}",
            row.title,
            row.state.label(),
            if row.model.is_empty() {
                row.harness.clone()
            } else {
                format!("{} {}", row.harness, row.model)
            },
            if row.archived { ", archived" } else { "" }
        );
        let id = row.id;
        let state_selector = format!("project-thread-state-{id}-{}", row.state.slug());
        let status_ink = match row.state {
            ThreadState::Error => status_fail(),
            ThreadState::Waiting => status_warn(),
            ThreadState::Working => content(0.78),
            ThreadState::Idle => content(0.45),
        };
        let mark: AnyElement = match row.state {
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
        };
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
        div()
            .id(SharedString::from(format!("project-thread-{id}")))
            .debug_selector(move || format!("project-thread-{id}"))
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(row.active)
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .w_full()
            .min_w_0()
            .px_3()
            .py_2p5()
            .rounded_lg()
            .border_1()
            .border_color(if row.active {
                content(0.14)
            } else {
                content(0.)
            })
            .when(row.active, |d| d.bg(content(0.07)))
            .hover(|s| s.bg(content(0.06)))
            .flex()
            .items_start()
            .gap_2p5()
            .child(
                div()
                    .debug_selector(move || state_selector.clone())
                    .h(px(20.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .child(mark),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                div()
                                    .debug_selector(move || format!("project-thread-title-{id}"))
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(content(if row.archived { 0.5 } else { 0.95 }))
                                    .child(row.title.clone()),
                            )
                            .when(row.pinned, |d| {
                                d.child(icon("pin", 12.).text_color(content(0.5)))
                            })
                            .when(row.archived, |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(content(0.12))
                                        .px_1p5()
                                        .py(px(1.))
                                        .text_size(px(10.))
                                        .text_color(content(0.45))
                                        .child("Archived"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("project-thread-snippet-{id}"))
                            .truncate()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(line_color)
                            .child(if line.is_empty() {
                                "No messages yet".to_owned()
                            } else {
                                line
                            }),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("project-thread-meta-{id}"))
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_x(px(10.))
                            .gap_y(px(3.))
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(content(0.42))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_color(if row.state == ThreadState::Idle {
                                        content(0.48)
                                    } else {
                                        status_ink
                                    })
                                    .child(div().size(px(5.)).rounded_full().bg(status_ink))
                                    .child(row.state.label()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .min_w_0()
                                    .child(provider_icon(&row.harness, 12.0))
                                    .child(div().min_w_0().truncate().child(
                                        if row.model.is_empty() {
                                            row.harness.clone()
                                        } else {
                                            row.model.clone()
                                        },
                                    )),
                            )
                            .when_some(row.branch.clone(), |d, branch| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .rounded(px(5.))
                                        .bg(content(0.055))
                                        .px_1p5()
                                        .py(px(1.))
                                        .text_color(content(0.55))
                                        .child(icon("git-branch", 11.).text_color(content(0.45)))
                                        .child(div().max_w(px(180.)).truncate().child(branch)),
                                )
                            })
                            .when(row.worktree, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_color(content(0.45))
                                        .child(icon("folder-tree", 11.).text_color(content(0.4)))
                                        .child("Worktree"),
                                )
                            })
                            .when(row.changed, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_color(content(0.52))
                                        .child(icon("git-compare", 11.).text_color(content(0.45)))
                                        .child("Changes"),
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
                icon("chevron-right", 13.)
                    .text_color(content(0.25))
                    .flex_shrink_0()
                    .mt(px(2.)),
            )
            .on_key_down(cx.listener(move |_, event: &gpui::KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.emit(Event::OpenThread(id));
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Event::OpenThread(id))))
            .into_any_element()
    }

    fn project_card(
        &self,
        group: &ProjectGroup,
        all_threads: usize,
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
            .any(|thread| !thread.archived && thread.state.running());
        let active = self.snapshot.current_project == group.path;
        let new_path = path.clone();
        let menu_path = path.clone();
        let toggle_path = path.clone();
        let key_toggle_path = path.clone();
        let new_selector = format!("project-new-{path}");
        let menu_selector = format!("project-menu-{path}");
        let count_selector = format!("project-count-{path}");
        let toggle_selector = format!("project-toggle-{path}");
        div()
            .id(SharedString::from(format!("project-card-{path}")))
            .debug_selector({
                let path = path.clone();
                move || format!("project-card-{path}")
            })
            .w_full()
            .min_w_0()
            .rounded_xl()
            .border_1()
            .border_color(content(0.09))
            .bg(content(0.028))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .group("project-card-header")
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2p5()
                    .child(
                        div()
                            .id(SharedString::from(format!("project-toggle-{path}")))
                            .debug_selector(move || toggle_selector.clone())
                            .role(Role::Button)
                            .aria_label(format!(
                                "{label}, {all_threads} {}",
                                if all_threads == 1 {
                                    "thread"
                                } else {
                                    "threads"
                                }
                            ))
                            .aria_expanded(!collapsed)
                            .focusable()
                            .tab_stop(true)
                            .cursor_pointer()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2p5()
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
                            .child(mark)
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
                                            .text_size(px(13.5))
                                            .line_height(px(18.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(content(if active { 0.95 } else { 0.82 }))
                                            .child(label.clone()),
                                    )
                                    .when(!group.path.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .truncate()
                                                .text_size(px(11.))
                                                .line_height(px(15.))
                                                .text_color(content(0.35))
                                                .child(group.path.clone()),
                                        )
                                    }),
                            )
                            .when(running, |d| {
                                d.child(
                                    div()
                                        .debug_selector({
                                            let path = path.clone();
                                            move || format!("project-running-{path}")
                                        })
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(content(0.75))
                                        .flex_shrink_0(),
                                )
                            })
                            .child(
                                div()
                                    .debug_selector(move || count_selector.clone())
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(content(0.06))
                                    .px_2()
                                    .py(px(1.))
                                    .text_size(px(11.))
                                    .line_height(px(15.))
                                    .text_color(content(0.55))
                                    .child(all_threads.to_string()),
                            )
                            .on_key_down(cx.listener(
                                move |this, event: &gpui::KeyDownEvent, _, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        let next =
                                            !this.snapshot.collapsed.contains(&key_toggle_path);
                                        if next {
                                            this.snapshot.collapsed.insert(key_toggle_path.clone());
                                        } else {
                                            this.snapshot.collapsed.remove(&key_toggle_path);
                                        }
                                        cx.emit(Event::ProjectCollapsed {
                                            path: key_toggle_path.clone(),
                                            collapsed: next,
                                        });
                                        cx.notify();
                                        cx.stop_propagation();
                                    }
                                },
                            ))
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
                            .cursor_pointer()
                            .size(px(24.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(content(0.1)))
                            .child(icon("square-plus", 13.).text_color(content(0.5)))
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
                            .cursor_pointer()
                            .size(px(24.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(content(0.1)))
                            .child(icon("more-horizontal", 14.).text_color(content(0.5)))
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
            .when(!collapsed, |d| {
                d.child(
                    div()
                        .border_t_1()
                        .border_color(content(0.06))
                        .p_1p5()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .when(all_threads == 0, |d| {
                            d.child(
                                div()
                                    .debug_selector({
                                        let path = path.clone();
                                        move || format!("project-empty-{path}")
                                    })
                                    .px_3()
                                    .py_4()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .text_size(px(12.))
                                    .text_color(content(0.4))
                                    .child("No threads yet")
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "project-empty-new-{path}"
                                            )))
                                            .role(Role::Button)
                                            .aria_label("New thread")
                                            .cursor_pointer()
                                            .px_2()
                                            .py_1()
                                            .rounded_md()
                                            .text_color(content(0.75))
                                            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                                            .child("New thread")
                                            .on_click(cx.listener({
                                                let path = path.clone();
                                                move |_, _, _, cx| {
                                                    cx.emit(Event::NewThread(path.clone()))
                                                }
                                            })),
                                    ),
                            )
                        })
                        .children(
                            group
                                .threads
                                .iter()
                                .filter(|thread| self.filter_matches(thread))
                                .filter(|thread| {
                                    self.query_matches(group, thread, &self.thread_snippet(thread))
                                })
                                .map(|thread| self.thread_row(thread, reduced, cx)),
                        ),
                )
            })
            .into_any_element()
    }
}

impl Focusable for ProjectsThreads {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ProjectsThreads {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reduced = cx.reduce_motion();
        let counts = self.counts();
        let header = self.header(counts, cx);
        let filtering = !self.query.is_empty() || self.filter != Filter::All;
        let mut visible: Vec<(&ProjectGroup, Vec<&ThreadRow>, usize)> = Vec::new();
        for group in &self.snapshot.projects {
            let all = group
                .threads
                .iter()
                .filter(|thread| self.filter_matches(thread))
                .filter(|thread| self.query_matches(group, thread, &self.thread_snippet(thread)))
                .collect::<Vec<_>>();
            if group.threads.is_empty() && (filtering && self.filter != Filter::All) {
                continue;
            }
            if self.filter == Filter::All && self.query.is_empty() {
                visible.push((group, all.clone(), all.len()));
                continue;
            }
            if !all.is_empty() {
                let count = all.len();
                visible.push((group, all, count));
            }
        }
        let empty_projects = self.snapshot.projects.is_empty();
        let empty_matches = !empty_projects && visible.is_empty();
        let body: AnyElement = if empty_projects {
            self.empty_state(
                "folder-tree",
                "No projects yet",
                "Open a project to start a thread.",
                "Open project",
                false,
                cx,
            )
        } else if empty_matches {
            let message = if !self.query.is_empty() {
                "No threads match this search."
            } else {
                match self.filter {
                    Filter::Running => "No threads are running right now.",
                    Filter::Changed => "No threads have uncommitted changes.",
                    Filter::Archived => "No archived threads.",
                    Filter::All => "No threads yet.",
                }
            };
            self.empty_state(
                "search-01",
                "Nothing here",
                message,
                "Clear filters",
                true,
                cx,
            )
        } else {
            let cards: Vec<AnyElement> = visible
                .iter()
                .map(|(group, threads, count)| {
                    let mut copy = (*group).clone();
                    copy.threads = threads.iter().map(|thread| (*thread).clone()).collect();
                    self.project_card(&copy, *count, reduced, cx)
                })
                .collect();
            let wide = window.viewport_size().width.as_f32() >= 1200.;
            let grid: AnyElement = if wide && cards.len() > 1 {
                let half = cards.len().div_ceil(2);
                let mut iter = cards.into_iter();
                let left: Vec<AnyElement> = iter.by_ref().take(half).collect();
                let right: Vec<AnyElement> = iter.collect();
                div()
                    .debug_selector(|| "projects-grid".into())
                    .w_full()
                    .flex()
                    .items_start()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .children(left),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .children(right),
                    )
                    .into_any_element()
            } else {
                div()
                    .debug_selector(|| "projects-grid".into())
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(cards)
                    .into_any_element()
            };
            div()
                .w_full()
                .max_w(px(1180.))
                .mx_auto()
                .px_6()
                .py_5()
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
                if event.keystroke.key == "escape" && !this.query.is_empty() {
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

impl ProjectsThreads {
    fn empty_state(
        &self,
        glyph: &'static str,
        title: &'static str,
        message: &'static str,
        action: &'static str,
        clear: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let action_owned = action.to_owned();
        div()
            .debug_selector(|| "projects-empty".into())
            .w_full()
            .max_w(px(520.))
            .mx_auto()
            .px_6()
            .py_12()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2p5()
            .text_center()
            .child(
                div()
                    .size(px(40.))
                    .rounded_full()
                    .bg(content(0.05))
                    .border_1()
                    .border_color(content(0.1))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(glyph, 18.).text_color(content(0.5))),
            )
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(content(0.9))
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .text_color(content(0.45))
                    .child(message),
            )
            .child(
                div()
                    .id("projects-empty-action")
                    .debug_selector(|| "projects-empty-action".into())
                    .role(Role::Button)
                    .aria_label(action_owned.clone())
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .mt_1()
                    .h(px(30.))
                    .px_3()
                    .rounded_md()
                    .border_1()
                    .border_color(content(0.14))
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(content(0.85))
                    .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                    .child(action_owned)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if clear {
                            this.clear_filters(cx);
                        } else {
                            cx.emit(Event::OpenProject);
                        }
                    })),
            )
            .into_any_element()
    }
}
