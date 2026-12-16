//! Conversation-side ownership of the Artifacts viewer overlay and its
//! per-thread artifact count.
use super::*;

impl Conversation {
    pub(super) fn artifact_viewer(&self) -> AnyElement {
        self.artifacts.clone().into_any_element()
    }

    pub(crate) fn open_artifact(&mut self, id: String, cx: &mut Context<Self>) {
        self.artifacts
            .update(cx, |viewer, cx| viewer.open_artifact(id, cx));
        self.refresh_artifacts(cx);
        cx.notify();
    }

    pub(crate) fn toggle_artifacts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.artifacts.read(cx).is_open() {
            self.artifacts.update(cx, |viewer, cx| viewer.close(cx));
        } else {
            self.artifacts
                .update(cx, |viewer, cx| viewer.open_gallery(window, cx));
            self.refresh_artifacts(cx);
        }
        cx.notify();
    }

    pub(crate) fn close_artifacts(&mut self, cx: &mut Context<Self>) -> bool {
        if self.artifacts.read(cx).is_open() {
            self.artifacts.update(cx, |viewer, cx| viewer.close(cx));
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Refresh the toolbar count and, when open, the viewer after a
    /// publication, update or finished turn.
    pub(crate) fn refresh_artifacts(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let session = self.summary.id;
        let work = cx
            .background_executor()
            .spawn(async move { locked(&store)?.artifact_count(session) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(count) = result
                    && this.artifact_count != count
                {
                    this.artifact_count = count;
                    cx.notify();
                }
                if this.artifacts.read(cx).is_open() {
                    this.artifacts.update(cx, |viewer, cx| viewer.refresh(cx));
                }
            });
        })
        .detach();
    }
}
