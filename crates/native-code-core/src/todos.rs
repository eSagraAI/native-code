//! Native To-dos: actionable work shared by the board, threads and Bots.
//!
//! Documents and visual deliverables belong to Artifacts; a To-do is a unit of
//! work with a status, optional priority, project, tags and a linked thread.
use serde::{Deserialize, Serialize};
use std::sync::{LazyLock, Mutex};

static CHANGE_LISTENERS: LazyLock<Mutex<Vec<async_channel::Sender<()>>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// Subscribe to live To-do changes (board, plan panel, Bots and bridges all
/// share the same SQLite rows). The channel carries a coalescible change ping;
/// callers reload from the store.
pub fn subscribe_changes() -> async_channel::Receiver<()> {
    let (sender, receiver) = async_channel::unbounded();
    if let Ok(mut listeners) = CHANGE_LISTENERS.lock() {
        listeners.push(sender);
    }
    receiver
}

/// Notifies every subscribed UI surface after a To-do mutation. Never blocks.
pub fn notify_changed() {
    if let Ok(mut listeners) = CHANGE_LISTENERS.lock() {
        listeners.retain(|sender| {
            if sender.is_closed() {
                return false;
            }
            let _ = sender.try_send(());
            true
        });
    }
}

pub const MAX_TITLE: usize = 200;
pub const MAX_BODY: usize = 100_000;
pub const MAX_TAGS: usize = 20;
pub const MAX_TAG_LENGTH: usize = 48;
pub const MAX_PROJECT: usize = 4096;
pub const MAX_ID: usize = 200;
/// Session titles cap at 160 in the session store; keep derived ones shorter.
pub const MAX_THREAD_TITLE: usize = 120;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus {
    Backlog,
    #[default]
    Todo,
    InProgress,
    Done,
}

impl TodoStatus {
    pub const ALL: [Self; 4] = [Self::Backlog, Self::Todo, Self::InProgress, Self::Done];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Backlog => "backlog",
            Self::Todo => "todo",
            Self::InProgress => "in_progress",
            Self::Done => "done",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Backlog => "Backlog",
            Self::Todo => "To do",
            Self::InProgress => "In progress",
            Self::Done => "Done",
        }
    }

    pub fn from_id(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "backlog" | "later" | "someday" => Some(Self::Backlog),
            "todo" | "to_do" | "next" | "open" => Some(Self::Todo),
            "in_progress" | "doing" | "progress" | "active" => Some(Self::InProgress),
            "done" | "complete" | "completed" => Some(Self::Done),
            _ => None,
        }
    }

    pub const fn is_done(self) -> bool {
        matches!(self, Self::Done)
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum TodoPriority {
    #[default]
    None,
    Low,
    Medium,
    High,
    Urgent,
}

impl TodoPriority {
    pub const ALL: [Self; 5] = [
        Self::None,
        Self::Low,
        Self::Medium,
        Self::High,
        Self::Urgent,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Urgent => "urgent",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "No priority",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Urgent => "Urgent",
        }
    }

    pub fn from_id(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "none" | "normal" | "no_priority" | "" => Some(Self::None),
            "low" => Some(Self::Low),
            "medium" | "med" => Some(Self::Medium),
            "high" => Some(Self::High),
            "urgent" | "critical" => Some(Self::Urgent),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Todo {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub status: TodoStatus,
    pub priority: TodoPriority,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Native session linked to this To-do, if a thread already works on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<i64>,
    /// Provider of the linked session, so cards can show its mark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_provider: Option<String>,
    /// Thread that created the To-do, when it came from an agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migrated_from_note: Option<String>,
    pub position: f64,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<u64>,
}

impl Todo {
    /// Short single-paragraph summary used by cards and agent listings.
    pub fn preview(&self) -> String {
        let mut parts = Vec::new();
        let mut fence = false;
        for line in self.body.lines() {
            let line = line.trim();
            if line.starts_with("```") {
                fence = !fence;
                continue;
            }
            if fence || heading(line).is_some() || line.is_empty() || line == "---" {
                continue;
            }
            let line = line
                .strip_prefix("- [ ] ")
                .or_else(|| line.strip_prefix("- [x] "))
                .or_else(|| line.strip_prefix("- [X] "))
                .unwrap_or(line);
            let text = unwrap_markdown(
                line.strip_prefix("- ")
                    .or_else(|| line.strip_prefix("* "))
                    .or_else(|| line.strip_prefix("+ "))
                    .unwrap_or(line),
            );
            if text.is_empty() || text == self.title {
                continue;
            }
            parts.push(text);
            if parts.join(" ").chars().count() >= 140 {
                break;
            }
        }
        let text = parts.join(" ");
        if text.chars().count() > 140 {
            format!("{}…", text.chars().take(139).collect::<String>())
        } else {
            text
        }
    }

    pub fn project_name(&self) -> Option<String> {
        self.project
            .as_deref()
            .filter(|cwd| crate::notes::is_project(cwd))
            .map(crate::files::leaf_name)
    }

    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        query.is_empty()
            || [&self.title, &self.body]
                .iter()
                .any(|value| value.to_lowercase().contains(&query))
            || self
                .tags
                .iter()
                .any(|tag| tag.contains(query.trim_start_matches('#')))
            || self
                .project_name()
                .is_some_and(|name| name.to_lowercase().contains(&query))
            || self.status.label().to_lowercase().contains(&query)
            || self.priority.label().to_lowercase().contains(&query)
    }

    /// Whether a caller scoped to `projects` may see this To-do. Unassigned
    /// To-dos are shared; project To-dos stay inside their assigned projects.
    pub fn in_projects(&self, projects: &[String]) -> bool {
        self.project.as_deref().is_none_or(|project| {
            projects
                .iter()
                .any(|allowed| crate::files::path_key(allowed) == crate::files::path_key(project))
        })
    }

    /// Title for the thread opened from this To-do.
    pub fn thread_title(&self) -> String {
        let title = self.title.split_whitespace().collect::<Vec<_>>().join(" ");
        let title: String = title.chars().take(MAX_THREAD_TITLE).collect();
        if title.is_empty() {
            "To-do".into()
        } else {
            title
        }
    }

    /// Pre-loaded prompt for a thread that will work on this To-do.
    pub fn thread_prompt(&self) -> String {
        let mut prompt = format!("Work on this to-do: {}", self.title.trim());
        let body = self.body.trim();
        if !body.is_empty() {
            prompt.push_str("\n\n");
            prompt.push_str(body);
        }
        if let Some(project) = self
            .project
            .as_deref()
            .filter(|p| crate::notes::is_project(p))
        {
            prompt.push_str("\n\nProject: ");
            prompt.push_str(project);
        }
        prompt.push_str("\n\nTo-do ID: ");
        prompt.push_str(&self.id);
        prompt
    }
}

/// Fields for a new To-do. The store generates an id when `id` is `None`.
#[derive(Clone, Debug, Default)]
pub struct TodoCreate {
    pub id: Option<String>,
    pub title: String,
    pub body: String,
    pub status: TodoStatus,
    pub priority: TodoPriority,
    pub project: Option<String>,
    pub tags: Vec<String>,
    pub session_id: Option<i64>,
    pub session_provider: Option<String>,
    pub source_session_id: Option<String>,
}

/// Partial update. Double options distinguish "leave untouched" (`None`) from
/// "set or clear" (`Some(None)` / `Some(Some(value))`).
#[derive(Clone, Debug, Default)]
pub struct TodoPatch {
    pub title: Option<String>,
    pub body: Option<String>,
    pub status: Option<TodoStatus>,
    pub priority: Option<TodoPriority>,
    pub project: Option<Option<String>>,
    pub tags: Option<Vec<String>>,
    pub session_id: Option<Option<i64>>,
    pub session_provider: Option<Option<String>>,
    pub position: Option<f64>,
}

impl TodoPatch {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.body.is_none()
            && self.status.is_none()
            && self.priority.is_none()
            && self.project.is_none()
            && self.tags.is_none()
            && self.session_id.is_none()
            && self.session_provider.is_none()
            && self.position.is_none()
    }
}

pub fn valid_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > MAX_ID
        || !id
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_'))
    {
        return Err("Invalid to-do ID".into());
    }
    Ok(())
}

pub fn generated_id() -> String {
    format!(
        "todo-{}-{:016x}",
        crate::time::now_ms(),
        rand::random::<u64>()
    )
}

pub fn normalize_title(title: &str) -> Result<String, String> {
    let title = title
        .replace("\r\n", " ")
        .replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if title.is_empty() {
        return Err("Provide a title for the to-do.".into());
    }
    if title.chars().count() > MAX_TITLE {
        return Err(format!(
            "Title is too long (maximum {MAX_TITLE} characters)."
        ));
    }
    Ok(title)
}

pub fn normalize_body(body: &str) -> Result<String, String> {
    let body = body.replace("\r\n", "\n").replace('\r', "\n");
    if body.len() > MAX_BODY {
        return Err(format!("Details are too large (maximum {MAX_BODY} bytes)."));
    }
    Ok(body)
}

pub fn normalize_project(project: Option<&str>) -> Result<Option<String>, String> {
    let Some(project) = project
        .map(str::trim)
        .filter(|p| !p.is_empty() && *p != "~")
    else {
        return Ok(None);
    };
    if project.len() > MAX_PROJECT {
        return Err(format!(
            "Project path is too long (maximum {MAX_PROJECT} bytes)."
        ));
    }
    Ok(Some(project.to_owned()))
}

pub fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut result = Vec::new();
    for input in tags {
        let tag = input
            .trim()
            .trim_start_matches('#')
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("-")
            .to_lowercase()
            .chars()
            .take(MAX_TAG_LENGTH)
            .collect::<String>()
            .trim_end_matches('-')
            .to_owned();
        if !tag.is_empty() && !result.contains(&tag) {
            result.push(tag);
        }
        if result.len() == MAX_TAGS {
            break;
        }
    }
    result
}

pub fn validate_session_id(session_id: Option<i64>) -> Result<(), String> {
    if session_id.is_some_and(|id| id <= 0) {
        return Err("sessionId must be a positive session ID".into());
    }
    Ok(())
}

fn heading(line: &str) -> Option<&str> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let text = &line[indent..];
    let count = text.bytes().take_while(|c| *c == b'#').count();
    if (1..=6).contains(&count) && text[count..].starts_with(char::is_whitespace) {
        Some(text[count..].trim())
    } else {
        None
    }
}

fn unwrap_markdown(text: &str) -> String {
    static IMAGE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"!\[[^\]]*\]\([^)]*\)").unwrap());
    static LINK: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\[([^\]]+)\]\([^)]*\)").unwrap());
    LINK.replace_all(&IMAGE.replace_all(text, ""), "$1")
        .chars()
        .filter(|ch| !matches!(ch, '*' | '_' | '`'))
        .collect::<String>()
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn todo(title: &str, body: &str) -> Todo {
        Todo {
            id: "todo-test".into(),
            title: title.into(),
            body: body.into(),
            status: TodoStatus::Todo,
            priority: TodoPriority::None,
            project: Some("/work/atlas-app".into()),
            tags: vec!["release".into()],
            session_id: None,
            session_provider: None,
            source_session_id: None,
            migrated_from_note: None,
            position: 0.,
            created_at: 1,
            updated_at: 2,
            completed_at: None,
        }
    }

    #[test]
    fn status_and_priority_parse_canonical_ids_and_common_aliases() {
        for status in TodoStatus::ALL {
            assert_eq!(TodoStatus::from_id(status.id()), Some(status));
        }
        assert_eq!(TodoStatus::from_id("doing"), Some(TodoStatus::InProgress));
        assert_eq!(
            TodoStatus::from_id("In-Progress"),
            Some(TodoStatus::InProgress)
        );
        assert_eq!(TodoStatus::from_id("completed"), Some(TodoStatus::Done));
        assert_eq!(TodoStatus::from_id("nope"), None);
        for priority in TodoPriority::ALL {
            assert_eq!(TodoPriority::from_id(priority.id()), Some(priority));
        }
        assert_eq!(
            TodoPriority::from_id("critical"),
            Some(TodoPriority::Urgent)
        );
        assert_eq!(TodoPriority::from_id("normal"), Some(TodoPriority::None));
        assert_eq!(TodoPriority::from_id("wish"), None);
    }

    #[test]
    fn normalization_trims_titles_bodies_projects_and_tags_with_limits() {
        assert_eq!(
            normalize_title("  Ship\nrelease  board ").unwrap(),
            "Ship release board"
        );
        assert!(normalize_title("  \n ").is_err());
        assert!(normalize_title(&"x".repeat(MAX_TITLE + 1)).is_err());
        assert_eq!(normalize_body("a\r\nb\rc").unwrap(), "a\nb\nc");
        assert!(normalize_body(&"x".repeat(MAX_BODY + 1)).is_err());
        assert_eq!(normalize_project(Some(" ~ ")).unwrap(), None);
        assert_eq!(
            normalize_project(Some(" /work/app ")).unwrap(),
            Some("/work/app".into())
        );
        assert_eq!(
            normalize_tags(&[" #Release Plan ".into(), "release-plan".into(), "QA".into(),]),
            ["release-plan", "qa"]
        );
        assert!(valid_id("todo-1_ab").is_ok());
        assert!(valid_id("bad id").is_err());
        assert!(validate_session_id(Some(0)).is_err());
        assert!(validate_session_id(Some(4)).is_ok());
    }

    #[test]
    fn preview_matches_and_thread_prompt_are_board_and_thread_ready() {
        let item = todo(
            "Prepare release",
            "# Heading\n\n- [ ] Confirm rota\n- [x] Run tests\n\n```\nsecret()\n```\n\nWrite the **notes**.",
        );
        assert_eq!(item.preview(), "Confirm rota Run tests Write the notes.");
        assert!(item.matches("release"));
        assert!(item.matches("#release"));
        assert!(item.matches("atlas"));
        assert!(item.matches("rota"));
        assert!(!item.matches("missing"));
        assert_eq!(item.thread_title(), "Prepare release");
        assert_eq!(
            item.thread_prompt(),
            "Work on this to-do: Prepare release\n\n# Heading\n\n- [ ] Confirm rota\n- [x] Run tests\n\n```\nsecret()\n```\n\nWrite the **notes**.\n\nProject: /work/atlas-app\n\nTo-do ID: todo-test"
        );
        assert!(item.in_projects(&["/work/atlas-app".into()]));
        assert!(!item.in_projects(&["/work/other".into()]));
        let mut general = item.clone();
        general.project = None;
        assert!(general.in_projects(&[]));
        assert!(!general.thread_prompt().contains("Project:"));
    }

    #[test]
    fn long_thread_titles_stay_bounded_and_fall_back_when_empty() {
        let mut item = todo(&"a".repeat(MAX_TITLE), "");
        assert_eq!(item.thread_title().chars().count(), MAX_THREAD_TITLE);
        item.title = "   ".into();
        assert_eq!(item.thread_title(), "To-do");
    }
}
