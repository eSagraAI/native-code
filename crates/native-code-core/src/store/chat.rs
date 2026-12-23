//! Persistent chat annotations, conversation exports and branches.
//!
//! Annotations and branch metadata use the Store's settings sidecar, so they
//! need no schema change and work identically for native and desktop sessions.
use super::{Session, Store};
use crate::agent::Settings;
use crate::transcript::{
    branch_title, BranchOrigin, ChatMeta, ConversationExport, Interjection, Row,
};

/// Result of branching a conversation: the new summary, its copied and
/// sanitized settings, and the stored origin metadata.
#[derive(Clone, Debug)]
pub struct Branch {
    pub summary: Session,
    pub settings: Settings,
    pub origin: BranchOrigin,
}

impl Store {
    pub fn chat_meta(&self, session: i64) -> Result<ChatMeta, String> {
        let key = format!("chat-meta:{session}");
        self.setting(&key)?
            .map(|raw| serde_json::from_str::<ChatMeta>(&raw).map_err(|e| e.to_string()))
            .transpose()
            .map(Option::unwrap_or_default)
    }

    pub fn save_chat_meta(&self, session: i64, meta: &ChatMeta) -> Result<(), String> {
        let raw = serde_json::to_string(meta).map_err(|e| e.to_string())?;
        self.save_setting(&format!("chat-meta:{session}"), &raw)
    }

    pub fn branch_origin(&self, session: i64) -> Result<Option<BranchOrigin>, String> {
        let key = format!("branch-origin:{session}");
        self.setting(&key)?
            .map(|raw| serde_json::from_str::<BranchOrigin>(&raw).map_err(|e| e.to_string()))
            .transpose()
    }

    fn save_branch_origin(&self, session: i64, origin: &BranchOrigin) -> Result<(), String> {
        let raw = serde_json::to_string(origin).map_err(|e| e.to_string())?;
        self.save_setting(&format!("branch-origin:{session}"), &raw)
    }

    /// Build a self-contained export from persisted rows and annotations.
    pub fn export_conversation(&self, session: i64) -> Result<ConversationExport, String> {
        let summary = self
            .mono_session(session)?
            .ok_or("The conversation to export is no longer available.")?;
        let rows = self.load(session)?.rows;
        let settings = self.agent_settings(session)?.unwrap_or_default();
        let meta = self.chat_meta(session)?;
        let origin = self.branch_origin(session)?;
        Ok(ConversationExport::from_transcript(
            &summary,
            &rows,
            settings.model,
            &meta,
            origin,
            crate::time::now_ms(),
        ))
    }

    pub fn export_markdown(&self, session: i64) -> Result<String, String> {
        Ok(self.export_conversation(session)?.to_markdown())
    }

    pub fn export_json(&self, session: i64) -> Result<String, String> {
        self.export_conversation(session)?.to_json_pretty()
    }

    /// Create a new thread in the same project and provider whose transcript is
    /// `rows[..through]` plus a visible branch-origin notice. The branch gets
    /// no provider session id and sanitized settings, so its first turn starts
    /// a fresh provider conversation with the copied messages as context.
    pub fn branch_session(
        &mut self,
        source: i64,
        message_row: usize,
        through: usize,
    ) -> Result<Branch, String> {
        let source_summary = self
            .mono_session(source)?
            .ok_or("The conversation to branch is no longer available.")?;
        if source_summary.cwd.starts_with("remote://") {
            return Err("Branching remote conversations is not supported yet.".into());
        }
        let rows = self.load(source)?.rows;
        if rows.is_empty() {
            return Err("There are no messages to branch from yet.".into());
        }
        let through = through.min(rows.len());
        if message_row >= through {
            return Err("Choose an existing message to branch from.".into());
        }
        let meta = self.chat_meta(source)?;
        let mut settings = self.agent_settings(source)?.unwrap_or_default();
        let now = crate::time::now_ms();
        // A branch is a fresh provider session while retaining the source's
        // model, account, access mode and workspace selection.
        settings.revision = now
            .saturating_mul(1_000_000)
            .max(settings.revision.saturating_add(1));
        settings.handoff = None;
        settings.pending_provider_switch = None;
        settings.plan = false;
        settings.operator = false;
        settings.operator_enabled = false;
        settings.orchestrator = false;
        settings.new_worktree = false;
        settings.worktree_base = None;
        settings.turns.clear();
        settings.attachments.clear();
        settings.prepared_prompt = None;
        settings.remote_action = None;
        settings.turn_model = None;
        settings.control = None;
        settings.engine = None;
        settings.mono = None;
        settings.mono_message_id = None;
        settings.mono_sent_at = None;
        settings.internal_message = false;
        settings.environment.clear();

        let source_title =
            crate::session_title::display_title(&source_summary.title, &source_summary.provider)
                .replace('\n', " ");
        let title = branch_title(&source_title);
        let mut summary = self.create(&source_summary.provider, &source_summary.cwd)?;
        summary.title = title.clone();
        summary.has_messages = true;
        summary.updated_at = now;
        self.title(summary.id, &title)?;
        self.save_agent_settings(summary.id, &settings)?;

        let origin = BranchOrigin {
            source_session: source,
            source_title,
            message_row,
            through_row: through,
            created_at: now,
        };
        let notice = Interjection {
            text: format!(
                "Branched from “{}” at row {} — earlier tool calls were copied as context only.",
                origin.source_title, message_row
            ),
            custom_type: "branch-origin".into(),
            severity: None,
        };
        let mut seeded = Vec::with_capacity(through + 1);
        seeded.push(Row {
            role: "interjection".into(),
            text: serde_json::to_string(&notice).map_err(|e| e.to_string())?,
            first: true,
            sent_at: Some(now),
        });
        seeded.extend(rows[..through].iter().cloned());
        self.write_rows(summary.id, 0, &seeded)?;
        self.save_branch_origin(summary.id, &origin)?;

        // The notice sits at row 0, so copied message keys shift by one.
        let copied_meta = meta.prefix(through, 1);
        if !copied_meta.is_empty() {
            self.save_chat_meta(summary.id, &copied_meta)?;
        }
        Ok(Branch {
            summary,
            settings,
            origin,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AccessMode;
    use crate::tool::ToolCall;
    use crate::transcript::{ChatMeta, LOCAL_AUTHOR};
    use std::path::Path;

    fn row(role: &str, text: &str, first: bool, at: Option<u64>) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first,
            sent_at: at,
        }
    }

    fn tool_row() -> Row {
        let mut call = ToolCall::new("call-1", "Bash");
        call.input = r#"{"command":"touch side-effect-only"}"#.into();
        row("tool", &serde_json::to_string(&call).unwrap(), true, None)
    }

    fn source_rows() -> Vec<Row> {
        vec![
            row("user", "First prompt", true, Some(1_700_000_000_000)),
            tool_row(),
            row("assistant", "First answer", true, Some(1_700_000_010_000)),
            row("user", "Second prompt", true, Some(1_700_000_020_000)),
            row("assistant", "Second answer", true, Some(1_700_000_030_000)),
        ]
    }

    fn seed(store: &mut Store) -> (Session, Settings, ChatMeta) {
        let mut summary = store.create("codex", "/work/native-code").unwrap();
        summary.title = "Release plan".into();
        store.title(summary.id, "Release plan").unwrap();
        let settings = Settings {
            model: Some("gpt-6.1".into()),
            effort: Some("high".into()),
            access: AccessMode::ReadOnly,
            worktree_cwd: Some("/work/native-code".into()),
            revision: 7,
            ..Default::default()
        };
        store.save_agent_settings(summary.id, &settings).unwrap();
        store.write_rows(summary.id, 0, &source_rows()).unwrap();
        let mut meta = ChatMeta::default();
        assert!(meta.toggle_reaction(0, "👍", LOCAL_AUTHOR));
        assert!(meta.toggle_reaction(0, "👍", "helper"));
        assert!(meta.toggle_reaction(2, "🎉", LOCAL_AUTHOR));
        assert!(meta.toggle_pin(2));
        assert!(meta.toggle_pin(4));
        store.save_chat_meta(summary.id, &meta).unwrap();
        (summary, settings, meta)
    }

    #[test]
    fn reactions_and_pins_persist_and_toggle_by_author() {
        let mut store = Store::open(Path::new(":memory:")).unwrap();
        let (summary, _settings, meta) = seed(&mut store);
        assert_eq!(store.chat_meta(summary.id).unwrap(), meta);
        assert_eq!(meta.reaction_count(0, "👍"), 2);
        assert!(meta.has_reaction(0, "👍", "helper"));

        let mut changed = meta.clone();
        assert!(!changed.toggle_reaction(0, "👍", LOCAL_AUTHOR));
        assert!(changed.has_reaction(0, "👍", "helper"));
        assert!(!changed.toggle_pin(2));
        store.save_chat_meta(summary.id, &changed).unwrap();
        let reloaded = store.chat_meta(summary.id).unwrap();
        assert_eq!(reloaded.reaction_count(0, "👍"), 1);
        assert!(!reloaded.has_reaction(0, "👍", LOCAL_AUTHOR));
        assert!(!reloaded.is_pinned(2));
        assert!(reloaded.is_pinned(4));
    }

    #[test]
    fn desktop_store_keeps_annotations_and_branch_metadata_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native-code.db");
        let (id, meta) = {
            let mut store = Store::open_desktop(&path).unwrap();
            let (summary, _settings, meta) = seed(&mut store);
            let branch = store.branch_session(summary.id, 2, 3).unwrap();
            assert!(branch.summary.id != summary.id);
            (summary.id, meta)
        };
        let mut reopened = Store::open_desktop(&path).unwrap();
        assert_eq!(reopened.chat_meta(id).unwrap(), meta);
        let branch = reopened.branch_session(id, 2, 3).unwrap();
        let persisted = reopened.branch_origin(branch.summary.id).unwrap().unwrap();
        assert_eq!(persisted.source_session, id);
        assert_eq!(persisted.through_row, 3);
        let branch_meta = reopened.chat_meta(branch.summary.id).unwrap();
        assert!(branch_meta.has_reaction(1, "👍", LOCAL_AUTHOR));
        assert!(branch_meta.has_reaction(1, "👍", "helper"));
        assert!(branch_meta.is_pinned(3));
        assert!(!branch_meta.is_pinned(5));
        assert_eq!(branch_meta.reaction_count(0, "👍"), 0);
    }

    #[test]
    fn branch_copies_only_the_prefix_with_origin_and_fresh_provider_settings() {
        let mut store = Store::open(Path::new(":memory:")).unwrap();
        let (summary, settings, meta) = seed(&mut store);
        let source_before = store.load(summary.id).unwrap().rows;

        let branch = store.branch_session(summary.id, 2, 3).unwrap();
        assert_eq!(branch.summary.title, "(branch) Release plan");
        assert_eq!(branch.summary.provider, "codex");
        assert_eq!(branch.summary.cwd, "/work/native-code");
        assert!(branch.summary.has_messages);
        assert!(branch.summary.provider_id.is_none());
        assert_eq!(branch.settings.model, settings.model);
        assert_eq!(branch.settings.effort, settings.effort);
        assert_eq!(branch.settings.access, settings.access);
        assert_eq!(branch.settings.worktree_cwd, settings.worktree_cwd);
        assert!(branch.settings.turns.is_empty());
        assert!(branch.settings.revision > settings.revision);

        let rows = store.load(branch.summary.id).unwrap().rows;
        assert_eq!(rows.len(), 4, "origin notice plus the three copied rows");
        assert_eq!(rows[0].role, "interjection");
        let notice: Interjection = serde_json::from_str(&rows[0].text).unwrap();
        assert_eq!(notice.custom_type, "branch-origin");
        assert!(notice.text.contains("Branched from “Release plan”"));
        assert_eq!(&rows[1..], &source_before[..3]);
        assert_eq!(store.load(summary.id).unwrap().rows, source_before);

        let origin = store.branch_origin(branch.summary.id).unwrap().unwrap();
        assert_eq!(origin.source_session, summary.id);
        assert_eq!(origin.source_title, "Release plan");
        assert_eq!(origin.message_row, 2);
        assert_eq!(origin.through_row, 3);
        assert_eq!(branch.origin, origin);

        let copied_meta = store.chat_meta(branch.summary.id).unwrap();
        assert_eq!(copied_meta, meta.prefix(3, 1));
        assert!(copied_meta.has_reaction(1, "👍", LOCAL_AUTHOR));
        assert!(copied_meta.has_reaction(1, "👍", "helper"));
        assert!(copied_meta.is_pinned(3));
        assert!(!copied_meta.is_pinned(5));

        // A branch of a branch keeps exactly one title prefix.
        let nested = store.branch_session(branch.summary.id, 1, 2).unwrap();
        assert_eq!(nested.summary.title, "(branch) Release plan");
        let nested_origin = store.branch_origin(nested.summary.id).unwrap().unwrap();
        assert_eq!(nested_origin.source_session, branch.summary.id);
        let nested_rows = store.load(nested.summary.id).unwrap().rows;
        assert_eq!(nested_rows.len(), 3);
        assert_eq!(nested_rows[1].role, "interjection");
        assert_eq!(nested_rows[2].text, "First prompt");
    }

    #[test]
    fn export_markdown_and_json_include_conversation_metadata_and_annotations() {
        let mut store = Store::open(Path::new(":memory:")).unwrap();
        let (summary, _settings, _meta) = seed(&mut store);
        let attachment = Row {
            role: crate::transcript::attachments::ROLE.into(),
            text: serde_json::json!([
                {"path":"/tmp/brief.pdf","name":"brief.pdf","mimeType":"application/pdf","kind":"file"}
            ])
            .to_string(),
            first: true,
            sent_at: None,
        };
        store
            .write_rows(
                summary.id,
                5,
                &[
                    row("user", "Review the brief", true, Some(1_700_000_040_000)),
                    attachment,
                ],
            )
            .unwrap();

        let markdown = store.export_markdown(summary.id).unwrap();
        assert!(markdown.contains("# Release plan"));
        assert!(markdown.contains("**Model:** gpt-6.1"));
        assert!(markdown.contains("2023-11-14T22:13:20Z"));
        assert!(markdown.contains("`brief.pdf` — `/tmp/brief.pdf`"));
        assert!(markdown.contains("👍 ×2 (user, helper)"));
        assert!(markdown.contains("**Pinned:** yes"));
        assert!(markdown.contains("First answer"));
        assert!(!markdown.contains("side-effect-only"));

        let json = store.export_json(summary.id).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["format"], crate::transcript::EXPORT_FORMAT);
        assert_eq!(value["session"]["model"], "gpt-6.1");
        assert_eq!(value["session"]["provider"], "codex");
        assert_eq!(value["session"]["cwd"], "/work/native-code");
        assert_eq!(value["messages"][0]["role"], "user");
        assert_eq!(value["messages"][0]["reactions"][1]["author"], "helper");
        assert_eq!(value["messages"][1]["pinned"], true);
        assert_eq!(value["messages"].as_array().unwrap().len(), 5);
        assert_eq!(
            value["messages"][4]["attachments"][0]["path"],
            "/tmp/brief.pdf"
        );
    }
}
