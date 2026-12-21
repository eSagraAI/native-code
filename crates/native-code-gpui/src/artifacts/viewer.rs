//! The thread/project Artifacts gallery and viewer: searchable list, live
//! preview and source tabs, version history, rename, delete, copy and export.
use super::{ArtifactBody, BodyMode, chip, kind_icon, kind_tone, relative_time};
use crate::input::{self, Input};
use crate::runtime::{Database, locked};
use crate::theme::*;
use gpui::{
    AnyElement, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    Role, SharedString, Subscription, Window, div, prelude::*, px, rgb,
};
use native_code_core::artifacts::{
    self, Artifact, ArtifactFilter, ArtifactKind, ArtifactSummary, ArtifactVersionSummary,
};
use std::path::Path;

/// Emitted after a viewer edit (rename/delete) that transcript cards and the
/// thread count should reflect.
pub(crate) struct Changed;
/// Emitted when the full-page viewer asks to return to the previous surface.
pub(crate) struct Close;
impl EventEmitter<Changed> for Artifacts {}
impl EventEmitter<Close> for Artifacts {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Thread,
    Project,
    All,
}
impl Scope {
    const ALL: [Self; 3] = [Self::Thread, Self::Project, Self::All];
    fn label(self) -> &'static str {
        match self {
            Self::Thread => "This thread",
            Self::Project => "Project",
            Self::All => "All",
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Thread => "thread",
            Self::Project => "project",
            Self::All => "all",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Preview,
    Source,
}

#[derive(Clone)]
struct Shown {
    version: u64,
    title: String,
    summary: String,
    language: String,
    body: String,
    created_at: u64,
    latest: bool,
}

pub(crate) struct Artifacts {
    store: Database,
    session_id: i64,
    project: String,
    scope: Scope,
    query: Entity<Input>,
    _query: Subscription,
    rename: Entity<Input>,
    _rename: Subscription,
    renaming: bool,
    visible: bool,
    /// True while the viewer is the app-level Artifacts page instead of a
    /// conversation overlay.
    page: bool,
    page_initialized: bool,
    list: Vec<ArtifactSummary>,
    selected: Option<String>,
    detail: Option<Artifact>,
    versions: Vec<ArtifactVersionSummary>,
    shown: Option<Shown>,
    body: Option<Entity<ArtifactBody>>,
    tab: Tab,
    loading_list: bool,
    loading_detail: bool,
    error: Option<String>,
    copied: bool,
    copy_serial: u64,
    exported: Option<String>,
    delete_confirm: bool,
    list_requests: u64,
    detail_requests: u64,
    pending_open: Option<String>,
}

impl Focusable for Artifacts {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

impl Artifacts {
    pub(crate) fn new(
        store: Database,
        session_id: i64,
        project: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let query =
            cx.new(|cx| Input::field("Filter artifacts", "Search artifacts…", content(0.4), cx));
        query.update(cx, |input, _| input.set_font_size(12.));
        let query_sub = cx.subscribe(&query, |this: &mut Self, _, _: &input::Changed, cx| {
            this.load_list(cx);
            cx.notify();
        });
        let rename = cx.new(|cx| {
            let mut input = Input::field("Artifact title", "Artifact title", content(0.35), cx);
            input.set_font_size(17.);
            input.set_max_chars(artifacts::MAX_TITLE);
            input
        });
        let rename_sub = cx.subscribe(&rename, |this: &mut Self, _, _: &input::Submitted, cx| {
            this.save_rename(cx);
        });
        Self {
            store,
            session_id,
            project,
            scope: Scope::Thread,
            query,
            _query: query_sub,
            rename,
            _rename: rename_sub,
            renaming: false,
            visible: false,
            page: false,
            page_initialized: false,
            list: Vec::new(),
            selected: None,
            detail: None,
            versions: Vec::new(),
            shown: None,
            body: None,
            tab: Tab::Preview,
            loading_list: false,
            loading_detail: false,
            error: None,
            copied: false,
            copy_serial: 0,
            exported: None,
            delete_confirm: false,
            list_requests: 0,
            detail_requests: 0,
            pending_open: None,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.visible
    }

    pub(crate) fn open_artifact(&mut self, id: String, cx: &mut Context<Self>) {
        self.visible = true;
        self.page = false;
        self.pending_open = Some(id.clone());
        self.selected = Some(id.clone());
        self.delete_confirm = false;
        self.renaming = false;
        self.error = None;
        self.scope = Scope::Thread;
        self.load_list(cx);
        self.load_detail(id, true, cx);
        cx.notify();
    }

    pub(crate) fn open_gallery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.visible = true;
        self.page = false;
        self.error = None;
        self.load_list(cx);
        if let Some(id) = self.selected.clone() {
            self.load_detail(id, false, cx);
        } else if let Some(first) = self.list.first() {
            let id = first.id.clone();
            self.select(id, cx);
        }
        window.focus(&self.query.focus_handle(cx), cx);
        cx.notify();
    }

    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        if self.visible {
            self.visible = false;
            self.page = false;
            self.delete_confirm = false;
            self.renaming = false;
            cx.notify();
        }
    }

    /// Point the app-level page at the active thread and project.
    pub(crate) fn set_context(&mut self, session_id: i64, project: String, cx: &mut Context<Self>) {
        if self.session_id == session_id && self.project == project {
            return;
        }
        self.session_id = session_id;
        self.project = project;
        if self.visible && self.page {
            if self.scope == Scope::Thread {
                self.scope = Scope::Project;
            }
            self.selected = None;
            self.detail = None;
            self.shown = None;
            self.body = None;
            self.versions.clear();
            self.load_list(cx);
            cx.notify();
        }
    }

    /// Show the full-page library, defaulting to project scope once.
    pub(crate) fn open_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.visible = true;
        self.page = true;
        self.error = None;
        if !self.page_initialized {
            self.page_initialized = true;
            self.scope = Scope::Project;
            self.selected = None;
            self.detail = None;
            self.shown = None;
            self.body = None;
            self.versions.clear();
        }
        self.load_list(cx);
        if let Some(id) = self.selected.clone() {
            self.load_detail(id, false, cx);
        } else if let Some(first) = self.list.first() {
            let id = first.id.clone();
            self.select(id, cx);
        }
        window.focus(&self.query.focus_handle(cx), cx);
        cx.notify();
    }

    /// Hide the full-page surface without discarding its scope or selection.
    pub(crate) fn hide(&mut self, cx: &mut Context<Self>) {
        if self.visible {
            self.visible = false;
            self.page = false;
            self.delete_confirm = false;
            self.renaming = false;
            cx.notify();
        }
    }

    /// Refresh the gallery and, when open, the selected artifact after a live
    /// publication or when the viewer becomes visible.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        self.load_list(cx);
        if let Some(id) = self.selected.clone() {
            self.load_detail(id, false, cx);
        }
    }

    fn filter(&self, cx: &gpui::App) -> ArtifactFilter {
        let query = self.query.read(cx).content.trim().to_owned();
        let mut filter = ArtifactFilter {
            limit: 200,
            ..Default::default()
        };
        match self.scope {
            Scope::Thread => filter.session_id = Some(self.session_id),
            Scope::Project => filter.project = Some(self.project.clone()),
            Scope::All => {}
        }
        if !query.is_empty() {
            filter.query = Some(query);
        }
        filter
    }

    fn load_list(&mut self, cx: &mut Context<Self>) {
        let filter = self.filter(cx);
        let store = self.store.clone();
        self.loading_list = true;
        self.list_requests = self.list_requests.wrapping_add(1);
        let generation = self.list_requests;
        let work = cx
            .background_executor()
            .spawn(async move { locked(&store)?.artifact_summaries(&filter) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.list_requests != generation {
                    return;
                }
                this.loading_list = false;
                match result {
                    Ok(list) => {
                        this.list = list;
                        this.error = None;
                        if let Some(target) = this.pending_open.take() {
                            if let Some(found) = this.list.iter().find(|item| item.id == target) {
                                let id = found.id.clone();
                                this.selected = Some(id);
                            } else if this.scope == Scope::Thread {
                                // The artifact card may come from an older thread
                                // view; show the wider library instead of hiding it.
                                this.scope = Scope::All;
                                this.load_list(cx);
                            }
                        }
                        if this.selected.is_none()
                            && let Some(first) = this.list.first()
                        {
                            let id = first.id.clone();
                            this.select(id, cx);
                        }
                    }
                    Err(error) => this.error = Some(format!("Could not load artifacts: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&id) && self.detail.is_some() {
            return;
        }
        self.selected = Some(id.clone());
        self.shown = None;
        self.body = None;
        self.detail = None;
        self.versions.clear();
        self.delete_confirm = false;
        self.renaming = false;
        self.tab = Tab::Preview;
        self.error = None;
        self.load_detail(id, true, cx);
        cx.notify();
    }

    fn load_detail(&mut self, id: String, reset_to_latest: bool, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let target = id.clone();
        self.loading_detail = true;
        self.detail_requests = self.detail_requests.wrapping_add(1);
        let generation = self.detail_requests;
        let work = cx.background_executor().spawn(async move {
            let store = locked(&store)?;
            let artifact = store.artifact(&target)?;
            let versions = store.artifact_versions(&target)?;
            Ok::<_, String>((artifact, versions))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.detail_requests != generation || this.selected.as_deref() != Some(&id) {
                    return;
                }
                this.loading_detail = false;
                match result {
                    Ok((Some(artifact), versions)) => {
                        let was_latest = this.shown.as_ref().is_none_or(|shown| shown.latest);
                        this.detail = Some(artifact.clone());
                        this.versions = versions;
                        this.error = None;
                        if reset_to_latest || was_latest {
                            this.show_latest(&artifact, cx);
                        }
                    }
                    Ok((None, _)) => {
                        this.detail = None;
                        this.shown = None;
                        this.body = None;
                        this.error = Some("This artifact is no longer available.".into());
                    }
                    Err(error) => {
                        this.error = Some(format!("Could not load artifact: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show_latest(&mut self, artifact: &Artifact, cx: &mut Context<Self>) {
        let already = self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.version == artifact.version && shown.body == artifact.body);
        self.shown = Some(Shown {
            version: artifact.version,
            title: artifact.title.clone(),
            summary: artifact.summary.clone(),
            language: artifact.language.clone(),
            body: artifact.body.clone(),
            created_at: artifact.updated_at,
            latest: true,
        });
        if !already {
            self.rebuild_body(cx);
        }
    }

    fn select_version(&mut self, version: u64, cx: &mut Context<Self>) {
        let Some(detail) = self.detail.clone() else {
            return;
        };
        if version == detail.version {
            self.show_latest(&detail, cx);
            cx.notify();
            return;
        }
        if self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.version == version)
        {
            return;
        }
        let id = detail.id.clone();
        let store = self.store.clone();
        let generation = self.detail_requests.wrapping_add(1);
        self.detail_requests = generation;
        let work = cx
            .background_executor()
            .spawn(async move { locked(&store)?.artifact_version(&id, version) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.detail_requests != generation {
                    return;
                }
                match result {
                    Ok(Some(snapshot)) => {
                        this.shown = Some(Shown {
                            version: snapshot.version,
                            title: snapshot.title,
                            summary: snapshot.summary,
                            language: snapshot.language,
                            body: snapshot.body,
                            created_at: snapshot.created_at,
                            latest: false,
                        });
                        this.rebuild_body(cx);
                        this.error = None;
                    }
                    Ok(None) => {
                        this.error = Some(format!("Version {version} is no longer stored."));
                    }
                    Err(error) => this.error = Some(format!("Could not load version: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn rebuild_body(&mut self, cx: &mut Context<Self>) {
        let Some(detail) = &self.detail else {
            self.body = None;
            return;
        };
        let Some(shown) = &self.shown else {
            self.body = None;
            return;
        };
        let mode = match self.tab {
            Tab::Preview => BodyMode::Preview,
            Tab::Source => BodyMode::Source,
        };
        let id = detail.id.clone();
        let kind = detail.kind;
        let language = shown.language.clone();
        let body = shown.body.clone();
        let view = cx.new(|cx| ArtifactBody::new(&id, kind, &language, &body, mode, false, cx));
        self.body = Some(view);
    }

    fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.rebuild_body(cx);
        cx.notify();
    }

    fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = &self.detail else {
            return;
        };
        let title = detail.title.clone();
        self.rename.update(cx, |input, cx| {
            input.set_text(title, cx);
        });
        self.renaming = true;
        self.delete_confirm = false;
        window.focus(&self.rename.focus_handle(cx), cx);
        cx.notify();
    }

    fn save_rename(&mut self, cx: &mut Context<Self>) {
        let Some(detail) = self.detail.clone() else {
            return;
        };
        let title = self.rename.read(cx).content.trim().to_owned();
        if title.is_empty() {
            self.error = Some("Artifact title cannot be empty.".into());
            cx.notify();
            return;
        }
        let store = self.store.clone();
        let id = detail.id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { locked(&store)?.rename_artifact(&id, &title) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(updated) => {
                        this.renaming = false;
                        this.detail = Some(updated.clone());
                        this.show_latest(&updated, cx);
                        if let Some(shown) = this.shown.as_mut() {
                            shown.title = updated.title.clone();
                        }
                        this.error = None;
                        this.load_list(cx);
                        cx.emit(Changed);
                    }
                    Err(error) => this.error = Some(format!("Could not rename: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        self.delete_confirm = false;
        let store = self.store.clone();
        let target = id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { locked(&store)?.delete_artifact(&target) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(_) => {
                        this.selected = None;
                        this.detail = None;
                        this.shown = None;
                        this.body = None;
                        this.versions.clear();
                        this.error = None;
                        this.load_list(cx);
                        cx.emit(Changed);
                    }
                    Err(error) => this.error = Some(format!("Could not delete: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(shown.body.clone()));
        self.copied = true;
        self.copy_serial = self.copy_serial.wrapping_add(1);
        let serial = self.copy_serial;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1400))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.copy_serial == serial {
                    this.copied = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let Some(detail) = self.detail.clone() else {
            return;
        };
        let Some(shown) = self.shown.clone() else {
            return;
        };
        let filename =
            artifacts::export_filename_for(&shown.title, detail.kind, &shown.language, &detail.id);
        let directory = Path::new(&self.project);
        let directory = if directory.is_dir() {
            directory.to_path_buf()
        } else {
            std::env::temp_dir()
        };
        let receiver = cx.prompt_for_new_path(&directory, Some(&filename));
        let body = shown.body.clone();
        let title = shown.title.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let target = path.clone();
            let work = cx
                .background_executor()
                .spawn(async move { std::fs::write(&target, body) });
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        let name = path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| filename.clone());
                        this.exported = Some(format!("Exported {title} to {name}"));
                        this.error = None;
                    }
                    Err(error) => this.exported = Some(format!("Could not export: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn list_row(&self, ix: usize, item: &ArtifactSummary, cx: &mut Context<Self>) -> AnyElement {
        let id = item.id.clone();
        let selected = self.selected.as_ref() == Some(&id);
        let tone = kind_tone(item.kind);
        let title_id = id.clone();
        let summary_id = id.clone();
        let click_id = id.clone();
        let light = is_light();
        let mut meta = format!("{} · {}", item.kind.label(), relative_time(item.updated_at));
        if !item.language.trim().is_empty() {
            meta = format!("{} · {}", item.language.to_ascii_uppercase(), meta);
        }
        div()
            .id(("artifact-list-item", ix))
            .debug_selector({
                let id = id.clone();
                move || format!("artifact-list-item-{id}")
            })
            .role(Role::Button)
            .aria_label(format!(
                "{} {} v{}",
                item.kind.label(),
                item.title,
                item.version
            ))
            .aria_selected(selected)
            .group("artifact-row")
            .cursor_pointer()
            .relative()
            .w_full()
            .min_w_0()
            .rounded(px(12.))
            .border_1()
            .border_color(if selected {
                tone.opacity(if light { 0.34 } else { 0.4 })
            } else {
                gpui::transparent_black()
            })
            .bg(if selected {
                tone.opacity(if light { 0.075 } else { 0.11 })
            } else {
                gpui::transparent_black()
            })
            .when(!selected, |d| {
                d.hover(|style| style.bg(content(0.055)).border_color(content(0.08)))
            })
            .when(selected, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(0.))
                        .top(px(13.))
                        .bottom(px(13.))
                        .w(px(2.5))
                        .rounded_full()
                        .bg(tone),
                )
            })
            .px(px(10.))
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .size(px(32.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .bg(tone.opacity(if light { 0.1 } else { 0.15 }))
                    .border_1()
                    .border_color(tone.opacity(if light { 0.16 } else { 0.24 }))
                    .child(icon(kind_icon(item.kind), 15.).text_color(tone)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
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
                                    .debug_selector(move || {
                                        format!("artifact-list-title-{title_id}")
                                    })
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(content(0.96))
                                    .child(item.title.clone()),
                            )
                            .when(item.streaming, |d| d.child(chip("Live", accent_text())))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(5.))
                                    .bg(content(0.06))
                                    .font_family(crate::fonts::mono())
                                    .text_size(px(10.))
                                    .line_height(px(14.))
                                    .text_color(content(0.55))
                                    .child(format!("v{}", item.version)),
                            ),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("artifact-list-summary-{summary_id}"))
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(content(0.56))
                            .child(if item.summary.trim().is_empty() {
                                item.kind.label().to_owned()
                            } else {
                                item.summary.clone()
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .line_height(px(14.))
                            .text_color(content(0.4))
                            .child(meta),
                    ),
            )
            .child(
                icon("chevron-right", 13.)
                    .flex_shrink_0()
                    .text_color(if selected {
                        tone.opacity(0.9)
                    } else {
                        content(0.24)
                    })
                    .group_hover("artifact-row", |style| style.text_color(content(0.62))),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.select(click_id.clone(), cx)))
            .into_any_element()
    }

    fn scope_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut bar = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(10.))
            .bg(content(0.04))
            .border_1()
            .border_color(content(0.07));
        for scope in Scope::ALL {
            let selected = self.scope == scope;
            let debug = format!("artifact-scope-{}", scope.id());
            bar = bar.child(
                div()
                    .id(SharedString::from(format!(
                        "artifact-scope-button-{}",
                        scope.id()
                    )))
                    .debug_selector(move || debug.clone())
                    .role(Role::Button)
                    .aria_label(format!("Show {} artifacts", scope.label()))
                    .aria_selected(selected)
                    .cursor_pointer()
                    .h(px(26.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if selected {
                        picked_accent().opacity(if is_light() { 0.3 } else { 0.36 })
                    } else {
                        gpui::transparent_black()
                    })
                    .flex()
                    .items_center()
                    .text_size(px(11.5))
                    .font_weight(if selected {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if selected {
                        content(0.98)
                    } else {
                        content(0.58)
                    })
                    .when(selected, |d| {
                        d.bg(picked_accent().opacity(if is_light() { 0.12 } else { 0.18 }))
                    })
                    .hover(|style| style.text_color(content(0.95)).bg(content(0.07)))
                    .child(scope.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.scope != scope {
                            this.scope = scope;
                            this.load_list(cx);
                            cx.notify();
                        }
                    })),
            );
        }
        bar.into_any_element()
    }

    fn detail_view(&mut self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(detail) = self.detail.clone() else {
            return div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .rounded(px(16.))
                .border_1()
                .border_color(content(0.08))
                .bg(content(if is_light() { 0.022 } else { 0.028 }))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .px(px(24.))
                .text_center()
                .child(
                    div()
                        .size(px(46.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(14.))
                        .bg(picked_accent().opacity(if is_light() { 0.1 } else { 0.15 }))
                        .border_1()
                        .border_color(picked_accent().opacity(0.24))
                        .child(icon("sticky-note", 20.).text_color(accent_text())),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(0.85))
                        .child(if self.loading_detail {
                            "Loading artifact…"
                        } else {
                            "Select an artifact"
                        }),
                )
                .when(!self.loading_detail, |d| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(content(0.48))
                            .child("Pick one from the library to preview it here."),
                    )
                })
                .into_any_element();
        };
        let shown = self.shown.clone();
        let kind = detail.kind;
        let tone = kind_tone(kind);
        let (accent_fill, accent_ink) = primary_action(true);
        let title = shown
            .as_ref()
            .map_or(detail.title.clone(), |shown| shown.title.clone());
        let summary = shown
            .as_ref()
            .map_or(detail.summary.clone(), |shown| shown.summary.clone());
        let version = shown.as_ref().map_or(detail.version, |shown| shown.version);
        let is_latest = shown.as_ref().is_some_and(|shown| shown.latest);
        let streaming = detail.streaming;
        let shown_summary = summary.clone();

        let actions = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .flex_shrink_0()
            .child(
                viewer_button(
                    "artifact-copy-button",
                    if self.copied { "Copied" } else { "Copy" },
                    if self.copied {
                        "check"
                    } else {
                        "response-copy"
                    },
                )
                .when(self.copied, |d| d.text_color(tone))
                .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
            )
            .child(
                viewer_button("artifact-export-button", "Export", "share")
                    .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
            )
            .child(
                viewer_button("artifact-rename-button", "Rename", "pencil-edit")
                    .on_click(cx.listener(|this, _, window, cx| this.start_rename(window, cx))),
            )
            .child(
                viewer_button("artifact-delete-button", "Delete", "trash")
                    .when(self.delete_confirm, |d| d.bg(rgb(0xf87171).opacity(0.14)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.delete_confirm = !this.delete_confirm;
                        cx.notify();
                    })),
            );

        let header = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(20.))
            .pt(px(16.))
            .pb(px(14.))
            .border_b_1()
            .border_color(content(0.06))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .min_w(px(0.))
                    .when(compact, |d| {
                        d.child(
                            div()
                                .id("artifact-back-to-list")
                                .debug_selector(|| "artifact-back-to-list".into())
                                .role(Role::Button)
                                .aria_label("Back to artifacts list")
                                .cursor_pointer()
                                .size(px(28.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(7.))
                                .hover(|style| style.bg(content(0.08)))
                                .child(icon("chevron-left", 14.).text_color(content(0.7)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.selected = None;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .size(px(38.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(11.))
                            .bg(tone.opacity(if is_light() { 0.1 } else { 0.16 }))
                            .border_1()
                            .border_color(tone.opacity(if is_light() { 0.18 } else { 0.26 }))
                            .child(icon(kind_icon(kind), 18.).text_color(tone)),
                    )
                    .when(!self.renaming, |d| {
                        let badges = div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .flex_wrap()
                            .child(chip(kind.label(), tone))
                            .child(
                                div()
                                    .debug_selector(|| "artifact-viewer-version".into())
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(content(0.12))
                                    .font_family(crate::fonts::mono())
                                    .text_size(px(11.))
                                    .line_height(px(14.))
                                    .text_color(content(0.62))
                                    .child(format!("v{version}")),
                            )
                            .when(streaming, |d| d.child(chip("Updating", accent_text())))
                            .when(!is_latest, |d| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(content(0.48))
                                        .child(format!("latest is v{}", detail.version)),
                                )
                            });
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .debug_selector(|| "artifact-viewer-title".into())
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(20.))
                                        .line_height(px(26.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(content(0.98))
                                        .child(title.clone()),
                                )
                                .child(badges),
                        )
                    })
                    .when(self.renaming, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(34.))
                                        .px(px(8.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(accent_color().opacity(0.5))
                                        .bg(content(0.04))
                                        .flex()
                                        .items_center()
                                        .child(self.rename.clone()),
                                )
                                .child(
                                    div()
                                        .id("artifact-rename-save")
                                        .debug_selector(|| "artifact-rename-save".into())
                                        .role(Role::Button)
                                        .aria_label("Save title")
                                        .cursor_pointer()
                                        .h(px(30.))
                                        .px(px(10.))
                                        .rounded(px(7.))
                                        .bg(accent_fill)
                                        .text_color(accent_ink)
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .flex()
                                        .items_center()
                                        .child("Save")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.save_rename(cx)),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("artifact-rename-cancel")
                                        .debug_selector(|| "artifact-rename-cancel".into())
                                        .role(Role::Button)
                                        .aria_label("Cancel rename")
                                        .cursor_pointer()
                                        .h(px(30.))
                                        .px(px(8.))
                                        .rounded(px(7.))
                                        .text_size(px(12.))
                                        .text_color(content(0.6))
                                        .hover(|style| style.bg(content(0.08)))
                                        .flex()
                                        .items_center()
                                        .child("Cancel")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.renaming = false;
                                            cx.notify();
                                        })),
                                ),
                        )
                    }),
            )
            .when(!shown_summary.trim().is_empty(), |d| {
                d.child(
                    div()
                        .pl(px(48.))
                        .text_size(px(13.))
                        .line_height(px(19.))
                        .text_color(content(0.7))
                        .child(shown_summary.clone()),
                )
            })
            .when(self.delete_confirm, |d| {
                d.child(
                    div()
                        .debug_selector(|| "artifact-delete-confirm".into())
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(rgb(0xf87171).opacity(0.3))
                        .bg(rgb(0xf87171).opacity(0.08))
                        .text_size(px(12.))
                        .text_color(content(0.82))
                        .child(div().flex_1().child(format!(
                            "Delete “{}” and all {} versions? This cannot be undone.",
                            title,
                            self.versions.len().max(1)
                        )))
                        .child(
                            div()
                                .id("artifact-delete-confirm-button")
                                .debug_selector(|| "artifact-delete-confirm-button".into())
                                .role(Role::Button)
                                .aria_label("Confirm delete artifact")
                                .cursor_pointer()
                                .h(px(26.))
                                .px(px(9.))
                                .rounded(px(6.))
                                .bg(rgb(0xf87171))
                                .text_color(crate::theme::black(1.))
                                .font_weight(FontWeight::MEDIUM)
                                .flex()
                                .items_center()
                                .child("Delete")
                                .on_click(cx.listener(|this, _, _, cx| this.delete(cx))),
                        )
                        .child(
                            div()
                                .id("artifact-delete-cancel")
                                .role(Role::Button)
                                .aria_label("Cancel delete")
                                .cursor_pointer()
                                .h(px(26.))
                                .px(px(8.))
                                .rounded(px(6.))
                                .text_color(content(0.65))
                                .hover(|style| style.bg(content(0.08)))
                                .flex()
                                .items_center()
                                .child("Cancel")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.delete_confirm = false;
                                    cx.notify();
                                })),
                        ),
                )
            });

        let versions = if self.versions.is_empty() {
            None
        } else {
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_w_0()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.46))
                            .child("Versions"),
                    )
                    .child(
                        div()
                            .id("artifact-versions")
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .overflow_x_scroll()
                            .children(self.versions.iter().map(|entry| {
                                let selected = entry.version == version;
                                let version = entry.version;
                                div()
                                    .id(SharedString::from(format!(
                                        "artifact-version-option-{version}"
                                    )))
                                    .debug_selector(move || {
                                        format!("artifact-version-option-{version}")
                                    })
                                    .role(Role::Button)
                                    .aria_label(format!("View version {version}"))
                                    .aria_selected(selected)
                                    .cursor_pointer()
                                    .flex_shrink_0()
                                    .h(px(26.))
                                    .px(px(9.))
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(if selected {
                                        picked_accent().opacity(if is_light() { 0.32 } else { 0.4 })
                                    } else {
                                        content(0.08)
                                    })
                                    .bg(if selected {
                                        picked_accent().opacity(if is_light() { 0.1 } else { 0.16 })
                                    } else {
                                        gpui::transparent_black()
                                    })
                                    .flex()
                                    .items_center()
                                    .font_family(crate::fonts::mono())
                                    .text_size(px(11.))
                                    .text_color(if selected {
                                        content(0.98)
                                    } else {
                                        content(0.56)
                                    })
                                    .hover(|style| style.bg(content(0.08)).text_color(content(0.9)))
                                    .child(format!("v{version}"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_version(version, cx)
                                    }))
                            })),
                    ),
            )
        };

        let tabs = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(10.))
            .bg(content(0.04))
            .border_1()
            .border_color(content(0.07))
            .child(
                tab_button("Preview", self.tab == Tab::Preview, "artifact-tab-preview")
                    .on_click(cx.listener(|this, _, _, cx| this.set_tab(Tab::Preview, cx))),
            )
            .child(
                tab_button("Source", self.tab == Tab::Source, "artifact-tab-source")
                    .on_click(cx.listener(|this, _, _, cx| this.set_tab(Tab::Source, cx))),
            );

        let mut meta_text = String::new();
        if let Some(author) = Some(detail.author.clone()).filter(|author| !author.trim().is_empty())
        {
            meta_text.push_str(&format!("by {author} "));
        }
        meta_text.push_str(&format!(
            "in {}",
            if detail.project.trim().is_empty() {
                "this project".to_owned()
            } else {
                native_code_core::files::leaf_name(&detail.project)
            }
        ));
        if let Some(at) = shown
            .as_ref()
            .filter(|shown| shown.created_at > 0)
            .map(|shown| shown.created_at)
        {
            meta_text.push_str(&format!(" · {}", relative_time(at)));
        }
        let meta = div()
            .min_w_0()
            .flex_shrink(1.)
            .truncate()
            .text_size(px(11.5))
            .line_height(px(16.))
            .text_color(content(0.46))
            .child(meta_text);

        let body: AnyElement = if let Some(body) = &self.body {
            let body = body.clone();
            if kind == ArtifactKind::Visual && self.tab == Tab::Preview {
                div()
                    .id("artifact-viewer-body")
                    .debug_selector(|| "artifact-viewer-body".into())
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_y_scroll()
                    .px(px(18.))
                    .py(px(16.))
                    .child(body)
                    .into_any_element()
            } else if kind == ArtifactKind::Image && self.tab == Tab::Preview {
                div()
                    .id("artifact-viewer-body")
                    .debug_selector(|| "artifact-viewer-body".into())
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_y_scroll()
                    .flex()
                    .justify_center()
                    .px(px(18.))
                    .py(px(18.))
                    .child(body)
                    .into_any_element()
            } else {
                div()
                    .id("artifact-viewer-body")
                    .debug_selector(|| "artifact-viewer-body".into())
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .px(px(14.))
                    .py(px(12.))
                    .child(body)
                    .into_any_element()
            }
        } else {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(content(0.45))
                .child(if self.loading_detail {
                    "Loading artifact…"
                } else {
                    "Preview unavailable"
                })
                .into_any_element()
        };

        let light = is_light();
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .relative()
            .overflow_hidden()
            .rounded(px(16.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(if light { 0.022 } else { 0.028 }))
            .shadow(vec![
                gpui::BoxShadow::new(
                    px(0.),
                    px(10.),
                    crate::theme::black(if light { 0.05 } else { 0.18 }),
                )
                .blur_radius(px(26.))
                .spread_radius(px(-10.)),
            ])
            .child(div().absolute().top_0().left_0().right_0().h(px(170.)).bg(
                gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(tone.opacity(if light { 0.055 } else { 0.095 }), 0.),
                    gpui::linear_color_stop(tone.opacity(0.), 1.),
                ),
            ))
            .child(header)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(20.))
                    .py(px(9.))
                    .border_b_1()
                    .border_color(content(0.055))
                    .child(match versions {
                        Some(versions) => versions,
                        None => div(),
                    })
                    .child(meta),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(20.))
                    .py(px(10.))
                    .child(tabs)
                    .when(!self.renaming, |d| d.child(actions)),
            )
            .when_some(self.exported.clone(), |d, message| {
                d.child(
                    div()
                        .mx(px(20.))
                        .mb(px(8.))
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(content(0.07))
                        .bg(content(0.04))
                        .text_size(px(11.5))
                        .text_color(content(0.7))
                        .child(message),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .pt(px(12.))
                    .px(px(14.))
                    .pb(px(14.))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(content(0.06))
                            .bg(content(if light { 0.018 } else { 0.014 }))
                            .overflow_hidden()
                            .child(body),
                    ),
            )
            .into_any_element()
    }
}

fn viewer_button(
    id: &'static str,
    label: &'static str,
    glyph: &'static str,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .flex_shrink_0()
        .h(px(30.))
        .px(px(9.))
        .rounded(px(9.))
        .border_1()
        .border_color(content(0.08))
        .bg(content(0.035))
        .flex()
        .items_center()
        .gap(px(5.))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(content(0.76))
        .hover(|style| {
            style
                .bg(content(0.08))
                .border_color(content(0.16))
                .text_color(content(0.97))
        })
        .child(icon(glyph, 12.).text_color(content(0.55)))
        .child(label)
}

fn tab_button(label: &'static str, selected: bool, id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(label)
        .aria_selected(selected)
        .cursor_pointer()
        .h(px(28.))
        .px(px(12.))
        .rounded(px(8.))
        .border_1()
        .border_color(if selected {
            content(0.1)
        } else {
            gpui::transparent_black()
        })
        .flex()
        .items_center()
        .text_size(px(12.))
        .font_weight(if selected {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(if selected {
            content(0.98)
        } else {
            content(0.56)
        })
        .when(selected, |d| d.bg(content(0.11)))
        .hover(|style| style.bg(content(0.05)).text_color(content(0.92)))
        .child(label)
}

impl gpui::Render for Artifacts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            return div().into_any_element();
        }
        let compact = window.viewport_size().width.as_f32() < 760.;
        let count = self.list.len();
        let show_list = !(compact && self.selected.is_some());
        let show_detail = !compact || self.selected.is_some();

        let light = is_light();
        let searching = !self.query.read(cx).content.trim().is_empty();
        let empty_list: AnyElement = {
            let (title, body): (&str, String) = if searching {
                (
                    "No artifacts match",
                    "Try another search or clear the filter to see the rest of the library."
                        .to_owned(),
                )
            } else {
                match self.scope {
                    Scope::Thread => (
                        "No artifacts in this thread yet",
                        "Publish one from this thread with the artifact tools, or ask the agent for a report, diagram, visual or code artifact."
                            .to_owned(),
                    ),
                    Scope::Project => (
                        "No artifacts in this project yet",
                        "Ask an agent in a thread to create a report, diagram, visual or code artifact."
                            .to_owned(),
                    ),
                    Scope::All => (
                        "No artifacts yet",
                        "Artifacts published from any thread will appear here. Ask an agent for a report, diagram, visual or code artifact."
                            .to_owned(),
                    ),
                }
            };
            let mut empty =
                crate::primitives::EmptyState::new("sticky-note", title, body).compact();
            if searching {
                empty = empty.action(
                    crate::primitives::action_button(
                        "artifact-empty-clear",
                        "Clear search",
                        true,
                        cx.listener(|this, _, window, cx| {
                            this.query
                                .update(cx, |input, cx| input.set_text(String::new(), cx));
                            window.focus(&this.query.focus_handle(cx), cx);
                            cx.notify();
                        }),
                    )
                    .debug_selector(|| "artifact-empty-action".into()),
                );
            } else if self.scope != Scope::All {
                empty = empty.action(
                    crate::primitives::action_button(
                        "artifact-empty-all",
                        "Show all artifacts",
                        true,
                        cx.listener(|this, _, _, cx| {
                            this.scope = Scope::All;
                            this.selected = None;
                            this.detail = None;
                            this.shown = None;
                            this.versions.clear();
                            this.load_list(cx);
                            cx.notify();
                        }),
                    )
                    .debug_selector(|| "artifact-empty-action".into()),
                );
            } else if self.page {
                empty = empty.action(
                    crate::primitives::action_button(
                        "artifact-empty-chat",
                        "Back to chat",
                        true,
                        cx.listener(|this, _, _, cx| {
                            this.close(cx);
                            cx.emit(Close);
                        }),
                    )
                    .debug_selector(|| "artifact-empty-action".into()),
                );
            } else {
                empty = empty.action(
                    crate::primitives::action_button(
                        "artifact-empty-close",
                        "Close viewer",
                        true,
                        cx.listener(|this, _, _, cx| this.close(cx)),
                    )
                    .debug_selector(|| "artifact-empty-action".into()),
                );
            }
            div()
                .debug_selector(|| "artifact-empty".into())
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .px_3()
                .child(empty.build())
                .into_any_element()
        };
        let list: AnyElement = div()
            .id("artifact-list")
            .debug_selector(|| "artifact-list".into())
            .role(Role::ListBox)
            .aria_label("Published artifacts")
            .w(px(if compact { 100. } else { 292. }))
            .when(!compact, |d| d.flex_shrink_0())
            .when(compact, |d| d.flex_1())
            .h_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .rounded(px(16.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(if light { 0.022 } else { 0.028 }))
            .overflow_hidden()
            .shadow(vec![
                gpui::BoxShadow::new(
                    px(0.),
                    px(8.),
                    crate::theme::black(if light { 0.04 } else { 0.16 }),
                )
                .blur_radius(px(22.))
                .spread_radius(px(-10.)),
            ])
            .child(
                div()
                    .h(px(44.))
                    .flex_shrink_0()
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(content(0.06))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.62))
                            .child("Library"),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded_full()
                            .bg(content(0.06))
                            .text_size(px(10.5))
                            .line_height(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.55))
                            .child(count.to_string()),
                    ),
            )
            .when(self.loading_list && self.list.is_empty(), |d| {
                d.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .text_color(content(0.45))
                        .child("Loading artifacts…"),
                )
            })
            .when(!self.loading_list && self.list.is_empty(), |d| {
                d.child(empty_list)
            })
            .when(!self.list.is_empty(), |d| {
                d.child(
                    div()
                        .id("artifact-list-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(8.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(
                            self.list
                                .iter()
                                .enumerate()
                                .map(|(ix, item)| self.list_row(ix, item, cx))
                                .collect::<Vec<_>>(),
                        ),
                )
            })
            .into_any_element();

        let detail: AnyElement = if show_detail {
            self.detail_view(compact, cx)
        } else {
            div().into_any_element()
        };

        let page = self.page;
        let count_label = if count == 1 {
            "1 artifact · local library".to_owned()
        } else {
            format!("{count} artifacts · local library")
        };
        let header = div()
            .min_h(px(60.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(if compact { 12. } else { 18. }))
            .py(px(8.))
            .border_b_1()
            .border_color(content(0.06))
            .when(page, |d| {
                d.child(
                    div()
                        .id("artifact-page-back")
                        .debug_selector(|| "artifact-page-back".into())
                        .role(Role::Button)
                        .aria_label("Back to chat")
                        .cursor_pointer()
                        .flex_shrink_0()
                        .h(px(32.))
                        .px(px(10.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(content(0.09))
                        .bg(content(0.035))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(0.72))
                        .hover(|style| {
                            style
                                .bg(content(0.08))
                                .border_color(content(0.16))
                                .text_color(content(0.98))
                        })
                        .child(icon("chevron-left", 13.).text_color(content(0.6)))
                        .child("Back")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close(cx);
                            cx.emit(Close);
                        })),
                )
            })
            .child(
                div()
                    .size(px(32.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(brand_cyan(if light { 0.24 } else { 0.3 }))
                    .bg(gpui::linear_gradient(
                        135.,
                        gpui::linear_color_stop(brand_cyan(if light { 0.14 } else { 0.2 }), 0.),
                        gpui::linear_color_stop(brand_azure(if light { 0.1 } else { 0.15 }), 1.),
                    ))
                    .child(icon("sticky-note", 16.).text_color(accent_text())),
            )
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.97))
                            .child("Artifacts"),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(content(0.45))
                            .child(count_label),
                    ),
            )
            .child(div().flex_1())
            .child(self.scope_bar(cx))
            .child(
                div()
                    .id("artifact-search-field")
                    .debug_selector(|| "artifact-search-field".into())
                    .flex_1()
                    .min_w(px(if compact { 110. } else { 160. }))
                    .max_w(px(260.))
                    .h(px(32.))
                    .px(px(10.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(content(0.09))
                    .bg(content(0.035))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon("search", 13.).text_color(content(0.42)))
                    .child(div().flex_1().min_w_0().child(self.query.clone())),
            )
            .when(!page, |d| {
                d.child(
                    div()
                        .id("close-artifacts-viewer")
                        .debug_selector(|| "close-artifacts-viewer".into())
                        .role(Role::Button)
                        .aria_label("Close artifacts")
                        .cursor_pointer()
                        .size(px(32.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(10.))
                        .hover(|style| style.bg(content(0.08)))
                        .child(icon("close", 14.).text_color(content(0.62)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close(cx);
                            cx.emit(Close);
                        })),
                )
            });

        let mut root = div()
            .id("artifacts-viewer")
            .debug_selector(|| "artifacts-viewer".into())
            .relative()
            .flex()
            .flex_col()
            .text_color(content(1.));
        if page {
            root = root.size_full();
        } else {
            let mut fill = pane_fill();
            fill.a = 1.;
            root = root
                .occlude()
                .absolute()
                .inset_0()
                .bg(fill)
                .child(crate::atmosphere::panel(0.));
        }
        root.child(header)
            .when_some(self.error.clone(), |d, error| {
                d.child(
                    div()
                        .id("artifact-viewer-error")
                        .debug_selector(|| "artifact-viewer-error".into())
                        .role(Role::Alert)
                        .flex_shrink_0()
                        .mx(px(if compact { 10. } else { 16. }))
                        .mt(px(10.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(10.))
                        .bg(rgb(0xf87171).opacity(0.1))
                        .border_1()
                        .border_color(rgb(0xf87171).opacity(0.24))
                        .text_size(px(12.))
                        .text_color(rgb(0xf87171))
                        .child(error),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .gap(px(if compact { 10. } else { 16. }))
                    .p(px(if compact { 10. } else { 16. }))
                    .when(show_list, |d| d.child(list))
                    .when(show_detail, |d| d.child(detail)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::locked;
    use native_code_core::store::{Session, Store};
    use std::sync::{Arc, Mutex};

    struct Host(Entity<Artifacts>);
    impl gpui::Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().relative().child(self.0.clone())
        }
    }

    fn publish(
        store: &Database,
        session: &Session,
        id: &str,
        kind: ArtifactKind,
        title: &str,
        body: &str,
    ) -> Artifact {
        locked(store)
            .unwrap()
            .publish_artifact(
                native_code_core::artifacts::ArtifactDraft {
                    id: Some(id.into()),
                    kind: Some(kind),
                    title: Some(title.into()),
                    summary: Some(format!("{title} summary")),
                    body: Some(body.into()),
                    ..Default::default()
                },
                session.id,
                &session.cwd,
                "codex",
            )
            .unwrap()
    }

    fn revise(store: &Database, session: &Session, id: &str, body: &str) -> Artifact {
        locked(store)
            .unwrap()
            .publish_artifact(
                native_code_core::artifacts::ArtifactDraft {
                    id: Some(id.into()),
                    body: Some(body.into()),
                    ..Default::default()
                },
                session.id,
                &session.cwd,
                "codex",
            )
            .unwrap()
    }

    fn open_window(
        cx: &mut gpui::TestAppContext,
        store: &Database,
        session: &Session,
    ) -> (
        Entity<Artifacts>,
        gpui::WindowHandle<Host>,
        gpui::VisualTestContext,
    ) {
        let viewer = cx.update(|cx| {
            cx.new(|cx| Artifacts::new(store.clone(), session.id, session.cwd.clone(), cx))
        });
        let window = cx.update(|cx| {
            cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                        gpui::point(px(0.), px(0.)),
                        gpui::size(px(1120.), px(760.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| Host(viewer.clone())),
            )
            .unwrap()
        });
        let visual = gpui::VisualTestContext::from_window(window.into(), cx);
        (viewer, window, visual)
    }

    fn settle(visual: &mut gpui::VisualTestContext) {
        for _ in 0..4 {
            visual.run_until_parked();
        }
    }

    #[gpui::test]
    fn viewer_lists_searches_switches_versions_and_scopes(cx: &mut gpui::TestAppContext) {
        let raw = Store::open_desktop(std::path::Path::new(":memory:")).unwrap();
        let session = raw.create("codex", "/repo").unwrap();
        let other = raw.create("claude", "/repo").unwrap();
        let elsewhere = raw.create("claude", "/other").unwrap();
        let store: Database = Arc::new(Mutex::new(raw));
        publish(
            &store,
            &session,
            "report",
            ArtifactKind::Document,
            "Release report",
            "# Release\n\nFirst cut.",
        );
        revise(&store, &session, "report", "# Release\n\nSecond cut.");
        publish(
            &store,
            &session,
            "pipeline",
            ArtifactKind::Mermaid,
            "Deploy pipeline",
            "flowchart LR\n  A[PR] --> B[Deploy]\n",
        );
        publish(
            &store,
            &other,
            "extra",
            ArtifactKind::Code,
            "Helper",
            "fn helper() {}",
        );
        publish(
            &store,
            &elsewhere,
            "outside",
            ArtifactKind::Code,
            "Elsewhere",
            "fn there() {}",
        );

        let (viewer, window, mut visual) = open_window(cx, &store, &session);
        window
            .update(&mut visual, |host, window, cx| {
                host.0
                    .update(cx, |viewer, cx| viewer.open_gallery(window, cx));
            })
            .unwrap();
        settle(&mut visual);
        assert!(visual.debug_bounds("artifacts-viewer").is_some());
        assert!(visual.debug_bounds("artifact-list-item-report").is_some());
        assert!(visual.debug_bounds("artifact-list-item-pipeline").is_some());
        assert!(visual.debug_bounds("artifact-list-item-extra").is_none());
        assert_eq!(viewer.read_with(cx, |viewer, _| viewer.list.len()), 2);

        // Select the report card in the list.
        let row = visual
            .debug_bounds("artifact-list-item-report")
            .expect("report row");
        visual.simulate_click(row.center(), Default::default());
        settle(&mut visual);
        viewer.read_with(cx, |viewer, _| {
            assert_eq!(viewer.selected.as_deref(), Some("report"));
            assert_eq!(viewer.detail.as_ref().unwrap().version, 2);
            assert_eq!(viewer.shown.as_ref().unwrap().version, 2);
            assert!(viewer.shown.as_ref().unwrap().latest);
            assert!(viewer.body.is_some());
            assert_eq!(viewer.tab, Tab::Preview);
        });
        assert!(visual.debug_bounds("artifact-viewer-body").is_some());
        assert!(visual.debug_bounds("artifact-viewer-title").is_some());

        // Source tab swaps the rendered body without changing version.
        let source = visual
            .debug_bounds("artifact-tab-source")
            .expect("source tab");
        visual.simulate_click(source.center(), Default::default());
        settle(&mut visual);
        viewer.read_with(cx, |viewer, _| {
            assert_eq!(viewer.tab, Tab::Source);
            assert_eq!(viewer.shown.as_ref().unwrap().version, 2);
            assert!(viewer.body.is_some());
        });

        // Older versions are selectable and marked as not latest.
        let v1 = visual
            .debug_bounds("artifact-version-option-1")
            .expect("version 1");
        visual.simulate_click(v1.center(), Default::default());
        settle(&mut visual);
        viewer.read_with(cx, |viewer, _| {
            let shown = viewer.shown.as_ref().unwrap();
            assert_eq!(shown.version, 1);
            assert!(!shown.latest);
            assert!(shown.body.contains("First cut"));
        });
        let v2 = visual
            .debug_bounds("artifact-version-option-2")
            .expect("version 2");
        visual.simulate_click(v2.center(), Default::default());
        settle(&mut visual);
        viewer.read_with(cx, |viewer, _| {
            assert_eq!(viewer.shown.as_ref().unwrap().version, 2);
            assert!(viewer.shown.as_ref().unwrap().latest);
        });

        // Search narrows the list without touching the stored artifacts.
        viewer.update(cx, |viewer, cx| {
            viewer
                .query
                .update(cx, |input, cx| input.set_text("pipeline".into(), cx));
        });
        settle(&mut visual);
        viewer.read_with(cx, |viewer, _| {
            assert_eq!(viewer.list.len(), 1);
            assert_eq!(viewer.list[0].id, "pipeline");
        });
        assert!(visual.debug_bounds("artifact-list-item-pipeline").is_some());
        assert!(visual.debug_bounds("artifact-list-item-report").is_none());
        viewer.update(cx, |viewer, cx| {
            viewer
                .query
                .update(cx, |input, cx| input.set_text(String::new(), cx));
        });
        settle(&mut visual);
        viewer.read_with(cx, |viewer, _| assert_eq!(viewer.list.len(), 2));

        // Project scope includes other threads in the same project, not other
        // projects; All includes everything.
        let project = visual
            .debug_bounds("artifact-scope-project")
            .expect("project scope");
        visual.simulate_click(project.center(), Default::default());
        settle(&mut visual);
        viewer.read_with(cx, |viewer, _| {
            assert_eq!(viewer.list.len(), 3);
            assert!(viewer.list.iter().any(|item| item.id == "extra"));
            assert!(!viewer.list.iter().any(|item| item.id == "outside"));
        });
        let all = visual
            .debug_bounds("artifact-scope-all")
            .expect("all scope");
        visual.simulate_click(all.center(), Default::default());
        settle(&mut visual);
        viewer.read_with(cx, |viewer, _| {
            assert_eq!(viewer.list.len(), 4);
            assert!(viewer.list.iter().any(|item| item.id == "outside"));
        });
        let thread = visual
            .debug_bounds("artifact-scope-thread")
            .expect("thread scope");
        visual.simulate_click(thread.center(), Default::default());
        settle(&mut visual);
        viewer.read_with(cx, |viewer, _| assert_eq!(viewer.list.len(), 2));

        // Opening from a chat card selects that artifact even if hidden by scope.
        viewer.update(cx, |viewer, cx| {
            viewer.scope = Scope::Thread;
            viewer.list.clear();
            viewer.selected = None;
            viewer.open_artifact("extra".into(), cx);
        });
        settle(&mut visual);
        viewer.read_with(cx, |viewer, _| {
            assert_eq!(viewer.selected.as_deref(), Some("extra"));
            assert_eq!(viewer.scope, Scope::All);
        });
    }

    #[gpui::test]
    fn viewer_renames_deletes_copies_exports_and_tracks_live_versions(
        cx: &mut gpui::TestAppContext,
    ) {
        let raw = Store::open_desktop(std::path::Path::new(":memory:")).unwrap();
        let session = raw.create("codex", "/repo").unwrap();
        let store: Database = Arc::new(Mutex::new(raw));
        publish(
            &store,
            &session,
            "report",
            ArtifactKind::Document,
            "Release report",
            "# Release\n\nFirst cut.",
        );

        let (viewer, window, mut visual) = open_window(cx, &store, &session);
        window
            .update(&mut visual, |host, window, cx| {
                host.0
                    .update(cx, |viewer, cx| viewer.open_gallery(window, cx));
            })
            .unwrap();
        settle(&mut visual);
        viewer.read_with(cx, |viewer, _| {
            assert_eq!(viewer.selected.as_deref(), Some("report"));
        });

        // Copy puts the visible version on the clipboard.
        let copy = visual
            .debug_bounds("artifact-copy-button")
            .expect("copy button");
        visual.simulate_click(copy.center(), Default::default());
        settle(&mut visual);
        assert_eq!(
            visual
                .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
                .as_deref(),
            Some("# Release\n\nFirst cut.")
        );

        // Rename persists and updates the list and header.
        let rename = visual
            .debug_bounds("artifact-rename-button")
            .expect("rename button");
        visual.simulate_click(rename.center(), Default::default());
        settle(&mut visual);
        viewer.update(cx, |viewer, cx| {
            viewer.rename.update(cx, |input, cx| {
                input.set_text("Rollout plan".into(), cx);
            });
            viewer.save_rename(cx);
        });
        settle(&mut visual);
        assert_eq!(
            locked(&store)
                .unwrap()
                .artifact("report")
                .unwrap()
                .unwrap()
                .title,
            "Rollout plan"
        );
        viewer.read_with(cx, |viewer, _| {
            assert!(!viewer.renaming);
            assert_eq!(viewer.shown.as_ref().unwrap().title, "Rollout plan");
            assert_eq!(viewer.list[0].title, "Rollout plan");
        });

        // A live publication updates the selected latest version in place.
        revise(&store, &session, "report", "# Release\n\nSecond cut.");
        viewer.update(cx, |viewer, cx| viewer.refresh(cx));
        settle(&mut visual);
        viewer.read_with(cx, |viewer, _| {
            let shown = viewer.shown.as_ref().unwrap();
            assert_eq!(shown.version, 2);
            assert!(shown.latest);
            assert!(shown.body.contains("Second cut"));
        });

        // Viewing an old version survives a later publication without jumping.
        viewer.update(cx, |viewer, cx| viewer.select_version(1, cx));
        settle(&mut visual);
        revise(&store, &session, "report", "# Release\n\nThird cut.");
        viewer.update(cx, |viewer, cx| viewer.refresh(cx));
        settle(&mut visual);
        viewer.read_with(cx, |viewer, _| {
            let shown = viewer.shown.as_ref().unwrap();
            assert_eq!(shown.version, 1);
            assert!(!shown.latest);
            assert_eq!(viewer.detail.as_ref().unwrap().version, 3);
            assert_eq!(viewer.versions.len(), 3);
        });

        // Export writes the source to the chosen path.
        let export_path = std::env::temp_dir().join(format!(
            "native-code-artifact-export-{}-{}.md",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let target = export_path.clone();
        viewer.update(cx, |viewer, cx| viewer.export(cx));
        cx.simulate_new_path_selection(move |_| Some(target.clone()));
        settle(&mut visual);
        assert_eq!(
            std::fs::read_to_string(&export_path).unwrap(),
            "# Release\n\nFirst cut."
        );
        let _ = std::fs::remove_file(&export_path);

        // Delete removes the artifact and its versions, leaving an empty state.
        let delete = visual
            .debug_bounds("artifact-delete-button")
            .expect("delete button");
        visual.simulate_click(delete.center(), Default::default());
        settle(&mut visual);
        let confirm = visual
            .debug_bounds("artifact-delete-confirm-button")
            .expect("delete confirmation");
        visual.simulate_click(confirm.center(), Default::default());
        settle(&mut visual);
        assert!(
            locked(&store)
                .unwrap()
                .artifact("report")
                .unwrap()
                .is_none()
        );
        viewer.read_with(cx, |viewer, _| {
            assert!(viewer.selected.is_none());
            assert!(viewer.detail.is_none());
            assert!(viewer.list.is_empty());
        });
        assert!(visual.debug_bounds("artifact-list-item-report").is_none());
    }
}
