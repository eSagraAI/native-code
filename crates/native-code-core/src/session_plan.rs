//! Per-thread agent plan built on the shared To-dos.
//!
//! Plan items are real `todos` rows linked to the thread and tagged
//! `session-plan`, so they remain visible and editable in the To-dos board.
//! A small metadata row stores the plan title, explanation, sections and explicit
//! order. Any To-do mutation publishes a change ping for the composer panel.
use crate::{
    store::{SessionPlanMeta, Store},
    todos::{self, Todo, TodoCreate, TodoPatch, TodoStatus},
};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;

pub const PLAN_TAG: &str = "session-plan";
pub const MAX_STEPS: usize = 100;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PlanStep {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub status: TodoStatus,
    pub section: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct SessionPlanView {
    pub session_id: i64,
    pub title: String,
    pub explanation: String,
    pub steps: Vec<PlanStep>,
    pub updated_at: u64,
}

impl SessionPlanView {
    /// Number of finished steps out of the total.
    pub fn progress(&self) -> (usize, usize) {
        let done = self
            .steps
            .iter()
            .filter(|step| step.status == TodoStatus::Done)
            .count();
        (done, self.steps.len())
    }

    pub fn percent(&self) -> u8 {
        let (done, total) = self.progress();
        (done * 100).checked_div(total).unwrap_or(0).min(100) as u8
    }

    /// The active step, else the first pending one, else none when complete.
    pub fn current_step(&self) -> Option<&PlanStep> {
        self.steps
            .iter()
            .find(|step| step.status == TodoStatus::InProgress)
            .or_else(|| {
                self.steps
                    .iter()
                    .find(|step| step.status == TodoStatus::Todo)
            })
    }

    /// Steps grouped by section in first-appearance order; unsectioned steps
    /// come first under `None`.
    pub fn sections(&self) -> Vec<(Option<String>, Vec<&PlanStep>)> {
        let mut order: Vec<Option<String>> = Vec::new();
        let mut groups: HashMap<Option<String>, Vec<&PlanStep>> = HashMap::new();
        for step in &self.steps {
            let key = step
                .section
                .as_deref()
                .map(str::trim)
                .filter(|section| !section.is_empty())
                .map(str::to_owned);
            if !groups.contains_key(&key) {
                order.push(key.clone());
            }
            groups.entry(key).or_default().push(step);
        }
        order
            .into_iter()
            .map(|key| {
                let steps = groups.remove(&key).unwrap_or_default();
                (key, steps)
            })
            .collect()
    }

    pub fn to_json(&self) -> Value {
        let (done, total) = self.progress();
        json!({
            "sessionId": self.session_id,
            "title": self.title,
            "explanation": self.explanation,
            "progress": {"done": done, "total": total, "percent": self.percent()},
            "currentStepId": self.current_step().map(|step| step.id.clone()),
            "steps": self.steps.iter().map(|step| json!({
                "id": step.id,
                "title": step.title,
                "detail": step.detail,
                "status": status_id(step.status),
                "section": step.section,
            })).collect::<Vec<_>>(),
            "updatedAt": self.updated_at,
        })
    }
}

pub fn status_id(status: TodoStatus) -> &'static str {
    match status {
        TodoStatus::Backlog | TodoStatus::Todo => "pending",
        TodoStatus::InProgress => "in_progress",
        TodoStatus::Done => "completed",
    }
}

fn parse_status(value: Option<&Value>) -> Result<Option<TodoStatus>, String> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let status = value
        .as_str()
        .ok_or("step status must be text")?
        .trim()
        .to_ascii_lowercase();
    match status.as_str() {
        "pending" | "todo" | "open" | "not_started" | "backlog" | "pendiente" => {
            Ok(Some(TodoStatus::Todo))
        }
        "in_progress" | "in-progress" | "inprogress" | "doing" | "active" | "started"
        | "en_curso" | "en curso" => Ok(Some(TodoStatus::InProgress)),
        "completed" | "complete" | "done" | "finished" | "hecho" | "completado" => {
            Ok(Some(TodoStatus::Done))
        }
        other => Err(format!(
            "Unknown plan step status {other:?}; use pending, in_progress or completed."
        )),
    }
}

fn normalize_section(value: Option<&Value>) -> Result<Option<String>, String> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let section = value.as_str().ok_or("step section must be text")?.trim();
    if section.is_empty() {
        return Ok(None);
    }
    if section.chars().count() > 80 {
        return Err("Plan sections are limited to 80 characters.".into());
    }
    Ok(Some(section.to_owned()))
}

fn normalized_title(value: &str) -> String {
    value
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_plan_todo(todo: &Todo, session_id: i64) -> bool {
    todo.session_id == Some(session_id) && todo.tags.iter().any(|tag| tag == PLAN_TAG)
}

/// Loads the plan for a thread from its plan To-dos and metadata. Returns
/// `None` when there is no visible plan (no tagged items).
pub fn load(store: &Store, session_id: i64) -> Result<Option<SessionPlanView>, String> {
    let meta = store.session_plan_meta(session_id)?;
    let mut items: Vec<Todo> = store
        .list_todos()?
        .into_iter()
        .filter(|todo| is_plan_todo(todo, session_id))
        .collect();
    if items.is_empty() {
        return Ok(None);
    }
    let order: Vec<String> = meta
        .as_ref()
        .map(|meta| meta.order.clone())
        .unwrap_or_default();
    let rank = |todo: &Todo| {
        order
            .iter()
            .position(|id| id == &todo.id)
            .unwrap_or(usize::MAX)
    };
    items.sort_by(|left, right| {
        rank(left)
            .cmp(&rank(right))
            .then_with(|| left.position.total_cmp(&right.position))
            .then_with(|| left.created_at.cmp(&right.created_at))
            .then_with(|| left.id.cmp(&right.id))
    });
    let sections = meta
        .as_ref()
        .map(|meta| meta.sections.clone())
        .unwrap_or_default();
    let steps = items
        .into_iter()
        .map(|todo| PlanStep {
            section: sections
                .get(&todo.id)
                .map(|section| section.trim().to_owned())
                .filter(|section| !section.is_empty()),
            detail: todo.body,
            title: todo.title,
            status: todo.status,
            id: todo.id,
        })
        .collect();
    let meta = meta.unwrap_or(SessionPlanMeta {
        title: "Plan".into(),
        ..Default::default()
    });
    Ok(Some(SessionPlanView {
        session_id,
        title: if meta.title.trim().is_empty() {
            "Plan".into()
        } else {
            meta.title
        },
        explanation: meta.explanation,
        steps,
        updated_at: meta.updated_at,
    }))
}

fn clear_plan(store: &Store, session_id: i64) -> Result<(), String> {
    let plan_todos: Vec<Todo> = store
        .list_todos()?
        .into_iter()
        .filter(|todo| is_plan_todo(todo, session_id))
        .collect();
    for todo in plan_todos {
        store.delete_todo(&todo.id)?;
    }
    store.delete_session_plan_meta(session_id)?;
    store.notify_todo_changes();
    Ok(())
}

/// Applies the `update_plan` tool input for `session_id`. Returns the new plan,
/// or `None` when the plan was cleared or has no steps.
pub fn apply_update(
    store: &Store,
    session_id: i64,
    provider: Option<&str>,
    project: Option<&str>,
    input: &Value,
) -> Result<Option<SessionPlanView>, String> {
    if !input.is_object() {
        return Err("Plan input must be a JSON object.".into());
    }
    let clear_requested = input.get("clear").and_then(Value::as_bool).unwrap_or(false);
    let steps_value = input
        .get("steps")
        .or_else(|| input.get("items"))
        .or_else(|| input.get("plan"))
        .or_else(|| input.get("todos"));
    if clear_requested
        || steps_value
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
    {
        clear_plan(store, session_id)?;
        return Ok(None);
    }
    let steps = steps_value.and_then(Value::as_array);
    if let Some(steps) = steps {
        if steps.len() > MAX_STEPS {
            return Err(format!(
                "A session plan supports at most {MAX_STEPS} steps."
            ));
        }
    }

    let existing_meta = store.session_plan_meta(session_id)?.unwrap_or_default();
    let existing: Vec<Todo> = store
        .list_todos()?
        .into_iter()
        .filter(|todo| is_plan_todo(todo, session_id))
        .collect();
    let real_project = project
        .map(str::trim)
        .filter(|path| !path.is_empty() && *path != "~")
        .map(|path| {
            crate::project_scope::root_project(store, Some(session_id), path)
                .unwrap_or_else(|| path.to_owned())
        });

    let title = input
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(str::to_owned)
        .or_else(|| (!existing_meta.title.trim().is_empty()).then(|| existing_meta.title.clone()))
        .unwrap_or_else(|| "Plan".into());
    if title.chars().count() > 120 {
        return Err("Plan titles are limited to 120 characters.".into());
    }
    let explanation = input
        .get("explanation")
        .or_else(|| input.get("description"))
        .or_else(|| input.get("summary"))
        .and_then(Value::as_str)
        .map(str::trim)
        .map(str::to_owned)
        .unwrap_or_else(|| existing_meta.explanation.clone());
    if explanation.chars().count() > 2000 {
        return Err("Plan explanations are limited to 2000 characters.".into());
    }

    let Some(steps) = steps else {
        // Metadata-only update; keep the existing items.
        if existing.is_empty() {
            return Ok(None);
        }
        let meta = SessionPlanMeta {
            title,
            explanation,
            sections: existing_meta.sections,
            order: existing_meta.order,
            updated_at: crate::time::now_ms(),
        };
        store.save_session_plan_meta(session_id, &meta)?;
        store.notify_todo_changes();
        return load(store, session_id);
    };

    let mut unused: HashMap<String, Todo> = existing
        .into_iter()
        .map(|todo| (todo.id.clone(), todo))
        .collect();
    let mut by_title: HashMap<String, String> = HashMap::new();
    for todo in unused.values() {
        by_title
            .entry(normalized_title(&todo.title))
            .or_insert_with(|| todo.id.clone());
    }
    let mut order = Vec::with_capacity(steps.len());
    let mut sections: HashMap<String, String> = HashMap::new();
    for (index, step) in steps.iter().enumerate() {
        let (requested_id, raw_title, detail, status, section) = match step {
            Value::String(title) => (None, title.as_str(), None, None, None),
            Value::Object(_) => {
                let requested_id = step
                    .get("id")
                    .or_else(|| step.get("todoId"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned);
                let raw_title = step
                    .get("title")
                    .or_else(|| step.get("content"))
                    .or_else(|| step.get("step"))
                    .or_else(|| step.get("text"))
                    .or_else(|| step.get("task"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("Step {} needs a title.", index + 1))?;
                let detail = step
                    .get("detail")
                    .or_else(|| step.get("body"))
                    .or_else(|| step.get("description"))
                    .map(|value| {
                        value
                            .as_str()
                            .map(str::to_owned)
                            .ok_or("step detail must be text")
                    })
                    .transpose()?;
                let status = parse_status(step.get("status"))?;
                let section = normalize_section(step.get("section"))?;
                (requested_id, raw_title, detail, status, section)
            }
            _ => return Err(format!("Step {} must be a string or object.", index + 1)),
        };
        let title = todos::normalize_title(raw_title)?;
        let key = normalized_title(&title);
        let matched_id = requested_id
            .filter(|id| unused.contains_key(id))
            .or_else(|| {
                by_title
                    .get(&key)
                    .filter(|id| unused.contains_key(*id))
                    .cloned()
            });
        let todo = if let Some(id) = matched_id {
            let existing = unused
                .remove(&id)
                .ok_or_else(|| "Plan step disappeared.".to_owned())?;
            let body = detail
                .clone()
                .map(|detail| todos::normalize_body(&detail))
                .transpose()?
                .unwrap_or_else(|| existing.body.clone());
            let status = status.unwrap_or(if existing.status == TodoStatus::Backlog {
                TodoStatus::Todo
            } else {
                existing.status
            });
            let mut tags = existing.tags.clone();
            if !tags.iter().any(|tag| tag == PLAN_TAG) {
                tags.push(PLAN_TAG.into());
            }
            let patch = TodoPatch {
                title: Some(title),
                body: Some(body),
                status: Some(status),
                project: real_project
                    .as_deref()
                    .map(|project| Some(project.to_owned())),
                tags: Some(tags),
                session_id: Some(Some(session_id)),
                session_provider: Some(provider.map(str::to_owned)),
                position: Some(index as f64),
                ..Default::default()
            };
            store.update_todo(&id, &patch)?
        } else {
            let create = TodoCreate {
                id: None,
                title,
                body: detail
                    .clone()
                    .map(|detail| todos::normalize_body(&detail))
                    .transpose()?
                    .unwrap_or_default(),
                status: status.unwrap_or(TodoStatus::Todo),
                priority: Default::default(),
                project: real_project.clone(),
                tags: vec![PLAN_TAG.into()],
                session_id: Some(session_id),
                session_provider: provider.map(str::to_owned),
                source_session_id: None,
            };
            let created = store.create_todo(&create)?;
            // Keep the explicit plan order stable even when statuses differ.
            store.update_todo(
                &created.id,
                &TodoPatch {
                    position: Some(index as f64),
                    ..Default::default()
                },
            )?
        };
        if let Some(section) = section {
            sections.insert(todo.id.clone(), section);
        }
        order.push(todo.id);
    }
    // Plan items omitted from the new snapshot are removed.
    for (id, _) in unused {
        store.delete_todo(&id)?;
    }
    let meta = SessionPlanMeta {
        title,
        explanation,
        sections,
        order,
        updated_at: crate::time::now_ms(),
    };
    store.save_session_plan_meta(session_id, &meta)?;
    store.notify_todo_changes();
    load(store, session_id)
}

/// Light editing from the composer panel: toggles a plan item done/pending.
pub fn toggle_step(
    store: &Store,
    session_id: i64,
    todo_id: &str,
    done: bool,
) -> Result<(), String> {
    let todo = store.get_todo(todo_id)?.ok_or("Plan item not found.")?;
    if !is_plan_todo(&todo, session_id) {
        return Err("This To-do does not belong to this thread's plan.".into());
    }
    store.update_todo(
        todo_id,
        &TodoPatch {
            status: Some(if done {
                TodoStatus::Done
            } else {
                TodoStatus::Todo
            }),
            ..Default::default()
        },
    )?;
    Ok(())
}

/// Marks the open `session-plan` To-dos of `session_ids` as done, preserving
/// manual To-dos and plans of other threads. Returns how many steps were closed.
pub fn complete_open_plan_todos(store: &Store, session_ids: &[i64]) -> Result<usize, String> {
    if session_ids.is_empty() {
        return Ok(0);
    }
    let sessions: std::collections::HashSet<i64> = session_ids.iter().copied().collect();
    let mut closed = 0;
    for todo in store.list_todos()? {
        if todo.status == TodoStatus::Done
            || !todo.tags.iter().any(|tag| tag == PLAN_TAG)
            || todo
                .session_id
                .is_none_or(|session| !sessions.contains(&session))
        {
            continue;
        }
        store.update_todo(
            &todo.id,
            &TodoPatch {
                status: Some(TodoStatus::Done),
                ..Default::default()
            },
        )?;
        closed += 1;
    }
    Ok(closed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("test.db")).unwrap();
        (dir, store)
    }

    #[test]
    fn update_plan_persists_order_sections_and_progress_across_restart() {
        let (dir, store) = store();
        let plan = apply_update(
            &store,
            7,
            Some("codex"),
            Some("/work/app"),
            &json!({
                "title": "Ship feature",
                "explanation": "Implement, verify and document.",
                "steps": [
                    {"title": "Inspect", "status": "completed", "detail": "Read files"},
                    {"title": "Implement", "status": "in_progress", "section": "Build"},
                    {"title": "Verify", "status": "pending", "section": "Build"}
                ]
            }),
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan.session_id, 7);
        assert_eq!(plan.title, "Ship feature");
        assert_eq!(plan.progress(), (1, 3));
        assert_eq!(plan.percent(), 33);
        assert_eq!(plan.current_step().unwrap().title, "Implement");
        let sections = plan.sections();
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].1[0].title, "Inspect");
        assert_eq!(sections[1].0.as_deref(), Some("Build"));
        assert_eq!(sections[1].1.len(), 2);
        assert_eq!(plan.steps[0].detail, "Read files");

        // The items are ordinary To-dos linked to the thread and tagged for the plan.
        let todos = store.list_todos().unwrap();
        assert_eq!(todos.len(), 3);
        assert!(todos.iter().all(|todo| todo.session_id == Some(7)));
        let first_id = plan.steps[0].id.clone();
        let second_id = plan.steps[1].id.clone();

        // Updating by id preserves the item id and drops omitted steps.
        let next = apply_update(
            &store,
            7,
            Some("codex"),
            Some("/work/app"),
            &json!({
                "title": "Ship feature",
                "steps": [
                    {"id": first_id, "title": "Inspect", "status": "done"},
                    {"id": second_id, "title": "Implement", "status": "completed", "section": "Build"}
                ]
            }),
        )
        .unwrap()
        .unwrap();
        assert_eq!(next.progress(), (2, 2));
        assert_eq!(next.steps[0].id, plan.steps[0].id);
        assert_eq!(store.list_todos().unwrap().len(), 2);

        // Reopening the store shows the same persisted plan.
        drop(store);
        let reopened = Store::open(&dir.path().join("test.db")).unwrap();
        let loaded = load(&reopened, 7).unwrap().unwrap();
        assert_eq!(loaded.title, "Ship feature");
        assert_eq!(loaded.steps.len(), 2);
        assert_eq!(loaded.progress(), (2, 2));

        // Another thread has no plan.
        assert!(load(&reopened, 8).unwrap().is_none());

        // Checking a To-do from the panel persists and moves progress back.
        toggle_step(&reopened, 7, &loaded.steps[1].id, false).unwrap();
        let after = load(&reopened, 7).unwrap().unwrap();
        assert_eq!(after.steps[1].status, TodoStatus::Todo);
        assert_eq!(after.progress(), (1, 2));

        // Editing the To-do notifies only subscribers of that store.
        let receiver = reopened.subscribe_todo_changes();
        let other_store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let other = other_store.subscribe_todo_changes();
        reopened.complete_todo(&loaded.steps[1].id, true).unwrap();
        assert!(receiver.try_recv().is_ok());
        assert!(other.try_recv().is_err());
        assert_eq!(load(&reopened, 7).unwrap().unwrap().progress(), (2, 2));

        // Clearing hides the panel and removes only plan To-dos.
        let cleared = apply_update(
            &reopened,
            7,
            Some("codex"),
            Some("/work/app"),
            &json!({"clear": true}),
        )
        .unwrap();
        assert!(cleared.is_none());
        assert!(load(&reopened, 7).unwrap().is_none());
        assert!(reopened.list_todos().unwrap().is_empty());
    }

    #[test]
    fn plan_validation_and_multi_thread_isolation() {
        let (_dir, store) = store();
        let error = apply_update(
            &store,
            1,
            None,
            None,
            &json!({"steps": [{"title": "X", "status": "nope"}]}),
        )
        .unwrap_err();
        assert!(error.contains("Unknown plan step status"));
        let error = apply_update(
            &store,
            1,
            None,
            None,
            &json!({"title": "x".repeat(121), "steps": [{"title": "One"}]}),
        )
        .unwrap_err();
        assert!(error.contains("Plan titles"));
        apply_update(
            &store,
            1,
            Some("claude"),
            Some("~"),
            &json!({"title": "One", "steps": ["First", "Second"]}),
        )
        .unwrap();
        apply_update(
            &store,
            2,
            Some("codex"),
            Some("/work/b"),
            &json!({"title": "Two", "steps": [{"title": "Other"}]}),
        )
        .unwrap();
        assert_eq!(load(&store, 1).unwrap().unwrap().steps.len(), 2);
        assert_eq!(load(&store, 2).unwrap().unwrap().steps.len(), 1);
        // Plans without a project keep project = None.
        assert!(store
            .list_todos()
            .unwrap()
            .iter()
            .any(|todo| todo.session_id == Some(1) && todo.project.is_none()));
    }

    #[test]
    fn plan_project_uses_root_for_worktree_threads_and_keeps_unknown_cwds() {
        let (_dir, store) = store();
        let root = "/work/root";
        let worktree = "/custom/feature";
        let session = store.create("codex", root).unwrap();
        store
            .save_agent_settings(
                session.id,
                &crate::agent::Settings {
                    worktree_cwd: Some(worktree.into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let plan = apply_update(
            &store,
            session.id,
            Some("codex"),
            Some(worktree),
            &json!({"title": "Worktree work", "steps": ["One", "Two"]}),
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan.steps.len(), 2);
        let todos: Vec<_> = store
            .list_todos()
            .unwrap()
            .into_iter()
            .filter(|todo| todo.session_id == Some(session.id))
            .collect();
        assert_eq!(todos.len(), 2);
        assert!(todos
            .iter()
            .all(|todo| todo.project.as_deref() == Some(root)));

        // Updating the plan from the same worktree keeps the stable root project.
        let next = apply_update(
            &store,
            session.id,
            Some("codex"),
            Some(worktree),
            &json!({"title": "Worktree work", "steps": ["One", "Two", "Three"]}),
        )
        .unwrap()
        .unwrap();
        assert_eq!(next.steps.len(), 3);
        let todos: Vec<_> = store
            .list_todos()
            .unwrap()
            .into_iter()
            .filter(|todo| todo.session_id == Some(session.id))
            .collect();
        assert!(todos
            .iter()
            .all(|todo| todo.project.as_deref() == Some(root)));

        // An unlinked path is not guessed into a project root.
        let cwd = "/work/plain-project";
        let other = store.create("codex", cwd).unwrap();
        apply_update(
            &store,
            other.id,
            Some("codex"),
            Some(cwd),
            &json!({"steps": ["Only"]}),
        )
        .unwrap();
        let todo = store
            .list_todos()
            .unwrap()
            .into_iter()
            .find(|todo| todo.session_id == Some(other.id))
            .unwrap();
        assert_eq!(todo.project.as_deref(), Some(cwd));
    }
}
