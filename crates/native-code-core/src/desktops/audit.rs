//! What Bots did on a desktop: one JSON line per call, on disk, bounded. It
//! records the tool and where it ran, never typed text or full commands.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

const MAX_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Entry {
    pub at_ms: u64,
    pub bot: String,
    pub session: i64,
    /// "private", "shared" or "host".
    pub target: String,
    pub tool: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// Nobody was in front of the turn.
    pub unattended: bool,
    pub ok: bool,
}

pub struct Audit {
    path: PathBuf,
    write: Mutex<()>,
}

impl Audit {
    pub fn new(root: &Path) -> Self {
        Self {
            path: root.join("audit.jsonl"),
            write: Mutex::new(()),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn record(&self, entry: &Entry) {
        let _guard = self.write.lock().unwrap_or_else(|e| e.into_inner());
        if std::fs::metadata(&self.path).is_ok_and(|meta| meta.len() > MAX_BYTES) {
            let _ = std::fs::rename(&self.path, self.path.with_extension("old.jsonl"));
        }
        let Ok(line) = serde_json::to_string(entry) else {
            return;
        };
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            let _ = writeln!(file, "{line}");
        }
    }

    /// The latest entries, newest first.
    pub fn recent(&self, count: usize) -> Vec<Entry> {
        let Ok(mut file) = std::fs::File::open(&self.path) else {
            return Vec::new();
        };
        let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        let _ = file.seek(SeekFrom::Start(len.saturating_sub(64 * 1024)));
        let mut bytes = Vec::new();
        let _ = file.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes)
            .lines()
            .rev()
            .filter_map(|line| serde_json::from_str(line).ok())
            .take(count)
            .collect()
    }
}

/// What a call was about, without anything the user or a page may consider
/// secret: app and key names yes, typed text, URLs and command arguments no.
pub fn detail(tool: &str, args: &Value) -> String {
    let text = |key: &str| args[key].as_str().unwrap_or_default();
    match tool {
        "desktop_exec" => {
            let command = text("command").trim();
            let program = command.split_whitespace().next().unwrap_or_default();
            // `TOKEN=x cmd` would otherwise put the value in the log.
            let program = if program.contains('=') {
                "…"
            } else {
                program
            };
            format!(
                "{} ({} chars)",
                program.chars().take(40).collect::<String>(),
                command.chars().count()
            )
        }
        "computer_type" | "computer_set_value" => format!(
            "{} chars",
            args["text"]
                .as_str()
                .or(args["value"].as_str())
                .unwrap_or_default()
                .chars()
                .count()
        ),
        // One printable key at a time is still typed text.
        "computer_press_key" if text("key").chars().count() > 1 => {
            text("key").chars().take(20).collect()
        }
        "computer_launch" => {
            let app = [text("name"), text("path"), text("aumid")]
                .into_iter()
                .find(|value| !value.is_empty())
                .unwrap_or_default();
            app.chars().take(80).collect()
        }
        "computer_steps" => format!(
            "{} steps",
            args["steps"].as_array().map(Vec::len).unwrap_or_default()
        ),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn entries_never_hold_typed_text_or_arguments() {
        let secret = "hunter2";
        for (tool, args) in [
            ("computer_type", json!({"text": secret})),
            ("computer_set_value", json!({"value": secret})),
            ("computer_press_key", json!({"key": "h"})),
            (
                "desktop_exec",
                json!({"command": format!("curl -u me:{secret} x")}),
            ),
            (
                "desktop_exec",
                json!({"command": format!("PASS={secret} run")}),
            ),
            (
                "computer_launch",
                json!({"name": "firefox", "urls": [format!("https://x/?k={secret}")]}),
            ),
            ("computer_steps", json!({"steps": [{"text": secret}]})),
        ] {
            let text = detail(tool, &args);
            assert!(!text.contains(secret), "{tool}: {text}");
        }
        assert_eq!(detail("computer_press_key", &json!({"key": "h"})), "");
        assert_eq!(
            detail("computer_launch", &json!({"name": "firefox"})),
            "firefox"
        );
        assert!(detail("desktop_exec", &json!({"command": "ls -la"})).starts_with("ls ("));
    }

    #[test]
    fn the_log_reads_newest_first_and_rotates() {
        let root = tempfile::tempdir().unwrap();
        let audit = Audit::new(root.path());
        assert!(audit.recent(5).is_empty());
        for session in 0..3 {
            audit.record(&Entry {
                session,
                tool: "computer_click".into(),
                ok: true,
                ..Default::default()
            });
        }
        let sessions: Vec<i64> = audit.recent(2).iter().map(|e| e.session).collect();
        assert_eq!(sessions, [2, 1]);
        std::fs::write(audit.path(), vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        audit.record(&Entry::default());
        assert!(std::fs::metadata(audit.path()).unwrap().len() < 1000);
        assert!(root.path().join("audit.old.jsonl").exists());
    }
}
