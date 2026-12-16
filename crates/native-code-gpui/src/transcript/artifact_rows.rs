//! Artifact rows in the transcript: one live card per artifact in a turn, kept
//! updated from the local store as new publications arrive.
use super::*;
use crate::artifacts::card::{ArtifactCard, ArtifactChanged, Open};
use gpui::AnyElement;
use native_code_core::artifacts::{ArtifactCardRef, ROLE};

pub(crate) struct OpenArtifact(pub String);
impl gpui::EventEmitter<OpenArtifact> for TranscriptView {}

pub(super) struct CachedArtifact {
    pub(super) card: Entity<ArtifactCard>,
    _events: Vec<gpui::Subscription>,
}

fn parse_at(source: &[Row], at: usize) -> Option<ArtifactCardRef> {
    let row = source.get(at)?;
    if row.role != ROLE || !row.first {
        return None;
    }
    let end = (at + 1..source.len())
        .find(|&ix| source[ix].first)
        .unwrap_or(source.len());
    let text: String = source[at..end]
        .iter()
        .map(|row| row.text.as_str())
        .collect();
    serde_json::from_str(&text).ok()
}

/// The card stays at the artifact's first position in a turn while carrying
/// the latest snapshot published in that turn. Later turns that update the
/// same artifact get their own card.
pub(super) fn resolve(
    source: &[Row],
    at: usize,
    turn: usize,
    turn_end: usize,
    current: &ArtifactCardRef,
) -> Option<ArtifactCardRef> {
    let mut latest = current.clone();
    let mut ix = turn;
    while ix < turn_end {
        if ix != at
            && source
                .get(ix)
                .is_some_and(|row| row.first && row.role == ROLE)
            && let Some(candidate) = parse_at(source, ix)
        {
            if candidate.id != current.id {
                ix += 1;
                continue;
            }
            if ix < at {
                return None;
            }
            latest = candidate;
        }
        ix += 1;
    }
    Some(latest)
}

impl TranscriptView {
    pub(super) fn artifact_row(
        &mut self,
        message: usize,
        reference: Arc<ArtifactCardRef>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(cached) = self.artifact_cards.get(&message) {
            cached
                .card
                .update(cx, |card, cx| card.set_reference((*reference).clone(), cx));
        } else {
            let store = self.store.clone();
            let card = cx.new(|cx| ArtifactCard::new(store, (*reference).clone(), cx));
            let changed = cx.subscribe(&card, |this, _, _: &ArtifactChanged, cx| {
                this.remeasure_artifact_rows();
                cx.notify();
            });
            let opened = cx.subscribe(&card, |_this, _, event: &Open, cx| {
                cx.emit(OpenArtifact(event.0.clone()));
            });
            self.artifact_cards.insert(
                message,
                CachedArtifact {
                    card: card.clone(),
                    _events: vec![changed, opened],
                },
            );
        }
        let card = self.artifact_cards[&message].card.clone();
        div()
            .w_full()
            .min_w_0()
            .py_2()
            .child(card)
            .into_any_element()
    }

    pub(super) fn remeasure_artifact_rows(&mut self) {
        for (ix, row) in self.rows.iter().enumerate() {
            if matches!(row.body, Body::Artifact(_)) {
                self.list.remeasure_items(ix..ix + 1);
            }
        }
    }

    /// Cards hold the artifact's current state from the store; reload them
    /// after a viewer rename/delete or when a streaming turn settles.
    pub(crate) fn reload_artifact_cards(&mut self, cx: &mut Context<Self>) {
        for cached in self.artifact_cards.values() {
            cached.card.update(cx, |card, cx| card.reload(cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Database, locked};
    use gpui::{Bounds, TestAppContext, VisualTestContext, point, size};
    use native_code_core::artifacts::{Artifact, ArtifactDraft, ArtifactKind};
    use native_code_core::store::{Session, Store};
    use native_code_core::transcript::Transcript;
    use std::sync::{Arc, Mutex};

    fn publish(store: &Database, session: &Session, id: Option<&str>, body: &str) -> Artifact {
        locked(store)
            .unwrap()
            .publish_artifact(
                ArtifactDraft {
                    id: id.map(str::to_owned),
                    kind: Some(ArtifactKind::Document),
                    title: Some("Release report".into()),
                    summary: Some("Rollout checklist".into()),
                    body: Some(body.into()),
                    ..Default::default()
                },
                session.id,
                &session.cwd,
                "codex",
            )
            .unwrap()
    }

    fn artifact_row(artifact: &Artifact) -> Row {
        Row {
            role: ROLE.into(),
            text: serde_json::to_string(&ArtifactCardRef::of(artifact)).unwrap(),
            first: true,
            sent_at: None,
        }
    }

    fn tool_row() -> Row {
        let mut call = ToolCall::new("read", "Read");
        call.input = r#"{"file_path":"ops/deploys.json"}"#.into();
        call.state = native_code_core::tool::ToolState::Completed;
        Row {
            role: "tool".into(),
            text: serde_json::to_string(&call).unwrap(),
            first: true,
            sent_at: None,
        }
    }

    fn row(role: &str, text: &str) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }

    #[gpui::test]
    fn artifact_card_stays_visible_dedupes_live_updates_and_opens(cx: &mut TestAppContext) {
        let raw = Store::open_desktop(std::path::Path::new(":memory:")).unwrap();
        let session = raw.create("codex", "/repo").unwrap();
        let store: Database = Arc::new(Mutex::new(raw));
        let first = publish(&store, &session, Some("report"), "# Report\n\nFirst cut.");
        let rows = vec![
            row("user", "Write the release report"),
            tool_row(),
            artifact_row(&first),
            row("assistant", "The report is ready."),
        ];
        let view = cx.new(|cx| {
            let mut view = TranscriptView::new();
            view.set_store(store.clone());
            view.patch(0, rows.clone(), cx);
            view
        });
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = opened.clone();
        let _subscription = cx.update(|cx| {
            cx.subscribe(&view, move |_, event: &OpenArtifact, _| {
                sink.borrow_mut().push(event.0.clone());
            })
        });
        let window = cx.update(|cx| {
            cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(720.)),
                    ))),
                    ..Default::default()
                },
                |_, _| view.clone(),
            )
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        for _ in 0..4 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("artifact-card-report").is_some());
        assert!(visual.debug_bounds("artifact-preview-report").is_some());
        assert!(
            view.read_with(cx, |view, _| {
                view.rows
                    .iter()
                    .filter(|row| matches!(row.body, Body::Artifact(_)))
                    .count()
            }) == 1,
            "the artifact card stays visible while surrounding work folds"
        );

        // A later snapshot in the same turn keeps the first position and
        // carries the latest version into the same card.
        let second = publish(&store, &session, Some("report"), "# Report\n\nSecond cut.");
        view.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Write the release report"),
                    tool_row(),
                    artifact_row(&first),
                    artifact_row(&second),
                    row("assistant", "The report is ready."),
                ],
                cx,
            );
        });
        for _ in 0..4 {
            visual.run_until_parked();
        }
        view.read_with(cx, |view, _| {
            let cards: Vec<_> = view
                .rows
                .iter()
                .filter_map(|row| match &row.body {
                    Body::Artifact(reference) => Some(reference.clone()),
                    _ => None,
                })
                .collect();
            assert_eq!(cards.len(), 1);
            assert_eq!(cards[0].version, 2);
            let message_start = view
                .rows
                .iter()
                .find(|row| matches!(row.body, Body::Artifact(_)))
                .map(|row| view.messages[row.message].start)
                .unwrap();
            assert_eq!(
                view.artifact_cards[&message_start]
                    .card
                    .read_with(cx, |card, _| card.loaded_version()),
                Some(2)
            );
        });

        // Opening from the card emits the viewer request with its id.
        let open = visual
            .debug_bounds("artifact-open-button-report")
            .expect("open button");
        visual.simulate_click(open.center(), Default::default());
        for _ in 0..3 {
            visual.run_until_parked();
        }
        assert_eq!(opened.borrow().as_slice(), ["report".to_owned()]);

        // A stored artifact row survives a save/load round trip in the desktop
        // schema and rebuilds the same card after reopening.
        let mut transcript = Transcript::default();
        for row in [
            row("user", "Write the release report"),
            artifact_row(&second),
            row("assistant", "Done."),
        ] {
            transcript.rows.push(row);
        }
        locked(&store)
            .unwrap()
            .write_rows(session.id, 0, &transcript.rows)
            .unwrap();
        let saved = locked(&store).unwrap().load(session.id).unwrap();
        assert!(saved.rows.iter().any(|row| row.role == ROLE));
        let reopened = cx.new(|cx| {
            let mut view = TranscriptView::new();
            view.set_store(store.clone());
            view.patch(0, saved.rows, cx);
            view
        });
        assert_eq!(
            reopened.read_with(cx, |view, _| {
                view.rows
                    .iter()
                    .filter(|row| matches!(row.body, Body::Artifact(_)))
                    .count()
            }),
            1
        );
    }
}
