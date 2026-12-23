//! Per-thread fixed notes, persisted in the store's key/value metadata so they
//! work identically on native and shared desktop databases and are removed
//! with the session.
use super::Store;
use crate::thread_notes::{clean_text, context, ThreadNote, MAX_NOTES};
use std::sync::Mutex;

static NOTES_LOCK: Mutex<()> = Mutex::new(());

fn key(session: i64) -> String {
    format!("thread-notes:{session}")
}

impl Store {
    /// Notes of a thread, oldest first.
    pub fn thread_notes(&self, session: i64) -> Result<Vec<ThreadNote>, String> {
        match self.setting(&key(session))? {
            None => Ok(Vec::new()),
            Some(raw) => serde_json::from_str(&raw)
                .map_err(|error| format!("Thread notes are unreadable: {error}")),
        }
    }

    fn save_thread_notes(&self, session: i64, notes: &[ThreadNote]) -> Result<(), String> {
        let raw = serde_json::to_string(notes).map_err(|error| error.to_string())?;
        self.save_setting(&key(session), &raw)
    }

    /// Adds a note unless one with the same normalized text already exists;
    /// retries return the existing note and never duplicate it.
    pub fn add_thread_note(&self, session: i64, text: &str) -> Result<ThreadNote, String> {
        let _guard = NOTES_LOCK.lock().map_err(|error| error.to_string())?;
        let text = clean_text(text)?;
        let notes = self.thread_notes(session)?;
        let normalized = crate::mono::memory::meta::normalize_text(&text);
        if let Some(existing) = notes
            .iter()
            .find(|note| crate::mono::memory::meta::normalize_text(&note.text) == normalized)
        {
            return Ok(existing.clone());
        }
        if notes.len() >= MAX_NOTES {
            return Err(format!(
                "This thread already has {MAX_NOTES} notes; delete one before adding another"
            ));
        }
        let now = crate::time::now_ms();
        let note = ThreadNote {
            id: format!("tnote-{}", &crate::mono::new_id()[..12]),
            text,
            created_at: now,
            updated_at: now,
        };
        let mut updated = notes;
        updated.push(note.clone());
        self.save_thread_notes(session, &updated)?;
        Ok(note)
    }

    pub fn update_thread_note(
        &self,
        session: i64,
        id: &str,
        text: &str,
    ) -> Result<ThreadNote, String> {
        let _guard = NOTES_LOCK.lock().map_err(|error| error.to_string())?;
        let text = clean_text(text)?;
        let mut notes = self.thread_notes(session)?;
        let note = notes
            .iter_mut()
            .find(|note| note.id == id)
            .ok_or("Thread note not found")?;
        if note.text == text {
            return Ok(note.clone());
        }
        note.text = text;
        note.updated_at = crate::time::now_ms();
        let updated = note.clone();
        self.save_thread_notes(session, &notes)?;
        Ok(updated)
    }

    pub fn delete_thread_note(&self, session: i64, id: &str) -> Result<ThreadNote, String> {
        let _guard = NOTES_LOCK.lock().map_err(|error| error.to_string())?;
        let mut notes = self.thread_notes(session)?;
        let index = notes
            .iter()
            .position(|note| note.id == id)
            .ok_or("Thread note not found")?;
        let removed = notes.remove(index);
        self.save_thread_notes(session, &notes)?;
        Ok(removed)
    }

    /// Compact `<thread_notes>` block for the thread's turns.
    pub fn thread_notes_context(&self, session: i64) -> Result<String, String> {
        Ok(context(&self.thread_notes(session)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn run_crud(store: &Store) {
        let session = store.create("codex", "/thread-notes-test").unwrap();
        assert!(store.thread_notes(session.id).unwrap().is_empty());
        let first = store
            .add_thread_note(session.id, "Keep the public API stable")
            .unwrap();
        assert!(first.id.starts_with("tnote-"));
        // Same note (case/punctuation cosmetic) is idempotent.
        let again = store
            .add_thread_note(session.id, "keep the public API stable.")
            .unwrap();
        assert_eq!(again.id, first.id);
        let second = store
            .add_thread_note(session.id, "Never write to main")
            .unwrap();
        let notes = store.thread_notes(session.id).unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].id, first.id);
        assert_eq!(notes[1].id, second.id);
        let updated = store
            .update_thread_note(session.id, &second.id, "Never push to main")
            .unwrap();
        assert_eq!(updated.text, "Never push to main");
        assert_eq!(
            store.thread_notes(session.id).unwrap()[1].text,
            "Never push to main"
        );
        assert!(store
            .update_thread_note(session.id, "missing", "x")
            .is_err());
        let removed = store.delete_thread_note(session.id, &first.id).unwrap();
        assert_eq!(removed.id, first.id);
        assert!(store.delete_thread_note(session.id, &first.id).is_err());
        let notes = store.thread_notes(session.id).unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].id, second.id);
        // Context is compact and carries the surviving note.
        let context = store.thread_notes_context(session.id).unwrap();
        assert!(context.contains("<thread_notes>"));
        assert!(context.contains("Never push to main"));
        // Limits and secret redaction.
        let secret = ["sk", "1234567890abcdefghijklmnop"].join("-");
        let masked = store
            .add_thread_note(session.id, &format!("token {secret}"))
            .unwrap();
        assert!(!masked.text.contains(&secret));
        assert!(store.add_thread_note(session.id, "  ").is_err());
        assert!(store.add_thread_note(session.id, &"x".repeat(501)).is_err());
        for n in 0..(MAX_NOTES - 2) {
            store
                .add_thread_note(session.id, &format!("filler note {n}"))
                .unwrap();
        }
        assert_eq!(store.thread_notes(session.id).unwrap().len(), MAX_NOTES);
        assert!(store.add_thread_note(session.id, "one too many").is_err());
    }

    #[test]
    fn thread_notes_crud_works_on_native_and_shared_stores() {
        let native = Store::open(Path::new(":memory:")).unwrap();
        run_crud(&native);
        let shared = Store::open_desktop(Path::new(":memory:")).unwrap();
        run_crud(&shared);
    }

    #[test]
    fn deleting_a_session_drops_its_thread_notes() {
        for shared in [false, true] {
            let mut store = if shared {
                Store::open_desktop(Path::new(":memory:")).unwrap()
            } else {
                Store::open(Path::new(":memory:")).unwrap()
            };
            let session = store.create("codex", "/delete-thread-notes").unwrap();
            store
                .add_thread_note(session.id, "will be removed")
                .unwrap();
            assert_eq!(store.thread_notes(session.id).unwrap().len(), 1);
            store.delete(session.id).unwrap();
            assert!(store.thread_notes(session.id).unwrap().is_empty());
        }
    }
}
