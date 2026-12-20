//! A Bot's daily log: short dated notes it keeps for continuity across
//! provider context rotations and long gaps. Stored in `DIARY.md` beside its
//! soul and memory, redacted like memory and bounded so it never bloats a turn.
use super::{files, memory};
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const FILE: &str = "DIARY.md";
/// Oldest entries are dropped once the log passes this many lines.
pub const MAX_ENTRIES: usize = 120;
pub const MAX_BYTES: usize = 16 * 1024;
/// How much of the latest diary travels in each turn's context.
pub const CONTEXT_CHARS: usize = 2000;
const ENTRY_MAX_CHARS: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub date: String,
    pub time: String,
    pub text: String,
}

fn clean(text: &str) -> Result<String, String> {
    // Diary notes travel in the prompt too, so forged context tags are
    // neutralized exactly like in memory.
    let text = memory::meta::neutralize_context_tags(text);
    let text = memory::redact(&text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() || text.chars().count() > ENTRY_MAX_CHARS {
        return Err(format!(
            "A diary entry must contain 1–{ENTRY_MAX_CHARS} characters"
        ));
    }
    Ok(text)
}

pub fn parse(text: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut date: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(day) = line.strip_prefix("## ") {
            let day = day.trim();
            date = (day.len() == 10 && day.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
                .then(|| day.to_string());
            continue;
        }
        let Some(day) = date.as_deref() else { continue };
        let Some(rest) = line.strip_prefix("- ") else {
            continue;
        };
        let Some((time, body)) = rest.split_once(" · ") else {
            continue;
        };
        let time = time.trim();
        let body = body.trim();
        if time.len() == 5
            && time.as_bytes()[2] == b':'
            && time
                .bytes()
                .enumerate()
                .all(|(i, b)| i == 2 || b.is_ascii_digit())
            && !body.is_empty()
        {
            entries.push(Entry {
                date: day.to_string(),
                time: time.to_string(),
                text: body.to_string(),
            });
        }
    }
    entries
}

fn render(entries: &[Entry]) -> String {
    let mut out = String::from("# Diary\n");
    let mut last = "";
    for entry in entries {
        if entry.date != last {
            out.push_str(&format!("\n## {}\n", entry.date));
            last = &entry.date;
        }
        out.push_str(&format!("- {} · {}\n", entry.time, entry.text));
    }
    out
}

fn bounded(mut entries: Vec<Entry>) -> Vec<Entry> {
    while entries.len() > MAX_ENTRIES || render(&entries).len() > MAX_BYTES {
        entries.remove(0);
    }
    entries
}

fn append_entry(root: &Path, id: &str, text: &str, day: &str, time: &str) -> Result<Entry, String> {
    let text = clean(text)?;
    let entry = Entry {
        date: day.to_string(),
        time: time.to_string(),
        text,
    };
    for _ in 0..5 {
        let file = files::read(root, id, None, FILE)?;
        let mut entries = parse(file.text.as_deref().unwrap_or_default());
        // Retrying the exact same note on the same minute is a no-op.
        if entries.last().is_some_and(|last| last == &entry) {
            return Ok(entry);
        }
        entries.push(entry.clone());
        let entries = bounded(entries);
        let content = render(&entries);
        match files::save(root, id, None, FILE, &content, Some(&file.hash)) {
            Ok(_) => return Ok(entry),
            Err(error) if error == files::CONFLICT => continue,
            Err(error) => return Err(error),
        }
    }
    Err("The diary kept changing; try again".into())
}

/// Appends one note under today's heading, redacted and whitespace-normalized.
pub fn append(root: &Path, id: &str, text: &str) -> Result<Entry, String> {
    let now = Local::now();
    append_entry(
        root,
        id,
        text,
        &now.format("%Y-%m-%d").to_string(),
        &now.format("%H:%M").to_string(),
    )
}

/// The latest entries first, at most `limit`.
pub fn recent(root: &Path, id: &str, limit: usize) -> Result<Vec<Entry>, String> {
    let entries = parse(&files::read(root, id, None, FILE)?.text.unwrap_or_default());
    let limit = limit.clamp(1, 50);
    Ok(entries.into_iter().rev().take(limit).collect())
}

/// Latest entries in chronological order for a turn's prompt context, clipped
/// to [`CONTEXT_CHARS`], or empty when the Bot has not written anything yet.
pub fn context_for_dir(dir: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(dir.join(FILE)) else {
        return String::new();
    };
    let entries = parse(&text);
    let mut kept: Vec<Entry> = Vec::new();
    let mut bytes = 0usize;
    for entry in entries.into_iter().rev() {
        let line = format!("## {}\n- {} · {}\n", entry.date, entry.time, entry.text);
        if bytes + line.len() > CONTEXT_CHARS {
            break;
        }
        bytes += line.len();
        kept.push(entry);
    }
    kept.reverse();
    render(&kept)
        .trim_start_matches("# Diary\n")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("mono-diary-{}", crate::mono::new_id()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn entries_are_grouped_by_day_redacted_and_deduplicated() {
        let root = temp_root();
        let id = "diary-test";
        let leaked = ["sk", "1234567890abcdefghijklmnop"].join("-");
        let note = format!("Found token={leaked} and fixed it");
        append_entry(&root, id, "Reviewed the release PR", "2026-12-16", "18:05").unwrap();
        append_entry(&root, id, &note, "2026-12-17", "09:15").unwrap();
        append_entry(&root, id, &note, "2026-12-17", "09:15").unwrap();
        let entries = parse(&files::read(&root, id, None, FILE).unwrap().text.unwrap());
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].date, "2026-12-16");
        assert_eq!(entries[1].time, "09:15");
        assert!(!entries[1].text.contains(&leaked));
        assert!(entries[1].text.contains("redacted"));
        let recent = recent(&root, id, 1).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].text, entries[1].text);
        let context = context_for_dir(&root.join(id));
        assert!(context.contains("## 2026-12-17"));
        assert!(context.contains("Reviewed the release PR"));
        assert!(append_entry(&root, id, "   ", "2026-12-17", "09:20").is_err());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn old_entries_are_dropped_to_keep_the_log_bounded() {
        let root = temp_root();
        let id = "diary-bound";
        for n in 0..(MAX_ENTRIES + 15) {
            append_entry(&root, id, &format!("note {n}"), "2026-12-17", "10:00").unwrap();
        }
        let entries = parse(&files::read(&root, id, None, FILE).unwrap().text.unwrap());
        assert!(entries.len() <= MAX_ENTRIES);
        assert_eq!(
            entries.last().unwrap().text,
            format!("note {}", MAX_ENTRIES + 14)
        );
        assert!(!entries.iter().any(|e| e.text == "note 0"));
        std::fs::remove_dir_all(root).ok();
    }
}
