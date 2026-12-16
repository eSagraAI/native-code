//! Native artifacts and their revisions, stored in the local SQLite database.
//! Tables are created idempotently on writable open, so existing databases
//! gain artifacts without touching desktop tables or notes.
use super::Store;
use crate::artifacts::{
    self, Artifact, ArtifactDraft, ArtifactFilter, ArtifactKind, ArtifactSummary, ArtifactVersion,
    ArtifactVersionSummary, MAX_VERSIONS,
};
use rusqlite::{params, types::Value, Connection, OptionalExtension};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS artifacts (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  title TEXT NOT NULL,
  summary TEXT NOT NULL DEFAULT '',
  language TEXT NOT NULL DEFAULT '',
  body TEXT NOT NULL,
  session_id INTEGER NOT NULL DEFAULT 0,
  project TEXT NOT NULL DEFAULT '',
  author TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  current_version INTEGER NOT NULL DEFAULT 1,
  streaming INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS artifacts_updated_idx ON artifacts(updated_at DESC, id);
CREATE INDEX IF NOT EXISTS artifacts_session_idx ON artifacts(session_id, updated_at DESC);
CREATE INDEX IF NOT EXISTS artifacts_project_idx ON artifacts(project, updated_at DESC);
CREATE TABLE IF NOT EXISTS artifact_versions (
  artifact_id TEXT NOT NULL,
  version INTEGER NOT NULL,
  title TEXT NOT NULL,
  summary TEXT NOT NULL DEFAULT '',
  language TEXT NOT NULL DEFAULT '',
  body TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (artifact_id, version)
);
";

pub(super) fn ensure(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(SCHEMA).map_err(|e| e.to_string())
}

fn now_ms() -> i64 {
    crate::time::now_ms().min(i64::MAX as u64) as i64
}

fn as_u64(value: i64) -> u64 {
    value.max(0) as u64
}

fn read_artifact(row: &rusqlite::Row<'_>) -> rusqlite::Result<(Artifact, String)> {
    let kind: String = row.get(1)?;
    Ok((
        Artifact {
            id: row.get(0)?,
            kind: ArtifactKind::Document,
            title: row.get(2)?,
            summary: row.get(3)?,
            language: row.get(4)?,
            body: row.get(5)?,
            session_id: row.get(6)?,
            project: row.get(7)?,
            author: row.get(8)?,
            created_at: as_u64(row.get(9)?),
            updated_at: as_u64(row.get(10)?),
            version: as_u64(row.get(11)?),
            streaming: row.get::<_, i64>(12)? != 0,
        },
        kind,
    ))
}

fn parse_artifact(row: &rusqlite::Row<'_>) -> rusqlite::Result<Artifact> {
    let (mut artifact, kind) = read_artifact(row)?;
    // Invalid stored kinds are surfaced as an error rather than silently
    // rewriting history; kind_from_db keeps the message legible.
    artifact.kind = match kind.as_str() {
        "document" => ArtifactKind::Document,
        "code" => ArtifactKind::Code,
        "mermaid" => ArtifactKind::Mermaid,
        "visual" => ArtifactKind::Visual,
        "image" => ArtifactKind::Image,
        _ => {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("Unknown artifact kind: {kind}"),
                )),
            ));
        }
    };
    Ok(artifact)
}

const SELECT_ARTIFACT: &str = "SELECT id,kind,title,summary,language,body,session_id,project,author,created_at,updated_at,current_version,streaming FROM artifacts";

impl Store {
    fn artifacts_readable(&self) -> Result<bool, String> {
        super::shared::has_table(&self.conn, "artifacts")
    }

    fn artifacts_writable(&self) -> Result<(), String> {
        if self
            .shared
            .as_ref()
            .is_some_and(|shared| shared.is_read_only())
        {
            return Err("This Native Code store is read-only".into());
        }
        ensure(&self.conn)
    }

    pub fn artifact(&self, id: &str) -> Result<Option<Artifact>, String> {
        if !self.artifacts_readable()? {
            return Ok(None);
        }
        self.conn
            .query_row(
                &format!("{SELECT_ARTIFACT} WHERE id=?1"),
                params![id],
                parse_artifact,
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn artifact_summaries(
        &self,
        filter: &ArtifactFilter,
    ) -> Result<Vec<ArtifactSummary>, String> {
        if !self.artifacts_readable()? {
            return Ok(Vec::new());
        }
        let mut clauses = Vec::new();
        let mut values: Vec<Value> = Vec::new();
        if let Some(session_id) = filter.session_id {
            values.push(session_id.into());
            clauses.push(format!("session_id = ?{}", values.len()));
        }
        if let Some(kind) = filter.kind {
            values.push(kind.id().to_owned().into());
            clauses.push(format!("kind = ?{}", values.len()));
        }
        if let Some(query) = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|query| !query.is_empty())
        {
            let query = format!("%{}%", escape_like(&query.to_lowercase()));
            values.push(query.into());
            let n = values.len();
            clauses.push(format!(
                "(lower(id) LIKE ?{n} ESCAPE '\\' OR lower(title) LIKE ?{n} ESCAPE '\\' OR lower(summary) LIKE ?{n} ESCAPE '\\' OR lower(body) LIKE ?{n} ESCAPE '\\')"
            ));
        }
        let where_clause = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT id,kind,title,summary,language,session_id,project,author,created_at,updated_at,current_version,streaming FROM artifacts{where_clause} ORDER BY updated_at DESC, id ASC"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(values.iter()), |row| {
                let kind: String = row.get(1)?;
                let kind = ArtifactKind::parse(&kind).unwrap_or(ArtifactKind::Document);
                Ok(ArtifactSummary {
                    id: row.get(0)?,
                    kind,
                    title: row.get(2)?,
                    summary: row.get(3)?,
                    language: row.get(4)?,
                    session_id: row.get(5)?,
                    project: row.get(6)?,
                    author: row.get(7)?,
                    created_at: as_u64(row.get(8)?),
                    updated_at: as_u64(row.get(9)?),
                    version: as_u64(row.get(10)?),
                    streaming: row.get::<_, i64>(11)? != 0,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut result = Vec::new();
        let offset = filter.offset;
        let limit = filter.bounded_limit();
        let mut matched = 0usize;
        for row in rows {
            let summary = row.map_err(|e| e.to_string())?;
            if let Some(project) = filter.project.as_deref() {
                if !artifacts::same_project(project, &summary.project) {
                    continue;
                }
            }
            if matched < offset {
                matched += 1;
                continue;
            }
            matched += 1;
            result.push(summary);
            if result.len() >= limit {
                break;
            }
        }
        Ok(result)
    }

    /// Total artifacts in the local library, for navigation counts.
    pub fn artifact_total_count(&self) -> Result<usize, String> {
        if !self.artifacts_readable()? {
            return Ok(0);
        }
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM artifacts", [], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        Ok(count.max(0) as usize)
    }

    pub fn artifact_count(&self, session_id: i64) -> Result<usize, String> {
        if !self.artifacts_readable()? {
            return Ok(0);
        }
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM artifacts WHERE session_id=?1",
                params![session_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(count.max(0) as usize)
    }

    pub fn artifact_versions(&self, id: &str) -> Result<Vec<ArtifactVersionSummary>, String> {
        if !self.artifacts_readable()? {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .conn
            .prepare(
                "SELECT version,title,summary,language,length(CAST(body AS BLOB)),created_at
                 FROM artifact_versions WHERE artifact_id=?1 ORDER BY version DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![id], |row| {
                Ok(ArtifactVersionSummary {
                    version: as_u64(row.get(0)?),
                    title: row.get(1)?,
                    summary: row.get(2)?,
                    language: row.get(3)?,
                    bytes: row.get::<_, i64>(4)?.max(0) as usize,
                    created_at: as_u64(row.get(5)?),
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())
    }

    pub fn artifact_version(
        &self,
        id: &str,
        version: u64,
    ) -> Result<Option<ArtifactVersion>, String> {
        if !self.artifacts_readable()? {
            return Ok(None);
        }
        self.conn
            .query_row(
                "SELECT artifact_id,version,title,summary,language,body,created_at
                 FROM artifact_versions WHERE artifact_id=?1 AND version=?2",
                params![id, version.min(i64::MAX as u64) as i64],
                |row| {
                    Ok(ArtifactVersion {
                        artifact_id: row.get(0)?,
                        version: as_u64(row.get(1)?),
                        title: row.get(2)?,
                        summary: row.get(3)?,
                        language: row.get(4)?,
                        body: row.get(5)?,
                        created_at: as_u64(row.get(6)?),
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    /// Create an artifact or update one owned by `session_id`. A finalized
    /// content change adds a version; streaming updates revise the current
    /// version in place until a non-streaming call finalizes it.
    pub fn publish_artifact(
        &self,
        draft: ArtifactDraft,
        session_id: i64,
        project: &str,
        author: &str,
    ) -> Result<Artifact, String> {
        self.artifacts_writable()?;
        if let Some(id) = draft.id.as_deref() {
            artifacts::validate_id(id)?;
        }
        let existing = match draft.id.as_deref() {
            Some(id) => self.artifact(id)?,
            None => None,
        };
        if let Some(existing) = existing {
            if existing.session_id != session_id {
                return Err(
                    "Artifact belongs to another thread; publish a new artifact instead".into(),
                );
            }
            let kind = match draft.kind {
                Some(kind) if kind != existing.kind => {
                    return Err("An artifact's kind cannot change between versions".into())
                }
                _ => existing.kind,
            };
            let title = match draft.title.as_deref() {
                Some(title) => artifacts::normalize_title(title)?,
                None => existing.title.clone(),
            };
            let body = match draft.body.as_deref() {
                Some(body) => artifacts::normalize_body(body),
                None => existing.body.clone(),
            };
            let summary = match draft.summary.as_deref() {
                Some(summary) => artifacts::normalize_summary(summary)?,
                None => existing.summary.clone(),
            };
            let language = match draft.language.as_deref() {
                Some(language) => artifacts::normalize_language(language)?,
                None => existing.language.clone(),
            };
            artifacts::validate_body(kind, &body)?;
            let streaming = draft.streaming;
            let content_changed = body != existing.body;
            let metadata_changed = title != existing.title
                || summary != existing.summary
                || language != existing.language;
            let streaming_changed = streaming != existing.streaming;
            if !content_changed && !metadata_changed && !streaming_changed {
                return Ok(existing);
            }
            let now = now_ms();
            let tx = self
                .conn
                .unchecked_transaction()
                .map_err(|e| e.to_string())?;
            if existing.streaming {
                // Streaming publication: revise the tip revision in place.
                tx.execute(
                    "UPDATE artifacts SET kind=?2,title=?3,summary=?4,language=?5,body=?6,
                        updated_at=?7,streaming=?8 WHERE id=?1",
                    params![
                        existing.id,
                        kind.id(),
                        title,
                        summary,
                        language,
                        body,
                        now,
                        streaming as i64
                    ],
                )
                .map_err(|e| e.to_string())?;
                tx.execute(
                    "UPDATE artifact_versions SET title=?3,summary=?4,language=?5,body=?6
                     WHERE artifact_id=?1 AND version=?2",
                    params![
                        existing.id,
                        existing.version as i64,
                        title,
                        summary,
                        language,
                        body
                    ],
                )
                .map_err(|e| e.to_string())?;
            } else if content_changed {
                let version = existing.version.saturating_add(1);
                tx.execute(
                    "UPDATE artifacts SET kind=?2,title=?3,summary=?4,language=?5,body=?6,
                        updated_at=?7,current_version=?8,streaming=?9 WHERE id=?1",
                    params![
                        existing.id,
                        kind.id(),
                        title,
                        summary,
                        language,
                        body,
                        now,
                        version as i64,
                        streaming as i64
                    ],
                )
                .map_err(|e| e.to_string())?;
                tx.execute(
                    "INSERT INTO artifact_versions(artifact_id,version,title,summary,language,body,created_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7)",
                    params![
                        existing.id,
                        version as i64,
                        title,
                        summary,
                        language,
                        body,
                        now
                    ],
                )
                .map_err(|e| e.to_string())?;
                if version > MAX_VERSIONS {
                    let cutoff = (version - MAX_VERSIONS) as i64;
                    tx.execute(
                        "DELETE FROM artifact_versions WHERE artifact_id=?1 AND version<=?2",
                        params![existing.id, cutoff],
                    )
                    .map_err(|e| e.to_string())?;
                }
            } else {
                // Metadata-only change on a finalized artifact: keep history,
                // update the latest revision's labels alongside it.
                tx.execute(
                    "UPDATE artifacts SET title=?2,summary=?3,language=?4,updated_at=?5,
                        streaming=?6 WHERE id=?1",
                    params![existing.id, title, summary, language, now, streaming as i64],
                )
                .map_err(|e| e.to_string())?;
                tx.execute(
                    "UPDATE artifact_versions SET title=?3,summary=?4,language=?5
                     WHERE artifact_id=?1 AND version=?2",
                    params![
                        existing.id,
                        existing.version as i64,
                        title,
                        summary,
                        language
                    ],
                )
                .map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())?;
            return self
                .artifact(&existing.id)?
                .ok_or_else(|| "Artifact disappeared after saving".into());
        }

        let kind = draft
            .kind
            .ok_or("Provide kind: document, code, mermaid, visual or image")?;
        let title = artifacts::normalize_title(
            draft
                .title
                .as_deref()
                .ok_or("Provide a title for a new artifact")?,
        )?;
        let body = artifacts::normalize_body(
            draft
                .body
                .as_deref()
                .ok_or("Provide body content for a new artifact")?,
        );
        artifacts::validate_body(kind, &body)?;
        let summary = match draft.summary.as_deref() {
            Some(summary) => artifacts::normalize_summary(summary)?,
            None => artifacts::excerpt(kind, &body),
        };
        let language = match draft.language.as_deref() {
            Some(language) => artifacts::normalize_language(language)?,
            None => String::new(),
        };
        let id = match draft.id {
            Some(id) => {
                artifacts::validate_id(&id)?;
                if self.artifact(&id)?.is_some() {
                    return Err(format!("Artifact already exists: {id}"));
                }
                id
            }
            None => {
                let mut candidate = artifacts::generated_id(None);
                while self.artifact(&candidate)?.is_some() {
                    candidate = artifacts::generated_id(None);
                }
                candidate
            }
        };
        let now = now_ms();
        let project = project.trim().to_owned();
        let author: String = author.trim().chars().take(40).collect();
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO artifacts(id,kind,title,summary,language,body,session_id,project,author,created_at,updated_at,current_version,streaming)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10,1,?11)",
            params![
                id,
                kind.id(),
                title,
                summary,
                language,
                body,
                session_id,
                project,
                author,
                now,
                draft.streaming as i64
            ],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO artifact_versions(artifact_id,version,title,summary,language,body,created_at)
             VALUES(?1,1,?2,?3,?4,?5,?6)",
            params![id, title, summary, language, body, now],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        self.artifact(&id)?
            .ok_or_else(|| "Artifact disappeared after saving".into())
    }

    /// Rename an artifact without adding a content version.
    pub fn rename_artifact(&self, id: &str, title: &str) -> Result<Artifact, String> {
        self.artifacts_writable()?;
        let title = artifacts::normalize_title(title)?;
        let existing = self.artifact(id)?.ok_or("Artifact not found")?;
        if existing.title == title {
            return Ok(existing);
        }
        let now = now_ms();
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE artifacts SET title=?2,updated_at=?3 WHERE id=?1",
            params![id, title, now],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE artifact_versions SET title=?3 WHERE artifact_id=?1 AND version=?2",
            params![id, existing.version as i64, title],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        self.artifact(id)?
            .ok_or_else(|| "Artifact disappeared after rename".into())
    }

    pub fn delete_artifact(&self, id: &str) -> Result<bool, String> {
        self.artifacts_writable()?;
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM artifact_versions WHERE artifact_id=?1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
        let removed = tx
            .execute("DELETE FROM artifacts WHERE id=?1", params![id])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(removed > 0)
    }

    /// Called when a turn settles so a publisher that forgot streaming:false
    /// does not leave an artifact marked live.
    pub fn finish_streaming_artifacts(&self, session_id: i64) -> Result<usize, String> {
        self.artifacts_writable()?;
        let now = now_ms();
        self.conn
            .execute(
                "UPDATE artifacts SET streaming=0,updated_at=?2 WHERE session_id=?1 AND streaming<>0",
                params![session_id, now],
            )
            .map_err(|e| e.to_string())
    }
}

fn escape_like(query: &str) -> String {
    query
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifacts::{ArtifactCardRef, ArtifactDraft};

    fn draft(kind: &str, title: &str, body: &str) -> ArtifactDraft {
        ArtifactDraft {
            kind: ArtifactKind::parse(kind),
            title: Some(title.into()),
            body: Some(body.into()),
            ..Default::default()
        }
    }

    #[test]
    fn publish_version_streaming_rename_and_delete_roundtrip() {
        let path = std::env::temp_dir().join(format!(
            "native-code-artifacts-store-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = Store::open_desktop(&path).unwrap();
        let session = store.create("claude", "/repo").unwrap();
        let saved = store
            .publish_artifact(
                draft("markdown", "Release report", "# Release\n\nFirst cut."),
                session.id,
                "/repo",
                "claude",
            )
            .unwrap();
        assert_eq!(saved.version, 1);
        assert_eq!(saved.kind, ArtifactKind::Document);
        assert_eq!(saved.summary, "First cut.");
        assert_eq!(saved.session_id, session.id);
        assert_eq!(saved.author, "claude");
        let id = saved.id.clone();

        // Identical republish is a no-op.
        let mut identical = draft("document", "Release report", "# Release\n\nFirst cut.");
        identical.id = Some(id.clone());
        let same = store
            .publish_artifact(identical, session.id, "/repo", "claude")
            .unwrap();
        assert_eq!(same.version, 1);

        // Finalized change adds a version.
        let mut update = ArtifactDraft {
            id: Some(id.clone()),
            body: Some("# Release\n\nSecond pass.".into()),
            ..Default::default()
        };
        let second = store
            .publish_artifact(update.clone(), session.id, "/repo", "claude")
            .unwrap();
        assert_eq!(second.version, 2);
        let versions = store.artifact_versions(&id).unwrap();
        assert_eq!(
            versions.iter().map(|v| v.version).collect::<Vec<_>>(),
            vec![2, 1]
        );
        assert_eq!(
            store.artifact_version(&id, 1).unwrap().unwrap().body,
            "# Release\n\nFirst cut."
        );

        // Streaming updates revise the tip in place until finalized.
        update.body = Some("# Release\n\nStreaming 1".into());
        update.streaming = true;
        let streaming = store
            .publish_artifact(update.clone(), session.id, "/repo", "claude")
            .unwrap();
        assert_eq!(streaming.version, 3);
        assert!(streaming.streaming);
        update.body = Some("# Release\n\nStreaming 2".into());
        let streaming = store
            .publish_artifact(update.clone(), session.id, "/repo", "claude")
            .unwrap();
        assert_eq!(streaming.version, 3);
        assert_eq!(store.artifact_versions(&id).unwrap().len(), 3);
        assert_eq!(
            store.artifact_version(&id, 3).unwrap().unwrap().body,
            "# Release\n\nStreaming 2"
        );
        update.body = Some("# Release\n\nFinal".into());
        update.streaming = false;
        let finalized = store
            .publish_artifact(update, session.id, "/repo", "claude")
            .unwrap();
        assert_eq!(finalized.version, 3);
        assert!(!finalized.streaming);

        // Rename keeps the revision count.
        let renamed = store.rename_artifact(&id, "Release readiness").unwrap();
        assert_eq!(renamed.title, "Release readiness");
        assert_eq!(renamed.version, 3);
        assert_eq!(store.artifact_versions(&id).unwrap().len(), 3);

        // Another thread cannot overwrite the artifact.
        let other = store.create("codex", "/repo").unwrap();
        let err = store
            .publish_artifact(
                ArtifactDraft {
                    id: Some(id.clone()),
                    body: Some("hijack".into()),
                    ..Default::default()
                },
                other.id,
                "/repo",
                "codex",
            )
            .unwrap_err();
        assert!(err.contains("another thread"));

        // Registry filters.
        let filter = ArtifactFilter {
            project: Some("/repo".into()),
            query: Some("release".into()),
            ..Default::default()
        };
        assert_eq!(store.artifact_summaries(&filter).unwrap().len(), 1);
        assert_eq!(store.artifact_count(session.id).unwrap(), 1);
        assert!(store
            .artifact_summaries(&ArtifactFilter {
                project: Some("/elsewhere".into()),
                ..Default::default()
            })
            .unwrap()
            .is_empty());

        assert!(store.delete_artifact(&id).unwrap());
        assert!(store.artifact(&id).unwrap().is_none());
        assert!(store.artifact_versions(&id).unwrap().is_empty());
        assert!(!store.delete_artifact(&id).unwrap());

        drop(store);
        let reopened = Store::open_desktop(&path).unwrap();
        let published = reopened
            .publish_artifact(
                draft("code", "Limiter", "fn limit() {}"),
                session.id,
                "/repo",
                "codex",
            )
            .unwrap();
        assert_eq!(published.version, 1);
        drop(reopened);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn visual_and_image_kinds_validate_and_finish_streaming_per_turn() {
        let path = std::env::temp_dir().join(format!(
            "native-code-artifacts-kinds-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = Store::open_desktop(&path).unwrap();
        let session = store.create("codex", "/repo").unwrap();
        let bad = store.publish_artifact(
            draft("visual", "Broken", "while (true) {}"),
            session.id,
            "/repo",
            "codex",
        );
        assert!(bad.is_err());
        let visual = store
            .publish_artifact(
                ArtifactDraft {
                    id: Some("dashboard".into()),
                    kind: Some(ArtifactKind::Visual),
                    title: Some("Throughput".into()),
                    body: Some("return () => visual.text('Ready');".into()),
                    streaming: true,
                    ..Default::default()
                },
                session.id,
                "/repo",
                "codex",
            )
            .unwrap();
        assert_eq!(visual.kind, ArtifactKind::Visual);
        assert!(visual.streaming);
        let image = store
            .publish_artifact(
                draft(
                    "image",
                    "Chart",
                    "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAFgwJ/lK3nWQAAAABJRU5ErkJggg==",
                ),
                session.id,
                "/repo",
                "codex",
            )
            .unwrap();
        assert_eq!(image.kind, ArtifactKind::Image);
        assert!(image.summary.starts_with("Image"));
        assert_eq!(store.finish_streaming_artifacts(session.id).unwrap(), 1);
        assert!(!store.artifact("dashboard").unwrap().unwrap().streaming);
        let summary = store
            .artifact_summaries(&ArtifactFilter::default())
            .unwrap();
        assert_eq!(summary[0].version, 1);
        let reference = ArtifactCardRef::of(&visual);
        assert_eq!(reference.id, "dashboard");
        drop(store);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn legacy_database_gains_artifacts_without_touching_notes_or_sessions() {
        let path = std::env::temp_dir().join(format!(
            "native-code-artifacts-legacy-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        // A minimal older desktop schema without the artifact tables.
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE sessions (
                   id TEXT PRIMARY KEY, cwd TEXT NOT NULL, harness TEXT NOT NULL,
                   model TEXT NOT NULL, model_settings TEXT NOT NULL DEFAULT '{}',
                   runtime_mode TEXT NOT NULL, title TEXT NOT NULL, provider_session_id TEXT,
                   blocks_json TEXT NOT NULL DEFAULT '[]', created_at INTEGER NOT NULL,
                   updated_at INTEGER NOT NULL
                 );
                 CREATE TABLE notes(id TEXT PRIMARY KEY,slug TEXT NOT NULL UNIQUE,title TEXT NOT NULL,
                   body TEXT NOT NULL DEFAULT '',tags_json TEXT NOT NULL DEFAULT '[]',source_session_id TEXT,
                   source_cwd TEXT,slug_pending INTEGER NOT NULL DEFAULT 0,created_at INTEGER NOT NULL,
                   updated_at INTEGER NOT NULL);",
            )
            .unwrap();
        }
        let store = Store::open_desktop(&path).unwrap();
        assert!(store
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('artifacts','artifact_versions')",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap()
            == 2);
        let notes_before: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM notes", [], |row| row.get(0))
            .unwrap();
        assert_eq!(notes_before, 0);
        let session = store.create("claude", "/repo").unwrap();
        store
            .publish_artifact(
                draft("document", "Doc", "Body"),
                session.id,
                "/repo",
                "claude",
            )
            .unwrap();
        assert_eq!(store.list_notes().unwrap().len(), 0);
        assert_eq!(store.artifact_count(session.id).unwrap(), 1);
        drop(store);
        let _ = std::fs::remove_file(&path);
    }
}
