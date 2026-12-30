//! Application destinations share one navigation and focus boundary.
use super::*;
use crate::{artifacts, automations, email, inbox, todos};

pub(super) use crate::workspace::AppView;

impl Shell {
    pub(super) fn app_view_open(&self) -> bool {
        self.active_app_view.is_some()
    }

    pub(crate) fn app_view_label(&self) -> Option<&'static str> {
        self.active_app_view.map(|view| match view {
            AppView::NeedsYou => "Needs you",
            AppView::Inbox => "Inbox",
            AppView::Todos => "To-dos",
            AppView::Artifacts => "Artifacts",
            AppView::Automations => "Automations",
            AppView::Email => "Email",
            AppView::Marketplace => "Marketplace",
            AppView::Projects => "Projects & threads",
        })
    }

    pub(super) fn app_title_tab(
        &self,
        view: AppView,
        width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let active = self.active_app_view == Some(view);
        let close = active || width >= TAB_CLOSE_MIN_WIDTH;
        div()
            .id(SharedString::from(format!(
                "app-title-tab-{}",
                view.label()
            )))
            .debug_selector(move || format!("app-title-tab-{}", view.label()))
            .group("app-title-tab")
            .role(Role::Tab)
            .aria_label(view.label())
            .aria_selected(active)
            .cursor_pointer()
            .w(px(width))
            .h(px(TITLE_BAR_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .relative()
            .child(
                title_tab_plate(active, false)
                    .text_color(content(if active { 1. } else { 0.5 }))
                    .w_full()
                    .min_w_0()
                    .when(close && width >= TAB_CLOSE_MIN_WIDTH, |d| d.pr_7())
                    .when(width < NARROW_TAB, |d| {
                        d.px(px(((width - TAB_TILE.w) / 2.).max(0.)))
                    })
                    .gap(px(TAB_TILE_GAP))
                    .group_hover("app-title-tab", |s| {
                        s.text_color(content(1.)).bg(title_tab_fill(active, true))
                    })
                    .child(mark_tile(
                        &TAB_TILE,
                        Face::Neutral,
                        icon(view.icon(), 14.).text_color(crate::tab_tile::tile_ink()),
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(TITLE_TAB_TEXT_SIZE))
                            .child(view.label()),
                    ),
            )
            .when(close, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!(
                            "close-app-tab-{}",
                            view.label()
                        )))
                        .debug_selector(move || format!("close-app-tab-{}", view.label()))
                        .role(Role::Button)
                        .aria_label(format!("Close {}", view.label()))
                        .absolute()
                        .right_1()
                        .top(px(10.))
                        .size(px(20.))
                        .rounded_sm()
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(0.)
                        .group_hover("app-title-tab", |s| s.opacity(1.))
                        .hover(|s| s.bg(content(0.1)))
                        .child(icon("close", 12.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_title_tabs(&[TitleTab::App(view)], None, window, cx);
                        })),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event, _, cx| {
                    this.start_tab_drag(TitleTab::App(view), event, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(
                        MenuTarget::AppTab(view),
                        Anchor::Point(event.position),
                        window,
                        cx,
                    )
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_title_tabs(&[TitleTab::App(view)], None, window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if std::mem::take(&mut this.skip_tab_click) {
                    return;
                }
                this.open_title_tab(&TitleTab::App(view), window, cx);
            }))
    }
    /// Reads how many open To-dos the store holds for the sidebar's row.
    pub(super) fn load_todo_count(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let work = cx
            .background_executor()
            .spawn(async move { locked(&store)?.todo_open_count() });
        cx.spawn(async move |this, cx| {
            let Ok(count) = work.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.todo_count != Some(count) {
                    this.todo_count = Some(count);
                    this.notify_sidebar(cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn todo_sessions(&self) -> HashMap<i64, String> {
        self.session_summaries
            .iter()
            .map(|(id, summary)| (*id, summary.title.clone()))
            .collect()
    }

    /// Re-reads the open To-dos view with fresh context and data.
    pub(super) fn refresh_todos_view(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = &self.todos {
            let sessions = self.todo_sessions();
            let cwd = self.workspace.project.clone();
            let projects = self.workspace.projects.clone();
            let appearances = self.workspace.project_appearance.clone();
            view.update(cx, |view, cx| {
                view.set_context(cwd, projects, appearances, sessions, cx);
                view.refresh(cx);
            });
        }
    }

    /// Called after agents, Bots or the view itself change To-dos so both the
    /// board and the sidebar counter update without a reload.
    pub(crate) fn todos_changed(&mut self, cx: &mut Context<Self>) {
        self.load_todo_count(cx);
        self.refresh_todos_view(cx);
    }

    /// Test-visible snapshot of the open board and its sidebar counter.
    #[cfg(test)]
    pub(crate) fn todos_for_test(
        &self,
        cx: &App,
    ) -> (Vec<native_code_core::todos::Todo>, Option<usize>) {
        (
            self.todos
                .as_ref()
                .map(|view| view.read(cx).items().to_vec())
                .unwrap_or_default(),
            self.todo_count,
        )
    }

    pub(super) fn leave_app_views(&mut self, cx: &mut Context<Self>) {
        if self.active_app_view == Some(AppView::Todos)
            && let Some(view) = &self.todos
        {
            view.update(cx, |view, cx| view.flush(cx));
        }
        if self.active_app_view == Some(AppView::Artifacts)
            && let Some(page) = &self.artifacts_page
        {
            page.update(cx, |page, cx| page.hide(cx));
        }
        self.active_app_view = None;
        self.invalidate_chrome(cx);
    }

    pub(super) fn close_app_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_app_views(cx);
        if self.workspace.active.is_none() {
            let previous = self
                .workspace
                .project_focus
                .get(&self.workspace.project)
                .copied()
                .filter(|id| self.workspace.tab_of(*id).is_some());
            if let Some(id) = previous {
                self.activate_session(id, window, cx);
            }
        }
        self.ensure_project_session(window, cx);
        self.update_chat_visibility(cx);
        self.sync_right_panel(cx);
        self.focus_active(window, cx);
        if let Some(tab) = self.active_title_tab(cx) {
            self.remember_title_tab(tab);
        }
        self.persist(cx);
        cx.notify();
    }

    pub(super) fn prepare_app_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_app_search(cx);
        self.close_preview(cx);
        self.close_menu(cx);
        if self.settings.is_some() {
            self.close_settings(window, cx);
        }
        if let Some(bots) = self.bots.clone() {
            bots.update(cx, |bots, cx| bots.close(cx));
        }
        self.navigation_revision += 1;
        self.review_focused = false;
        self.pending_composer_focus = None;
    }

    pub(super) fn show_app_view(
        &mut self,
        view: AppView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_app_view != Some(view) {
            self.leave_app_views(cx);
        }
        self.active_app_view = Some(view);
        if !self.workspace.classic_layout {
            self.remember_title_tab(TitleTab::App(view));
            self.reveal_active_tab(cx);
        }
        self.update_chat_visibility(cx);
        self.sync_right_panel(cx);
        self.invalidate_chrome(cx);
        self.focus_app_view(window, cx);
        self.persist(cx);
        cx.notify();
    }

    pub(super) fn app_view_body(&self) -> Option<AnyElement> {
        match self.active_app_view? {
            AppView::Todos => self.todos.clone().map(IntoElement::into_any_element),
            AppView::NeedsYou => self
                .needs_you
                .view
                .clone()
                .map(IntoElement::into_any_element),
            AppView::Inbox => self.inbox.clone().map(IntoElement::into_any_element),
            AppView::Email => self.email.clone().map(IntoElement::into_any_element),
            AppView::Artifacts => self
                .artifacts_page
                .clone()
                .map(IntoElement::into_any_element),
            AppView::Automations => self.automations.clone().map(IntoElement::into_any_element),
            AppView::Marketplace => self.marketplace.clone().map(|view| {
                view.cached(gpui::StyleRefinement::default().size_full())
                    .into_any_element()
            }),
            AppView::Projects => self
                .projects_view
                .clone()
                .map(IntoElement::into_any_element),
        }
    }

    pub(super) fn focus_app_view(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let focus = match self.active_app_view {
            Some(AppView::Todos) => self.todos.as_ref().map(|view| view.focus_handle(cx)),
            Some(AppView::NeedsYou) => self
                .needs_you
                .view
                .as_ref()
                .map(|view| view.focus_handle(cx)),
            Some(AppView::Inbox) => self.inbox.as_ref().map(|view| view.focus_handle(cx)),
            Some(AppView::Email) => self.email.as_ref().map(|view| view.focus_handle(cx)),
            Some(AppView::Artifacts) => self
                .artifacts_page
                .as_ref()
                .map(|view| view.focus_handle(cx)),
            Some(AppView::Automations) => {
                self.automations.as_ref().map(|view| view.focus_handle(cx))
            }
            Some(AppView::Marketplace) => {
                self.marketplace.as_ref().map(|view| view.focus_handle(cx))
            }
            Some(AppView::Projects) => self
                .projects_view
                .as_ref()
                .map(|view| view.focus_handle(cx)),
            None => return false,
        };
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        true
    }

    /// Reads the whole library size for the sidebar's Artifacts row.
    pub(super) fn load_artifact_count(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let work = cx
            .background_executor()
            .spawn(async move { locked(&store)?.artifact_total_count() });
        cx.spawn(async move |this, cx| {
            let Ok(count) = work.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.artifact_count != Some(count) {
                    this.artifact_count = Some(count);
                    this.notify_sidebar(cx);
                }
            });
        })
        .detach();
    }

    /// Open the full-page Artifacts destination, scoped to the active thread's
    /// project, so the library is reachable from any conversation or the hub.
    pub(super) fn open_artifacts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prepare_app_view(window, cx);
        let session = self
            .workspace
            .active
            .map(|id| self.workspace.session_for_pane(id))
            .unwrap_or(0);
        let project = self.workspace.project.clone();
        if self.artifacts_page.is_none() {
            let view = cx.new(|cx| {
                artifacts::Artifacts::new(self.store.clone(), session, project.clone(), cx)
            });
            self.app_view_events.push(cx.subscribe_in(
                &view,
                window,
                |this, _, _: &artifacts::viewer::Close, window, cx| {
                    this.close_app_view(window, cx);
                },
            ));
            self.app_view_events.push(cx.subscribe_in(
                &view,
                window,
                |this, _, _: &artifacts::viewer::Changed, _, cx| {
                    this.load_artifact_count(cx);
                },
            ));
            self.artifacts_page = Some(view);
        }
        if let Some(page) = &self.artifacts_page {
            page.update(cx, |page, cx| {
                page.set_context(session, project, cx);
                page.open_page(window, cx);
            });
        }
        self.show_app_view(AppView::Artifacts, window, cx);
    }

    pub(crate) fn open_todos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prepare_app_view(window, cx);
        if self.todos.is_none() {
            let view = cx.new(|cx| todos::Todos::new(self.store.clone(), cx));
            self.app_view_events.push(cx.subscribe_in(
                &view,
                window,
                |this, _, event: &todos::Event, window, cx| match event {
                    todos::Event::Close => this.close_app_view(window, cx),
                    todos::Event::Changed => this.load_todo_count(cx),
                    todos::Event::OpenThread(id) => {
                        let id = *id;
                        if !this.session_summaries.contains_key(&id) {
                            let summary = crate::runtime::read_store(&this.store)
                                .lock()
                                .ok()
                                .and_then(|store| {
                                    store
                                        .sessions()
                                        .ok()?
                                        .into_iter()
                                        .find(|summary| summary.id == id)
                                });
                            if let Some(summary) = summary {
                                this.add(summary, cx);
                            }
                        }
                        if this.session_summaries.contains_key(&id) {
                            this.open(id, window, cx);
                        } else {
                            this.error = Some("Linked thread is no longer available.".into());
                            cx.notify();
                        }
                    }
                    todos::Event::StartThread { todo, worktree } => {
                        this.work_on_todo(todo.as_ref().clone(), *worktree, window, cx)
                    }
                },
            ));
            self.app_view_events
                .push(cx.observe(&view, |this, view, cx| {
                    if let Some(count) = view.read(cx).count()
                        && this.todo_count != Some(count)
                    {
                        this.todo_count = Some(count);
                        this.notify_sidebar(cx);
                    }
                }));
            self.todos = Some(view);
        }
        self.refresh_todos_view(cx);
        self.show_app_view(AppView::Todos, window, cx);
    }

    /// Open the full-page Projects & threads destination, creating it on
    /// first use and refreshing its snapshot from the current workspace.
    pub(crate) fn open_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prepare_app_view(window, cx);
        if self.projects_view.is_none() {
            let view =
                cx.new(|cx| crate::projects_threads::ProjectsThreads::new(self.store.clone(), cx));
            self.app_view_events.push(cx.subscribe_in(
                &view,
                window,
                |this, _, event: &crate::projects_threads::Event, window, cx| match event {
                    crate::projects_threads::Event::OpenThread(id) => this.open(*id, window, cx),
                    crate::projects_threads::Event::NewThread(path) => {
                        let context = if path.is_empty() {
                            new_thread::NewThreadContext::Default
                        } else {
                            new_thread::NewThreadContext::Project(path.clone())
                        };
                        this.request_new_thread(context, window, cx);
                    }
                    crate::projects_threads::Event::ProjectMenu { path, at } => {
                        this.open_menu(
                            MenuTarget::Project {
                                path: path.clone(),
                                rail: false,
                            },
                            Anchor::Point(*at),
                            window,
                            cx,
                        );
                    }
                    crate::projects_threads::Event::ProjectCollapsed { path, collapsed } => {
                        if *collapsed {
                            this.workspace
                                .sidebar_collapsed_projects
                                .insert(path.clone());
                        } else {
                            this.workspace.sidebar_collapsed_projects.remove(path);
                        }
                        this.persist(cx);
                        this.notify_sidebar(cx);
                        this.tabs_frame.update(cx, |_, cx| cx.notify());
                        this.refresh_projects_view(cx);
                        cx.notify();
                    }
                    crate::projects_threads::Event::OpenProject => this.open_project(cx),
                    crate::projects_threads::Event::ThreadMenu { id, anchor } => {
                        let anchor = match anchor {
                            crate::projects_threads::ThreadMenuAnchor::Point(at) => {
                                Anchor::Point(*at)
                            }
                            crate::projects_threads::ThreadMenuAnchor::Slot(slot) => {
                                Anchor::Slot(slot.clone())
                            }
                        };
                        this.open_menu(MenuTarget::ProjectThread(*id), anchor, window, cx);
                    }
                    crate::projects_threads::Event::ThreadAction { id, action } => {
                        this.run_project_thread_menu(*id, action, window, cx);
                    }
                    crate::projects_threads::Event::RenameThread { id, title } => {
                        this.rename_session(*id, title.clone(), cx);
                    }
                    crate::projects_threads::Event::DeleteThread(id) => {
                        this.confirm_delete_session(*id, window, cx);
                    }
                },
            ));
            self.projects_view = Some(view);
        }
        self.refresh_projects_view(cx);
        self.show_app_view(AppView::Projects, window, cx);
    }

    /// Push a fresh Projects & threads snapshot while that view is active.
    pub(super) fn refresh_projects_view(&mut self, cx: &mut Context<Self>) {
        if self.active_app_view != Some(AppView::Projects) {
            return;
        }
        let Some(view) = self.projects_view.clone() else {
            return;
        };
        let snapshot = self.projects_snapshot(cx);
        view.update(cx, |view, cx| view.set_snapshot(snapshot, cx));
    }

    fn projects_snapshot(&self, cx: &App) -> crate::projects_threads::Snapshot {
        use crate::projects_threads::{ProjectGroup, Snapshot, ThreadRow, ThreadState};
        let mut projects = Vec::new();
        for path in self.unified_project_order() {
            let mut threads = Vec::new();
            for id in self.project_thread_ids(&path, cx) {
                let metadata = self.session_metadata(id, cx);
                let summary = metadata.summary;
                let live = self.sessions.get(&id).map(|view| view.read(cx));
                let saved = self.session_details.get(&id);
                let settled_error = live
                    .filter(|session| session.bot_history_ready())
                    .and_then(|session| session.error_line(cx));
                // A turn stays busy while it waits for an answer, and waiting
                // is what the user can act on.
                let state = if metadata.needs_approval() {
                    ThreadState::Waiting
                } else if metadata.busy {
                    ThreadState::Working
                } else if settled_error.is_some() {
                    ThreadState::Error
                } else {
                    ThreadState::Idle
                };
                let detail = match state {
                    ThreadState::Error => settled_error,
                    ThreadState::Waiting => Some("Waiting for your approval".to_owned()),
                    _ => None,
                };
                let model_id = live
                    .and_then(|session| session.bot_model())
                    .or_else(|| saved.and_then(|details| details.model.clone()));
                let model = live
                    .map(|session| session.bot_model_label().to_string())
                    .filter(|model| !model.trim().is_empty())
                    .unwrap_or_else(|| {
                        crate::pickers::cached_model_name_for(
                            &summary.provider,
                            model_id.as_deref(),
                        )
                        .to_string()
                    });
                let worktree_path = saved.and_then(|details| {
                    (!details.worktree_removed)
                        .then(|| details.worktree_cwd.clone())
                        .flatten()
                });
                let worktree = worktree_path.is_some();
                let branch = live
                    .and_then(|session| session.branch_name())
                    .map(str::to_owned)
                    .or_else(|| saved.and_then(|details| details.branch.clone()))
                    .or_else(|| {
                        worktree_path.as_deref().and_then(|path| {
                            std::path::Path::new(path)
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                        })
                    });
                let changed =
                    worktree || live.is_some_and(|session| session.has_uncommitted_changes());
                let effort = live
                    .and_then(|session| session.bot_effort_label())
                    .map(|label| label.to_string())
                    .or_else(|| {
                        saved
                            .and_then(|details| details.effort.as_deref())
                            .map(|value| crate::conversation::effort_name(value).to_string())
                    })
                    .filter(|label| !label.is_empty() && label != "Default");
                let location = worktree_path.clone().unwrap_or_else(|| summary.cwd.clone());
                threads.push(ThreadRow {
                    id,
                    title: metadata.display_title(),
                    state,
                    detail,
                    model,
                    effort,
                    harness: summary.provider.clone(),
                    branch,
                    worktree,
                    location,
                    updated_at: summary.updated_at,
                    snippet: live.and_then(|session| session.bot_snippet(cx)),
                    archived: summary.archived,
                    pinned: summary.pinned,
                    changed,
                    active: self.workspace.active == Some(id),
                    work_item: summary.work_item.clone(),
                });
            }
            projects.push(ProjectGroup {
                label: self.project_label(&path),
                appearance: self.appearance(&path),
                path,
                threads,
            });
        }
        Snapshot {
            projects,
            current_project: self.workspace.project.clone(),
            collapsed: self.workspace.sidebar_collapsed_projects.clone(),
            loaded: true,
        }
    }

    /// Context menu for a thread row in Projects & threads. Every entry maps
    /// to a real session action; archived rows offer restore instead of archive.
    pub(super) fn project_thread_menu_items(&self, id: i64, cx: &App) -> Vec<MenuItem> {
        let Some(summary) = self.session_summaries.get(&id) else {
            return Vec::new();
        };
        let metadata = self.session_metadata(id, cx);
        let running = metadata.busy || metadata.needs_approval();
        let archived = metadata.summary.archived;
        let mut items: Vec<MenuItem> = vec![
            MenuAction::new("open", "Open thread")
                .icon("message-square")
                .into(),
            MenuAction::new("open-window", "Open in window")
                .icon("app-window")
                .disabled(!self.thread_popup_allowed(id, cx))
                .into(),
            MenuItem::Separator,
            MenuAction::new("rename", "Rename…")
                .icon("pencil-edit-02")
                .shortcut("F2")
                .into(),
        ];
        if running {
            items.push(MenuAction::new("stop", "Stop").icon("square").into());
        }
        items.push(
            MenuAction::new("copy-id", "Copy session ID")
                .icon("response-copy")
                .into(),
        );
        items.push(
            MenuAction::new("copy-path", "Copy working folder")
                .icon("folder-open")
                .into(),
        );
        if let Some(item) = &summary.work_item {
            items.push(
                MenuAction::new(
                    "copy-link",
                    if item.kind == "pr" {
                        "Copy PR link"
                    } else {
                        "Copy issue link"
                    },
                )
                .icon("share")
                .into(),
            );
        }
        items.push(MenuItem::Separator);
        if archived {
            items.push(
                MenuAction::new("restore", "Restore")
                    .icon("rotate-ccw")
                    .into(),
            );
        } else {
            items.push(MenuAction::new("archive", "Archive").icon("archive").into());
        }
        items.push(
            MenuAction::new("delete", "Delete…")
                .icon("trash")
                .danger()
                .into(),
        );
        items
    }

    pub(super) fn run_project_thread_menu(
        &mut self,
        id: i64,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.session_summaries.contains_key(&id) {
            return;
        }
        match action {
            "open" => self.open(id, window, cx),
            "open-window" => {
                if !self.open_thread_popup(id, true, cx) {
                    self.open(id, window, cx);
                }
            }
            "rename" => {
                if let Some(view) = self.projects_view.clone() {
                    view.update(cx, |view, cx| view.begin_rename(id, window, cx));
                } else {
                    self.start_rename(session_groups::RenameTarget::Session(id), window, cx);
                }
            }
            "stop" => {
                if let Some(view) = self.ensure_session(id, cx) {
                    view.update(cx, |view, cx| view.stop_app_session(cx));
                    self.invalidate_chrome(cx);
                    cx.notify();
                }
            }
            "copy-id" => {
                let text = crate::runtime::read_store(&self.store)
                    .lock()
                    .and_then(|store| store.persisted_session_id(id))
                    .ok()
                    .or_else(|| {
                        self.session_summaries
                            .get(&id)
                            .and_then(|summary| summary.provider_id.clone())
                    })
                    .unwrap_or_else(|| id.to_string());
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            "copy-path" => {
                let path = self.session_working_copy(id, cx).to_owned();
                cx.write_to_clipboard(ClipboardItem::new_string(path));
            }
            "copy-link" => {
                if let Some(url) = self
                    .session_summaries
                    .get(&id)
                    .and_then(|summary| summary.work_item.as_ref())
                    .map(|item| item.url.clone())
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(url));
                }
            }
            "restore" => self.set_archived(id, false, cx),
            "archive" => {
                if self.thread_has_active_work(id, cx) {
                    self.confirm_archive_session(id, window, cx);
                } else {
                    self.set_archived(id, true, cx);
                }
            }
            "delete" => self.confirm_delete_session(id, window, cx),
            _ => {}
        }
    }

    /// Whether archiving this thread would interrupt work or hide a worktree:
    /// a running or waiting turn, an active worktree, or uncommitted changes.
    fn thread_has_active_work(&self, id: i64, cx: &App) -> bool {
        let Some(summary) = self.session_summaries.get(&id) else {
            return false;
        };
        let metadata = self.session_metadata(id, cx);
        if metadata.busy || metadata.needs_approval() {
            return true;
        }
        if self
            .session_details
            .get(&id)
            .is_some_and(|details| !details.worktree_removed && details.worktree_cwd.is_some())
        {
            return true;
        }
        if self
            .session_worktrees
            .get(&id)
            .and_then(|path| path.as_deref())
            .is_some_and(|path| path != summary.cwd)
        {
            return true;
        }
        self.sessions
            .get(&id)
            .is_some_and(|view| view.read(cx).has_uncommitted_changes())
    }

    pub(super) fn confirm_archive_session(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self.session_metadata(id, cx).display_title();
        let prompt = window.prompt(
            gpui::PromptLevel::Warning,
            &format!("Archive “{title}”?"),
            Some(
                "This thread is still active, has a worktree or has uncommitted changes. Archiving stops it and moves it to Archived; you can restore it later.",
            ),
            &["Archive", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if prompt.await != Ok(0) {
                return;
            }
            let _ = this.update(cx, |this, cx| this.set_archived(id, true, cx));
        })
        .detach();
    }

    /// Open the full-page Marketplace catalog (apps, skills and templates),
    /// creating it on first use.
    pub(crate) fn open_marketplace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prepare_app_view(window, cx);
        let cwd = self.workspace.project.clone();
        let data_dir = self.settings_data_dir.get().cloned().or_else(|| {
            crate::runtime::read_store(&self.store)
                .lock()
                .ok()
                .and_then(|store| store.data_dir().map(std::path::Path::to_path_buf))
        });
        let library_root =
            data_dir.map(|dir| native_code_core::skills::library::root_for_data(&dir));
        let disabled = self.workspace.preferences.disabled_skill_paths.clone();
        let created = self.marketplace.is_none();
        if created {
            let view = cx.new(crate::marketplace::Marketplace::new);
            view.update(cx, |view, cx| {
                view.set_context(cwd.clone(), library_root.clone(), disabled.clone(), cx);
            });
            self.app_view_events.push(cx.subscribe_in(
                &view,
                window,
                |this, _, event: &crate::marketplace::MarketplaceEvent, window, cx| match event {
                    crate::marketplace::MarketplaceEvent::OpenSettings(section) => {
                        this.open_settings(*section, window, cx)
                    }
                    crate::marketplace::MarketplaceEvent::OpenAutomations => {
                        this.open_automations(window, cx)
                    }
                    crate::marketplace::MarketplaceEvent::UseAutomationTemplate(id) => {
                        this.automation_state.open_template = Some(id.clone());
                        this.open_automations(window, cx);
                    }
                    crate::marketplace::MarketplaceEvent::SetSkillEnabled { path, enabled } => {
                        let path = path.clone();
                        let enabled = *enabled;
                        let disabled = &mut this.workspace.preferences.disabled_skill_paths;
                        disabled.retain(|entry| entry != &path);
                        if !enabled {
                            disabled.push(path);
                        }
                        this.apply_preferences(cx);
                        this.persist(cx);
                        this.invalidate_chrome(cx);
                        cx.notify();
                    }
                },
            ));
            self.marketplace = Some(view);
        } else if let Some(view) = &self.marketplace {
            view.update(cx, |view, cx| {
                view.set_context(cwd, library_root, disabled, cx);
                view.refresh(cx);
            });
        }
        self.show_app_view(AppView::Marketplace, window, cx);
    }

    pub(super) fn open_inbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prepare_app_view(window, cx);
        self.ensure_background_inbox(window, cx);
        if let Some(inbox) = &self.inbox {
            inbox.update(cx, |inbox, cx| inbox.refresh(cx));
        }
        self.show_app_view(AppView::Inbox, window, cx);
    }

    pub(super) fn open_email(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prepare_app_view(window, cx);
        self.ensure_email(window, cx);
        if let Some(email) = &self.email {
            email.update(cx, |email, cx| email.refresh(cx));
        }
        self.show_app_view(AppView::Email, window, cx);
    }

    /// Creates the Email view on first use; it reads the shared service.
    pub(super) fn ensure_email(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.email.is_none() {
            let view = cx.new(email::Email::new);
            self.app_view_events.push(cx.subscribe_in(
                &view,
                window,
                |this, _, event: &email::Event, window, cx| match event {
                    email::Event::Close => this.close_app_view(window, cx),
                    email::Event::OpenSettings => {
                        this.open_settings(crate::settings::Section::Email, window, cx)
                    }
                },
            ));
            self.email = Some(view);
        }
    }

    pub(super) fn ensure_background_inbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inbox.is_none() {
            let projects = self.workspace.projects.iter().map(Into::into).collect();
            let cwd = self.workspace.project.clone().into();
            let view = cx.new(|cx| inbox::Inbox::new(self.store.clone(), projects, cwd, cx));
            self.app_view_events.push(cx.subscribe_in(
                &view,
                window,
                |this, _, event: &inbox::Event, window, cx| match event {
                    inbox::Event::Close => this.close_app_view(window, cx),
                    inbox::Event::OpenSession(id) => this.open(*id, window, cx),
                    inbox::Event::StartSession { item, prompt } => {
                        this.start_inbox_session(item.as_ref().clone(), prompt.clone(), cx);
                    }
                    inbox::Event::ItemsChanged(items) => {
                        this.inbox_automation_events(items.clone(), cx)
                    }
                },
            ));
            self.app_view_events
                .push(cx.observe(&view, |this, inbox, cx| {
                    if let Some(automations) = &this.automations {
                        let connections = inbox
                            .read(cx)
                            .connection_statuses()
                            .into_iter()
                            .map(|(provider, (connected, _))| (provider, connected))
                            .collect();
                        automations
                            .update(cx, |view, cx| view.set_trigger_connections(connections, cx));
                    }
                    this.invalidate_chrome(cx);
                    this.sync_settings(cx);
                    cx.notify();
                }));
            self.inbox = Some(view);
        }
        if let Some(inbox) = &self.inbox {
            let projects = self.workspace.projects.iter().map(Into::into).collect();
            let cwd = self.workspace.project.clone().into();
            inbox.update(cx, |inbox, cx| {
                inbox.set_appearances(self.workspace.project_appearance.clone(), cx);
                inbox.set_context(projects, cwd, cx);
            });
        }
    }

    pub(super) fn open_automations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(service) = self.automation_state.service.clone() else {
            self.automation_state.open_requested = Some(self.navigation_revision);
            self.initialize_automations(cx);
            return;
        };
        self.prepare_app_view(window, cx);
        if self.automations.is_none() {
            let cwd = self.workspace.project.clone();
            let projects = self.workspace.projects.clone();
            let view = cx.new(|cx| automations::Automations::new(service, cwd, projects, cx));
            view.update(cx, |view, cx| view.set_database(self.store.clone(), cx));
            self.app_view_events.push(cx.subscribe_in(
                &view,
                window,
                |this, _, event: &automations::Event, window, cx| match event {
                    automations::Event::Close => this.close_app_view(window, cx),
                    automations::Event::Launch(run) => {
                        this.launch_automation(run.as_ref().clone(), true, cx)
                    }
                    automations::Event::OpenSession(id) => {
                        let native = locked(&this.store)
                            .ok()
                            .and_then(|store| store.resolve_existing_session_id(id));
                        if let Some(id) = native {
                            this.open(id, window, cx);
                        }
                    }
                },
            ));
            self.automations = Some(view);
        }
        let selected = self.automation_state.open_selected.take();
        let template = self.automation_state.open_template.take();
        if let Some(view) = &self.automations {
            let cwd = self.workspace.project.clone();
            let projects = self.workspace.projects.clone();
            view.update(cx, |view, cx| {
                view.set_appearances(self.workspace.project_appearance.clone(), cx);
                let connections = self
                    .inbox
                    .as_ref()
                    .map(|inbox| inbox.read(cx).connection_statuses())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(provider, (connected, _))| (provider, connected))
                    .collect();
                view.set_trigger_connections(connections, cx);
                view.set_context(cwd, projects, cx);
                view.refresh(cx);
                if let Some(id) = template {
                    view.use_template(&id, cx);
                } else if let Some(id) = selected {
                    view.open_automation(id, cx);
                }
            });
        }
        self.show_app_view(AppView::Automations, window, cx);
    }

    /// Opens the Automations view on one automation, from a Bot chat card.
    pub(crate) fn open_automation_view(&mut self, id: String, cx: &mut Context<Self>) {
        if id.trim().is_empty() {
            return;
        }
        self.automation_state.open_selected = Some(id);
        let Some(handle) = self.window_handle else {
            self.automation_state.open_requested = Some(self.navigation_revision);
            self.initialize_automations(cx);
            return;
        };
        let entity = cx.entity();
        let app: &mut App = cx;
        app.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                entity.update(cx, |shell, cx| shell.open_automations(window, cx));
            });
        });
    }

    /// Opens a new conversation for a To-do in its project: title derived from
    /// the To-do, prompt pre-loaded with its details, and a bidirectional link.
    fn work_on_todo(
        &mut self,
        todo: native_code_core::todos::Todo,
        worktree: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cwd = todo
            .project
            .clone()
            .filter(|path| native_code_core::notes::is_project(path))
            .unwrap_or_else(|| self.workspace.project.clone());
        let choice = self.new_chat_choice(&cwd);
        let provider = choice.kind;
        let settings = native_code_core::agent::Settings {
            model: choice.model,
            effort: crate::conversation::preferred_effort(&provider, cx),
            access: self
                .workspace
                .preferences
                .default_access
                .as_deref()
                .map(native_code_core::agent::AccessMode::from_id)
                .unwrap_or_default(),
            account: Kind::parse(&provider)
                .and_then(|kind| {
                    crate::accounts::get(cx).map(|accounts| accounts.read(cx).selected(kind, &cwd))
                })
                .unwrap_or_default(),
            new_worktree: worktree,
            ..Default::default()
        };
        let title = todo.thread_title();
        let prompt = todo.thread_prompt();
        let todo_id = todo.id.clone();
        let store = self.store.clone();
        self.navigation_revision += 1;
        let revision = self.navigation_revision;
        let work = cx.background_executor().spawn(async move {
            if !std::path::Path::new(&cwd).is_dir() {
                return Err(format!(
                    "The project folder for this to-do is not available: {cwd}"
                ));
            }
            let mut store = locked(&store)?;
            let mut summary = store.create(&provider, &cwd)?;
            let result = (|| -> Result<(), String> {
                summary.title = title.clone();
                store.title(summary.id, &title)?;
                store.save_agent_settings(summary.id, &settings)?;
                store.attach_todo_session(&todo_id, summary.id, Some(&provider), true)?;
                Ok(())
            })();
            if let Err(error) = result {
                let _ = store.delete(summary.id);
                return Err(error);
            }
            Ok::<_, String>((summary, settings, prompt))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok((summary, settings, prompt)) => {
                    let id = summary.id;
                    this.add(summary, cx);
                    if let Some(view) = this.sessions.get(&id) {
                        view.update(cx, |view, cx| {
                            view.seed_new_settings(settings, cx);
                            view.input
                                .update(cx, |input, cx| input.set_text(prompt.clone(), cx));
                        });
                    }
                    this.todos_changed(cx);
                    if this.navigation_revision == revision {
                        this.activate_session(id, window, cx);
                    }
                    this.persist(cx);
                }
                Err(error) => {
                    this.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn start_inbox_session(
        &mut self,
        item: native_code_core::inbox::Item,
        prompt: String,
        cx: &mut Context<Self>,
    ) {
        let cwd = if item.project_path.is_empty() {
            self.workspace.project.clone()
        } else {
            item.project_path.clone()
        };
        let choice = self.new_chat_choice(&cwd);
        let provider = choice.kind;
        let settings = native_code_core::agent::Settings {
            model: choice.model,
            effort: crate::conversation::preferred_effort(&provider, cx),
            access: self
                .workspace
                .preferences
                .default_access
                .as_deref()
                .map(native_code_core::agent::AccessMode::from_id)
                .unwrap_or_default(),
            account: Kind::parse(&provider)
                .and_then(|kind| {
                    crate::accounts::get(cx).map(|accounts| accounts.read(cx).selected(kind, &cwd))
                })
                .unwrap_or_default(),
            ..Default::default()
        };
        let store = self.store.clone();
        self.navigation_revision += 1;
        let revision = self.navigation_revision;
        let work = cx.background_executor().spawn(async move {
            if !std::path::Path::new(&cwd).is_dir() {
                return Err("Choose a project folder before starting work on this item".into());
            }
            let store = locked(&store)?;
            let mut summary = store.create(&provider, &cwd)?;
            summary.title = format!("{} · {}", item.reference(), item.title);
            summary.work_item = Some(item.work_item());
            store.title(summary.id, &summary.title)?;
            store.set_work_item(summary.id, summary.work_item.as_ref())?;
            store.save_agent_settings(summary.id, &settings)?;
            Ok::<_, String>((summary, settings, prompt))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok((summary, settings, prompt)) => {
                    let id = summary.id;
                    this.add(summary, cx);
                    this.sessions[&id]
                        .update(cx, |view, cx| view.quick_submit(prompt, settings, cx));
                    if this.navigation_revision == revision {
                        this.activate_session(id, window, cx);
                    }
                    this.persist(cx);
                }
                Err(error) => {
                    this.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
