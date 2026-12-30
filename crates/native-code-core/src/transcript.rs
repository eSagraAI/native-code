//! Incremental, UTF-8-safe transcript blocks. Even a giant single answer is virtualizable.
use serde::{Deserialize, Serialize};

pub mod annotations;
pub mod attachments;
pub mod export;
pub mod notice;
pub use annotations::{
    branch_title, reaction_name, BranchOrigin, ChatMeta, Reaction, LOCAL_AUTHOR, REACTION_PALETTE,
};
pub use export::{
    ConversationExport, ExportAttachment, ExportMessage, ExportSession, EXPORT_FORMAT,
    EXPORT_VERSION,
};
pub use notice::{readable_command, JobLaunch, NoticeCard, NoticeKind, NoticeStatus};

pub const ROW_BYTES: usize = 2048;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interjection {
    pub text: String,
    pub custom_type: String,
    pub severity: Option<String>,
}
impl Interjection {
    pub fn label(&self) -> &str {
        match self.custom_type.as_str() {
            "advisor" => "Advisor",
            "custom" => "Notice",
            label => label,
        }
    }
    /// Human-readable card for provider-injected notices; unknown text is kept verbatim.
    pub fn card(&self) -> NoticeCard {
        notice::interpret(self)
    }
    /// Provider-internal transcript markers are storage bookkeeping, never a
    /// notice the user should read.
    pub fn is_hidden_marker(&self) -> bool {
        hidden_marker(&self.custom_type)
    }
}
/// Whether `custom_type` names a provider-internal transcript marker.
/// OMP records idle compactions as a displayed custom message
/// (`idle-compaction-marker`); Native Code keeps its own context handling, so
/// the marker would repeat as a `Notice` card in every compacted session.
pub fn hidden_marker(custom_type: &str) -> bool {
    let kind = custom_type.trim();
    kind == "idle-compaction-marker" || kind.ends_with("/idle-compaction-marker")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub role: String,
    pub text: String,
    pub first: bool,
    /// Wall-clock send time on the first row; older histories may not have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<u64>,
}
impl Row {
    pub fn is_prompt(&self) -> bool {
        matches!(self.role.as_str(), "user" | "bot-system")
    }
}

#[derive(Default, Debug)]
pub struct Transcript {
    pub rows: Vec<Row>,
}

/// Upper bound for structured chat history sent to stateless engines; older
/// turns are dropped from the request, never truncated mid-message.
pub const CHAT_HISTORY_BYTES: usize = 256 * 1024;

impl Transcript {
    /// Prior conversation turns for a stateless OpenAI-compatible transport:
    /// `user`/`assistant` rows before `end`, oldest first, coalescing transcript
    /// chunks and skipping tool, reasoning and notice cards. Keeps the newest
    /// complete turns that fit in [`CHAT_HISTORY_BYTES`].
    pub fn chat_history(&self, end: usize) -> Vec<crate::agent::ChatMessage> {
        let end = end.min(self.rows.len());
        let mut collected: Vec<crate::agent::ChatMessage> = Vec::new();
        for row in &self.rows[..end] {
            let role = match row.role.as_str() {
                "user" | "bot-system" => "user",
                "assistant" => "assistant",
                _ => continue,
            };
            if row.first || collected.last().is_none_or(|last| last.role != role) {
                collected.push(crate::agent::ChatMessage {
                    role: role.into(),
                    content: String::new(),
                });
            }
            collected
                .last_mut()
                .expect("pushed above")
                .content
                .push_str(&row.text);
        }
        let mut kept = Vec::new();
        let mut bytes = 0usize;
        for message in collected
            .into_iter()
            .filter(|message| !message.content.trim().is_empty())
            .rev()
        {
            if bytes + message.content.len() > CHAT_HISTORY_BYTES {
                break;
            }
            bytes += message.content.len();
            kept.push(message);
        }
        kept.reverse();
        kept
    }

    pub fn begin(&mut self, role: &str) -> usize {
        let ix = self.rows.len();
        self.rows.push(Row {
            role: role.into(),
            text: String::new(),
            first: true,
            sent_at: Some(crate::time::now_ms()),
        });
        ix
    }

    /// Returns the first changed row. Earlier rows retain their identities and content.
    pub fn append(&mut self, mut text: &str) -> usize {
        assert!(!self.rows.is_empty(), "begin a message before appending");
        let changed = self.rows.len() - 1;
        while !text.is_empty() {
            let last = self.rows.last_mut().unwrap();
            let lines = last.text.matches('\n').count();
            let room = if lines >= 12 {
                0
            } else {
                ROW_BYTES - last.text.len()
            };
            let mut end = room.min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            // Bound height as well as bytes, including pathological newline floods.
            if let Some((ix, _)) = text[..end].match_indices('\n').nth(11 - lines.min(11)) {
                end = ix + 1;
            }
            if end == 0 {
                let role = last.role.clone();
                self.rows.push(Row {
                    role,
                    text: String::new(),
                    first: false,
                    sent_at: None,
                });
                continue;
            }
            last.text.push_str(&text[..end]);
            text = &text[end..];
            if !text.is_empty() {
                let role = last.role.clone();
                self.rows.push(Row {
                    role,
                    text: String::new(),
                    first: false,
                    sent_at: None,
                });
            }
        }
        changed
    }
}

/// Port of integrations/harness/core/streamText.ts::snapshotRemainder.
/// Tokens append verbatim. Completed snapshots contribute only missing suffixes.
pub fn snapshot_remainder<'a>(already: &str, snapshot: &'a str) -> &'a str {
    if let Some(suffix) = snapshot.strip_prefix(already) {
        suffix
    } else if already.starts_with(snapshot) {
        ""
    } else {
        snapshot
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn giant_unicode_message_and_newline_flood_are_bounded() {
        let mut transcript = Transcript::default();
        transcript.begin("assistant");
        let source = "🙂e\u{301}漢字\n".repeat(40_000);
        transcript.append(&source);
        assert!(transcript.rows.iter().all(|r| r.text.len() <= ROW_BYTES));
        assert!(transcript
            .rows
            .iter()
            .all(|r| r.text.matches('\n').count() <= 12));
        assert_eq!(
            transcript
                .rows
                .iter()
                .map(|r| r.text.as_str())
                .collect::<String>(),
            source
        );
    }
    #[test]
    fn perf_probe_streaming_append() {
        let chunk = "Streaming delta with words and café 🙂. ";
        let mut transcript = Transcript::default();
        transcript.begin("assistant");
        let started = std::time::Instant::now();
        for _ in 0..2000 {
            transcript.append(chunk);
        }
        let elapsed = started.elapsed();
        println!(
            "PROBE transcript::append(2000 deltas): {:.2} ms total, {:.2} us/delta ({} filas, {} bytes)",
            elapsed.as_secs_f64() * 1e3,
            elapsed.as_secs_f64() * 1e6 / 2000.,
            transcript.rows.len(),
            transcript.rows.iter().map(|row| row.text.len()).sum::<usize>()
        );
        assert_eq!(
            transcript
                .rows
                .iter()
                .map(|row| row.text.as_str())
                .collect::<String>(),
            chunk.repeat(2000)
        );
    }
    #[test]
    fn append_changes_only_tail_and_preserves_blank_lines() {
        let mut t = Transcript::default();
        t.begin("assistant");
        t.append(&"x".repeat(ROW_BYTES));
        let prefix = t.rows[0].clone();
        t.append("\n");
        t.append("\n");
        assert_eq!(t.rows[0], prefix);
        assert_eq!(t.rows[1].text, "\n\n");
        assert_eq!(snapshot_remainder("Hello", "Hello world"), " world");
        assert_eq!(snapshot_remainder("Hello world", "Hello"), "");
        assert_eq!(snapshot_remainder("Hello", "Hello"), "");
    }
    #[test]
    fn chat_history_maps_internal_rows_to_ordered_user_assistant_turns() {
        let mut transcript = Transcript::default();
        let user = transcript.begin("bot-system");
        transcript.rows[user].text = "Prior prompt".into();
        transcript.rows.push(Row {
            role: "assistant".into(),
            text: "Partial ".into(),
            first: true,
            sent_at: None,
        });
        transcript.rows.push(Row {
            role: "reasoning".into(),
            text: "hidden reasoning".into(),
            first: true,
            sent_at: None,
        });
        transcript.rows.push(Row {
            role: "tool".into(),
            text: "{}".into(),
            first: true,
            sent_at: None,
        });
        transcript.rows.push(Row {
            role: "assistant".into(),
            text: "answer".into(),
            first: false,
            sent_at: None,
        });
        transcript.rows.push(Row {
            role: "assistant".into(),
            text: "   ".into(),
            first: true,
            sent_at: None,
        });
        transcript.rows.push(Row {
            role: "user".into(),
            text: "Next prompt".into(),
            first: true,
            sent_at: None,
        });
        let history = transcript.chat_history(transcript.rows.len());
        assert_eq!(history.len(), 3);
        assert_eq!(
            history
                .iter()
                .map(|message| (message.role.as_str(), message.content.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("user", "Prior prompt"),
                ("assistant", "Partial answer"),
                ("user", "Next prompt"),
            ]
        );
        let before_next = transcript.chat_history(transcript.rows.len() - 1);
        assert_eq!(before_next.len(), 2);
        assert_eq!(before_next[1].content, "Partial answer");
        assert!(transcript.chat_history(0).is_empty());
    }

    #[test]
    fn chat_history_drops_oldest_complete_turns_over_the_byte_budget() {
        let mut transcript = Transcript::default();
        for index in 0..4 {
            transcript.begin("user");
            transcript.append(&format!("{index}:{}", "x".repeat(100_000)));
            transcript.begin("assistant");
            transcript.append(&format!("{index}:{}", "y".repeat(100_000)));
        }
        let history = transcript.chat_history(transcript.rows.len());
        assert!(!history.is_empty());
        assert!(history.iter().map(|m| m.content.len()).sum::<usize>() <= CHAT_HISTORY_BYTES);
        assert_eq!(
            history.last().unwrap().content,
            format!("3:{}", "y".repeat(100_000))
        );
        assert!(history
            .iter()
            .all(|message| !message.content.starts_with("0:")));
        assert!(history.windows(2).all(|pair| pair[0].role != pair[1].role));
    }

    #[test]
    fn idle_compaction_markers_are_provider_bookkeeping_not_notices() {
        assert!(hidden_marker("idle-compaction-marker"));
        assert!(hidden_marker("omp/idle-compaction-marker"));
        assert!(hidden_marker(" idle-compaction-marker "));
        assert!(!hidden_marker("async-result"));
        assert!(!hidden_marker("launch-completion"));
        assert!(!hidden_marker("advisor"));
        assert!(!hidden_marker("custom"));
        let note = Interjection {
            text: "Shaken [cold] · 243K → 233K tokens".into(),
            custom_type: "idle-compaction-marker".into(),
            severity: None,
        };
        assert!(note.is_hidden_marker());
    }
}
