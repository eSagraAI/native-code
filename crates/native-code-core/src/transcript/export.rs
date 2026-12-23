//! Portable conversation exports (Markdown and JSON).
//!
//! Exports are built from the persisted transcript and its annotations, not
//! from the live UI cache, so they include the whole conversation even when
//! only a page of history is currently loaded.
use super::{
    annotations::{BranchOrigin, ChatMeta, Reaction},
    attachments, Row,
};
use crate::store::Session;
use chrono::{DateTime, SecondsFormat};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const EXPORT_FORMAT: &str = "native-code-conversation";
pub const EXPORT_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportAttachment {
    pub name: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportMessage {
    /// First transcript row of this message; reactions and pins use this key.
    pub row: usize,
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at_iso: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<ExportAttachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reactions: Vec<Reaction>,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSession {
    pub id: i64,
    pub title: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at_iso: Option<String>,
    pub updated_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at_iso: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationExport {
    pub format: String,
    pub version: u32,
    pub session: ExportSession,
    pub exported_at: u64,
    pub exported_at_iso: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_origin: Option<BranchOrigin>,
    /// All stored reactions keyed by message row. Each message also carries its
    /// own slice so consumers can read either representation.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reactions: BTreeMap<usize, Vec<Reaction>>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub pinned: BTreeSet<usize>,
    pub messages: Vec<ExportMessage>,
}

pub fn iso_time(epoch_ms: u64) -> String {
    DateTime::from_timestamp_millis(epoch_ms.min(i64::MAX as u64) as i64)
        .map(|time| time.to_rfc3339_opts(SecondsFormat::Secs, true))
        .unwrap_or_default()
}

/// Safe, readable filename for an export of `title` in session `id`.
pub fn suggested_filename(title: &str, id: i64, extension: &str) -> String {
    let mut slug = String::new();
    let mut separated = false;
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            if separated && !slug.is_empty() {
                slug.push('-');
            }
            separated = false;
            for lower in ch.to_lowercase() {
                slug.push(lower);
            }
            if slug.chars().count() >= 48 {
                break;
            }
        } else {
            separated = true;
        }
    }
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() {
        "conversation"
    } else {
        slug
    };
    format!("native-code-{slug}-{id}.{extension}")
}

fn attachments_after(rows: &[Row], at: usize) -> Vec<ExportAttachment> {
    let Some(row) = rows.get(at).filter(|row| row.role == attachments::ROLE) else {
        return Vec::new();
    };
    let Ok(files) = serde_json::from_str::<serde_json::Value>(&row.text) else {
        return Vec::new();
    };
    let Some(files) = files.as_array() else {
        return Vec::new();
    };
    files
        .iter()
        .filter_map(|file| {
            let path = file["path"]
                .as_str()
                .or_else(|| file.as_str())
                .filter(|path| !path.is_empty())?
                .to_owned();
            let name = file["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    std::path::Path::new(&path)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                });
            Some(ExportAttachment {
                name,
                path,
                mime_type: file["mimeType"].as_str().map(str::to_owned),
                kind: file["kind"].as_str().map(str::to_owned),
                size: file["size"].as_u64(),
            })
        })
        .collect()
}

fn reaction_summary(reactions: &[Reaction]) -> String {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for reaction in reactions {
        if let Some((_, authors)) = groups
            .iter_mut()
            .find(|(emoji, _)| *emoji == reaction.emoji)
        {
            authors.push(reaction.author.clone());
        } else {
            groups.push((reaction.emoji.clone(), vec![reaction.author.clone()]));
        }
    }
    groups
        .into_iter()
        .map(|(emoji, authors)| {
            let count = authors.len();
            format!("{emoji} ×{count} ({})", authors.join(", "))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

impl ConversationExport {
    /// Build an export from persisted rows. Only user and assistant prose is
    /// included; tool payloads and internal metadata stay out of the portable
    /// transcript so importing or reading it cannot re-run a tool.
    pub fn from_transcript(
        summary: &Session,
        rows: &[Row],
        model: Option<String>,
        meta: &ChatMeta,
        branch_origin: Option<BranchOrigin>,
        exported_at: u64,
    ) -> Self {
        let mut messages = Vec::new();
        let mut at = 0;
        while at < rows.len() {
            let end = (at + 1..rows.len())
                .find(|&ix| rows[ix].first)
                .unwrap_or(rows.len());
            let role = rows[at].role.as_str();
            if matches!(role, "user" | "assistant") {
                let text: String = rows[at..end].iter().map(|row| row.text.as_str()).collect();
                let reaction_message =
                    role == "assistant" && text.trim_start().starts_with("<reaction>");
                if !reaction_message && (role == "user" || !text.trim().is_empty()) {
                    let attachments = if role == "user" {
                        attachments_after(rows, end)
                    } else {
                        Vec::new()
                    };
                    let sent_at = rows[at].sent_at;
                    messages.push(ExportMessage {
                        row: at,
                        role: role.to_owned(),
                        text,
                        sent_at,
                        sent_at_iso: sent_at.map(iso_time),
                        attachments,
                        reactions: meta.reactions_for(at).to_vec(),
                        pinned: meta.is_pinned(at),
                    });
                }
            }
            at = end;
        }
        let created_at = rows.iter().filter_map(|row| row.sent_at).min();
        let updated_at = summary.updated_at;
        Self {
            format: EXPORT_FORMAT.into(),
            version: EXPORT_VERSION,
            session: ExportSession {
                id: summary.id,
                title: summary.title.clone(),
                provider: summary.provider.clone(),
                model,
                cwd: summary.cwd.clone(),
                created_at,
                created_at_iso: created_at.map(iso_time),
                updated_at,
                updated_at_iso: (updated_at > 0).then(|| iso_time(updated_at)),
            },
            exported_at,
            exported_at_iso: iso_time(exported_at),
            branch_origin,
            reactions: meta.reactions.clone(),
            pinned: meta.pinned.clone(),
            messages,
        }
    }

    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self)
            .map(|mut text| {
                text.push('\n');
                text
            })
            .map_err(|error| error.to_string())
    }

    pub fn to_markdown(&self) -> String {
        let session = &self.session;
        let mut out = String::new();
        out.push_str(&format!("# {}\n\n", session.title.trim()));
        out.push_str(&format!("- **Session:** `{}`\n", session.id));
        out.push_str(&format!("- **Harness:** {}\n", session.provider));
        if let Some(model) = session.model.as_deref().filter(|model| !model.is_empty()) {
            out.push_str(&format!("- **Model:** {model}\n"));
        }
        out.push_str(&format!("- **Directory:** `{}`\n", session.cwd));
        if let Some(created) = &session.created_at_iso {
            out.push_str(&format!("- **Created:** {created}\n"));
        }
        if let Some(updated) = &session.updated_at_iso {
            out.push_str(&format!("- **Updated:** {updated}\n"));
        }
        out.push_str(&format!("- **Exported:** {}\n", self.exported_at_iso));
        if let Some(origin) = &self.branch_origin {
            out.push_str(&format!(
                "- **Branch origin:** {} (session `{}`, row {})\n",
                origin.source_title, origin.source_session, origin.message_row
            ));
        }
        out.push_str("\n---\n");
        for message in &self.messages {
            let role = match message.role.as_str() {
                "user" => "User",
                "assistant" => "Assistant",
                other => other,
            };
            out.push_str(&format!("\n## {role}"));
            if let Some(time) = &message.sent_at_iso {
                out.push_str(&format!(" — {time}"));
            }
            out.push_str("\n\n");
            out.push_str(message.text.trim_end());
            out.push_str("\n\n");
            if !message.attachments.is_empty() {
                out.push_str("### Attachments\n\n");
                for attachment in &message.attachments {
                    out.push_str(&format!(
                        "- `{}` — `{}`\n",
                        attachment.name, attachment.path
                    ));
                }
                out.push('\n');
            }
            if !message.reactions.is_empty() {
                out.push_str(&format!(
                    "- **Reactions:** {}\n",
                    reaction_summary(&message.reactions)
                ));
            }
            if message.pinned {
                out.push_str("- **Pinned:** yes\n");
            }
            if !message.reactions.is_empty() || message.pinned {
                out.push('\n');
            }
        }
        out.trim_end().to_owned() + "\n"
    }

    pub fn suggested_filename(&self, extension: &str) -> String {
        suggested_filename(&self.session.title, self.session.id, extension)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::annotations::ChatMeta;

    fn row(role: &str, text: &str, at: Option<u64>) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: at,
        }
    }

    fn session() -> Session {
        Session {
            id: 42,
            title: "Release plan".into(),
            provider: "codex".into(),
            cwd: "/work/native-code".into(),
            provider_id: None,
            has_messages: true,
            updated_at: 1_700_000_100_000,
            archived: false,
            pinned: false,
            work_item: None,
        }
    }

    #[test]
    fn markdown_and_json_carry_model_dates_attachments_reactions_and_pins() {
        let rows = vec![
            row("user", "Check the release", Some(1_700_000_000_000)),
            Row {
                role: attachments::ROLE.into(),
                text: serde_json::json!([
                    {"path":"/tmp/spec.pdf","name":"spec.pdf","mimeType":"application/pdf","kind":"file"}
                ])
                .to_string(),
                first: true,
                sent_at: None,
            },
            row("assistant", "Everything is ready.", Some(1_700_000_050_000)),
            row("tool", r#"{"id":"t","name":"Bash","input":"rm -rf /"}"#, None),
        ];
        let mut meta = ChatMeta::default();
        assert!(meta.toggle_reaction(0, "👍", "user"));
        assert!(meta.toggle_reaction(0, "👍", "helper"));
        assert!(meta.toggle_pin(2));

        let export = ConversationExport::from_transcript(
            &session(),
            &rows,
            Some("gpt-6.1".into()),
            &meta,
            None,
            1_700_000_200_000,
        );
        assert_eq!(export.messages.len(), 2);
        assert_eq!(export.messages[0].attachments[0].path, "/tmp/spec.pdf");
        assert_eq!(export.messages[0].reactions.len(), 2);
        assert!(export.messages[1].pinned);

        let markdown = export.to_markdown();
        assert!(markdown.contains("# Release plan"));
        assert!(markdown.contains("**Model:** gpt-6.1"));
        assert!(markdown.contains("2023-11-14T22:13:20Z"));
        assert!(markdown.contains("`spec.pdf` — `/tmp/spec.pdf`"));
        assert!(markdown.contains("👍 ×2 (user, helper)"));
        assert!(markdown.contains("**Pinned:** yes"));
        assert!(markdown.contains("Everything is ready."));
        assert!(!markdown.contains("rm -rf /"));

        let json = export.to_json_pretty().unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["format"], EXPORT_FORMAT);
        assert_eq!(value["session"]["model"], "gpt-6.1");
        assert_eq!(value["session"]["createdAt"], 1_700_000_000_000_u64);
        assert_eq!(value["messages"][0]["sentAtIso"], "2023-11-14T22:13:20Z");
        assert_eq!(
            value["messages"][0]["attachments"][0]["path"],
            "/tmp/spec.pdf"
        );
        assert_eq!(value["messages"][0]["reactions"][0]["author"], "user");
        assert_eq!(value["messages"][1]["pinned"], true);
        assert_eq!(value["pinned"][0], 2);

        assert_eq!(
            export.suggested_filename("md"),
            "native-code-release-plan-42.md"
        );
    }
}
