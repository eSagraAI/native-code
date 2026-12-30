//! The full-page Projects & threads destination: one column of project
//! sections whose threads line up as a ledger, with the projects that have no
//! active threads kept apart so they never open holes in the page. Search and
//! filters are local to this view; Shell pushes a fresh snapshot when sessions
//! or projects change and owns the thread and project context menus.
//!
//! Every section has a known height, so the page only builds the rows near the
//! viewport however many threads a project holds.
use crate::{
    input::{self, Input},
    popover::AnchorSlot,
    primitives::focus_ring,
    pulse,
    runtime::{Database, locked, read_store},
    theme::*,
    tokens::motion,
};
use gpui::{
    Animation, AnimationExt, AnyElement, AnyView, App, BoxShadow, Context, Div, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, HighlightStyle, Hsla, KeyBinding,
    KeyDownEvent, MouseButton, Pixels, Point, Role, ScrollHandle, SharedString, Stateful,
    StyledText, Subscription, Window, actions, div, linear_color_stop, linear_gradient, point,
    prelude::*, px, rgb,
};
use native_code_core::project_appearance::ProjectAppearance;
use native_code_core::session_groups::WorkItem;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

actions!(
    projects_threads,
    [
        RenameFocusedThread,
        OpenFocusedThreadMenu,
        DeleteFocusedThread,
        FocusProjectsSearch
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
        KeyBinding::new("secondary-f", FocusProjectsSearch, Some("ProjectsThreads")),
    ]);
}

/// The widest the page grows, padding included.
const PAGE: f32 = 1320.;
/// A thread row, and what a project section adds around its rows. The page
/// places rows from these numbers without measuring them.
const ROW: f32 = 58.;
const HEAD: f32 = 68.;
const BODY_PAD: f32 = 8.;
const MORE: f32 = 40.;
const GAP: f32 = 16.;
const PAGE_TOP: f32 = 10.;
const BORDER: f32 = 1.;
/// Threads a project shows before "Show more", and the fewest worth hiding.
const PREVIEW: usize = 6;
const WORTH_HIDING: usize = 3;
/// Rows built beyond each edge of the viewport.
const OVERSCAN: usize = 6;
/// The column of projects without active threads on wide windows.
const ASIDE: f32 = 288.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Filter {
    All,
    Running,
    Changed,
    Archived,
}

impl Filter {
    const EACH: [Self; 4] = [Self::All, Self::Running, Self::Changed, Self::Archived];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Running => "Running",
            Self::Changed => "With changes",
            Self::Archived => "Archived",
        }
    }
    /// The word on its segment; `label` stays the accessible name.
    fn short(self) -> &'static str {
        match self {
            Self::Changed => "Changes",
            _ => self.label(),
        }
    }
    fn selector(self) -> &'static str {
        match self {
            Self::All => "projects-filter-all",
            Self::Running => "projects-filter-running",
            Self::Changed => "projects-filter-changed",
            Self::Archived => "projects-filter-archived",
        }
    }
    fn index(self) -> usize {
        Self::EACH.iter().position(|f| *f == self).unwrap_or(0)
    }
    fn count(self, counts: Counts) -> usize {
        match self {
            Self::All => counts.threads,
            Self::Running => counts.running,
            Self::Changed => counts.changed,
            Self::Archived => counts.archived,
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
    ProjectMenu {
        path: String,
        at: Point<Pixels>,
    },
    ThreadMenu {
        id: i64,
        anchor: ThreadMenuAnchor,
    },
    /// Runs one of the thread menu's actions straight from the row.
    ThreadAction {
        id: i64,
        action: &'static str,
    },
    ProjectCollapsed {
        path: String,
        collapsed: bool,
    },
    OpenProject,
    RenameThread {
        id: i64,
        title: String,
    },
    DeleteThread(i64),
}
impl EventEmitter<Event> for ProjectsThreads {}

struct Renaming {
    id: i64,
    input: Entity<Input>,
    _events: Vec<Subscription>,
}

/// What each project contributes to the page under the active filter and
/// search, as indices into the snapshot. Rebuilt only when one of them
/// changes: spinners and scrolling redraw the page many times a second.
#[derive(Default)]
struct Page {
    counts: Counts,
    waiting: usize,
    running_projects: usize,
    sections: Vec<Section>,
    /// Projects without active threads, shown apart from the sections.
    quiet: Vec<usize>,
}

struct Section {
    group: usize,
    rows: Vec<usize>,
    /// The rows shown before "Show more".
    preview: Vec<usize>,
    waiting: usize,
    running: usize,
    changed: usize,
    archived: usize,
}

/// A section's body growing or shrinking from the height it had.
struct Resize {
    from: f32,
    start: Instant,
}

/// Where a section was last placed, relative to the scrolled content.
#[derive(Clone, Copy, Default)]
struct Placed {
    top: f32,
    body: f32,
}

/// How much of a row fits: a narrow page moves details into tooltips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Columns {
    Full,
    Compact,
    Minimal,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Fit {
    pad: f32,
    /// Quiet projects sit beside the sections instead of below them.
    aside: bool,
    columns: Columns,
    tiles: usize,
    /// The title and its buttons, and the filters and search, share a line.
    roomy: bool,
}

impl Fit {
    fn of(width: f32, aside: bool) -> Self {
        let pad = if width < 640. { 16. } else { 28. };
        let inner = width.min(PAGE) - 2. * pad;
        let aside = aside && inner >= 1040.;
        let main = inner - if aside { ASIDE + GAP + 8. } else { 0. };
        Self {
            pad,
            aside,
            columns: match main {
                780.0.. => Columns::Full,
                560.0.. => Columns::Compact,
                _ => Columns::Minimal,
            },
            tiles: match inner {
                1040.0.. => 4,
                760.0.. => 3,
                480.0.. => 2,
                _ => 1,
            },
            roomy: inner >= 700.,
        }
    }
}

/// A segment's left edge and width inside the filter track.
type Span = (f32, f32);

/// The selected segment's plate sliding from where it was.
struct Slide {
    from: Span,
    start: Instant,
}

pub(crate) struct ProjectsThreads {
    store: Database,
    focus: FocusHandle,
    search: Entity<Input>,
    query: String,
    filter: Filter,
    snapshot: Rc<Snapshot>,
    collapsed: HashSet<String>,
    /// Projects showing every thread instead of the first few.
    expanded: HashSet<String>,
    page: Rc<Page>,
    scroll: ScrollHandle,
    width: Rc<Cell<f32>>,
    placed: HashMap<String, Placed>,
    resizing: HashMap<String, Resize>,
    /// Advances when the filter changes, to fade the new page in.
    turn: usize,
    /// Each segment's left edge and width, from the track's own left edge.
    segments: Rc<RefCell<[Option<Span>; 4]>>,
    track: Rc<Cell<f32>>,
    slide: Option<Slide>,
    tabs: [FocusHandle; 4],
    snippets: HashMap<i64, String>,
    snippets_pending: HashSet<i64>,
    snippets_attempted: HashMap<i64, u64>,
    renaming: Option<Renaming>,
    row_slots: HashMap<i64, AnchorSlot>,
    row_focus: HashMap<i64, FocusHandle>,
    /// The last thread reached with the keyboard, where the arrows resume.
    cursor: Option<i64>,
    #[cfg(test)]
    built_rows: usize,
    _subscriptions: Vec<Subscription>,
}

impl ProjectsThreads {
    pub(crate) fn new(store: Database, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            Input::field(
                "Search projects & threads",
                "Search threads, models, branches…",
                dim(),
                cx,
            )
        });
        let changed = cx.subscribe(&search, |this, input, _: &input::Changed, cx| {
            let next = input.read(cx).content.trim().to_lowercase();
            if this.query != next {
                this.query = next;
                this.scroll_to_top();
                this.turn_page();
                cx.notify();
            }
        });
        Self {
            store,
            focus: cx.focus_handle(),
            search,
            query: String::new(),
            filter: Filter::All,
            snapshot: Rc::default(),
            collapsed: HashSet::new(),
            expanded: HashSet::new(),
            page: Rc::default(),
            scroll: ScrollHandle::new(),
            width: Rc::default(),
            placed: HashMap::new(),
            resizing: HashMap::new(),
            turn: 0,
            segments: Rc::default(),
            track: Rc::default(),
            slide: None,
            tabs: std::array::from_fn(|_| cx.focus_handle()),
            snippets: HashMap::new(),
            snippets_pending: HashSet::new(),
            snippets_attempted: HashMap::new(),
            renaming: None,
            row_slots: HashMap::new(),
            row_focus: HashMap::new(),
            cursor: None,
            #[cfg(test)]
            built_rows: 0,
            _subscriptions: vec![changed],
        }
    }

    pub(crate) fn set_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        if *self.snapshot == snapshot && self.collapsed == snapshot.collapsed {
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
        self.cursor = self.cursor.filter(|id| ids.contains(id));
        if self
            .renaming
            .as_ref()
            .is_some_and(|renaming| !ids.contains(&renaming.id))
        {
            self.renaming = None;
        }
        // The project menu and the sidebar collapse projects too.
        let toggled: Vec<String> = self
            .collapsed
            .symmetric_difference(&snapshot.collapsed)
            .cloned()
            .collect();
        for path in toggled {
            self.start_resize(&path);
        }
        self.collapsed.clone_from(&snapshot.collapsed);
        self.snapshot = Rc::new(snapshot);
        self.turn_page();
        let recent: Vec<i64> = self
            .snapshot
            .projects
            .iter()
            .flat_map(|group| group.threads.iter().map(|thread| thread.id))
            .collect();
        self.queue_snippets(&recent, cx);
        cx.notify();
    }

    /// Reads saved history for threads whose live view is not loaded, a
    /// bounded batch at a time, cached by `updated_at`.
    fn queue_snippets(&mut self, ids: &[i64], cx: &mut Context<Self>) {
        let ids: HashSet<i64> = ids.iter().copied().collect();
        let mut wanted: Vec<(i64, u64)> = Vec::new();
        for group in &self.snapshot.projects {
            for thread in &group.threads {
                if ids.contains(&thread.id)
                    && thread.snippet.is_none()
                    && !self.snippets_pending.contains(&thread.id)
                    && self.snippets_attempted.get(&thread.id) != Some(&thread.updated_at)
                {
                    wanted.push((thread.id, thread.updated_at));
                }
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
                let reader = read_store(&store);
                let cached = reader
                    .lock()
                    .ok()
                    .and_then(|db| db.session_snippets(&task_wanted).ok())
                    .unwrap_or_default();
                let mut found: Vec<(i64, String)> = cached.into_iter().collect();
                for (id, updated) in &task_wanted {
                    if found.iter().any(|(cached_id, _)| cached_id == id) {
                        continue;
                    }
                    // Read through the dedicated connection so a long load
                    // never waits behind a writer save.
                    let Ok(history) = reader.lock().and_then(|db| db.load(*id)) else {
                        continue;
                    };
                    if let Some(snippet) =
                        crate::preview_text::last_assistant_text(&history.rows, 140)
                    {
                        let _ = locked(&store)
                            .and_then(|db| db.save_session_snippet(*id, *updated, &snippet));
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
                if !this.query.is_empty() {
                    this.turn_page();
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn scroll_to_top(&self) {
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        if self.filter == filter {
            return;
        }
        if let Some(from) = self.plate(Instant::now()) {
            self.slide = Some(Slide {
                from,
                start: Instant::now(),
            });
        }
        self.filter = filter;
        self.turn = self.turn.wrapping_add(1);
        self.resizing.clear();
        self.scroll_to_top();
        self.turn_page();
        cx.notify();
    }

    fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.query.clear();
        self.search
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        self.turn_page();
        cx.notify();
    }

    fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.set_filter(Filter::All, cx);
        self.clear_search(cx);
    }

    fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.search.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn set_query_for_test(&mut self, query: &str, cx: &mut Context<Self>) {
        self.query = query.trim().to_lowercase();
        self.search
            .update(cx, |input, cx| input.set_text(query.to_owned(), cx));
        self.turn_page();
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn counts_for_test(&self) -> Counts {
        self.page.counts
    }

    #[cfg(test)]
    pub(crate) fn visible_thread_ids_for_test(&self) -> Vec<i64> {
        self.page
            .sections
            .iter()
            .flat_map(|section| {
                let threads = &self.snapshot.projects[section.group].threads;
                section.rows.iter().map(|ix| threads[*ix].id)
            })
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

    /// Rebuilds [`Page`] after the snapshot, the filter or the search change.
    fn turn_page(&mut self) {
        let snapshot = self.snapshot.clone();
        let terms: Vec<&str> = self.query.split_whitespace().collect();
        let overview = self.filter == Filter::All && terms.is_empty();
        let mut page = Page::default();
        for (group_ix, group) in snapshot.projects.iter().enumerate() {
            let mut section = Section {
                group: group_ix,
                rows: Vec::new(),
                preview: Vec::new(),
                waiting: 0,
                running: 0,
                changed: 0,
                archived: 0,
            };
            for (ix, thread) in group.threads.iter().enumerate() {
                if thread.archived {
                    section.archived += 1;
                } else {
                    page.counts.threads += 1;
                    section.waiting += usize::from(thread.state == ThreadState::Waiting);
                    section.running += usize::from(thread.state.running());
                    section.changed += usize::from(thread.changed);
                }
                if self.filter_matches(thread) && self.query_matches(&terms, group, thread) {
                    section.rows.push(ix);
                }
            }
            page.waiting += section.waiting;
            page.running_projects += usize::from(section.running > 0);
            page.counts.running += section.running;
            page.counts.changed += section.changed;
            page.counts.archived += section.archived;
            let counted = if self.filter == Filter::Archived {
                section.archived > 0
            } else {
                group.threads.len() > section.archived
            };
            page.counts.projects += usize::from(counted);
            if !section.rows.is_empty() {
                section.preview = preview(&section.rows, &group.threads);
                page.sections.push(section);
            } else if overview {
                page.quiet.push(group_ix);
            }
        }
        self.page = Rc::new(page);
    }

    fn query_matches(&self, terms: &[&str], group: &ProjectGroup, thread: &ThreadRow) -> bool {
        if terms.is_empty() {
            return true;
        }
        let mut haystack = format!(
            "{} {} {} {} {} {} {} {} {}",
            group.label,
            group.path,
            thread.title,
            self.thread_snippet(thread),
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
        terms.iter().all(|term| haystack.contains(term))
    }

    fn filter_matches(&self, thread: &ThreadRow) -> bool {
        match self.filter {
            Filter::All => !thread.archived,
            Filter::Running => !thread.archived && thread.state.running(),
            Filter::Changed => !thread.archived && thread.changed,
            Filter::Archived => thread.archived,
        }
    }

    fn thread_snippet<'a>(&'a self, thread: &'a ThreadRow) -> &'a str {
        thread
            .snippet
            .as_deref()
            .or_else(|| self.snippets.get(&thread.id).map(String::as_str))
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
                dim(),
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
            let row = self.row_focus(renaming.id, cx);
            window.focus(&row, cx);
        }
        cx.notify();
    }

    /// The rows a section shows: all of them, or its first few.
    fn shown<'a>(&self, section: &'a Section) -> &'a [usize] {
        if self.expanded.contains(&self.path_of(section)) {
            &section.rows
        } else {
            &section.preview
        }
    }

    fn path_of(&self, section: &Section) -> String {
        self.snapshot.projects[section.group].path.clone()
    }

    /// Searching looks inside collapsed projects: a match must be visible.
    fn is_collapsed(&self, path: &str) -> bool {
        self.query.is_empty() && self.collapsed.contains(path)
    }

    fn body_height(&self, section: &Section) -> f32 {
        if self.is_collapsed(&self.snapshot.projects[section.group].path) {
            return 0.;
        }
        let more = if section.rows.len() > section.preview.len() {
            MORE
        } else {
            0.
        };
        self.shown(section).len() as f32 * ROW + more + BODY_PAD
    }

    fn start_resize(&mut self, path: &str) {
        if let Some(placed) = self.placed.get(path) {
            self.resizing.insert(
                path.to_owned(),
                Resize {
                    from: placed.body,
                    start: Instant::now(),
                },
            );
        }
    }

    fn toggle_project(&mut self, path: &str, cx: &mut Context<Self>) {
        self.start_resize(path);
        let collapsed = !self.collapsed.remove(path);
        if collapsed {
            self.collapsed.insert(path.to_owned());
        }
        cx.emit(Event::ProjectCollapsed {
            path: path.to_owned(),
            collapsed,
        });
        cx.notify();
    }

    fn toggle_more(&mut self, path: &str, cx: &mut Context<Self>) {
        self.start_resize(path);
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_owned());
        } else if let Some(placed) = self.placed.get(path)
            && placed.top < -self.scroll.offset().y.as_f32()
        {
            // Folding a long list leaves its project in view, not what follows.
            self.scroll.set_offset(point(px(0.), px(-placed.top)));
        }
        cx.notify();
    }

    /// Opens Archived at one project's threads.
    fn show_archived(&mut self, path: &str, cx: &mut Context<Self>) {
        self.set_filter(Filter::Archived, cx);
        if self.collapsed.contains(path) {
            self.toggle_project(path, cx);
        }
        let mut top = PAGE_TOP;
        for section in &self.page.sections {
            if self.snapshot.projects[section.group].path == path {
                break;
            }
            top += HEAD + 2. * BORDER + self.body_height(section) + GAP;
        }
        self.scroll.set_offset(point(px(0.), px(PAGE_TOP - top)));
    }

    /// Every reachable thread, top to bottom.
    fn reachable(&self) -> Vec<i64> {
        self.page
            .sections
            .iter()
            .filter(|section| !self.is_collapsed(&self.snapshot.projects[section.group].path))
            .flat_map(|section| {
                let threads = &self.snapshot.projects[section.group].threads;
                self.shown(section).iter().map(|ix| threads[*ix].id)
            })
            .collect()
    }

    fn focused_row(&self, window: &Window) -> Option<i64> {
        self.row_focus
            .iter()
            .find(|(_, focus)| focus.is_focused(window))
            .map(|(id, _)| *id)
    }

    /// Moves the keyboard to another thread, scrolling it into view first:
    /// rows far from the viewport do not exist yet.
    fn focus_row(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = Some(id);
        let focus = self.row_focus(id, cx);
        for section in &self.page.sections {
            let group = &self.snapshot.projects[section.group];
            let Some(ix) = self
                .shown(section)
                .iter()
                .position(|ix| group.threads[*ix].id == id)
            else {
                continue;
            };
            let Some(placed) = self.placed.get(&group.path) else {
                break;
            };
            let top = placed.top + BORDER + HEAD + ix as f32 * ROW;
            let view = self.scroll.bounds().size.height.as_f32();
            let offset = -self.scroll.offset().y.as_f32();
            let next = if top - GAP < offset {
                // The first thread brings its project's name along.
                top - GAP - if ix == 0 { HEAD } else { 0. }
            } else if top + ROW + GAP > offset + view {
                top + ROW + GAP - view
            } else {
                offset
            };
            self.scroll.set_offset(point(px(0.), px(-next.max(0.))));
            break;
        }
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Returns whether the key was used.
    fn navigate(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let rows = self.reachable();
        let focused = self.focused_row(window);
        let searching = self.search.read(cx).focus_handle(cx).is_focused(window);
        if searching && key != "down" {
            return false;
        }
        let current = focused
            .or(self.cursor.filter(|_| !searching))
            .and_then(|id| rows.iter().position(|row| *row == id));
        let next = match (key, current) {
            ("down", Some(ix)) => (ix + 1).min(rows.len() - 1),
            ("down", None) | ("home", _) => 0,
            ("up", Some(0) | None) => {
                self.focus_search(window, cx);
                return true;
            }
            ("up", Some(ix)) => ix - 1,
            ("end", _) => rows.len().saturating_sub(1),
            _ => return false,
        };
        let Some(id) = rows.get(next).copied() else {
            return false;
        };
        self.focus_row(id, window, cx);
        true
    }

    /// The selected segment's plate, mid-slide or at rest.
    fn plate(&self, now: Instant) -> Option<Span> {
        let to = self.segments.borrow()[self.filter.index()]?;
        let Some(slide) = &self.slide else {
            return Some(to);
        };
        let t = progress(slide.start, motion::SLOW, now);
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Some((mix(slide.from.0, to.0), mix(slide.from.1, to.1)))
    }
}

/// 0..1 eased progress of something that began at `start`.
fn progress(start: Instant, length: Duration, now: Instant) -> f32 {
    let t = now.saturating_duration_since(start).as_secs_f32() / length.as_secs_f32();
    if t >= 1. { 1. } else { motion::ease_out(t) }
}

/// The threads a long project shows first: its newest, and any older one that
/// is running, waiting, failing, pinned or open. Hiding those would lie.
fn preview(rows: &[usize], threads: &[ThreadRow]) -> Vec<usize> {
    let picked: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(place, ix)| {
            let thread = &threads[**ix];
            *place < PREVIEW
                || (!thread.archived
                    && (thread.state != ThreadState::Idle || thread.pinned || thread.active))
        })
        .map(|(_, ix)| *ix)
        .collect();
    if rows.len() < picked.len() + WORTH_HIDING {
        rows.to_vec()
    } else {
        picked
    }
}

/// The rows to build out of `count`, for a list whose first row starts `top`
/// pixels below the top of a viewport `view` tall.
fn near_viewport(count: usize, top: f32, view: f32) -> Range<usize> {
    let row = |at: f32| at.clamp(0., count as f32) as usize;
    let spare = OVERSCAN as f32;
    row((-top / ROW).floor() - spare)..row(((view - top) / ROW).ceil() + spare)
}

fn plural(count: usize, one: &'static str) -> String {
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}

/// Secondary ink that keeps AA contrast on both themes' surfaces.
fn dim() -> Hsla {
    content(if is_light() { 0.64 } else { 0.54 })
}
fn soft() -> Hsla {
    content(if is_light() { 0.76 } else { 0.7 })
}

/// Status inks as small text: the light theme's amber needs more depth than
/// its dots do.
fn state_ink(state: ThreadState) -> Hsla {
    match state {
        ThreadState::Error => status_fail(),
        ThreadState::Waiting if is_light() => rgb(0xb45309).into(),
        ThreadState::Waiting => status_warn(),
        ThreadState::Working => content(0.86),
        ThreadState::Idle => dim(),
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

fn home() -> &'static str {
    static HOME: OnceLock<String> = OnceLock::new();
    HOME.get_or_init(|| {
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_default()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_owned()
    })
}

/// Where a project lives, as a short trail: `~ › Workspace › Apps`. The name
/// above it already says the folder, so the trail repeats it only when the
/// project was renamed. The full path waits in a tooltip.
fn project_trail(path: &str, label: &str, home: &str) -> String {
    let shown = project_path_label(path);
    if let Some(remote) = shown.strip_prefix("remote://") {
        return remote.to_owned();
    }
    let shown = shown.replace('\\', "/");
    let in_home = !home.is_empty()
        && shown
            .get(..home.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(home))
        && matches!(shown.as_bytes().get(home.len()), None | Some(b'/'));
    let rest = if in_home {
        &shown[home.len()..]
    } else {
        &shown
    };
    let mut parts: Vec<String> = rest
        .split('/')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect();
    if parts.last().is_some_and(|last| last == label) && (in_home || parts.len() > 1) {
        parts.pop();
    }
    if in_home {
        parts.insert(0, "~".into());
    } else if rest.starts_with('/') {
        match parts.first_mut() {
            Some(first) => first.insert(0, '/'),
            None => parts.push("/".into()),
        }
    }
    if parts.len() > 4 {
        let tail = parts.split_off(parts.len() - 2);
        parts.truncate(1);
        parts.push("…".into());
        parts.extend(tail);
    }
    parts.join(" › ")
}

/// A thread's branch as its row names it. Worktrees the app creates carry a
/// generated name that only means something in the tooltip.
fn branch_label(branch: &str) -> &str {
    let generated = ["nc/native-", "mc/native-", "nc-native-", "mc-native-"]
        .iter()
        .find_map(|prefix| branch.strip_prefix(prefix))
        .is_some_and(|rest| {
            !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit() || b == b'-')
        });
    if generated { "Worktree" } else { branch }
}

/// Where `query`'s words appear in `text`. Case folding that changes a
/// text's length would misplace the ranges, so such texts stay plain.
fn matches_in(text: &str, query: &str) -> Vec<Range<usize>> {
    let folded = text.to_lowercase();
    if query.is_empty() || folded.len() != text.len() {
        return Vec::new();
    }
    let mut ranges: Vec<Range<usize>> = query
        .split_whitespace()
        .flat_map(|term| {
            folded
                .match_indices(term)
                .map(|(at, found)| at..at + found.len())
                .collect::<Vec<_>>()
        })
        .filter(|range| text.is_char_boundary(range.start) && text.is_char_boundary(range.end))
        .collect();
    ranges.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

struct Tip(SharedString);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(7.))
            .rounded(px(8.))
            .bg(floating_fill())
            .border_1()
            .border_color(content(0.12))
            .max_w(px(420.))
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(content(0.85))
            .child(self.0.clone())
    }
}
fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

fn card_fill() -> Hsla {
    if is_light() {
        white(0.9)
    } else {
        content(0.032)
    }
}

fn card_shadow() -> Vec<BoxShadow> {
    if is_light() {
        vec![
            BoxShadow::new(px(0.), px(1.), black(0.05)).blur_radius(px(2.)),
            BoxShadow::new(px(0.), px(6.), black(0.05))
                .blur_radius(px(18.))
                .spread_radius(px(-6.)),
        ]
    } else {
        vec![BoxShadow::new(px(0.), px(1.), black(0.24)).blur_radius(px(2.))]
    }
}

/// A project's own colour, the page's only chroma. A logo without a chosen
/// colour keeps a neutral tile rather than a hue it does not have.
fn project_ink(group: &ProjectGroup) -> Hsla {
    if group.appearance.logo.is_some() && group.appearance.color.is_none() {
        content(1.)
    } else {
        rgb(group.appearance.color(&group.path)).into()
    }
}

fn project_tile(group: &ProjectGroup, side: f32) -> Div {
    let ink = project_ink(group);
    div()
        .size(px(side))
        .flex_shrink_0()
        .rounded(px(side * 0.29))
        .border_1()
        .border_color(ink.opacity(if is_light() { 0.2 } else { 0.18 }))
        .bg(ink.opacity(if is_light() { 0.1 } else { 0.13 }))
        .flex()
        .items_center()
        .justify_center()
        .child(crate::project_settings::project_icon(
            &group.appearance,
            &group.path,
            side * 0.58,
        ))
}

/// A square icon control, quiet until its row or header is hovered.
fn icon_button(id: String, glyph: &'static str, side: f32) -> Stateful<Div> {
    let selector = id.clone();
    div()
        .id(SharedString::from(id))
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .tab_index(0)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(focus_ring)
        .cursor_pointer()
        .size(px(side))
        .flex_shrink_0()
        .rounded(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .hover(|s| s.bg(content(0.09)))
        .active(|s| s.bg(content(0.14)))
        .child(icon(glyph, 15.).text_color(soft()))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn text_button(id: &'static str, label: &'static str, primary: bool) -> Stateful<Div> {
    let (fill, ink) = primary_action(true);
    let base = div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .border_1()
        .cursor_pointer()
        .h(px(34.))
        .px(px(13.))
        .flex_shrink_0()
        .rounded(px(9.))
        .flex()
        .items_center()
        .gap(px(7.))
        .text_size(px(13.))
        .line_height(px(18.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap();
    if primary {
        // The ring's own colour is the button's: a gap of page shows it.
        base.bg(fill)
            .text_color(ink)
            .border_color(gpui::transparent_black())
            .focus_visible(|s| {
                s.shadow(vec![
                    BoxShadow::new(px(0.), px(0.), background_base()).spread_radius(px(2.)),
                    BoxShadow::new(px(0.), px(0.), accent_color()).spread_radius(px(4.)),
                ])
            })
            .hover(move |s| s.bg(fill.opacity(0.88)))
            .active(move |s| s.bg(fill.opacity(0.76)))
    } else {
        base.bg(content(0.04))
            .text_color(content(0.84))
            .border_color(content(0.1))
            .focus_visible(focus_ring)
            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
            .active(|s| s.bg(content(0.12)))
    }
}

impl ProjectsThreads {
    /// One sentence for what is going on, and one quieter for how much there is.
    fn headline(&self) -> (String, String) {
        let counts = self.page.counts;
        if self.filter == Filter::Archived {
            let archived = format!(
                "{} in {}",
                plural(counts.archived, "archived thread"),
                plural(counts.projects, "project")
            );
            return (archived, String::new());
        }
        let total = format!(
            "{} in {}",
            plural(counts.threads, "thread"),
            plural(counts.projects, "project")
        );
        if counts.running == 0 {
            return if counts.threads == 0 {
                ("No active threads".into(), String::new())
            } else {
                (total, String::new())
            };
        }
        let working = counts.running - self.page.waiting;
        let mut live = Vec::new();
        if self.page.waiting > 0 {
            live.push(format!("{} waiting for you", self.page.waiting));
        }
        if working > 0 {
            live.push(format!("{working} running"));
        }
        (live.join(", "), total)
    }

    fn title(&mut self, fit: Fit, cx: &mut Context<Self>) -> AnyElement {
        let current = self.snapshot.current_project.clone();
        let (lead, rest) = self.headline();
        let live = self.page.counts.running > 0 && self.filter != Filter::Archived;
        let waiting = self.page.waiting > 0;
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .debug_selector(|| "projects-title".into())
                            .text_size(px(24.))
                            .line_height(px(30.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(1.))
                            .child("Projects & threads"),
                    )
                    .child(
                        div()
                            .id("projects-count")
                            .debug_selector(|| "projects-count".into())
                            .role(Role::Status)
                            .aria_label(format!("{lead} {rest}"))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(dim())
                            .when(live, |d| {
                                d.child(live_dot(
                                    "projects-live",
                                    if waiting {
                                        state_ink(ThreadState::Waiting)
                                    } else {
                                        content(0.9)
                                    },
                                ))
                            })
                            .child(
                                div()
                                    .when(live, |d| {
                                        d.font_weight(FontWeight::MEDIUM).text_color(content(0.86))
                                    })
                                    .child(lead),
                            )
                            .when(!rest.is_empty(), |d| {
                                d.child(div().min_w_0().truncate().child(rest))
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        text_button("projects-open-project", "Open project", false)
                            .child(icon("folder-add", 15.).text_color(soft()))
                            .when(fit.columns != Columns::Minimal, |d| d.child("Open project"))
                            .when(fit.columns == Columns::Minimal, |d| {
                                d.tooltip(tip("Open project"))
                            })
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::OpenProject))),
                    )
                    .child(
                        text_button("projects-new-thread", "New thread", true)
                            .child(icon("plus", 14.).text_color(primary_action(true).1))
                            .child("New thread")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(Event::NewThread(current.clone()))
                            })),
                    ),
            )
            .into_any_element()
    }

    fn segment(&self, filter: Filter, measured: bool, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.filter == filter;
        let count = filter.count(self.page.counts);
        let ix = filter.index();
        let selector = filter.selector();
        let (slots, origin) = (self.segments.clone(), self.track.clone());
        let weak = cx.weak_entity();
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .role(Role::Tab)
            .aria_label(format!("{}, {count}", filter.label()))
            .aria_selected(selected)
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(Filter::EACH.len())
            .track_focus(&self.tabs[ix])
            .tab_index(0)
            .relative()
            .h(px(28.))
            .px(px(11.))
            .rounded(px(7.))
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(focus_ring)
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .text_size(px(12.5))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .text_color(if selected { content(1.) } else { dim() })
            .hover(|s| s.text_color(content(1.)))
            .when(selected && !measured, |d| d.bg(plate_fill()))
            .child(
                gpui::canvas(
                    move |bounds, window, _| {
                        let at = (
                            bounds.left().as_f32() - origin.get(),
                            bounds.size.width.as_f32(),
                        );
                        let was = slots.borrow_mut()[ix].replace(at);
                        if was.is_none_or(|was| {
                            (was.0 - at.0).abs() > 0.5 || (was.1 - at.1).abs() > 0.5
                        }) {
                            window.on_next_frame(move |_, cx| {
                                let _ = weak.update(cx, |_, cx| cx.notify());
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(filter.short())
            .when(count > 0, |d| {
                d.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(if selected { soft() } else { dim() })
                        .child(count.to_string()),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.set_filter(filter, cx)))
            .into_any_element()
    }

    fn filters(&mut self, now: Instant, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self
            .slide
            .as_ref()
            .is_some_and(|slide| now.saturating_duration_since(slide.start) >= motion::SLOW)
            || cx.reduce_motion()
        {
            self.slide = None;
        }
        if self.slide.is_some() {
            window.request_animation_frame();
        }
        let plate = self.plate(now);
        let origin = self.track.clone();
        div()
            .id("projects-filters")
            .debug_selector(|| "projects-filters".into())
            .role(Role::TabList)
            .aria_label("Filter threads")
            .relative()
            .flex_shrink_0()
            .p(px(3.))
            .rounded(px(10.))
            .border_1()
            .border_color(content(0.06))
            .bg(content(0.045))
            .flex()
            .items_center()
            .child(
                gpui::canvas(
                    move |bounds, _, _| origin.set(bounds.left().as_f32()),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .when_some(plate, |d, (left, width)| {
                d.child(
                    div()
                        .debug_selector(|| "projects-filter-plate".into())
                        .absolute()
                        .top(px(3.))
                        .left(px(left))
                        .w(px(width))
                        .h(px(28.))
                        .rounded(px(7.))
                        .bg(plate_fill())
                        .when(is_light(), |d| {
                            d.shadow(vec![
                                BoxShadow::new(px(0.), px(1.), black(0.12)).blur_radius(px(2.)),
                            ])
                        }),
                )
            })
            .children(Filter::EACH.map(|filter| self.segment(filter, plate.is_some(), cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let ix = this.filter.index();
                let next = match event.keystroke.key.as_str() {
                    "left" => ix.checked_sub(1).unwrap_or(Filter::EACH.len() - 1),
                    "right" => (ix + 1) % Filter::EACH.len(),
                    _ => return,
                };
                this.set_filter(Filter::EACH[next], cx);
                window.focus(&this.tabs[next], cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    fn search_field(&self, fit: Fit, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        div()
            .id("projects-search")
            .debug_selector(|| "projects-search".into())
            .h(px(36.))
            .flex_1()
            .min_w(px(220.))
            .when(fit.roomy, |d| d.max_w(px(320.)).ml_auto())
            .rounded(px(10.))
            .bg(content(0.045))
            .border_1()
            .border_color(if focused {
                composer_border(true)
            } else {
                content(0.06)
            })
            .when(!focused, |d| d.hover(|s| s.border_color(content(0.16))))
            .pl(px(11.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(icon("search-01", 14.).text_color(dim()))
            .child(div().flex_1().min_w_0().child(self.search.clone()))
            .when(self.query.is_empty() && !focused, |d| {
                d.child(crate::primitives::keycap("/", false))
            })
            .when(!self.query.is_empty(), |d| {
                d.child(
                    icon_button("projects-search-clear".into(), "cancel-01", 24.)
                        .aria_label("Clear search")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_search(cx);
                            this.focus_search(window, cx);
                        })),
                )
            })
            .into_any_element()
    }

    fn header(
        &mut self,
        fit: Fit,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scrolled = self.scroll.offset().y < px(-1.);
        div()
            .flex_shrink_0()
            .w_full()
            .border_b_1()
            .border_color(content(if scrolled { 0.08 } else { 0. }))
            .child(
                div()
                    .w_full()
                    .max_w(px(PAGE))
                    .mx_auto()
                    .px(px(fit.pad))
                    .pt(px(if fit.roomy { 26. } else { 18. }))
                    .pb(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(if fit.roomy { 20. } else { 14. }))
                    .child(self.title(fit, cx))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(10.))
                            .child(self.filters(now, window, cx))
                            .child(self.search_field(fit, window, cx)),
                    ),
            )
            .into_any_element()
    }

    fn state_mark(&self, row: &ThreadRow) -> AnyElement {
        let ink = state_ink(row.state);
        match row.state {
            ThreadState::Working => crate::session_mark::spinner(
                ("project-thread-spinner", row.id as usize),
                pulse::Rate::Half,
            )
            .into_any_element(),
            ThreadState::Waiting => icon("clock", 15.).text_color(ink).into_any_element(),
            ThreadState::Error => icon("alert-circle", 15.).text_color(ink).into_any_element(),
            ThreadState::Idle if row.archived => {
                let id = row.id;
                div()
                    .debug_selector(move || format!("project-thread-chip-archived-{id}"))
                    .child(icon("archive", 14.).text_color(dim()))
                    .into_any_element()
            }
            ThreadState::Idle => div()
                .size(px(7.))
                .rounded_full()
                .border_1()
                .border_color(content(0.34))
                .into_any_element(),
        }
    }

    fn work_item_chip(&self, item: &WorkItem, id: i64) -> AnyElement {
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
            .tab_index(0)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(focus_ring)
            .flex_shrink_0()
            .h(px(18.))
            .px(px(5.))
            .rounded(px(5.))
            .bg(content(0.07))
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(11.))
            .line_height(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(soft())
            .cursor_pointer()
            .hover(|s| s.bg(content(0.13)).text_color(content(1.)))
            .child(
                icon(
                    if is_pr {
                        "git-pull-request"
                    } else {
                        "circle-dot"
                    },
                    11.,
                )
                .text_color(soft()),
            )
            .child(label)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&url);
            })
            .into_any_element()
    }

    fn rename_row(&self, row: &ThreadRow, input: Entity<Input>, cx: &mut Context<Self>) -> Div {
        let id = row.id;
        div()
            .debug_selector(move || format!("project-thread-rename-{id}"))
            .h(px(ROW))
            .mx(px(BODY_PAD))
            .px(px(10.))
            .rounded(px(10.))
            .bg(content(0.06))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(lead(self.state_mark(row)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .key_context("SessionRename")
                    .on_action(
                        cx.listener(|this, _: &crate::shell::CancelRename, window, cx| {
                            this.finish_rename(false, window, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .h(px(32.))
                            .px(px(9.))
                            .rounded(px(8.))
                            .bg(content(0.06))
                            .border_1()
                            .border_color(composer_border(true))
                            .flex()
                            .items_center()
                            .child(input),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(dim())
                    .child("Enter to save, Esc to cancel"),
            )
    }

    /// `text` with what the search found in it highlighted.
    fn marked(&self, text: &str) -> StyledText {
        let marks = matches_in(text, &self.query).into_iter().map(|range| {
            (
                range,
                HighlightStyle {
                    background_color: Some(text_selection()),
                    ..Default::default()
                },
            )
        });
        StyledText::new(text.to_owned()).with_highlights(marks)
    }

    /// What the thread last said, led by its state when that needs a word.
    fn thread_line(&self, row: &ThreadRow) -> AnyElement {
        let id = row.id;
        let detail = row
            .detail
            .as_deref()
            .filter(|detail| !detail.trim().is_empty());
        let snippet = self.thread_snippet(row);
        let read =
            row.snippet.is_some() || self.snippets_attempted.get(&row.id) == Some(&row.updated_at);
        let (state, line) = match row.state {
            ThreadState::Error => (Some("Error"), detail.unwrap_or(snippet)),
            ThreadState::Waiting => (Some("Needs input"), detail.unwrap_or(snippet)),
            ThreadState::Working => (Some("Running"), snippet),
            ThreadState::Idle if snippet.is_empty() && read => (None, "No reply yet"),
            ThreadState::Idle => (None, snippet),
        };
        div()
            .debug_selector(move || format!("project-thread-snippet-{id}"))
            .h(px(18.))
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(7.))
            .text_size(px(12.5))
            .line_height(px(18.))
            .text_color(dim())
            .when_some(row.work_item.as_ref(), |d, item| {
                d.child(self.work_item_chip(item, id))
            })
            .when_some(state, |d, state| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .when(row.state != ThreadState::Working, |d| {
                            d.font_weight(FontWeight::MEDIUM)
                        })
                        .text_color(state_ink(row.state))
                        .child(state),
                )
            })
            .child(div().flex_1().min_w_0().truncate().child(self.marked(line)))
            .into_any_element()
    }

    fn thread_details(&self, row: &ThreadRow, columns: Columns) -> Vec<AnyElement> {
        let id = row.id;
        let model = if row.model.is_empty() {
            row.harness.clone()
        } else {
            row.model.clone()
        };
        let mut about = model.clone();
        if !row.model.is_empty() {
            about.push_str(&format!("\n{}", row.harness));
        }
        if let Some(effort) = &row.effort {
            about.push_str(&format!("\n{effort} effort"));
        }
        let cell = |kind: &str| {
            let selector = format!("project-thread-{kind}-{id}");
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(7.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(dim())
        };
        let mut cells = vec![
            cell("meta")
                .when(columns == Columns::Full, |d| d.w(px(208.)))
                .when(columns == Columns::Compact, |d| d.w(px(150.)))
                .child(provider_icon(&row.harness, 14.))
                .when(columns != Columns::Minimal, |d| {
                    d.child(div().min_w_0().truncate().text_color(soft()).child(model))
                })
                .when(columns == Columns::Full, |d| {
                    d.when_some(row.effort.clone(), |d, effort| {
                        d.child(div().flex_shrink_0().child(effort))
                    })
                })
                .tooltip(tip(about))
                .into_any_element(),
        ];
        if columns == Columns::Minimal {
            return cells;
        }
        let full = columns == Columns::Full;
        let place = div()
            .flex_shrink_0()
            .w(px(if full { 128. } else { 18. }))
            .flex()
            .items_center();
        let name = match (&row.branch, row.changed) {
            (Some(branch), _) => Some(branch_label(branch).to_owned()),
            (None, true) => Some("Changes".to_owned()),
            (None, false) => None,
        };
        let Some(name) = name else {
            cells.push(place.into_any_element());
            return cells;
        };
        let mut about = row.branch.clone().unwrap_or_default();
        for line in [
            row.changed.then(|| "Has changes".to_owned()),
            row.worktree
                .then(|| format!("Worktree at {}", project_path_label(&row.location))),
        ]
        .into_iter()
        .flatten()
        {
            if !about.is_empty() {
                about.push('\n');
            }
            about.push_str(&line);
        }
        let changed = row.changed;
        cells.push(
            place
                .child(
                    cell("branch")
                        .min_w_0()
                        .max_w_full()
                        .child(
                            div()
                                .relative()
                                .flex_shrink_0()
                                .child(
                                    icon(
                                        if row.worktree {
                                            "folder-tree"
                                        } else if row.branch.is_some() {
                                            "git-branch"
                                        } else {
                                            "git-compare"
                                        },
                                        13.,
                                    )
                                    .text_color(if changed {
                                        soft()
                                    } else {
                                        dim()
                                    }),
                                )
                                .when(changed, |d| {
                                    d.child(
                                        div()
                                            .debug_selector(move || {
                                                format!("project-thread-chip-changed-{id}")
                                            })
                                            .absolute()
                                            .top(px(-2.))
                                            .right(px(-3.))
                                            .size(px(5.))
                                            .rounded_full()
                                            .bg(content(0.9)),
                                    )
                                }),
                        )
                        .when(full, |d| d.child(div().min_w_0().truncate().child(name)))
                        .tooltip(tip(about)),
                )
                .into_any_element(),
        );
        cells
    }

    fn thread_row(
        &mut self,
        row: &ThreadRow,
        place: (usize, usize),
        columns: Columns,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(renaming) = self.renaming.as_ref().filter(|r| r.id == row.id) {
            let input = renaming.input.clone();
            return self.rename_row(row, input, cx).into_any_element();
        }
        let id = row.id;
        let slot = self.row_slot(id);
        let focus = self.row_focus(id, cx);
        let focused = focus.contains_focused(window, cx) && window.last_input_was_keyboard();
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
        let group: SharedString = format!("project-thread-row-{id}").into();
        let title = self.marked(&row.title);
        let (quick, quick_glyph, quick_label) = if row.archived {
            ("restore", "rotate-ccw", "Restore")
        } else {
            ("archive", "archive", "Archive")
        };
        let action_slot = slot.clone();
        let key_slot = slot.clone();
        let hidden = if focused { 1. } else { 0. };
        div()
            .id(SharedString::from(format!("project-thread-{id}")))
            .debug_selector(move || format!("project-thread-{id}"))
            .key_context("ProjectsThreadRow")
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(row.active)
            .aria_position_in_set(place.0 + 1)
            .aria_size_of_set(place.1)
            .track_focus(&focus)
            .tab_index(0)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(focus_ring)
            .cursor_pointer()
            .group(group.clone())
            .relative()
            .h(px(ROW))
            .flex_shrink_0()
            .mx(px(BODY_PAD))
            .px(px(9.))
            .rounded(px(10.))
            .when(row.active, |d| d.bg(content(0.06)))
            .hover(|s| s.bg(content(if row.active { 0.085 } else { 0.05 })))
            .active(|s| s.bg(content(0.1)))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(slot.probe())
            .child(lead(self.state_mark(row)).debug_selector(move || state_selector.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(
                                div()
                                    .debug_selector(move || format!("project-thread-title-{id}"))
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(14.))
                                    .line_height(px(20.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if row.archived { soft() } else { content(0.96) })
                                    .child(title),
                            )
                            .when(row.pinned, |d| d.child(icon("pin", 12.).text_color(dim()))),
                    )
                    .child(self.thread_line(row)),
            )
            .children(self.thread_details(row, columns))
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .w(px(62.))
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .when(row.updated_at > 0, |d| {
                        d.child(
                            div()
                                .debug_selector(move || format!("project-thread-time-{id}"))
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(dim())
                                .opacity(1. - hidden)
                                .group_hover(group.clone(), |s| s.opacity(0.))
                                .child(crate::artifacts::relative_time(row.updated_at)),
                        )
                    })
                    .child(
                        div()
                            .absolute()
                            .right_0()
                            .top_0()
                            .flex()
                            .gap(px(2.))
                            .child(
                                icon_button(
                                    format!("project-thread-{quick}-{id}"),
                                    quick_glyph,
                                    30.,
                                )
                                .aria_label(format!("{quick_label} {}", row.title))
                                .tooltip(tip(quick_label))
                                .opacity(hidden)
                                .focus(|s| s.opacity(1.))
                                .group_hover(group.clone(), |s| s.opacity(1.))
                                .on_click(cx.listener(
                                    move |_, _, _, cx| {
                                        cx.stop_propagation();
                                        cx.emit(Event::ThreadAction { id, action: quick });
                                    },
                                )),
                            )
                            .child(
                                icon_button(
                                    format!("project-thread-menu-{id}"),
                                    "more-horizontal",
                                    30.,
                                )
                                .aria_label(format!("Thread actions for {}", row.title))
                                .opacity(hidden)
                                .focus(|s| s.opacity(1.))
                                .group_hover(group, |s| s.opacity(1.))
                                .on_click(cx.listener(
                                    move |_, event: &gpui::ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        cx.emit(Event::ThreadMenu {
                                            id,
                                            anchor: ThreadMenuAnchor::Point(event.position()),
                                        });
                                    },
                                )),
                            ),
                    ),
            )
            .on_action(
                cx.listener(move |this, _: &RenameFocusedThread, window, cx| {
                    this.begin_rename(id, window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_action(cx.listener(move |_, _: &OpenFocusedThreadMenu, _, cx| {
                cx.emit(Event::ThreadMenu {
                    id,
                    anchor: ThreadMenuAnchor::Slot(action_slot.clone()),
                });
                cx.stop_propagation();
            }))
            .on_action(cx.listener(move |_, _: &DeleteFocusedThread, _, cx| {
                cx.emit(Event::DeleteThread(id));
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.to_ascii_lowercase().as_str() {
                    "f2" => this.begin_rename(id, window, cx),
                    "f10" | "contextmenu" => cx.emit(Event::ThreadMenu {
                        id,
                        anchor: ThreadMenuAnchor::Slot(key_slot.clone()),
                    }),
                    "delete" | "backspace" => cx.emit(Event::DeleteThread(id)),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, event: &gpui::MouseDownEvent, _, cx| {
                    cx.emit(Event::ThreadMenu {
                        id,
                        anchor: ThreadMenuAnchor::Point(event.position),
                    });
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Event::OpenThread(id))))
            .into_any_element()
    }

    fn section_header(
        &self,
        section: &Section,
        group: &ProjectGroup,
        open: f32,
        columns: Columns,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = group.path.clone();
        let label = group.label.clone();
        let collapsed = self.is_collapsed(&path);
        let count = section.rows.len();
        let current = self.snapshot.current_project == path;
        let hover: SharedString = format!("project-header-{path}").into();
        let selector = |kind: &str| {
            let selector = format!("project-{kind}-{path}");
            move || selector.clone()
        };
        let working = section.running - section.waiting;
        let overview = self.filter == Filter::All;
        let note = |kind: &str, ink: Hsla, text: String| {
            div()
                .debug_selector(selector(kind))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(ink)
                .child(text)
        };
        let toggle_path = path.clone();
        let new_path = path.clone();
        let menu_path = path.clone();
        let archived_path = path.clone();
        div()
            .group(hover.clone())
            .relative()
            .h(px(HEAD))
            .flex_shrink_0()
            .pl(px(14.))
            .pr(px(12.))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .id(SharedString::from(format!("project-toggle-{path}")))
                    .debug_selector(selector("toggle"))
                    .role(Role::Button)
                    .aria_label(format!("{label}, {}", plural(count, "thread")))
                    .aria_expanded(!collapsed)
                    .tab_index(0)
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus_visible(focus_ring)
                    .rounded(px(11.))
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .h(px(52.))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(project_tile(group, 40.).ml(px(3.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(16.))
                                            .line_height(px(21.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(content(if current { 1. } else { 0.94 }))
                                            .child(label.clone()),
                                    )
                                    .child(
                                        div()
                                            .debug_selector(selector("count"))
                                            .flex_shrink_0()
                                            .text_size(px(13.))
                                            .line_height(px(21.))
                                            .text_color(dim())
                                            .child(count.to_string()),
                                    )
                                    .child(
                                        icon("chevron-down", 12.)
                                            .text_color(dim())
                                            .with_transformation(gpui::Transformation::rotate(
                                                gpui::radians(
                                                    -std::f32::consts::FRAC_PI_2 * (1. - open),
                                                ),
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("project-path-{path}")))
                                    .debug_selector(selector("path"))
                                    .truncate()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(dim())
                                    .child(project_trail(&path, &label, home()))
                                    .tooltip(tip(project_path_label(&path))),
                            ),
                    )
                    .when(self.filter != Filter::Archived, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(14.))
                                .when(section.waiting > 0, |d| {
                                    d.child(
                                        note(
                                            "chip-waiting",
                                            state_ink(ThreadState::Waiting),
                                            format!("{} waiting", section.waiting),
                                        )
                                        .font_weight(FontWeight::MEDIUM),
                                    )
                                })
                                .when(working > 0, |d| {
                                    d.child(note(
                                        "chip-running",
                                        content(0.86),
                                        format!("{working} running"),
                                    ))
                                })
                                .when(section.changed > 0 && columns != Columns::Minimal, |d| {
                                    d.child(note(
                                        "chip-changed",
                                        dim(),
                                        format!("{} changed", section.changed),
                                    ))
                                }),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_project(&toggle_path, cx);
                    })),
            )
            .when(overview && section.archived > 0, |d| {
                d.child(
                    icon_button(format!("project-chip-archived-{path}"), "archive", 32.)
                        .aria_label(format!("View {} archived in {label}", section.archived))
                        .tooltip(tip(format!("{} archived", section.archived)))
                        .opacity(0.72)
                        .focus(|s| s.opacity(1.))
                        .group_hover(hover.clone(), |s| s.opacity(1.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_archived(&archived_path, cx);
                        })),
                )
            })
            .child(
                icon_button(format!("project-new-{path}"), "plus", 32.)
                    .aria_label(format!("New thread in {label}"))
                    .tooltip(tip("New thread"))
                    .opacity(0.72)
                    .focus(|s| s.opacity(1.))
                    .group_hover(hover.clone(), |s| s.opacity(1.))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(Event::NewThread(new_path.clone()));
                    })),
            )
            .child(
                icon_button(format!("project-menu-{path}"), "more-horizontal", 32.)
                    .aria_label(format!("Project actions for {label}"))
                    .opacity(0.72)
                    .focus(|s| s.opacity(1.))
                    .group_hover(hover, |s| s.opacity(1.))
                    .on_click(cx.listener(move |_, event: &gpui::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        cx.emit(Event::ProjectMenu {
                            path: menu_path.clone(),
                            at: event.position(),
                        });
                    })),
            )
            .into_any_element()
    }

    /// Draws one project at `top`, building only the rows near the viewport.
    #[allow(clippy::too_many_arguments)]
    fn section(
        &mut self,
        section: &Section,
        top: f32,
        view: Range<f32>,
        columns: Columns,
        built: &mut HashSet<i64>,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (f32, AnyElement) {
        let snapshot = self.snapshot.clone();
        let group = &snapshot.projects[section.group];
        let path = group.path.clone();
        let target = self.body_height(section);
        let collapsed = self.is_collapsed(&path);
        let mut body = target;
        let mut moving = false;
        if let Some(resize) = self.resizing.get(&path) {
            let t = progress(resize.start, motion::OVERLAY, now);
            if t < 1. && !cx.reduce_motion() {
                body = resize.from + (target - resize.from) * t;
                moving = true;
                window.request_animation_frame();
            } else {
                self.resizing.remove(&path);
            }
        }
        self.placed.insert(path.clone(), Placed { top, body });
        let hides = section.rows.len() > section.preview.len();
        let more = if hides { MORE } else { 0. };
        // A folding section keeps the rows it is about to hide until it lands.
        let rows = if moving && section.rows.len() as f32 * ROW > body {
            let fits = ((body - more - BODY_PAD) / ROW).ceil().max(0.) as usize;
            &section.rows[..fits.max(self.shown(section).len()).min(section.rows.len())]
        } else {
            self.shown(section)
        };
        let list_top = top + BORDER + HEAD;
        let window_rows = near_viewport(rows.len(), list_top - view.start, view.end - view.start);
        let mut children = Vec::with_capacity(window_rows.len());
        if body > 0. {
            for ix in window_rows.clone() {
                let row = &group.threads[rows[ix]];
                built.insert(row.id);
                children.push(self.thread_row(row, (ix, rows.len()), columns, window, cx));
            }
        }
        let open = if moving && (collapsed || self.shown(section).len() == rows.len()) {
            let full = (self.shown(section).len() as f32 * ROW + more + BODY_PAD).max(1.);
            (body / full).min(1.)
        } else if collapsed {
            0.
        } else {
            1.
        };
        let expanded = self.expanded.contains(&path);
        let left = section.rows.len() - section.preview.len();
        let more_path = path.clone();
        let more_selector = format!("project-more-{path}");
        let ink = project_ink(group);
        let wash = if is_light() { 0.1 } else { 0.09 };
        let current = snapshot.current_project == path;
        let card_selector = format!("project-card-{path}");
        let element = div()
            .id(SharedString::from(card_selector.clone()))
            .debug_selector(move || card_selector.clone())
            .role(Role::Group)
            .aria_label(group.label.clone())
            .relative()
            .w_full()
            .h(px(HEAD + 2. * BORDER + body))
            .flex_shrink_0()
            .rounded(px(16.))
            .border_1()
            .border_color(content(if current { 0.13 } else { 0.075 }))
            .bg(card_fill())
            .shadow(card_shadow())
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(px(HEAD + body.min(48.)))
                    .rounded(px(15.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(ink.opacity(wash), 0.),
                        linear_color_stop(ink.opacity(0.), 1.),
                    )),
            )
            .child(self.section_header(section, group, open, columns, cx))
            .when(body > 0., |d| {
                d.child(
                    div()
                        .relative()
                        .h(px((body - more).max(0.)))
                        .overflow_hidden()
                        .opacity(0.35 + 0.65 * open)
                        .flex()
                        .flex_col()
                        .child(div().flex_shrink_0().h(px(window_rows.start as f32 * ROW)))
                        .children(children),
                )
                .when(hides, |d| {
                    d.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .w_full()
                            .h(px(MORE.min(body)))
                            .overflow_hidden()
                            .px(px(BODY_PAD))
                            .child(
                                div()
                                    .id(SharedString::from(more_selector.clone()))
                                    .debug_selector(move || more_selector.clone())
                                    .role(Role::Button)
                                    .aria_expanded(expanded)
                                    .aria_label(if expanded {
                                        format!("Show fewer threads in {}", group.label)
                                    } else {
                                        format!("Show {left} more threads in {}", group.label)
                                    })
                                    .tab_index(0)
                                    .border_1()
                                    .border_color(gpui::transparent_black())
                                    .focus_visible(focus_ring)
                                    .cursor_pointer()
                                    .h(px(32.))
                                    // Under the titles, past the state marks.
                                    .pl(px(41.))
                                    .rounded(px(9.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(12.5))
                                    .line_height(px(16.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(dim())
                                    .hover(|s| s.bg(content(0.05)).text_color(content(0.95)))
                                    .active(|s| s.bg(content(0.1)))
                                    .child(if expanded {
                                        "Show less".to_owned()
                                    } else {
                                        format!("Show {left} more")
                                    })
                                    .child(
                                        icon(
                                            if expanded {
                                                "chevron-up"
                                            } else {
                                                "chevron-down"
                                            },
                                            11.,
                                        )
                                        .text_color(dim()),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_more(&more_path, cx);
                                    })),
                            ),
                    )
                })
            })
            .into_any_element();
        (HEAD + 2. * BORDER + body, element)
    }

    /// A project without active threads: its name and the way to start one.
    fn quiet_project(
        &self,
        group: &ProjectGroup,
        boxed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = group.path.clone();
        let label = group.label.clone();
        // Every thread of a quiet project is archived.
        let archived = group.threads.len();
        let hover: SharedString = format!("project-quiet-{path}").into();
        let card = format!("project-empty-{path}");
        let start = format!("project-empty-new-{path}");
        let view = format!("project-empty-view-archived-{path}");
        let start_path = path.clone();
        let new_path = path.clone();
        let menu_path = path.clone();
        let archived_path = path.clone();
        div()
            .debug_selector(move || card.clone())
            .group(hover.clone())
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(if boxed { 64. } else { 52. }))
            .rounded(px(if boxed { 14. } else { 11. }))
            .when(boxed, |d| {
                d.border_1()
                    .border_color(content(0.075))
                    .bg(card_fill())
                    .shadow(card_shadow())
            })
            .pr(px(if boxed { 10. } else { 4. }))
            .flex()
            .items_center()
            .hover(|s| s.bg(content(if boxed { 0.06 } else { 0.05 })))
            // The whole tile starts a thread; its other controls sit above.
            .child(
                div()
                    .id(SharedString::from(start.clone()))
                    .debug_selector(move || start.clone())
                    .role(Role::Button)
                    .aria_label(format!("New thread in {label}"))
                    .tab_index(0)
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .rounded(px(if boxed { 13. } else { 11. }))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus_visible(focus_ring)
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(Event::NewThread(start_path.clone()));
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(if boxed { 13. } else { 8. }))
                    .flex()
                    .items_center()
                    .gap(px(11.))
                    .child(project_tile(group, 34.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .items_start()
                            .child(
                                div()
                                    .id(SharedString::from(format!("project-path-{path}")))
                                    .max_w_full()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .line_height(px(19.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(content(0.92))
                                    .child(label.clone())
                                    .tooltip(tip(project_path_label(&path))),
                            )
                            .child(if archived > 0 {
                                div()
                                    .id(SharedString::from(view.clone()))
                                    .debug_selector(move || view.clone())
                                    .role(Role::Button)
                                    .aria_label(format!("View {archived} archived in {label}"))
                                    .tab_index(0)
                                    .focus_visible(|s| s.text_color(content(1.)).underline())
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .line_height(px(17.))
                                    .text_color(dim())
                                    .hover(|s| s.text_color(content(1.)).underline())
                                    .child(format!("{archived} archived"))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.show_archived(&archived_path, cx);
                                    }))
                                    .into_any_element()
                            } else {
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(17.))
                                    .text_color(dim())
                                    .child("No threads yet")
                                    .into_any_element()
                            }),
                    ),
            )
            .child(
                icon_button(format!("project-menu-{path}"), "more-horizontal", 30.)
                    .aria_label(format!("Project actions for {label}"))
                    .opacity(0.)
                    .focus(|s| s.opacity(1.))
                    .group_hover(hover.clone(), |s| s.opacity(1.))
                    .on_click(cx.listener(move |_, event: &gpui::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        cx.emit(Event::ProjectMenu {
                            path: menu_path.clone(),
                            at: event.position(),
                        });
                    })),
            )
            .child(
                icon_button(format!("project-new-{path}"), "plus", 30.)
                    .aria_label(format!("New thread in {label}"))
                    // The tile is the same action, already in the tab order.
                    .tab_stop(false)
                    .opacity(0.6)
                    .group_hover(hover, |s| s.opacity(1.))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(Event::NewThread(new_path.clone()));
                    })),
            )
            .into_any_element()
    }

    fn quiet_projects(&self, fit: Fit, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self.snapshot.clone();
        let page = self.page.clone();
        let alone = page.sections.is_empty();
        let columns = if fit.aside { 1 } else { fit.tiles };
        let heading = div()
            .pb(px(if fit.aside { 8. } else { 12. }))
            .when(fit.aside, |d| d.pl(px(8.)).pt(px(8.)))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(13.))
            .line_height(px(18.))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(soft())
                    .child(if alone {
                        "Pick a project to start a thread"
                    } else {
                        "No active threads"
                    }),
            )
            .when(!alone, |d| {
                d.child(div().text_color(dim()).child(page.quiet.len().to_string()))
            });
        div()
            .debug_selector(|| "projects-quiet".into())
            .flex_shrink_0()
            .when(fit.aside, |d| d.w(px(ASIDE)))
            .when(!fit.aside, |d| d.w_full())
            .child(heading)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(if fit.aside { 2. } else { 10. }))
                    .children(page.quiet.chunks(columns).map(|line| {
                        div()
                            .w_full()
                            .flex()
                            .gap(px(10.))
                            .children(line.iter().map(|ix| {
                                div().flex_1().min_w_0().flex().child(self.quiet_project(
                                    &snapshot.projects[*ix],
                                    !fit.aside,
                                    cx,
                                ))
                            }))
                            // Short last lines keep the grid's columns.
                            .children((line.len()..columns).map(|_| div().flex_1().min_w_0()))
                    })),
            )
            .into_any_element()
    }

    fn skeleton(&self, fit: Fit) -> AnyElement {
        use crate::primitives::skeleton;
        div()
            .debug_selector(|| "projects-skeleton".into())
            .w_full()
            .max_w(px(PAGE))
            .mx_auto()
            .px(px(fit.pad))
            .py(px(PAGE_TOP))
            .flex()
            .flex_col()
            .gap(px(GAP))
            .children((0..2usize).map(|card| {
                div()
                    .w_full()
                    .rounded(px(16.))
                    .border_1()
                    .border_color(content(0.075))
                    .bg(card_fill())
                    .px(px(18.))
                    .pb(px(BODY_PAD))
                    .child(
                        div()
                            .h(px(HEAD))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(skeleton(("projects-skeleton-tile", card), 40., 40.))
                            .child(skeleton(("projects-skeleton-name", card), 150., 14.)),
                    )
                    .children((0..3usize).map(|row| {
                        let ix = card * 3 + row;
                        div()
                            .h(px(ROW))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(8.))
                            .pl(px(4.))
                            .child(skeleton(
                                ("projects-skeleton-title", ix),
                                300. - 50. * row as f32,
                                12.,
                            ))
                            .child(skeleton(("projects-skeleton-line", ix), 190., 10.))
                    }))
            }))
            .into_any_element()
    }

    /// The whole page with nothing in it: why, and the one way out.
    fn empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let (glyph, title, message, action) = if self.snapshot.projects.is_empty() {
            (
                "folder-add",
                "No projects yet",
                "Open a folder to start your first thread.".to_owned(),
                "Open project",
            )
        } else if !self.query.is_empty() {
            let place = if self.filter == Filter::All {
                String::new()
            } else {
                format!(" in {}", self.filter.short())
            };
            (
                "search-01",
                "No matches",
                format!("Nothing matches \u{201c}{}\u{201d}{place}.", self.query),
                if self.filter == Filter::All {
                    "Clear search"
                } else {
                    "Clear filters"
                },
            )
        } else {
            let (glyph, title, message) = match self.filter {
                Filter::Running | Filter::All => (
                    "circle-dashed",
                    "Nothing running",
                    "Threads show up here while they work or wait for you.",
                ),
                Filter::Changed => (
                    "git-compare",
                    "No changes",
                    "Threads with a worktree or uncommitted work show up here.",
                ),
                Filter::Archived => (
                    "archive",
                    "No archived threads",
                    "Threads you archive wait here until you restore or delete them.",
                ),
            };
            (glyph, title, message.to_owned(), "Show all threads")
        };
        let first_run = self.snapshot.projects.is_empty();
        div()
            .debug_selector(|| "projects-empty".into())
            .w_full()
            .px(px(24.))
            .pt(px(96.))
            .pb(px(48.))
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .child(icon(glyph, 28.).text_color(content(0.4)))
            .child(
                div()
                    .mt(px(16.))
                    .text_size(px(17.))
                    .line_height(px(23.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.95))
                    .child(title),
            )
            .child(
                div()
                    .mt(px(4.))
                    .max_w(px(360.))
                    .text_size(px(13.))
                    .line_height(px(19.))
                    .text_color(dim())
                    .child(message),
            )
            .child(
                div().mt(px(18.)).child(
                    text_button("projects-empty-action", action, first_run)
                        .child(action)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if first_run {
                                cx.emit(Event::OpenProject);
                            } else {
                                this.clear_filters(cx);
                            }
                        })),
                ),
            )
            .into_any_element()
    }

    fn sections(
        &mut self,
        fit: Fit,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = self.page.clone();
        let start = -self.scroll.offset().y.as_f32();
        let height = match self.scroll.bounds().size.height.as_f32() {
            height if height > 0. => height,
            _ => window.viewport_size().height.as_f32(),
        };
        let mut top = PAGE_TOP;
        let mut built = HashSet::new();
        let mut cards = Vec::with_capacity(page.sections.len());
        for section in &page.sections {
            let (size, card) = self.section(
                section,
                top,
                start..start + height,
                fit.columns,
                &mut built,
                now,
                window,
                cx,
            );
            top += size + GAP;
            cards.push(card);
        }
        #[cfg(test)]
        {
            self.built_rows = built.len();
        }
        // Scrolled away, the focused row stops existing: the page takes its
        // place, and the arrows resume from where it was.
        if let Some(id) = self.focused_row(window).filter(|id| !built.contains(id)) {
            self.cursor = Some(id);
            let focus = self.focus.clone();
            window.on_next_frame(move |window, cx| window.focus(&focus, cx));
        }
        if self.snippets_pending.is_empty() {
            let unread = built
                .iter()
                .any(|id| !self.snippets_attempted.contains_key(id));
            if unread {
                let ids: Vec<i64> = built.into_iter().collect();
                self.queue_snippets(&ids, cx);
            }
        }
        let main = div()
            .debug_selector(|| "projects-grid".into())
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .children(cards);
        let quiet = (!page.quiet.is_empty()).then(|| self.quiet_projects(fit, cx));
        div()
            .w_full()
            .max_w(px(PAGE))
            .mx_auto()
            .px(px(fit.pad))
            .pt(px(PAGE_TOP))
            .pb(px(36.))
            .flex()
            .map(|d| {
                if fit.aside {
                    d.items_start().gap(px(GAP + 8.))
                } else {
                    d.flex_col().gap(px(28.))
                }
            })
            .when(!page.sections.is_empty(), |d| d.child(main))
            .children(quiet)
            .into_any_element()
    }
}

fn plate_fill() -> Hsla {
    if is_light() { white(1.) } else { content(0.12) }
}

/// The column of state marks every row starts with.
fn lead(mark: AnyElement) -> Div {
    div()
        .w(px(20.))
        .h(px(20.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(mark)
}

/// A dot that breathes while something is alive, still under reduced motion.
fn live_dot(id: &'static str, ink: Hsla) -> pulse::Looping {
    pulse::looping(
        id,
        Duration::from_millis(1_800),
        pulse::Rate::Half,
        move |phase| {
            let breath = 0.5 + 0.5 * (phase * std::f32::consts::TAU).cos();
            div()
                .size(px(7.))
                .flex_shrink_0()
                .rounded_full()
                .bg(ink.opacity(0.45 + 0.55 * breath))
        },
    )
}

impl Focusable for ProjectsThreads {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ProjectsThreads {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let width = match self.width.get() {
            width if width > 0. => width,
            _ => window.viewport_size().width.as_f32(),
        };
        let aside = !self.page.quiet.is_empty() && !self.page.sections.is_empty();
        let fit = Fit::of(width, aside);
        let header = self.header(fit, now, window, cx);
        let body: AnyElement = if !self.snapshot.loaded {
            self.skeleton(fit)
        } else if self.page.sections.is_empty() && self.page.quiet.is_empty() {
            self.empty_state(cx)
        } else {
            self.sections(fit, now, window, cx)
        };
        let body = if self.turn == 0 || cx.reduce_motion() {
            body
        } else {
            div()
                .relative()
                .child(body)
                .with_animation(
                    ("projects-turn", self.turn),
                    Animation::new(motion::SLOW).with_easing(motion::ease_out),
                    |page, t| page.opacity(t).top(px(8. * (1. - t))),
                )
                .into_any_element()
        };
        let (measured, weak) = (self.width.clone(), cx.weak_entity());
        div()
            .id("projects-view")
            .debug_selector(|| "projects-view".into())
            .key_context("ProjectsThreads")
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &FocusProjectsSearch, window, cx| {
                this.focus_search(window, cx);
            }))
            // Escape undoes the search and the filter before it leaves the page.
            .on_action(cx.listener(|this, _: &crate::shell::DismissMenu, _, cx| {
                if this.query.is_empty() && this.filter == Filter::All {
                    cx.propagate();
                } else {
                    this.clear_filters(cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &crate::input::Down, window, cx| {
                let search = this.search.read(cx).focus_handle(cx);
                if search.is_focused(window) && this.navigate("down", window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                // Several layouts type "/" with Shift.
                let slash = keystroke.key == "/" || keystroke.key_char.as_deref() == Some("/");
                let mut modifiers = keystroke.modifiers;
                modifiers.shift &= !slash;
                if this.renaming.is_some() || modifiers.modified() {
                    return;
                }
                let key = if slash { "/" } else { keystroke.key.as_str() };
                let used = match key {
                    "/" if !this.search.read(cx).focus_handle(cx).is_focused(window) => {
                        this.focus_search(window, cx);
                        true
                    }
                    key => this.navigate(key, window, cx),
                };
                if used {
                    cx.stop_propagation();
                }
            }))
            .child(
                gpui::canvas(
                    move |bounds, window, _| {
                        let now = bounds.size.width.as_f32();
                        let was = measured.replace(now);
                        if Fit::of(was, aside) != Fit::of(now, aside) {
                            window.on_next_frame(move |_, cx| {
                                let _ = weak.update(cx, |_, cx| cx.notify());
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(header)
            .child(
                div()
                    .id("projects-scroll")
                    .debug_selector(|| "projects-scroll".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, Bounds, TestAppContext, VisualTestContext, size};
    use native_code_core::store::Store;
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
        // The page measures itself while painting and relays out next frame.
        visual.update(|window, cx| window.simulate_next_frame(cx));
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

    fn group(path: &str, label: &str, threads: Vec<ThreadRow>) -> ProjectGroup {
        ProjectGroup {
            path: path.into(),
            label: label.into(),
            appearance: ProjectAppearance::default(),
            threads,
        }
    }

    fn many(first: i64, count: i64) -> Vec<ThreadRow> {
        (first..first + count)
            .map(|id| thread(id, &format!("Thread {id}"), false, ThreadState::Idle, false))
            .collect()
    }

    fn show(
        view: &Entity<ProjectsThreads>,
        visual: &mut VisualTestContext,
        projects: Vec<ProjectGroup>,
    ) {
        view.update(visual, |view, cx| {
            view.set_snapshot(
                Snapshot {
                    projects,
                    current_project: String::new(),
                    collapsed: HashSet::new(),
                    loaded: true,
                },
                cx,
            )
        });
        settle(visual);
    }

    fn bounds(visual: &mut VisualTestContext, selector: String) -> Option<Bounds<Pixels>> {
        // `debug_bounds` wants a static name; tests are short-lived.
        visual.debug_bounds(Box::leak(selector.into_boxed_str()))
    }

    fn click(visual: &mut VisualTestContext, selector: &str) {
        let target = bounds(visual, selector.into()).unwrap_or_else(|| panic!("no {selector}"));
        visual.simulate_click(target.center(), Default::default());
        settle(visual);
    }

    #[test]
    fn trails_name_where_a_project_lives_without_repeating_its_name() {
        let home = "C:/Users/ada";
        let trail = |path: &str, label: &str| project_trail(path, label, home);
        assert_eq!(
            trail("\\\\?\\C:\\Users\\Ada\\Code\\atlas", "atlas"),
            "~ › Code"
        );
        assert_eq!(
            trail("C:\\Users\\ada\\Code\\atlas", "Atlas API"),
            "~ › Code › atlas"
        );
        assert_eq!(trail("C:\\Users\\ada", "ada"), "~");
        assert_eq!(trail("C:\\Users\\adam\\x", "x"), "C: › Users › adam");
        assert_eq!(trail("/work/atlas", "atlas"), "/work");
        assert_eq!(trail("/", "/"), "/");
        assert_eq!(trail("D:\\a\\b\\c\\e", "e"), "D: › a › b › c");
        assert_eq!(trail("D:\\a\\b\\c\\d\\e\\f", "f"), "D: › … › d › e");
        assert_eq!(trail("remote://box/srv/app", "app"), "box/srv/app");
        assert_eq!(project_trail("/work/atlas", "atlas", ""), "/work");
    }

    #[test]
    fn generated_branches_read_as_worktrees_and_named_ones_stay() {
        assert_eq!(branch_label("nc/native-42-1798457037247"), "Worktree");
        assert_eq!(branch_label("nc-native-42-1798457037247"), "Worktree");
        assert_eq!(branch_label("nc/native-search"), "nc/native-search");
        assert_eq!(branch_label("feat/search"), "feat/search");
    }

    #[test]
    fn matches_merge_and_survive_unicode() {
        assert_eq!(matches_in("Fix search bar", "search fix"), [0..3, 4..10]);
        assert_eq!(matches_in("aaaa", "aa aaa"), vec![0..4]);
        assert_eq!(matches_in("Menú 🥐 café", "café"), vec![11..16]);
        // `İ` grows when lowercased: no ranges rather than wrong ones.
        assert!(matches_in("İstanbul", "stan").is_empty());
        assert!(matches_in("Anything", "").is_empty());
    }

    #[test]
    fn previews_keep_live_threads_and_never_hide_a_couple() {
        let mut threads = many(0, 20);
        let rows: Vec<usize> = (0..20).collect();
        assert_eq!(preview(&rows, &threads), (0..6).collect::<Vec<_>>());
        threads[15].state = ThreadState::Waiting;
        threads[18].pinned = true;
        assert_eq!(
            preview(&rows, &threads),
            vec![0, 1, 2, 3, 4, 5, 15, 18],
            "a thread that waits or is pinned stays in sight"
        );
        assert_eq!(preview(&rows[..8], &threads).len(), 8);
        assert_eq!(preview(&rows[..9], &threads).len(), 6);
    }

    #[test]
    fn only_rows_near_the_viewport_are_built() {
        assert_eq!(near_viewport(1000, 100., 580.), 0..15);
        assert_eq!(near_viewport(1000, -5800., 580.), 94..116);
        assert_eq!(near_viewport(10, -5800., 580.), 10..10);
        assert_eq!(near_viewport(10, 5800., 580.), 0..0);
        assert_eq!(near_viewport(0, 0., 580.), 0..0);
    }

    /// The page places rows arithmetically; every card and row it draws must
    /// really be there, at every width, without touching its neighbours.
    #[gpui::test]
    fn sections_line_up_and_quiet_projects_never_open_holes(cx: &mut TestAppContext) {
        let (view, mut visual) = open(cx);
        let visual = &mut visual;
        let mut long = many(1, 12);
        long[0].title = "A title that goes on and on ".repeat(12);
        long[0].branch = Some("feature/a-branch-name-longer-than-its-column-can-hold".into());
        long[0].model = "A model whose name does not fit in the column either".into();
        long[1].state = ThreadState::Waiting;
        long[2].state = ThreadState::Error;
        long[2].detail = Some("Connection refused ".repeat(20));
        show(
            &view,
            visual,
            vec![
                group("/work/quiet", "Quiet", Vec::new()),
                group("/work/long", "Long", long),
                group("/work/<odd> & name", "<Odd> & «name»", many(20, 2)),
                group(
                    "/work/old",
                    "Old",
                    vec![thread(30, "Done", true, ThreadState::Idle, false)],
                ),
                group("/work/c", "C", Vec::new()),
                group("/work/d", "D", Vec::new()),
                group("/work/e", "E", Vec::new()),
            ],
        );
        for (width, beside) in [(520., false), (860., false), (1200., true), (1700., true)] {
            visual.simulate_resize(size(px(width), px(1400.)));
            settle(visual);
            settle(visual);
            let page = visual.debug_bounds("projects-scroll").unwrap();
            let first = visual.debug_bounds("project-card-/work/long").unwrap();
            let second = visual
                .debug_bounds("project-card-/work/<odd> & name")
                .unwrap();
            let quiet = visual.debug_bounds("projects-quiet").unwrap();
            assert_eq!(first.left(), second.left(), "at {width}");
            assert_eq!(first.right(), second.right(), "at {width}");
            assert_eq!(second.top() - first.bottom(), px(GAP), "at {width}");
            for part in [first, second, quiet] {
                assert!(part.left() >= page.left() && part.right() <= page.right());
            }
            if beside {
                assert!(quiet.left() >= first.right(), "beside at {width}");
                assert_eq!(quiet.top(), first.top());
            } else {
                assert!(quiet.top() >= second.bottom(), "below at {width}");
            }
            let tiles = ["quiet", "old", "c", "d", "e"].map(|name| {
                bounds(visual, format!("project-empty-/work/{name}")).expect("a quiet project")
            });
            for tile in &tiles {
                assert_eq!(tile.size.height, tiles[0].size.height);
                // Columns land on whole pixels, so widths differ by rounding.
                let slack = (tile.size.width - tiles[0].size.width).abs();
                assert!(slack <= px(1.), "one tile width at {width}");
            }
            view.read_with(visual, |view, _| {
                let placed = view.placed["/work/long"];
                assert_eq!(first.top() - page.top(), px(placed.top), "at {width}");
                assert_eq!(first.size.height, px(placed.body + HEAD + 2. * BORDER));
            });
            for id in 1..=3 {
                let row = bounds(visual, format!("project-thread-{id}")).unwrap();
                let at = |visual: &mut VisualTestContext, part: &str| {
                    bounds(visual, format!("project-thread-{part}-{id}")).unwrap()
                };
                let title = at(visual, "title");
                let line = at(visual, "snippet");
                let meta = at(visual, "meta");
                let menu = at(visual, "menu");
                assert_eq!(row.size.height, px(ROW));
                assert_eq!(
                    row.top() - first.top(),
                    px(BORDER + HEAD + (id - 1) as f32 * ROW)
                );
                assert!(title.bottom() <= line.top() && line.bottom() <= row.bottom());
                assert!(
                    title.right() <= meta.left(),
                    "title over details at {width}"
                );
                assert!(line.right() <= meta.left(), "line over details at {width}");
                assert!(meta.right() <= menu.left() && menu.right() <= row.right());
                if id == 1 {
                    assert!(
                        title.size.width > px(180.),
                        "no room for a title at {width}"
                    );
                }
            }
        }
    }

    #[gpui::test]
    fn long_projects_fold_unfold_and_build_only_what_shows(cx: &mut TestAppContext) {
        let (view, mut visual) = open(cx);
        let visual = &mut visual;
        show(
            &view,
            visual,
            vec![
                group("/work/big", "Big", many(1, 600)),
                group("/work/next", "Next", many(1001, 2)),
            ],
        );
        assert!(visual.debug_bounds("project-thread-6").is_some());
        assert!(visual.debug_bounds("project-thread-7").is_none());
        assert!(visual.debug_bounds("project-thread-1001").is_some());

        click(visual, "project-more-/work/big");
        let built = view.read_with(visual, |view, _| view.built_rows);
        assert!((7..40).contains(&built), "{built} rows built out of 602");
        assert!(visual.debug_bounds("project-thread-600").is_none());

        // The far end of the list exists once it is scrolled to.
        view.update(visual, |view, cx| {
            view.scroll.set_offset(point(px(0.), px(-1e6)));
            cx.notify();
        });
        settle(visual);
        settle(visual);
        let last = visual.debug_bounds("project-thread-600").unwrap();
        let page = visual.debug_bounds("projects-scroll").unwrap();
        assert!(last.top() > page.top() && last.bottom() < page.bottom());
        assert!(visual.debug_bounds("project-thread-1").is_none());
        assert!(view.read_with(visual, |view, _| view.built_rows) < 40);

        // Folding brings back the start of the project.
        click(visual, "project-more-/work/big");
        settle(visual);
        let first = visual.debug_bounds("project-thread-1").unwrap();
        assert!(first.top() >= page.top());
        assert!(visual.debug_bounds("project-thread-600").is_none());
        assert!(visual.debug_bounds("project-thread-1001").is_some());
    }

    #[gpui::test]
    fn collapsing_closes_the_gap_and_search_looks_inside(cx: &mut TestAppContext) {
        let (view, mut visual) = open(cx);
        let visual = &mut visual;
        show(
            &view,
            visual,
            vec![
                group("/work/a", "Alpha", many(1, 3)),
                group("/work/b", "Beta", many(10, 3)),
            ],
        );
        let before = visual.debug_bounds("project-card-/work/b").unwrap();
        click(visual, "project-toggle-/work/a");
        let card = visual.debug_bounds("project-card-/work/a").unwrap();
        let after = visual.debug_bounds("project-card-/work/b").unwrap();
        assert_eq!(card.size.height, px(HEAD + 2. * BORDER));
        assert_eq!(after.top() - card.bottom(), px(GAP));
        assert_eq!(before.top() - after.top(), px(3. * ROW + BODY_PAD));
        assert!(visual.debug_bounds("project-thread-1").is_none());

        view.update(visual, |view, cx| view.set_query_for_test("thread 2", cx));
        settle(visual);
        assert!(
            visual.debug_bounds("project-thread-2").is_some(),
            "a match inside a collapsed project shows"
        );
        view.update(visual, |view, cx| view.clear_search(cx));
        settle(visual);
        assert!(visual.debug_bounds("project-thread-2").is_none());
    }

    #[gpui::test]
    fn the_keyboard_reaches_search_filters_and_every_thread(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::input::bind(cx);
            bind(cx);
        });
        let (view, mut visual) = open(cx);
        let visual = &mut visual;
        show(
            &view,
            visual,
            vec![
                group("/work/a", "Alpha", many(1, 40)),
                group("/work/b", "Beta", many(101, 3)),
            ],
        );
        click(visual, "project-more-/work/a");
        visual.update(|window, cx| {
            let focus = view.focus_handle(cx);
            window.focus(&focus, cx);
        });
        let press = |visual: &mut VisualTestContext, key: &str| {
            visual.simulate_keystrokes(key);
            settle(visual);
            settle(visual);
        };
        let focused = |visual: &mut VisualTestContext| {
            visual.update(|window, cx| view.read(cx).focused_row(window))
        };
        let searching = |visual: &mut VisualTestContext| {
            visual.update(|window, cx| {
                let search = view.read(cx).search.read(cx).focus_handle(cx);
                search.is_focused(window)
            })
        };
        press(visual, "/");
        assert!(searching(visual));
        visual.update(|window, cx| {
            let focus = view.focus_handle(cx);
            window.focus(&focus, cx);
        });
        visual.simulate_event(KeyDownEvent {
            keystroke: gpui::Keystroke {
                modifiers: gpui::Modifiers::shift(),
                key: "7".into(),
                key_char: Some("/".into()),
            },
            is_held: false,
            prefer_character_input: false,
        });
        settle(visual);
        assert!(
            searching(visual),
            "layouts that type it with Shift work too"
        );
        press(visual, "down");
        assert_eq!(focused(visual), Some(1));
        assert!(view.read_with(visual, |view, _| view.query.is_empty()));
        press(visual, "up");
        assert!(searching(visual), "above the first thread is the search");
        press(visual, "down");
        for id in 2..=40 {
            press(visual, "down");
            assert_eq!(focused(visual), Some(id));
            let row = bounds(visual, format!("project-thread-{id}")).unwrap();
            let page = visual.debug_bounds("projects-scroll").unwrap();
            assert!(row.top() >= page.top() && row.bottom() <= page.bottom());
        }
        press(visual, "down");
        assert_eq!(focused(visual), Some(101), "the arrows cross projects");
        press(visual, "home");
        assert_eq!(focused(visual), Some(1));
        press(visual, "end");
        assert_eq!(focused(visual), Some(103));

        // Scrolling the focused row away keeps the arrows where they were.
        view.update(visual, |view, cx| {
            view.scroll_to_top();
            cx.notify();
        });
        settle(visual);
        visual.update(|window, cx| window.simulate_next_frame(cx));
        settle(visual);
        assert_eq!(focused(visual), None);
        press(visual, "up");
        assert_eq!(focused(visual), Some(102));

        visual.simulate_keystrokes("secondary-f");
        assert!(searching(visual));
        visual.update(|window, cx| {
            let tab = view.read(cx).tabs[0].clone();
            window.focus(&tab, cx);
        });
        press(visual, "left");
        assert_eq!(
            view.read_with(visual, |view, _| view.filter),
            Filter::Archived
        );
        press(visual, "right");
        assert_eq!(view.read_with(visual, |view, _| view.filter), Filter::All);
    }

    #[gpui::test]
    fn rows_archive_and_restore_in_place(cx: &mut TestAppContext) {
        let (view, mut visual) = open(cx);
        let actions = Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let _sub = cx.update(|cx| {
            view.update(cx, |_, cx| {
                cx.subscribe_self(move |_, event: &Event, _| match event {
                    Event::ThreadAction { id, action } => seen.borrow_mut().push((*id, *action)),
                    Event::OpenThread(_) => panic!("an action opened its thread"),
                    _ => {}
                })
            })
        });
        let visual = &mut visual;
        show(
            &view,
            visual,
            vec![group(
                "/work/a",
                "Alpha",
                vec![
                    thread(1, "Now", false, ThreadState::Idle, false),
                    thread(2, "Then", true, ThreadState::Idle, false),
                ],
            )],
        );
        click(visual, "project-thread-archive-1");
        // The project's own archived control opens Archived.
        click(visual, "project-chip-archived-/work/a");
        assert_eq!(
            view.read_with(visual, |view, _| view.filter),
            Filter::Archived
        );
        click(visual, "project-thread-restore-2");
        assert_eq!(*actions.borrow(), [(1, "archive"), (2, "restore")]);
    }
}
