//! Read selected Mono work metadata in the background, once per source revision.
use super::*;
/// Each thread session's revision.
type Revision = Vec<(i64, (u64, u64, u64))>;
#[derive(Default)]
pub(super) struct Cache {
    revisions: HashMap<String, Revision>,
    pending: HashSet<String>,
    checked: HashMap<String, std::time::Instant>,
    pub(super) documents: HashMap<String, mono::Document>,
    pub(super) loading_documents: HashSet<String>,
}
/// Whether `id` is a document `mono`'s chat projection carries whole, rather
/// than one read from the shared store.
pub(super) fn inline_document(mono: &Mono, id: &str) -> bool {
    mono.documents.iter().any(|d| {
        d.id == id
            && (d.kind == "visual" || !mono.desktop_document_ids.iter().any(|source| source == id))
    })
}
impl Monos {
    /// The shared store no longer has `id`: drop its cached body and readers,
    /// and send any page or remembered view showing it back to the Documents
    /// list. The chat's reference to it can outlive the record.
    pub(super) fn forget_document(&mut self, id: &str, cx: &mut Context<Self>) {
        self.work.documents.remove(id);
        self.documents.remove(id);
        self.html_documents.remove(id);
        self.visual_documents.remove(id);
        let route = Some(Route::Document(id.into()));
        if self.route == route {
            self.route = None;
            self.overview_tab = OverviewTab::Documents;
        }
        for view in self.panel_views.values_mut() {
            if view.route == route {
                view.route = None;
                view.tab = OverviewTab::Documents;
            }
        }
        cx.notify();
    }
    pub(super) fn open_document(&mut self, id: &str, cx: &mut Context<Self>) {
        // Visual documents carry their whole body from the chat projection.
        if self.current().is_some_and(|mono| inline_document(mono, id)) {
            return;
        }
        if !self.work.loading_documents.insert(id.into()) {
            return;
        }
        let store = self.store.clone();
        let id = id.to_owned();
        let target = id.clone();
        let task = cx
            .background_executor()
            .spawn(async move { locked(&store)?.mono_document(&target) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.work.loading_documents.remove(&id);
                match result {
                    Ok(Some(document)) => {
                        this.work.documents.insert(id.clone(), document);
                        this.documents.remove(&id);
                        this.html_documents.remove(&id);
                    }
                    Ok(None) => {
                        this.forget_document(&id, cx);
                        this.error = Some("Document unavailable. It may have been deleted.".into());
                    }
                    Err(error) => {
                        this.error = Some(format!("Could not open this document: {error}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn refresh_work(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.work.pending.contains(id)
            || self
                .work
                .checked
                .get(id)
                .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        let sessions: Vec<i64> = self
            .roster
            .get(id)
            .map_or_else(Vec::new, |m| m.thread_sessions().collect());
        if sessions.is_empty() {
            return;
        }
        self.work.pending.insert(id.into());
        self.work
            .checked
            .insert(id.into(), std::time::Instant::now());
        let previous = self.work.revisions.get(id).cloned();
        let store = self.store.clone();
        let id = id.to_owned();
        let work = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            let mut revision = Revision::new();
            for &session in &sessions {
                if let Some(found) = db.mono_work_revision(session)? {
                    revision.push((session, found));
                }
            }
            let mut data = Vec::new();
            if !revision.is_empty() && previous.as_ref() != Some(&revision) {
                for &(session, _) in &revision {
                    if let Some(work) = db.mono_work(session)? {
                        data.push((session, work));
                    }
                }
            }
            Ok::<_, String>((revision, data))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.work.pending.remove(&id);
                let (revision, data) = match result {
                    Ok(value) => value,
                    Err(error) => {
                        this.error = Some(format!("Could not refresh this Bot’s work: {error}"));
                        cx.notify();
                        return;
                    }
                };
                if !revision.is_empty() {
                    this.work.revisions.insert(id.clone(), revision);
                }
                if data.is_empty() {
                    return;
                }
                let Some(mono) = this.roster.get_mut(&id) else {
                    return;
                };
                // A thread reset while loading makes this read stale.
                if data
                    .iter()
                    .any(|(session, _)| mono.thread_of_session(*session).is_none())
                {
                    return;
                }
                let old_documents = mono.desktop_document_ids.clone();
                let changed = mono.apply_thread_work(data).unwrap_or(false);
                if changed {
                    // Replace readers whose body changed while they were open.
                    for id in old_documents
                        .iter()
                        .chain(mono.documents.iter().map(|d| &d.id))
                    {
                        this.documents.remove(id);
                        this.html_documents.remove(id);
                        this.visual_documents.remove(id);
                        this.work.documents.remove(id);
                    }
                    if this.active.as_deref() == Some(&id)
                        && let Some(Route::Document(document)) = this.route.clone()
                    {
                        this.open_document(&document, cx);
                    }
                    this.configure_chat(&id, cx);
                    this.refresh_cards(cx);
                    cx.emit(Changed);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
