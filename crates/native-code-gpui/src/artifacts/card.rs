//! Native chat card for a published artifact: header with kind, version and
//! live state, a real content preview and actions to copy or open the viewer.
use super::{ArtifactBody, BodyMode, chip, kind_icon, kind_tone, relative_time};
use crate::runtime::{Database, locked};
use crate::theme::*;
use gpui::{
    AnyElement, ClipboardItem, Context, Entity, EventEmitter, FontWeight, Role, SharedString,
    Window, div, prelude::*, px,
};
use native_code_core::artifacts::{Artifact, ArtifactCardRef, ArtifactKind};

pub(crate) struct Open(pub String);
pub(crate) struct ArtifactChanged;
impl EventEmitter<Open> for ArtifactCard {}
impl EventEmitter<ArtifactChanged> for ArtifactCard {}

pub(crate) struct ArtifactCard {
    store: Option<Database>,
    reference: ArtifactCardRef,
    artifact: Option<Artifact>,
    body: Option<Entity<ArtifactBody>>,
    loading: bool,
    error: Option<String>,
    copied: bool,
    copy_serial: u64,
    requests: u64,
}

impl ArtifactCard {
    pub(crate) fn new(
        store: Option<Database>,
        reference: ArtifactCardRef,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            store,
            reference,
            artifact: None,
            body: None,
            loading: false,
            error: None,
            copied: false,
            copy_serial: 0,
            requests: 0,
        };
        this.load(cx);
        this
    }

    /// Re-read the artifact from the store, for example after the viewer
    /// renames or deletes it, or when a streaming turn settles.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
    }

    pub(crate) fn set_reference(&mut self, reference: ArtifactCardRef, cx: &mut Context<Self>) {
        if self.reference.same_snapshot(&reference)
            && (self.artifact.is_some() || self.loading || self.error.is_some())
        {
            return;
        }
        self.reference = reference;
        self.load(cx);
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            self.loading = false;
            self.error = Some("Artifact storage is unavailable here.".into());
            cx.emit(ArtifactChanged);
            cx.notify();
            return;
        };
        let id = self.reference.id.clone();
        self.loading = true;
        self.error = None;
        self.requests = self.requests.wrapping_add(1);
        let generation = self.requests;
        let work = cx
            .background_executor()
            .spawn(async move { locked(&store)?.artifact(&id) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.requests != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(Some(artifact)) => {
                        let changed = this.artifact.as_ref().is_none_or(|old| {
                            old.version != artifact.version
                                || old.updated_at != artifact.updated_at
                                || old.streaming != artifact.streaming
                                || old.title != artifact.title
                                || old.summary != artifact.summary
                                || old.language != artifact.language
                                || old.body != artifact.body
                        });
                        this.artifact = Some(artifact.clone());
                        this.error = None;
                        if changed || this.body.is_none() {
                            if let Some(body) = this.body.as_ref() {
                                let id = artifact.id.clone();
                                let language = artifact.language.clone();
                                let content = artifact.body.clone();
                                body.update(cx, |body, cx| {
                                    body.update(&id, &language, &content, true, cx);
                                    cx.notify();
                                });
                            } else {
                                let id = artifact.id.clone();
                                let language = artifact.language.clone();
                                let content = artifact.body.clone();
                                let kind = artifact.kind;
                                let view = cx.new(|cx| {
                                    ArtifactBody::new(
                                        &id,
                                        kind,
                                        &language,
                                        &content,
                                        BodyMode::Preview,
                                        true,
                                        cx,
                                    )
                                });
                                this.body = Some(view);
                            }
                        }
                    }
                    Ok(None) => {
                        this.artifact = None;
                        this.body = None;
                        this.error = Some("This artifact is no longer available.".into());
                    }
                    Err(error) => {
                        this.error = Some(format!("Could not load this artifact: {error}"));
                    }
                }
                cx.emit(ArtifactChanged);
                cx.notify();
            });
        })
        .detach();
    }

    fn open(&mut self, cx: &mut Context<Self>) {
        cx.emit(Open(self.reference.id.clone()));
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(artifact) = &self.artifact else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(artifact.body.clone()));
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
}

struct HeaderInfo {
    kind: ArtifactKind,
    title: String,
    summary: String,
    version: u64,
    streaming: bool,
    updated_at: u64,
    id: String,
}

fn kind_header(info: HeaderInfo, cx: &mut Context<ArtifactCard>) -> AnyElement {
    let HeaderInfo {
        kind,
        title,
        summary,
        version,
        streaming,
        updated_at,
        id,
    } = info;
    let tone = kind_tone(kind);
    let title_id = id.clone();
    let summary_id = id.clone();
    let version_id = id.clone();
    let open_id = id.clone();
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .py(px(11.))
        .child(
            div()
                .size(px(30.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(9.))
                .bg(tone.opacity(if is_light() { 0.1 } else { 0.14 }))
                .border_1()
                .border_color(tone.opacity(if is_light() { 0.16 } else { 0.22 }))
                .child(icon(kind_icon(kind), 15.).text_color(tone)),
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
                        .gap(px(7.))
                        .min_w_0()
                        .child(
                            div()
                                .debug_selector(move || format!("artifact-title-{title_id}"))
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(px(13.5))
                                .line_height(px(18.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(content(0.95))
                                .child(title),
                        )
                        .child(chip(kind.label(), tone))
                        .child(
                            div()
                                .debug_selector(move || format!("artifact-version-{version_id}"))
                                .flex_shrink_0()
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
                        .when(streaming, |d| {
                            let live_id = id.clone();
                            d.child(
                                div()
                                    .debug_selector(move || format!("artifact-live-{live_id}"))
                                    .flex_shrink_0()
                                    .child(chip("Updating", accent_text())),
                            )
                        }),
                )
                .when(!summary.is_empty(), |d| {
                    d.child(
                        div()
                            .debug_selector(move || format!("artifact-summary-{summary_id}"))
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(px(18.))
                            .text_color(content(0.68))
                            .child(summary),
                    )
                })
                .when(updated_at > 0, |d| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(content(0.42))
                            .child(format!("Updated {}", relative_time(updated_at))),
                    )
                }),
        )
        .child(
            div()
                .id(SharedString::from(format!("artifact-open-{open_id}")))
                .debug_selector({
                    let open_id = id.clone();
                    move || format!("artifact-open-button-{open_id}")
                })
                .role(Role::Button)
                .aria_label("Open artifact in viewer")
                .cursor_pointer()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(5.))
                .h(px(28.))
                .px(px(10.))
                .rounded(px(8.))
                .border_1()
                .border_color(content(0.12))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(0.82))
                .hover(|style| style.bg(content(0.08)).border_color(content(0.22)))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, _, cx| this.open(cx)))
                .child(icon("external-link", 13.).text_color(content(0.6)))
                .child("Open"),
        )
        .into_any_element()
}

#[cfg(test)]
impl ArtifactCard {
    pub(crate) fn loaded_version(&self) -> Option<u64> {
        self.artifact.as_ref().map(|artifact| artifact.version)
    }

    pub(crate) fn preview_ready(&self) -> bool {
        self.body.is_some()
    }
}

impl gpui::Render for ArtifactCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self
            .artifact
            .as_ref()
            .map_or(self.reference.kind, |artifact| artifact.kind);
        let title = self
            .artifact
            .as_ref()
            .map_or(self.reference.title.clone(), |artifact| {
                artifact.title.clone()
            });
        let summary = self
            .artifact
            .as_ref()
            .map_or(self.reference.summary.clone(), |artifact| {
                artifact.summary.clone()
            });
        let version = self
            .artifact
            .as_ref()
            .map_or(self.reference.version, |artifact| artifact.version);
        let streaming = self
            .artifact
            .as_ref()
            .map_or(self.reference.streaming, |artifact| artifact.streaming);
        let updated_at = self
            .artifact
            .as_ref()
            .map_or(self.reference.updated_at, |artifact| artifact.updated_at);
        let language = self
            .artifact
            .as_ref()
            .map_or(self.reference.language.clone(), |artifact| {
                artifact.language.clone()
            });
        let author = self
            .artifact
            .as_ref()
            .map(|artifact| artifact.author.clone())
            .unwrap_or_default();
        let id = self.reference.id.clone();
        let card_id = id.clone();
        let preview_id = id.clone();
        let footer_id = id.clone();
        let copy_id = id.clone();
        let tone = kind_tone(kind);
        let can_copy = self.artifact.is_some();

        let header = kind_header(
            HeaderInfo {
                kind,
                title: title.clone(),
                summary,
                version,
                streaming,
                updated_at,
                id: id.clone(),
            },
            cx,
        );

        let preview: Option<AnyElement> = if let Some(body) = &self.body {
            let view = body.clone();
            let height = match kind {
                ArtifactKind::Document | ArtifactKind::Code => Some(150.),
                ArtifactKind::Mermaid => Some(210.),
                ArtifactKind::Visual => None,
                ArtifactKind::Image => None,
            };
            Some(
                div()
                    .debug_selector(move || format!("artifact-preview-{preview_id}"))
                    .w_full()
                    .min_w_0()
                    .border_t_1()
                    .border_color(content(0.06))
                    .bg(content(0.018))
                    .overflow_hidden()
                    .when_some(height, |d, height| d.h(px(height)))
                    .when(height.is_none(), |d| d.max_h(px(300.)))
                    .px(px(10.))
                    .py(px(8.))
                    .child(view)
                    .into_any_element(),
            )
        } else if let Some(error) = &self.error {
            let error_id = id.clone();
            Some(
                div()
                    .debug_selector(move || format!("artifact-error-{error_id}"))
                    .w_full()
                    .min_w_0()
                    .border_t_1()
                    .border_color(content(0.06))
                    .px(px(12.))
                    .py(px(10.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.55))
                    .child(error.clone())
                    .into_any_element(),
            )
        } else {
            None
        };

        let author_label = if author.is_empty() {
            "agent"
        } else {
            author.as_str()
        };
        let meta = if language.trim().is_empty() {
            format!("{} · {} · v{version}", kind.label(), author_label)
        } else {
            format!(
                "{} · {} · {} · v{version}",
                kind.label(),
                language,
                author_label
            )
        };
        let footer = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(7.))
            .border_t_1()
            .border_color(content(0.06))
            .child(
                div()
                    .debug_selector(move || format!("artifact-footer-{footer_id}"))
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(content(0.48))
                    .child(meta),
            )
            .child(
                div()
                    .id(SharedString::from(format!("artifact-copy-{copy_id}")))
                    .debug_selector(move || format!("artifact-copy-{copy_id}"))
                    .role(Role::Button)
                    .aria_label(if self.copied {
                        "Copied"
                    } else {
                        "Copy artifact"
                    })
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .when(can_copy, |d| {
                        d.cursor_pointer()
                            .hover(|style| style.bg(content(0.08)).text_color(content(0.9)))
                    })
                    .when(!can_copy, |d| d.opacity(0.4))
                    .text_size(px(11.5))
                    .text_color(content(0.62))
                    .child(
                        icon(
                            if self.copied {
                                "check"
                            } else {
                                "response-copy"
                            },
                            12.,
                        )
                        .text_color(if self.copied {
                            tone
                        } else {
                            content(0.55)
                        }),
                    )
                    .child(if self.copied { "Copied" } else { "Copy" })
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.artifact.is_some() {
                            this.copy(cx);
                        }
                    })),
            );

        div()
            .id(SharedString::from(format!("artifact-card-{card_id}")))
            .debug_selector({
                let card_id = card_id.clone();
                move || format!("artifact-card-{card_id}")
            })
            .role(Role::Group)
            .aria_label(format!(
                "{} artifact {}, version {}",
                kind.label(),
                title,
                version
            ))
            .w_full()
            .min_w_0()
            .rounded(px(14.))
            .border_1()
            .border_color(content(if is_light() { 0.1 } else { 0.09 }))
            .bg(content(if is_light() { 0.028 } else { 0.035 }))
            .overflow_hidden()
            .flex()
            .flex_col()
            .hover(|style| style.border_color(content(0.18)))
            .child(
                div()
                    .id(SharedString::from(format!("artifact-header-{}", id)))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.open(cx)))
                    .child(header),
            )
            .children(preview)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Database, locked};
    use gpui::{Bounds, TestAppContext, VisualTestContext, point, size};
    use std::sync::{Arc, Mutex};

    struct Host(Entity<ArtifactCard>);
    impl gpui::Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div().size_full().p(px(24.)).child(self.0.clone())
        }
    }

    fn publish(store: &Database, session: i64, id: Option<&str>, body: &str) -> Artifact {
        locked(store)
            .unwrap()
            .publish_artifact(
                native_code_core::artifacts::ArtifactDraft {
                    id: id.map(str::to_owned),
                    kind: Some(ArtifactKind::Document),
                    title: Some("Release report".into()),
                    summary: Some("Rollout checklist and risks".into()),
                    body: Some(body.into()),
                    ..Default::default()
                },
                session,
                "/repo",
                "codex",
            )
            .unwrap()
    }

    #[gpui::test]
    fn card_previews_updates_to_new_versions_copies_and_opens(cx: &mut TestAppContext) {
        let store =
            native_code_core::store::Store::open_desktop(std::path::Path::new(":memory:")).unwrap();
        let session = store.create("codex", "/repo").unwrap();
        let store: Database = Arc::new(Mutex::new(store));
        let first = publish(&store, session.id, Some("report"), "# Report\n\nFirst cut.");
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let card =
            cx.new(|cx| ArtifactCard::new(Some(store.clone()), ArtifactCardRef::of(&first), cx));
        let sink = opened.clone();
        let _subscription = cx.update(|cx| {
            cx.subscribe(&card, move |_, event: &Open, _| {
                sink.borrow_mut().push(event.0.clone());
            })
        });
        let window = cx.update(|cx| {
            cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(760.), px(640.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| Host(card.clone())),
            )
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(visual.debug_bounds("artifact-card-report").is_some());
        assert!(visual.debug_bounds("artifact-title-report").is_some());
        assert!(visual.debug_bounds("artifact-preview-report").is_some());
        assert!(visual.debug_bounds("artifact-version-report").is_some());
        assert_eq!(card.read_with(cx, |card, _| card.loaded_version()), Some(1));
        assert!(card.read_with(cx, |card, _| card.preview_ready()));

        // A new published version refreshes the same card in place.
        let second = publish(
            &store,
            session.id,
            Some("report"),
            "# Report\n\nSecond cut.",
        );
        assert_eq!(second.version, 2);
        card.update(cx, |card, cx| {
            card.set_reference(ArtifactCardRef::of(&second), cx);
        });
        visual.run_until_parked();
        assert_eq!(card.read_with(cx, |card, _| card.loaded_version()), Some(2));

        // Clipboard copy carries the latest body.
        let copy = visual
            .debug_bounds("artifact-copy-report")
            .expect("copy button");
        visual.simulate_click(copy.center(), Default::default());
        visual.run_until_parked();
        assert_eq!(
            visual
                .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
                .as_deref(),
            Some("# Report\n\nSecond cut.")
        );

        // The card's action opens the full viewer with its artifact id.
        let open = visual
            .debug_bounds("artifact-open-button-report")
            .expect("open button");
        visual.simulate_click(open.center(), Default::default());
        visual.run_until_parked();
        assert_eq!(opened.borrow().as_slice(), ["report".to_owned()]);
    }

    #[gpui::test]
    fn missing_artifact_card_degrades_gracefully(cx: &mut TestAppContext) {
        let store: Database = Arc::new(Mutex::new(
            native_code_core::store::Store::open_desktop(std::path::Path::new(":memory:")).unwrap(),
        ));
        let reference = ArtifactCardRef {
            id: "gone".into(),
            version: 1,
            kind: ArtifactKind::Document,
            title: "Removed report".into(),
            summary: "Was here".into(),
            language: String::new(),
            streaming: false,
            updated_at: 0,
        };
        let card = cx.new(|cx| ArtifactCard::new(Some(store), reference, cx));
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| cx.new(|_| Host(card.clone())))
                .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(visual.debug_bounds("artifact-card-gone").is_some());
        assert!(visual.debug_bounds("artifact-error-gone").is_some());
        assert!(!card.read_with(cx, |card, _| card.preview_ready()));
    }
}
