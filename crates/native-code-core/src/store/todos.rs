//! Native To-dos stored in the local SQLite database. Tables are created
//! idempotently on writable open; legacy Notes are copied once into Backlog
//! without touching the `notes` table, so Artifacts and @note keep working.
use super::Store;
use crate::todos::{self, Todo, TodoCreate, TodoPatch, TodoPriority, TodoStatus, MAX_BODY};
use rusqlite::{params, Connection, OptionalExtension};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS todos (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  body TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'todo',
  priority TEXT NOT NULL DEFAULT 'none',
  project TEXT,
  tags_json TEXT NOT NULL DEFAULT '[]',
  session_id INTEGER,
  session_provider TEXT,
  source_session_id TEXT,
  migrated_from_note TEXT,
  position REAL NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  completed_at INTEGER
);
CREATE UNIQUE INDEX IF NOT EXISTS todos_migrated_note_idx
  ON todos(migrated_from_note) WHERE migrated_from_note IS NOT NULL;
CREATE INDEX IF NOT EXISTS todos_lane_idx
  ON todos(status, position, created_at, id);
CREATE INDEX IF NOT EXISTS todos_project_idx ON todos(project);
CREATE TABLE IF NOT EXISTS todo_migrations (
  name TEXT PRIMARY KEY,
  applied_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS session_plans (
  session_id INTEGER PRIMARY KEY,
  title TEXT NOT NULL,
  explanation TEXT NOT NULL DEFAULT '',
  sections_json TEXT NOT NULL DEFAULT '{}',
  order_json TEXT NOT NULL DEFAULT '[]',
  updated_at INTEGER NOT NULL
);
";

const NOTES_MIGRATION: &str = "notes-to-todos-v1";

const SELECT: &str = "SELECT id,title,body,status,priority,project,tags_json,session_id,session_provider,source_session_id,migrated_from_note,position,created_at,updated_at,completed_at FROM todos";

pub(super) fn ensure(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(SCHEMA).map_err(|e| e.to_string())
}

fn now_i64() -> i64 {
    crate::time::now_ms().min(i64::MAX as u64) as i64
}

fn as_u64(value: i64) -> u64 {
    value.max(0) as u64
}

fn stored_kind_error(column: &str, value: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("Unknown to-do {column}: {value}"),
        )),
    )
}

fn read_todo(row: &rusqlite::Row<'_>) -> rusqlite::Result<Todo> {
    let status: String = row.get(3)?;
    let status =
        TodoStatus::from_id(&status).ok_or_else(|| stored_kind_error("status", &status))?;
    let priority: String = row.get(4)?;
    let priority =
        TodoPriority::from_id(&priority).ok_or_else(|| stored_kind_error("priority", &priority))?;
    let tags_json: String = row.get(6)?;
    let tags = serde_json::from_str::<Vec<String>>(&tags_json).unwrap_or_default();
    Ok(Todo {
        id: row.get(0)?,
        title: row.get(1)?,
        body: row.get(2)?,
        status,
        priority,
        project: row.get(5)?,
        tags,
        session_id: row.get(7)?,
        session_provider: row.get(8)?,
        source_session_id: row.get(9)?,
        migrated_from_note: row.get(10)?,
        position: row.get(11)?,
        created_at: as_u64(row.get(12)?),
        updated_at: as_u64(row.get(13)?),
        completed_at: row.get::<_, Option<i64>>(14)?.map(as_u64),
    })
}

fn normalize_source_session_id(value: Option<&str>) -> Result<Option<String>, String> {
    let Some(value) = value.map(str::trim).filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    if value.len() > 200
        || !value
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_'))
    {
        return Err("Invalid source session ID".into());
    }
    Ok(Some(value.to_owned()))
}

fn normalize_provider(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|provider| !provider.is_empty())
        .map(|provider| provider.chars().take(64).collect())
}

impl Store {
    /// Subscribe to live To-do changes on this store. The channel carries a
    /// coalescible change ping; callers reload from the store.
    pub fn subscribe_todo_changes(&self) -> async_channel::Receiver<()> {
        let (sender, receiver) = async_channel::unbounded();
        if let Ok(mut listeners) = self.todo_listeners.lock() {
            listeners.push(sender);
        }
        receiver
    }

    /// Notifies this store's subscribed UI surfaces after a To-do mutation.
    pub(crate) fn notify_todo_changes(&self) {
        if let Ok(mut listeners) = self.todo_listeners.lock() {
            listeners.retain(|sender| {
                if sender.is_closed() {
                    return false;
                }
                let _ = sender.try_send(());
                true
            });
        }
    }

    fn todos_readable(&self) -> Result<bool, String> {
        super::shared::has_table(&self.conn, "todos")
    }

    fn todos_writable(&self) -> Result<(), String> {
        if self
            .shared
            .as_ref()
            .is_some_and(|shared| shared.is_read_only())
        {
            return Err("This Native Code store is read-only".into());
        }
        ensure(&self.conn)
    }

    fn next_todo_position(&self, status: TodoStatus) -> Result<f64, String> {
        self.conn
            .query_row(
                "SELECT COALESCE(MAX(position), -1.0) + 1.0 FROM todos WHERE status=?1",
                [status.id()],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// Copied once on writable open: legacy Notes become Backlog To-dos with
    /// their title, body, tags, project and original timestamps. The `notes`
    /// table is left untouched for @note references and legacy `notes.*`.
    pub(super) fn todos_writable_for_plan(&self) -> Result<(), String> {
        self.todos_writable()
    }

    pub fn migrate_notes_to_todos(&self) -> Result<usize, String> {
        if self
            .shared
            .as_ref()
            .is_some_and(|shared| shared.is_read_only())
        {
            return Ok(0);
        }
        ensure(&self.conn)?;
        let applied: i64 = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM todo_migrations WHERE name=?1)",
                [NOTES_MIGRATION],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if applied != 0 {
            return Ok(0);
        }
        let notes = self.list_notes()?;
        let now = now_i64();
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let mut position = tx
            .query_row(
                "SELECT COALESCE(MAX(position), -1.0) + 1.0 FROM todos WHERE status=?1",
                [TodoStatus::Backlog.id()],
                |row| row.get::<_, f64>(0),
            )
            .map_err(|e| e.to_string())?;
        let mut imported = 0usize;
        for note in notes {
            let hash = crate::mono::files::content_hash(&note.id);
            let id = format!("todo-note-{}", &hash[..32]);
            let title = todos::normalize_title(&note.title).unwrap_or_else(|_| "Untitled".into());
            let body = todos::normalize_body(&note.body).unwrap_or_else(|_| {
                let mut end = MAX_BODY.min(note.body.len());
                while !note.body.is_char_boundary(end) {
                    end -= 1;
                }
                note.body[..end].to_owned()
            });
            let project = todos::normalize_project(note.source_cwd.as_deref()).unwrap_or(None);
            let tags = todos::normalize_tags(&note.tags);
            let tags_json = serde_json::to_string(&tags).unwrap_or_else(|_| "[]".into());
            let created = note.created_at.max(0);
            let updated = note.updated_at.max(created);
            let changed = tx
                .execute(
                    "INSERT OR IGNORE INTO todos (
                       id,title,body,status,priority,project,tags_json,session_id,
                       session_provider,source_session_id,migrated_from_note,position,
                       created_at,updated_at,completed_at
                     ) VALUES (?1,?2,?3,?4,'none',?5,?6,NULL,NULL,?7,?8,?9,?10,?11,NULL)",
                    params![
                        id,
                        title,
                        body,
                        TodoStatus::Backlog.id(),
                        project,
                        tags_json,
                        note.source_session_id,
                        note.id,
                        position,
                        created,
                        updated,
                    ],
                )
                .map_err(|e| e.to_string())?;
            if changed > 0 {
                imported += 1;
                position += 1.0;
            }
        }
        tx.execute(
            "INSERT OR IGNORE INTO todo_migrations(name, applied_at) VALUES(?1, ?2)",
            params![NOTES_MIGRATION, now],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(imported)
    }

    pub fn list_todos(&self) -> Result<Vec<Todo>, String> {
        if !self.todos_readable()? {
            return Ok(Vec::new());
        }
        let mut query = self
            .conn
            .prepare(&format!(
                "{SELECT} ORDER BY CASE status WHEN 'backlog' THEN 0 WHEN 'todo' THEN 1 WHEN 'in_progress' THEN 2 ELSE 3 END, position ASC, created_at ASC, id ASC"
            ))
            .map_err(|e| e.to_string())?;
        let rows = query.query_map([], read_todo).map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())
    }

    pub fn get_todo(&self, id: &str) -> Result<Option<Todo>, String> {
        todos::valid_id(id)?;
        if !self.todos_readable()? {
            return Ok(None);
        }
        self.conn
            .query_row(&format!("{SELECT} WHERE id=?1"), params![id], read_todo)
            .optional()
            .map_err(|e| e.to_string())
    }

    /// Open To-dos for the sidebar counter (every lane except Done).
    pub fn todo_open_count(&self) -> Result<usize, String> {
        if !self.todos_readable()? {
            return Ok(0);
        }
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM todos WHERE status<>?1",
                [TodoStatus::Done.id()],
                |row| row.get::<_, i64>(0),
            )
            .map(|count| count.max(0) as usize)
            .map_err(|e| e.to_string())
    }

    pub fn create_todo(&self, create: &TodoCreate) -> Result<Todo, String> {
        self.todos_writable()?;
        let title = todos::normalize_title(&create.title)?;
        let body = todos::normalize_body(&create.body)?;
        let project = todos::normalize_project(create.project.as_deref())?;
        let tags = todos::normalize_tags(&create.tags);
        todos::validate_session_id(create.session_id)?;
        if let Some(provider) = &create.session_provider {
            if provider.len() > 64 {
                return Err("Session provider is too long".into());
            }
        }
        let session_provider = normalize_provider(create.session_provider.as_deref());
        let source_session_id = normalize_source_session_id(create.source_session_id.as_deref())?;
        let id = match create.id.as_deref() {
            Some(id) => {
                todos::valid_id(id)?;
                id.to_owned()
            }
            None => todos::generated_id(),
        };
        if self.get_todo(&id)?.is_some() {
            return Err(format!("To-do already exists: {id}"));
        }
        let tags_json = serde_json::to_string(&tags).map_err(|e| e.to_string())?;
        let now = now_i64();
        let position = self.next_todo_position(create.status)?;
        let completed_at = create.status.is_done().then_some(now);
        self.conn
            .execute(
                "INSERT INTO todos (
                   id,title,body,status,priority,project,tags_json,session_id,
                   session_provider,source_session_id,migrated_from_note,position,
                   created_at,updated_at,completed_at
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,NULL,?11,?12,?12,?13)",
                params![
                    id,
                    title,
                    body,
                    create.status.id(),
                    create.priority.id(),
                    project,
                    tags_json,
                    create.session_id,
                    session_provider,
                    source_session_id,
                    position,
                    now,
                    completed_at,
                ],
            )
            .map_err(|e| e.to_string())?;
        let todo = self
            .get_todo(&id)?
            .ok_or_else(|| "To-do disappeared after creation".to_owned())?;
        self.notify_todo_changes();
        Ok(todo)
    }

    pub fn update_todo(&self, id: &str, patch: &TodoPatch) -> Result<Todo, String> {
        todos::valid_id(id)?;
        self.todos_writable()?;
        let existing = self
            .get_todo(id)?
            .ok_or("To-do not found in this project")?;
        if patch.is_empty() {
            return Ok(existing);
        }
        let title = match &patch.title {
            Some(title) => todos::normalize_title(title)?,
            None => existing.title.clone(),
        };
        let body = match &patch.body {
            Some(body) => todos::normalize_body(body)?,
            None => existing.body.clone(),
        };
        let priority = patch.priority.unwrap_or(existing.priority);
        let project = match &patch.project {
            Some(project) => todos::normalize_project(project.as_deref())?,
            None => existing.project.clone(),
        };
        let tags = match &patch.tags {
            Some(tags) => todos::normalize_tags(tags),
            None => existing.tags.clone(),
        };
        let session_id = match patch.session_id {
            Some(session_id) => {
                todos::validate_session_id(session_id)?;
                session_id
            }
            None => existing.session_id,
        };
        let session_provider = match &patch.session_provider {
            Some(provider) => {
                if provider.as_deref().is_some_and(|p| p.len() > 64) {
                    return Err("Session provider is too long".into());
                }
                normalize_provider(provider.as_deref())
            }
            None => existing.session_provider.clone(),
        };
        let status = patch.status.unwrap_or(existing.status);
        let status_changed = status != existing.status;
        let now = now_i64();
        let now_u = as_u64(now);
        let completed_at = if status.is_done() {
            if existing.status.is_done() {
                existing.completed_at.or(Some(now_u))
            } else {
                Some(now_u)
            }
        } else {
            None
        };
        let position = match patch.position {
            Some(position) if position.is_finite() => position,
            Some(_) => return Err("position must be a finite number".into()),
            None if status_changed => self.next_todo_position(status)?,
            None => existing.position,
        };
        let changed = title != existing.title
            || body != existing.body
            || priority != existing.priority
            || project != existing.project
            || tags != existing.tags
            || status_changed
            || session_id != existing.session_id
            || session_provider != existing.session_provider
            || position != existing.position;
        let updated_at = if changed { now_u } else { existing.updated_at };
        let tags_json = serde_json::to_string(&tags).map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "UPDATE todos SET title=?2,body=?3,status=?4,priority=?5,project=?6,
                   tags_json=?7,session_id=?8,session_provider=?9,position=?10,
                   updated_at=?11,completed_at=?12 WHERE id=?1",
                params![
                    id,
                    title,
                    body,
                    status.id(),
                    priority.id(),
                    project,
                    tags_json,
                    session_id,
                    session_provider,
                    position,
                    updated_at.min(i64::MAX as u64) as i64,
                    completed_at.map(|time| time.min(i64::MAX as u64) as i64),
                ],
            )
            .map_err(|e| e.to_string())?;
        let todo = self
            .get_todo(id)?
            .ok_or_else(|| "To-do disappeared after update".to_owned())?;
        if changed {
            self.notify_todo_changes();
        }
        Ok(todo)
    }

    pub fn complete_todo(&self, id: &str, done: bool) -> Result<Todo, String> {
        todos::valid_id(id)?;
        self.todos_writable()?;
        let existing = self
            .get_todo(id)?
            .ok_or("To-do not found in this project")?;
        if done == existing.status.is_done() {
            return Ok(existing);
        }
        self.update_todo(
            id,
            &TodoPatch {
                status: Some(if done {
                    TodoStatus::Done
                } else {
                    TodoStatus::Todo
                }),
                ..Default::default()
            },
        )
    }

    pub fn delete_todo(&self, id: &str) -> Result<Todo, String> {
        todos::valid_id(id)?;
        self.todos_writable()?;
        let existing = self
            .get_todo(id)?
            .ok_or("To-do not found in this project")?;
        self.conn
            .execute("DELETE FROM todos WHERE id=?1", params![id])
            .map_err(|e| e.to_string())?;
        self.notify_todo_changes();
        Ok(existing)
    }

    /// Moves a To-do to `status`, inserting before `before` (or at the end) and
    /// normalizing lane positions in one transaction.
    pub fn move_todo(
        &self,
        id: &str,
        status: TodoStatus,
        before: Option<&str>,
    ) -> Result<Todo, String> {
        todos::valid_id(id)?;
        self.todos_writable()?;
        let existing = self
            .get_todo(id)?
            .ok_or("To-do not found in this project")?;
        let all = self.list_todos()?;
        let old_lane: Vec<String> = all
            .iter()
            .filter(|todo| todo.status == status)
            .map(|todo| todo.id.clone())
            .collect();
        let mut new_lane: Vec<String> = old_lane
            .iter()
            .filter(|lane_id| lane_id.as_str() != id)
            .cloned()
            .collect();
        let index = before
            .and_then(|before| new_lane.iter().position(|lane_id| lane_id == before))
            .unwrap_or(new_lane.len());
        new_lane.insert(index, id.to_owned());
        let status_changed = existing.status != status;
        let reordered = old_lane != new_lane;
        if !status_changed && !reordered {
            return Ok(existing);
        }
        let now = now_i64();
        let now_u = as_u64(now);
        let completed_at = if status.is_done() {
            if existing.status.is_done() {
                existing.completed_at.or(Some(now_u))
            } else {
                Some(now_u)
            }
        } else {
            None
        };
        let completed_db = completed_at.map(|time| time.min(i64::MAX as u64) as i64);
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        for (position, lane_id) in new_lane.iter().enumerate() {
            if lane_id == id {
                tx.execute(
                    "UPDATE todos SET status=?2,position=?3,updated_at=?4,completed_at=?5 WHERE id=?1",
                    params![id, status.id(), position as f64, now, completed_db],
                )
                .map_err(|e| e.to_string())?;
            } else {
                tx.execute(
                    "UPDATE todos SET position=?2 WHERE id=?1",
                    params![lane_id, position as f64],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        let todo = self
            .get_todo(id)?
            .ok_or_else(|| "To-do disappeared after move".to_owned())?;
        self.notify_todo_changes();
        Ok(todo)
    }

    /// Links a session to a To-do; when `start` is true, Backlog/To do items
    /// move to In progress.
    pub fn attach_todo_session(
        &self,
        id: &str,
        session_id: i64,
        provider: Option<&str>,
        start: bool,
    ) -> Result<Todo, String> {
        todos::valid_id(id)?;
        todos::validate_session_id(Some(session_id))?;
        self.todos_writable()?;
        let existing = self
            .get_todo(id)?
            .ok_or("To-do not found in this project")?;
        let status =
            (start && existing.status != TodoStatus::InProgress).then_some(TodoStatus::InProgress);
        self.update_todo(
            id,
            &TodoPatch {
                status,
                session_id: Some(Some(session_id)),
                session_provider: Some(normalize_provider(provider)),
                ..Default::default()
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn create(title: &str, status: TodoStatus) -> TodoCreate {
        TodoCreate {
            title: title.into(),
            status,
            ..Default::default()
        }
    }

    #[test]
    fn todos_crud_orders_lanes_and_tracks_completion() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let a = store
            .create_todo(&create("First", TodoStatus::Todo))
            .unwrap();
        let b = store
            .create_todo(&create("Second", TodoStatus::Todo))
            .unwrap();
        let c = store
            .create_todo(&create("Later", TodoStatus::Backlog))
            .unwrap();
        assert_eq!(a.id, store.list_todos().unwrap()[1].id);
        assert_eq!(store.todo_open_count().unwrap(), 3);

        let moved = store
            .move_todo(&c.id, TodoStatus::Todo, Some(&a.id))
            .unwrap();
        assert_eq!(moved.position, 0.);
        let lane: Vec<_> = store
            .list_todos()
            .unwrap()
            .into_iter()
            .filter(|todo| todo.status == TodoStatus::Todo)
            .map(|todo| todo.id)
            .collect();
        assert_eq!(lane, [c.id.clone(), a.id.clone(), b.id.clone()]);

        let completed = store.complete_todo(&a.id, true).unwrap();
        assert_eq!(completed.status, TodoStatus::Done);
        assert!(completed.completed_at.is_some());
        let count_after_complete: i64 = store
            .conn
            .query_row(
                "SELECT COUNT(*) FROM todos WHERE status='done'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count_after_complete, 1);
        assert_eq!(store.todo_open_count().unwrap(), 2);
        let reopened = store.complete_todo(&a.id, false).unwrap();
        assert_eq!(reopened.status, TodoStatus::Todo);
        assert!(reopened.completed_at.is_none());
        assert_eq!(
            store.complete_todo(&a.id, true).unwrap().status,
            TodoStatus::Done
        );

        let updated = store
            .update_todo(
                &b.id,
                &TodoPatch {
                    title: Some("Second, refined".into()),
                    body: Some("Step 1\nStep 2".into()),
                    priority: Some(TodoPriority::High),
                    project: Some(Some("/work/atlas".into())),
                    tags: Some(vec![" #Release ".into(), "release".into()]),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(updated.title, "Second, refined");
        assert_eq!(updated.priority, TodoPriority::High);
        assert_eq!(updated.project.as_deref(), Some("/work/atlas"));
        assert_eq!(updated.tags, ["release"]);
        let cleared = store
            .update_todo(
                &b.id,
                &TodoPatch {
                    project: Some(None),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(cleared.project.is_none());

        store
            .attach_todo_session(&c.id, 9, Some("codex"), true)
            .unwrap();
        let linked = store.get_todo(&c.id).unwrap().unwrap();
        assert_eq!(linked.status, TodoStatus::InProgress);
        assert_eq!(linked.session_id, Some(9));
        assert_eq!(linked.session_provider.as_deref(), Some("codex"));

        let deleted = store.delete_todo(&b.id).unwrap();
        assert_eq!(deleted.id, b.id);
        assert!(store.get_todo(&b.id).unwrap().is_none());
        assert!(store.delete_todo(&b.id).is_err());
    }

    #[test]
    fn validation_rejects_blank_titles_long_bodies_and_invalid_ids() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        assert!(store.create_todo(&create("   ", TodoStatus::Todo)).is_err());
        let mut big = create("Big", TodoStatus::Todo);
        big.body = "x".repeat(MAX_BODY + 1);
        assert!(store.create_todo(&big).is_err());
        let mut bad = create("Bad", TodoStatus::Todo);
        bad.id = Some("bad id".into());
        assert!(store.create_todo(&bad).is_err());
        let ok = store
            .create_todo(&create("Fine", TodoStatus::Todo))
            .unwrap();
        assert!(store.get_todo("bad id").is_err());
        assert!(store
            .update_todo(
                &ok.id,
                &TodoPatch {
                    title: Some(" ".into()),
                    ..Default::default()
                }
            )
            .is_err());
    }

    #[test]
    fn legacy_notes_migrate_once_to_backlog_and_stay_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native-code.db");
        {
            let store = Store::open_desktop(&path).unwrap();
            store
                .conn
                .execute(
                    "INSERT INTO notes(id,slug,title,body,tags_json,source_session_id,source_cwd,created_at,updated_at,content_kind)
                     VALUES('legacy-note','legacy-note','Plan the launch','# Launch\n\n- [ ] Tell the team','[\"release\"]','12','/work/atlas',100,200,'note')",
                    [],
                )
                .unwrap();
            store
                .conn
                .execute(
                    "INSERT INTO notes(id,slug,title,body,tags_json,source_cwd,created_at,updated_at,content_kind,artifact_kind)
                     VALUES('artifact-doc','artifact-doc','Report','Artifact body','[]','/work/atlas',100,200,'artifact','document')",
                    [],
                )
                .unwrap();
            // Existing desktop databases have no marker yet; reopening below
            // runs the automatic one-time migration.
            store
                .conn
                .execute(
                    "DELETE FROM todo_migrations WHERE name=?1",
                    [NOTES_MIGRATION],
                )
                .unwrap();
            assert!(store.list_todos().unwrap().is_empty());
            assert_eq!(store.list_notes().unwrap().len(), 1);
        }
        // Reopening migrates once and never duplicates.
        {
            let store = Store::open_desktop(&path).unwrap();
            let todos = store.list_todos().unwrap();
            assert_eq!(todos.len(), 1);
            let todo = &todos[0];
            assert_eq!(todo.title, "Plan the launch");
            assert_eq!(todo.body, "# Launch\n\n- [ ] Tell the team");
            assert_eq!(todo.status, TodoStatus::Backlog);
            assert_eq!(todo.priority, TodoPriority::None);
            assert_eq!(todo.project.as_deref(), Some("/work/atlas"));
            assert_eq!(todo.tags, ["release"]);
            assert_eq!(todo.source_session_id.as_deref(), Some("12"));
            assert_eq!(todo.migrated_from_note.as_deref(), Some("legacy-note"));
            assert_eq!((todo.created_at, todo.updated_at), (100, 200));
            assert_eq!(store.migrate_notes_to_todos().unwrap(), 0);
            assert_eq!(store.list_notes().unwrap().len(), 1);
            assert!(store.get_todo("artifact-doc").unwrap().is_none());
            // Reopening again does not duplicate the migrated To-do.
        }
        {
            let store = Store::open_desktop(&path).unwrap();
            assert_eq!(store.list_todos().unwrap().len(), 1);
        }
    }

    #[test]
    fn migration_runs_automatically_on_open_for_a_freshly_written_legacy_note() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native-code.db");
        {
            let store = Store::open_desktop(&path).unwrap();
            store
                .conn
                .execute(
                    "DELETE FROM todo_migrations WHERE name=?1",
                    [NOTES_MIGRATION],
                )
                .unwrap();
            store
                .conn
                .execute(
                    "INSERT INTO notes(id,slug,title,body,tags_json,source_cwd,created_at,updated_at,content_kind)
                     VALUES('late-note','late-note','Late note','Body','[]','/work/atlas',5,6,'note')",
                    [],
                )
                .unwrap();
        }
        let store = Store::open_desktop(&path).unwrap();
        let todos = store.list_todos().unwrap();
        assert_eq!(todos.len(), 1);
        assert_eq!(todos[0].title, "Late note");
        assert_eq!(todos[0].status, TodoStatus::Backlog);
        assert!(todos[0].migrated_from_note.is_some());
    }

    #[test]
    fn read_only_stores_read_todos_without_creating_tables_or_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native-code.db");
        let id = {
            let store = Store::open_desktop(&path).unwrap();
            store
                .create_todo(&create("Keep me", TodoStatus::Todo))
                .unwrap()
                .id
        };
        let store = Store::read_desktop(&path).unwrap();
        assert_eq!(store.list_todos().unwrap().len(), 1);
        assert!(store
            .create_todo(&create("Nope", TodoStatus::Todo))
            .is_err());
        assert!(store.delete_todo(&id).is_err());
        let target = dir.path().join("no-todos.db");
        {
            let writer = Store::open_desktop(&target).unwrap();
            writer.conn.execute("DROP TABLE todos", []).unwrap();
        }
        let reader = Store::read_desktop(&target).unwrap();
        assert!(reader.list_todos().unwrap().is_empty());
        assert!(reader.get_todo("missing").unwrap().is_none());
        assert_eq!(reader.todo_open_count().unwrap(), 0);
    }
}
