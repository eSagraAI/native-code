//! Persistent browser history and bookmarks, stored beside the isolated profile.
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const HISTORY_LIMIT: usize = 600;
pub const BOOKMARK_LIMIT: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visited_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
    pub created_at: u64,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Default, Serialize, Deserialize)]
struct HistoryFile {
    entries: VecDeque<HistoryEntry>,
}

pub struct HistoryStore {
    path: PathBuf,
    entries: VecDeque<HistoryEntry>,
}

impl HistoryStore {
    pub fn load(root: &Path) -> Self {
        let path = root.join("history.json");
        let entries = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<HistoryFile>(&bytes).ok())
            .map(|file| file.entries)
            .unwrap_or_default();
        Self { path, entries }
    }

    pub fn record(&mut self, url: &str, title: &str) {
        if !is_recordable(url) {
            return;
        }
        let title = title.trim();
        // A single page often emits several title or URL updates; fold them
        // into one visit while keeping the most recent position.
        if let Some(existing) = self.entries.iter_mut().find(|entry| entry.url == url) {
            existing.title = if title.is_empty() {
                existing.title.clone()
            } else {
                title.to_owned()
            };
            let updated = existing.clone();
            self.entries.retain(|entry| entry.url != url);
            self.entries.push_front(updated);
        } else {
            self.entries.push_front(HistoryEntry {
                url: url.to_owned(),
                title: title.to_owned(),
                visited_at: now_ms(),
            });
        }
        while self.entries.len() > HISTORY_LIMIT {
            self.entries.pop_back();
        }
        self.save();
    }

    pub fn set_title(&mut self, url: &str, title: &str) {
        if title.trim().is_empty() {
            return;
        }
        let changed = if let Some(entry) = self.entries.iter_mut().find(|entry| entry.url == url) {
            if entry.title != title.trim() {
                entry.title = title.trim().to_owned();
                true
            } else {
                false
            }
        } else {
            false
        };
        if changed {
            self.save();
        }
    }

    #[cfg(test)]
    pub fn entries(&self) -> Vec<HistoryEntry> {
        self.entries.iter().cloned().collect()
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<HistoryEntry> {
        let needle = query.trim().to_lowercase();
        self.entries
            .iter()
            .filter(|entry| {
                needle.is_empty()
                    || entry.url.to_lowercase().contains(&needle)
                    || entry.title.to_lowercase().contains(&needle)
            })
            .take(limit)
            .cloned()
            .collect()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.save();
    }

    fn save(&self) {
        let file = HistoryFile {
            entries: self.entries.clone(),
        };
        write_json(&self.path, &file);
    }
}

#[derive(Default, Serialize, Deserialize)]
struct BookmarksFile {
    bookmarks: Vec<Bookmark>,
}

pub struct BookmarkStore {
    path: PathBuf,
    bookmarks: Vec<Bookmark>,
}

impl BookmarkStore {
    pub fn load(root: &Path) -> Self {
        let path = root.join("bookmarks.json");
        let bookmarks = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<BookmarksFile>(&bytes).ok())
            .map(|file| file.bookmarks)
            .unwrap_or_default();
        Self { path, bookmarks }
    }

    pub fn list(&self) -> Vec<Bookmark> {
        self.bookmarks.clone()
    }

    pub fn contains(&self, url: &str) -> bool {
        self.bookmarks.iter().any(|bookmark| bookmark.url == url)
    }

    pub fn add(&mut self, url: &str, title: &str) -> Result<(), String> {
        if !is_recordable(url) {
            return Err("Only http and https pages can be bookmarked.".into());
        }
        let title = if title.trim().is_empty() {
            url.to_owned()
        } else {
            title.trim().to_owned()
        };
        if let Some(existing) = self.bookmarks.iter_mut().find(|b| b.url == url) {
            existing.title = title;
        } else {
            if self.bookmarks.len() >= BOOKMARK_LIMIT {
                self.bookmarks.remove(0);
            }
            self.bookmarks.insert(
                0,
                Bookmark {
                    url: url.to_owned(),
                    title,
                    created_at: now_ms(),
                },
            );
        }
        self.save();
        Ok(())
    }

    pub fn remove(&mut self, url: &str) -> bool {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|bookmark| bookmark.url != url);
        let removed = self.bookmarks.len() != before;
        if removed {
            self.save();
        }
        removed
    }

    fn save(&self) {
        let file = BookmarksFile {
            bookmarks: self.bookmarks.clone(),
        };
        write_json(&self.path, &file);
    }
}

fn is_recordable(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")) && url.len() <= 4096
}

fn write_json(path: &Path, value: &impl Serialize) {
    let Some(parent) = path.parent() else {
        return;
    };
    let _ = std::fs::create_dir_all(parent);
    let Ok(bytes) = serde_json::to_vec(value) else {
        return;
    };
    let temp = path.with_extension("json.tmp");
    if std::fs::write(&temp, bytes).is_ok() {
        let _ = std::fs::rename(&temp, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "native-code-browser-{name}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn history_deduplicates_urls_and_persists_across_loads() {
        let root = temp_root("history");
        let mut store = HistoryStore::load(&root);
        store.record("about:blank", "Blank");
        store.record("https://example.com/a", "A");
        store.record("https://example.com/b", "B");
        store.record("https://example.com/a", "A updated");
        let entries = store.entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].url, "https://example.com/a");
        assert_eq!(entries[0].title, "A updated");
        let reloaded = HistoryStore::load(&root);
        assert_eq!(reloaded.entries(), entries);
        assert_eq!(reloaded.search("updated", 10).len(), 1);
        let mut reloaded = reloaded;
        reloaded.clear();
        assert!(HistoryStore::load(&root).entries().is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn bookmarks_toggle_and_reject_non_web_urls() {
        let root = temp_root("bookmarks");
        let mut store = BookmarkStore::load(&root);
        assert!(store.add("file:///secret", "x").is_err());
        store.add("https://example.com", "Example").unwrap();
        store.add("https://example.com", "Example 2").unwrap();
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].title, "Example 2");
        assert!(store.contains("https://example.com"));
        let reloaded = BookmarkStore::load(&root);
        assert!(reloaded.contains("https://example.com"));
        let mut store = reloaded;
        assert!(store.remove("https://example.com"));
        assert!(!store.remove("https://example.com"));
        let _ = std::fs::remove_dir_all(root);
    }
}
