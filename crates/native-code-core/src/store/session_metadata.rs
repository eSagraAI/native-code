//! Small sidebar metadata can be gathered before the UI constructs chat entities.
use super::Store;
use crate::{agent::AccessMode, orchestration, session_groups};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct SessionSidebarMetadata {
    pub worktrees: HashMap<i64, Option<String>>,
    pub details: HashMap<i64, MobileSessionMetadata>,
    pub drafts: HashSet<i64>,
    pub sidebar_hidden: HashSet<i64>,
    pub started_by: HashMap<i64, i64>,
    pub orchestrations: HashMap<i64, orchestration::Summary>,
    pub groups: HashMap<String, session_groups::Groups>,
    pub reminders: Vec<super::Reminder>,
}

/// Scalar fields sent to paired phones, including sessions with no live view.
/// Model IDs use the native representation, as agent_settings does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MobileSessionMetadata {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub branch: Option<String>,
    pub worktree_cwd: Option<String>,
    pub worktree_removed: bool,
    pub access: AccessMode,
}

impl Store {
    /// One bounded metadata query per publication. Never decode transcript
    /// bodies or model controls, or load a Conversation just to list it.
    pub fn mobile_session_metadata(&self) -> Result<HashMap<i64, MobileSessionMetadata>, String> {
        let shared = self.shared.is_some();
        let query = if shared {
            format!(
                "SELECT id,harness,substr(model,1,512),substr({},1,512),substr({},1,4096),coalesce({},0),coalesce({},'supervised'),
                 CASE WHEN json_valid(model_settings) THEN coalesce(
                   nullif(json_extract(model_settings,'$.effort'),''),
                   nullif(json_extract(model_settings,'$.reasoning'),''),
                   nullif(json_extract(model_settings,'$.reasoningEffort'),''),
                   nullif(json_extract(model_settings,'$.reasoning_effort'),''),
                   nullif(json_extract(model_settings,'$.variant'),'')
                 ) END
                 FROM {}",
                self.shared_field("branch", "NULL"),
                self.shared_field("worktree_cwd", "NULL"),
                self.shared_field("worktree_removed", "0"),
                self.shared_field("runtime_mode", "'supervised'"),
                self.shared_metadata(),
            )
        } else {
            "SELECT cast(n.id AS TEXT),n.provider,
             CASE WHEN json_valid(s.value) THEN substr(json_extract(s.value,'$.model'),1,512) END,
             NULL,
             CASE WHEN json_valid(s.value) THEN substr(json_extract(s.value,'$.worktree_cwd'),1,4096) END,
             CASE WHEN json_valid(s.value) THEN coalesce(json_extract(s.value,'$.worktree_removed'),0) ELSE 0 END,
             CASE WHEN json_valid(s.value) THEN coalesce(json_extract(s.value,'$.access'),'supervised') ELSE 'supervised' END,
             CASE WHEN json_valid(s.value) THEN coalesce(
               nullif(json_extract(s.value,'$.effort'),''),
               nullif(json_extract(s.value,'$.model_settings.effort'),''),
               nullif(json_extract(s.value,'$.model_settings.reasoning'),''),
               nullif(json_extract(s.value,'$.model_settings.reasoningEffort'),''),
               nullif(json_extract(s.value,'$.model_settings.reasoning_effort'),''),
               nullif(json_extract(s.value,'$.model_settings.variant'),'')
             ) END
             FROM native_sessions n LEFT JOIN native_settings s ON s.key='agent:'||n.id".into()
        };
        let mut statement = self.conn.prepare(&query).map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, bool>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, Option<String>>(7)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut result = HashMap::new();
        for row in rows {
            let (id, provider, model, branch, worktree_cwd, worktree_removed, access, effort) =
                row.map_err(|e| e.to_string())?;
            let id = if shared {
                self.shared_register(&id)?
            } else {
                id.parse::<i64>().map_err(|e| e.to_string())?
            };
            result.insert(
                id,
                MobileSessionMetadata {
                    model: model
                        .as_deref()
                        .and_then(|model| super::native_model(model, &provider)),
                    effort: effort.filter(|value| !value.trim().is_empty()),
                    branch,
                    worktree_cwd,
                    worktree_removed,
                    access: AccessMode::from_id(&access),
                },
            );
        }
        Ok(result)
    }

    /// Reads no transcript bodies or full agent settings. Call this on a loader
    /// thread, before handing the snapshot to the interactive shell.
    pub fn session_sidebar_metadata(&self, projects: &[String]) -> SessionSidebarMetadata {
        // `mobile_session_metadata` already reads `worktree_cwd` for every
        // session, so derive the worktree map from it instead of scanning the
        // sessions and settings tables twice.
        let details = self.mobile_session_metadata().unwrap_or_default();
        let worktrees = details
            .iter()
            .map(|(&id, metadata)| (id, metadata.worktree_cwd.clone()))
            .collect();
        SessionSidebarMetadata {
            worktrees,
            details,
            drafts: self.draft_sessions().unwrap_or_default(),
            sidebar_hidden: if self.shared.is_some() {
                self.shared_sidebar_hidden().unwrap_or_default()
            } else {
                HashSet::new()
            },
            started_by: self.started_links().unwrap_or_default(),
            orchestrations: self.orchestration_summaries().unwrap_or_default(),
            groups: projects
                .iter()
                .filter_map(|project| {
                    self.groups(project)
                        .ok()
                        .map(|groups| (project.clone(), groups))
                })
                .collect(),
            reminders: self.reminders().unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn mobile_metadata_keeps_saved_branches_worktrees_models_and_access_without_decoding_history() {
        let store = Store::open_desktop(Path::new(":memory:")).unwrap();
        let session = store.create("claude", "/project").unwrap();
        let id = store.persisted_session_id(session.id).unwrap();
        store.conn.execute("UPDATE sessions SET model='claude:opus-5-5[effort=high]',branch='feature/mobile',worktree_cwd='/project-worktrees/mobile',runtime_mode='full-access',model_settings='broken JSON',blocks_json='broken JSON' WHERE id=?1", [&id]).unwrap();
        let metadata = store
            .mobile_session_metadata()
            .unwrap()
            .remove(&session.id)
            .unwrap();
        assert_eq!(metadata.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(
            metadata.effort, None,
            "invalid model_settings JSON is ignored"
        );
        assert_eq!(metadata.branch.as_deref(), Some("feature/mobile"));
        assert_eq!(
            metadata.worktree_cwd.as_deref(),
            Some("/project-worktrees/mobile")
        );
        assert_eq!(metadata.access, AccessMode::FullAccess);
        assert!(!metadata.worktree_removed);
        store
            .conn
            .execute(
                "UPDATE sessions SET model_settings=?2 WHERE id=?1",
                rusqlite::params![id, r#"{"effort":"high"}"#],
            )
            .unwrap();
        let with_effort = store
            .mobile_session_metadata()
            .unwrap()
            .remove(&session.id)
            .unwrap();
        assert_eq!(with_effort.effort.as_deref(), Some("high"));
        // Scalar updates need not change updated_at to appear on the phone.
        store.conn.execute("UPDATE sessions SET model='claude:sonnet',branch='main',worktree_removed=1,runtime_mode='read-only',model_settings=?2 WHERE id=?1", rusqlite::params![id, r#"{"reasoningEffort":"xhigh"}"#]).unwrap();
        let next = store
            .mobile_session_metadata()
            .unwrap()
            .remove(&session.id)
            .unwrap();
        assert_eq!(next.model.as_deref(), Some("sonnet"));
        assert_eq!(next.effort.as_deref(), Some("xhigh"));
        assert_eq!(next.branch.as_deref(), Some("main"));
        assert!(next.worktree_removed);
        assert_eq!(next.access, AccessMode::ReadOnly);
    }

    #[test]
    fn mobile_metadata_supports_legacy_defaults_and_invalid_settings_without_history_reads() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let first = store.create("codex", "/project").unwrap();
        let second = store.create("claude", "/other").unwrap();
        store.conn.execute("INSERT INTO native_settings(key,value) VALUES('agent:'||?1,?2)", rusqlite::params![first.id, serde_json::json!({"model":"codex:gpt-6.1-sol", "worktree_cwd":"/linked", "access":"auto", "worktree_removed":true, "effort":"medium"}).to_string()]).unwrap();
        store
            .conn
            .execute(
                "INSERT INTO native_settings(key,value) VALUES('agent:'||?1,'broken JSON')",
                [second.id],
            )
            .unwrap();
        store.conn.execute_batch("DROP TABLE native_rows").unwrap();
        let metadata = store.mobile_session_metadata().unwrap();
        assert_eq!(metadata[&first.id].model.as_deref(), Some("gpt-6.1-sol"));
        assert_eq!(metadata[&first.id].effort.as_deref(), Some("medium"));
        assert_eq!(metadata[&first.id].worktree_cwd.as_deref(), Some("/linked"));
        assert_eq!(metadata[&first.id].access, AccessMode::Auto);
        assert!(metadata[&first.id].worktree_removed);
        assert_eq!(metadata[&second.id], MobileSessionMetadata::default());
        // Saved model controls fill in the effort when the top-level field is absent.
        store
            .conn
            .execute(
                "UPDATE native_settings SET value=?2 WHERE key='agent:'||?1",
                rusqlite::params![
                    first.id,
                    serde_json::json!({"model":"codex:gpt-6.1-sol", "model_settings":{"reasoningEffort":"high"}}).to_string()
                ],
            )
            .unwrap();
        let fallback = store.mobile_session_metadata().unwrap();
        assert_eq!(fallback[&first.id].effort.as_deref(), Some("high"));
    }

    #[test]
    fn sidebar_snapshot_keeps_old_history_without_reading_transcripts() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let first = store.create("codex", "/work/first").unwrap();
        let second = store.create("claude", "/work/second").unwrap();
        // A malformed body must not be decoded while gathering sidebar state.
        store.conn.execute("INSERT INTO native_rows(session_id,row_ix,role,body,first) VALUES(?1,0,'user','not JSON',1)", [first.id]).unwrap();
        let snapshot = store.session_sidebar_metadata(&["/work/first".into()]);
        assert!(snapshot.worktrees.contains_key(&first.id));
        assert!(snapshot.worktrees.contains_key(&second.id));
        assert!(snapshot.details.contains_key(&first.id));
        assert!(snapshot.details.contains_key(&second.id));
        assert!(snapshot.groups.contains_key("/work/first"));
        assert!(!snapshot.groups.contains_key("/work/second"));
    }
}
