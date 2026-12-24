use super::*;
use native_code_core::mono::proactivity::{self, NoteInbox, Refusal};

/// The turn's runtime is the only writer of its rows, so a queued note has to
/// reach the saved chat even when the provider never answers.
#[test]
fn notes_queued_for_a_turn_are_saved_with_it_and_the_turn_then_refuses_more() {
    let dir = std::env::temp_dir().join(format!(
        "native-code-runtime-notes-{}",
        native_code_core::mono::new_id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open_desktop(&dir.join("sessions.db")).unwrap();
    let summary = store.create("codex", dir.to_str().unwrap()).unwrap();
    let session = summary.id;
    let store = Arc::new(Mutex::new(store));
    let inbox = NoteInbox::default();
    let card =
        proactivity::note_card(&serde_json::json!({"text": "Reviewing the diff"}), 1).unwrap();
    inbox.push(card.clone(), 3).unwrap();
    let (updates, receive) = async_channel::unbounded();
    let (_controls, control_rx) = std::sync::mpsc::channel();
    run_turn_using(
        TurnInput {
            summary,
            prompt: "Start working".into(),
            settings: Settings {
                text_only: true,
                notes: Some(inbox.clone()),
                ..Default::default()
            },
        },
        control_rx,
        store.clone(),
        Arc::new(AtomicBool::new(false)),
        updates,
        |_| None,
    );
    while receive.try_recv().is_ok_and(|update| !update.finished) {}
    let saved = locked(&store).unwrap().load(session).unwrap();
    let notes: Vec<_> = saved
        .rows
        .iter()
        .filter_map(proactivity::note_text)
        .collect();
    assert_eq!(notes, ["Reviewing the diff"], "{:?}", saved.rows);
    assert_eq!(inbox.push(card, 3), Err(Refusal::Closed));
    drop(store);
    let _ = std::fs::remove_dir_all(dir);
}
