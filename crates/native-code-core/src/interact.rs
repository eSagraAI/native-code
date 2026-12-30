//! Native human interaction for every harness and Bot:
//! - `ask_user`: confirm, multiple choice, free text and forms rendered as
//!   native cards in the conversation, with the answer returned to the waiting
//!   tool call. Secret questions route to the Vault's inline credential card.
//! - `update_plan` / `get_plan`: the per-thread agent plan, stored as real
//!   To-dos linked to the session and reflected live above the composer.
use crate::{
    session_plan::{self, SessionPlanView},
    store::Store,
    todos::TodoStatus,
    vault::{EntryKind, Scope, SecretRequestInput, VaultService},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, LazyLock, Mutex, OnceLock},
    time::{Duration, Instant},
};

pub const TOOL_NAMES: &[&str] = &["interact_docs", "ask_user", "update_plan", "get_plan"];
pub const DEFAULT_WAIT_SECONDS: u64 = 300;
pub const MIN_WAIT_SECONDS: u64 = 10;
pub const MAX_WAIT_SECONDS: u64 = 900;
const MAX_ITEMS: usize = 20;
const MAX_OPTIONS: usize = 50;
const MAX_TEXT: usize = 2000;
const MAX_PROMPT: usize = 500;

pub const INTERACT_GUIDE: &str = r#"# Native interaction tools

These tools connect you with the user inside the conversation. Use them for
all harnesses and Bots; they do not depend on provider-specific question
support. Read `interact_docs` once for exact shapes and return fields.

## When to ask (`ask_user`)
- Ask when there is real ambiguity or a decision only the user can make:
  choosing between approaches with different trade-offs, confirming a
  destructive/high-impact action, missing preferences, or a form of several
  related choices. Do not ask what you can inspect from the workspace or infer
  safely, and avoid unnecessary confirmation for obvious routine steps.
- Keep questions short, specific and actionable. Offer concrete options when
  there is a small set of sensible choices; include "Other" when free-form
  input is plausible.
- The card is non-blocking for the UI but this tool call waits for the answer
  (default 300 s, `wait_seconds` up to 900). The reply carries the user's
  answer to the agent that asked; a denial/cancel or timeout returns an error.

## Shapes
`ask_user` accepts either a `questions` array (forms) or one top-level question:
- `{"question":"Deploy to production?","type":"confirm"}` -> Yes/No choice.
- `{"question":"Which database?","options":["SQLite","Postgres"],"allowOther":true}`
  -> single choice with an optional Other text field.
- `{"question":"Which targets?","options":["Web","Desktop","Mobile"],"multiple":true}`
  -> multiple choice.
- `{"question":"Release notes?","type":"text"}` -> free text.
- `questions`: up to 20 items, each with `id?`, `question`/`prompt`, `type`
  (`text`, `select`, `multiselect`, `confirm`, `secret`), `options?` (strings or
  `{label, description?, id?}`), `allowOther?`, `multiple?`, `required?`,
  `placeholder?`, `description?`.
- `title` and `description` frame the card. The reply is JSON:
  `{"status":"answered","answers":{...},"responses":[{"id","prompt","answers"}]}`.
  Single-choice answers are strings; multiple-choice answers are arrays.

## Secrets
Never ask the user to paste a password, API key or token into ordinary chat
text. To collect a secret into the Vault, use `vault_request`, or call
`ask_user` with a single question whose `type` is `"secret"` (optionally
`name`, `entry_kind`, `reason`, `description`, `env_name`). That opens the
same inline Vault credential card: the user pastes a masked value or selects
an existing entry; you receive only a confirmation and handle, never the
value. Use `vault_exec` with the handle and never print capability variables.

## Session plan (`update_plan`, `get_plan`)
Use `update_plan` whenever a task needs several steps or you learn new steps.
The plan is shown above the composer in the user's conversation, not as
messages in the transcript, and is stored per thread as real To-dos linked to
this session (visible and editable in the To-dos board too).

`update_plan` input:
- `title?`, `explanation?` describe the plan.
- `steps` (alias `items`, `plan`, `todos`): array of strings or objects
  `{id?, title|content|step, status?, detail?, section?}`. Status is
  `pending`, `in_progress` or `completed` (aliases accepted).
- Sending `steps` replaces the current plan snapshot. Reuse an item's `id`
  from `get_plan` to preserve it when changing title/status; omitted items are
  removed. Send `{"clear":true}` or an empty `steps` array to hide the plan.
- `get_plan {}` returns the current plan with ids, statuses and progress.

Keep the plan current: mark the step you are working on `in_progress` and
completed steps `completed`, and use short imperative titles. Do not repeat
the whole plan as prose when the panel already shows it.
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskKind {
    Text,
    Select,
    MultiSelect,
    Confirm,
    Secret,
}

impl AskKind {
    fn is_choice(self) -> bool {
        matches!(self, Self::Select | Self::MultiSelect | Self::Confirm)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AskOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AskItem {
    pub id: String,
    pub prompt: String,
    #[serde(default)]
    pub description: String,
    pub kind: AskKind,
    #[serde(default)]
    pub multiple: bool,
    #[serde(default)]
    pub allow_custom: bool,
    #[serde(default = "default_true")]
    pub required: bool,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub options: Vec<AskOption>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug)]
pub struct AskInput {
    pub title: String,
    pub description: String,
    pub items: Vec<AskItem>,
}

/// A pending question card as the conversation UI shows it.
#[derive(Clone, Debug, Serialize)]
pub struct PendingAskView {
    pub id: String,
    pub session: i64,
    pub title: String,
    pub description: String,
    pub items: Vec<AskItem>,
    pub created_ms: i64,
}

#[derive(Clone, Debug)]
pub enum AskDecision {
    Answer { answers: Vec<Vec<String>> },
    Cancel,
}

#[derive(Clone, Debug, Serialize)]
pub struct AskAnswer {
    pub id: String,
    pub prompt: String,
    pub answers: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AskOutcome {
    pub status: &'static str,
    pub answers: Map<String, Value>,
    pub responses: Vec<AskAnswer>,
}

struct PendingAsk {
    view: PendingAskView,
    deadline: Instant,
}

enum AskReply {
    Decision(AskDecision),
    Failed(String),
}

/// Process-wide question broker shared by every session/bridge and the UI.
#[derive(Default)]
pub struct AskService {
    pending: Mutex<Vec<PendingAsk>>,
    responders: Mutex<HashMap<String, mpsc::Sender<AskReply>>>,
}

static ASK_SERVICE: LazyLock<AskService> = LazyLock::new(AskService::default);

/// Wakes conversation cards when an ask or Vault request is added or removed.
/// Each open conversation owns a channel so every one wakes, not just one
/// consumer of a shared receiver.
static PENDING_CHANGED: LazyLock<Mutex<Vec<async_channel::Sender<()>>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

pub fn watch_pending_changes() -> async_channel::Receiver<()> {
    let (sender, receiver) = async_channel::bounded(1);
    let mut senders = PENDING_CHANGED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    senders.retain(|sender| !sender.is_closed());
    senders.push(sender);
    receiver
}

pub(crate) fn pending_changed() {
    let mut senders = PENDING_CHANGED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    senders.retain(|sender| match sender.try_send(()) {
        Ok(()) | Err(async_channel::TrySendError::Full(_)) => true,
        Err(async_channel::TrySendError::Closed(_)) => false,
    });
}

pub fn ask_service() -> &'static AskService {
    &ASK_SERVICE
}

fn now_ms() -> i64 {
    crate::time::now_ms() as i64
}

impl AskService {
    // (tests below serialize access to the process-wide broker)
    /// Blocks the calling bridge worker until the user answers/cancels or the
    /// wait elapses. The UI thread never blocks; it polls `pending_requests`.
    pub fn ask(&self, session: i64, input: AskInput, wait: Duration) -> Result<AskOutcome, String> {
        validate_ask(&input)?;
        let id = format!("ask_{:016x}", rand::random::<u64>());
        let view = PendingAskView {
            id: id.clone(),
            session,
            title: input.title.clone(),
            description: input.description.clone(),
            items: input.items.clone(),
            created_ms: now_ms(),
        };
        let (sender, receiver) = mpsc::channel();
        {
            let mut pending = self
                .pending
                .lock()
                .map_err(|_| "Question state is unavailable")?;
            pending.push(PendingAsk {
                view,
                deadline: Instant::now() + wait,
            });
        }
        pending_changed();
        {
            let mut responders = self
                .responders
                .lock()
                .map_err(|_| "Question state is unavailable")?;
            responders.insert(id.clone(), sender);
        }
        let reply = receiver.recv_timeout(wait);
        if let Ok(mut pending) = self.pending.lock() {
            pending.retain(|request| request.view.id != id);
        }
        if let Ok(mut responders) = self.responders.lock() {
            responders.remove(&id);
        }
        pending_changed();
        match reply {
            Ok(AskReply::Decision(AskDecision::Answer { answers })) => {
                Ok(outcome_for(&input, answers))
            }
            Ok(AskReply::Decision(AskDecision::Cancel)) => {
                Err("The user cancelled the question.".into())
            }
            Ok(AskReply::Failed(message)) => Err(message),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(
                "The question timed out waiting for the user. Ask again when the user is ready."
                    .into(),
            ),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err("The question was cancelled.".into()),
        }
    }

    pub fn pending_requests(&self) -> Vec<PendingAskView> {
        self.expire();
        self.pending
            .lock()
            .map(|pending| pending.iter().map(|request| request.view.clone()).collect())
            .unwrap_or_default()
    }

    fn expire(&self) {
        let now = Instant::now();
        let expired: Vec<String> = self
            .pending
            .lock()
            .map(|pending| {
                pending
                    .iter()
                    .filter(|request| request.deadline <= now)
                    .map(|request| request.view.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        for id in expired {
            self.fail(&id, "The question expired before it was answered.");
        }
    }

    fn fail(&self, id: &str, message: &str) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.retain(|request| request.view.id != id);
        }
        pending_changed();
        if let Ok(mut responders) = self.responders.lock() {
            if let Some(sender) = responders.remove(id) {
                let _ = sender.send(AskReply::Failed(message.to_owned()));
            }
        }
    }

    pub fn resolve_request(&self, id: &str, decision: AskDecision) -> Result<(), String> {
        let exists = self
            .pending
            .lock()
            .map(|pending| pending.iter().any(|request| request.view.id == id))
            .unwrap_or(false);
        if !exists {
            return Err(
                "This question is no longer pending (it may have expired or been answered).".into(),
            );
        }
        let sender = self
            .responders
            .lock()
            .map_err(|_| "Question state is unavailable")?
            .remove(id)
            .ok_or_else(|| "This question is no longer pending.".to_owned())?;
        if let Ok(mut pending) = self.pending.lock() {
            pending.retain(|request| request.view.id != id);
        }
        pending_changed();
        sender
            .send(AskReply::Decision(decision))
            .map_err(|_| "The requesting agent is no longer waiting.".to_owned())
    }
}

fn validate_ask(input: &AskInput) -> Result<(), String> {
    if input.items.is_empty() {
        return Err("Ask at least one question.".into());
    }
    if input.items.len() > MAX_ITEMS {
        return Err(format!("Ask at most {MAX_ITEMS} questions at once."));
    }
    if input.title.len() > 160 || input.description.len() > MAX_TEXT {
        return Err("Question title/description is too long.".into());
    }
    let mut ids = HashSet::new();
    for item in &input.items {
        if item.kind == AskKind::Secret {
            return Err("Secret questions are handled by the Vault card.".into());
        }
        if item.prompt.trim().is_empty() || item.prompt.chars().count() > MAX_PROMPT {
            return Err("Each question needs a prompt of 1..500 characters.".into());
        }
        if item.id.is_empty() || item.id.len() > 120 || !ids.insert(item.id.clone()) {
            return Err("Question ids must be unique strings of up to 120 bytes.".into());
        }
        if item.options.len() > MAX_OPTIONS {
            return Err(format!("Use at most {MAX_OPTIONS} options per question."));
        }
        for option in &item.options {
            if option.label.trim().is_empty() || option.label.len() > 160 {
                return Err("Each option needs a label of 1..160 bytes.".into());
            }
        }
        if item.kind.is_choice() && item.options.is_empty() {
            return Err("Choice questions need at least one option.".into());
        }
    }
    Ok(())
}

fn outcome_for(input: &AskInput, answers: Vec<Vec<String>>) -> AskOutcome {
    let mut map = Map::new();
    let mut responses = Vec::with_capacity(input.items.len());
    for (index, item) in input.items.iter().enumerate() {
        let values: Vec<String> = answers
            .get(index)
            .map(|values| {
                values
                    .iter()
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let value = if item.multiple || item.kind == AskKind::MultiSelect {
            json!(values)
        } else {
            json!(values.first().cloned().unwrap_or_default())
        };
        map.insert(item.id.clone(), value);
        responses.push(AskAnswer {
            id: item.id.clone(),
            prompt: item.prompt.clone(),
            answers: values,
        });
    }
    AskOutcome {
        status: "answered",
        answers: map,
        responses,
    }
}

fn parse_options(row: &Value) -> Result<Vec<AskOption>, String> {
    let mut options = Vec::new();
    if let Some(values) = row.get("options").and_then(Value::as_array) {
        for (index, value) in values.iter().enumerate() {
            let (id, label, description) = match value {
                Value::String(label) => (None, label.clone(), String::new()),
                Value::Object(_) => {
                    let label = value
                        .get("label")
                        .or_else(|| value.get("value"))
                        .or_else(|| value.get("text"))
                        .or_else(|| value.get("title"))
                        .and_then(Value::as_str)
                        .ok_or("Each option needs a label.")?
                        .to_owned();
                    let id = value
                        .get("id")
                        .or_else(|| value.get("value"))
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let description = value
                        .get("description")
                        .or_else(|| value.get("detail"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    (id, label, description)
                }
                _ => return Err("Each option must be a string or object.".into()),
            };
            options.push(AskOption {
                id: id.unwrap_or_else(|| format!("o{}", index + 1)),
                label,
                description,
            });
        }
    }
    Ok(options)
}

fn parse_ask_kind(
    row: &Value,
    options: &[AskOption],
    multiple_hint: bool,
) -> Result<AskKind, String> {
    if row.get("secret").and_then(Value::as_bool) == Some(true) {
        return Ok(AskKind::Secret);
    }
    let raw = row
        .get("type")
        .or_else(|| row.get("kind"))
        .or_else(|| row.get("input"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let kind = match raw.as_str() {
        "secret" | "password" | "credential" => AskKind::Secret,
        "confirm" | "confirmation" | "boolean" | "bool" | "yes_no" | "yesno" => AskKind::Confirm,
        "select" | "single" | "single_select" | "choice" | "radio" => AskKind::Select,
        "multiselect" | "multi_select" | "multiple" | "multi" | "checkboxes" | "checkbox" => {
            AskKind::MultiSelect
        }
        "text" | "free_text" | "freetext" | "string" | "input" => AskKind::Text,
        "" => {
            if row.get("confirm").and_then(Value::as_bool) == Some(true) {
                AskKind::Confirm
            } else if !options.is_empty() {
                if multiple_hint {
                    AskKind::MultiSelect
                } else {
                    AskKind::Select
                }
            } else {
                AskKind::Text
            }
        }
        other => {
            return Err(format!(
                "Unknown question type {other:?}; use text, select, multiselect, confirm or secret."
            ));
        }
    };
    Ok(kind)
}

struct ParsedAsk {
    input: AskInput,
    secret: Option<SecretAsk>,
}

struct SecretAsk {
    name: String,
    kind: EntryKind,
    description: String,
    reason: String,
    scope: Scope,
    ttl_seconds: u64,
    env_name: Option<String>,
    wait_seconds: u64,
}

fn parse_ask(arguments: &Value) -> Result<ParsedAsk, String> {
    let title = arguments
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| "The agent has a question".into());
    let description = arguments
        .get("description")
        .or_else(|| arguments.get("message"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    let rows: Vec<Value> = if let Some(questions) = arguments.get("questions") {
        questions
            .as_array()
            .cloned()
            .ok_or("questions must be an array")?
    } else if arguments.get("question").is_some()
        || arguments.get("prompt").is_some()
        || arguments.get("label").is_some()
        || arguments.get("kind").and_then(Value::as_str) == Some("secret")
        || arguments.get("type").and_then(Value::as_str) == Some("secret")
    {
        vec![arguments.clone()]
    } else {
        return Err("Provide a question/prompt, or a questions array (see interact_docs).".into());
    };
    if rows.is_empty() {
        return Err("Ask at least one question.".into());
    }
    if rows.len() > MAX_ITEMS {
        return Err(format!("Ask at most {MAX_ITEMS} questions at once."));
    }
    let wait_seconds = arguments
        .get("wait_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_WAIT_SECONDS)
        .clamp(MIN_WAIT_SECONDS, MAX_WAIT_SECONDS);
    let mut items = Vec::with_capacity(rows.len());
    let mut ids = HashSet::new();
    let mut secret_rows = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let prompt = row
            .get("prompt")
            .or_else(|| row.get("question"))
            .or_else(|| row.get("header"))
            .or_else(|| row.get("label"))
            .or_else(|| row.get("text"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|prompt| !prompt.is_empty())
            .ok_or_else(|| format!("Question {} needs a question/prompt.", index + 1))?
            .to_owned();
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("q{}", index + 1));
        if !ids.insert(id.clone()) {
            return Err("Question ids must be unique.".into());
        }
        let options = parse_options(row)?;
        let multiple_hint = row.get("multiple").and_then(Value::as_bool) == Some(true)
            || row.get("multiSelect").and_then(Value::as_bool) == Some(true)
            || row.get("allowMultiple").and_then(Value::as_bool) == Some(true)
            || row.get("multiple").and_then(Value::as_str) == Some("true");
        let mut kind = parse_ask_kind(row, &options, multiple_hint)?;
        if kind == AskKind::Secret {
            secret_rows.push(row.clone());
            continue;
        }
        let mut options = options;
        if kind == AskKind::Confirm && options.is_empty() {
            options = vec![
                AskOption {
                    id: "yes".into(),
                    label: "Yes".into(),
                    description: String::new(),
                },
                AskOption {
                    id: "no".into(),
                    label: "No".into(),
                    description: String::new(),
                },
            ];
        }
        let multiple = kind == AskKind::MultiSelect || multiple_hint;
        if kind == AskKind::Confirm {
            kind = AskKind::Confirm;
        }
        let allow_custom = row
            .get("allowOther")
            .or_else(|| row.get("allowCustom"))
            .or_else(|| row.get("isOther"))
            .or_else(|| row.get("allow_other"))
            .or_else(|| row.get("allow_custom"))
            .and_then(Value::as_bool)
            .unwrap_or(matches!(kind, AskKind::Select | AskKind::MultiSelect));
        let required = row.get("required").and_then(Value::as_bool).unwrap_or(true);
        items.push(AskItem {
            id,
            prompt,
            description: row
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned(),
            kind,
            multiple,
            allow_custom,
            required,
            placeholder: row
                .get("placeholder")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|placeholder| !placeholder.is_empty())
                .map(str::to_owned),
            options,
        });
    }
    if !secret_rows.is_empty() {
        if rows.len() > 1 {
            return Err(
                "Do not mix secret and non-secret questions. Ask the normal questions first, then collect secrets with a single secret question or vault_request."
                    .into(),
            );
        }
        let row = &secret_rows[0];
        let secret_prompt = row
            .get("prompt")
            .or_else(|| row.get("question"))
            .or_else(|| row.get("header"))
            .or_else(|| row.get("label"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let name = arguments
            .get("name")
            .and_then(Value::as_str)
            .or_else(|| row.get("name").and_then(Value::as_str))
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(if secret_prompt.is_empty() {
                "Credential"
            } else {
                secret_prompt
            });
        let name: String = name.chars().take(120).collect();
        let entry_kind = arguments
            .get("entry_kind")
            .or_else(|| row.get("entry_kind"))
            .or_else(|| row.get("entryKind"))
            .and_then(Value::as_str)
            .and_then(EntryKind::from_id)
            .unwrap_or(EntryKind::Custom);
        let reason = arguments
            .get("reason")
            .and_then(Value::as_str)
            .or_else(|| row.get("reason").and_then(Value::as_str))
            .or_else(|| {
                row.get("description")
                    .and_then(Value::as_str)
                    .filter(|text| !text.trim().is_empty())
            })
            .or_else(|| (!description.is_empty()).then_some(description.as_str()))
            .or_else(|| (!secret_prompt.is_empty()).then_some(secret_prompt))
            .unwrap_or("The task needs this secret.")
            .trim()
            .to_owned();
        let secret_description = row
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or(description.as_str())
            .trim()
            .to_owned();
        let scope = match arguments
            .get("scope")
            .or_else(|| row.get("scope"))
            .and_then(Value::as_str)
        {
            Some("project") => Scope::Project(
                arguments
                    .get("project")
                    .and_then(Value::as_str)
                    .unwrap_or("project")
                    .to_owned(),
            ),
            _ => Scope::Global,
        };
        return Ok(ParsedAsk {
            input: AskInput {
                title,
                description,
                items: Vec::new(),
            },
            secret: Some(SecretAsk {
                name,
                kind: entry_kind,
                description: secret_description,
                reason,
                scope,
                ttl_seconds: arguments
                    .get("ttl_seconds")
                    .and_then(Value::as_u64)
                    .unwrap_or(crate::vault::DEFAULT_TTL_SECONDS),
                env_name: arguments
                    .get("env_name")
                    .or_else(|| row.get("env_name"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned),
                wait_seconds,
            }),
        });
    }
    let input = AskInput {
        title,
        description,
        items,
    };
    validate_ask(&input)?;
    Ok(ParsedAsk {
        input,
        secret: None,
    })
}

/// Session and storage context for the interaction tools.
pub struct ToolContext<'a> {
    pub session: i64,
    pub store: Option<&'a Store>,
    pub provider: Option<&'a str>,
    pub cwd: Option<&'a str>,
    pub vault: Option<&'a VaultService>,
    /// The other computer the turn runs on, when it is not this one.
    pub machine: Option<&'a str>,
}

/// Runs a tool against the shared store, which is held only while a plan is
/// read or written: a question may wait for hours. `context.store` is ignored.
pub fn execute_stored(
    store: &std::sync::Mutex<Store>,
    tool: &str,
    arguments: &Value,
    context: ToolContext<'_>,
) -> Result<String, String> {
    let store = matches!(tool, "update_plan" | "get_plan")
        .then(|| store.lock())
        .transpose()
        .map_err(|_| "The Native Code store is unavailable".to_owned())?;
    execute_tool(
        tool,
        arguments,
        ToolContext {
            store: store.as_deref(),
            ..context
        },
    )
}

pub fn execute_tool(
    tool: &str,
    arguments: &Value,
    context: ToolContext<'_>,
) -> Result<String, String> {
    if !TOOL_NAMES.contains(&tool) {
        return Err(format!(
            "Unknown interaction tool {tool}. Call interact_docs."
        ));
    }
    let arguments = if arguments.is_null() {
        json!({})
    } else if arguments.is_object() {
        arguments.clone()
    } else {
        return Err("Interaction tool arguments must be a JSON object.".into());
    };
    match tool {
        "interact_docs" => Ok(INTERACT_GUIDE.trim().to_owned()),
        "ask_user" => ask(&arguments, &context),
        "update_plan" => update_plan(&arguments, &context),
        "get_plan" => get_plan(&context),
        _ => Err(format!("Unknown interaction tool {tool}")),
    }
}

fn ask(arguments: &Value, context: &ToolContext<'_>) -> Result<String, String> {
    let parsed = parse_ask(arguments)?;
    if let Some(secret) = parsed.secret {
        let vault = context
            .vault
            .ok_or("The vault is unavailable, so a secret cannot be collected here. Start the chat from Native Code.")?;
        let outcome = vault.request_secret(
            context.session,
            SecretRequestInput {
                name: secret.name,
                kind: secret.kind,
                description: secret.description,
                reason: secret.reason,
                scope: secret.scope,
                ttl_seconds: secret.ttl_seconds,
                env_name: secret.env_name,
                machine: context.machine.map(str::to_owned),
            },
            Duration::from_secs(secret.wait_seconds),
        )?;
        return Ok(serde_json::to_string(&outcome).unwrap_or_else(|_| "{}".into()));
    }
    let outcome = ask_service().ask(
        context.session,
        parsed.input,
        Duration::from_secs(
            arguments
                .get("wait_seconds")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_WAIT_SECONDS)
                .clamp(MIN_WAIT_SECONDS, MAX_WAIT_SECONDS),
        ),
    )?;
    Ok(serde_json::to_string(&outcome).unwrap_or_else(|_| "{}".into()))
}

fn update_plan(arguments: &Value, context: &ToolContext<'_>) -> Result<String, String> {
    let store = context
        .store
        .ok_or("Plan storage is unavailable for this session.")?;
    let plan = session_plan::apply_update(
        store,
        context.session,
        context.provider,
        context.cwd,
        arguments,
    )?;
    Ok(serde_json::to_string(&plan_json(context.session, plan)).unwrap_or_else(|_| "{}".into()))
}

fn get_plan(context: &ToolContext<'_>) -> Result<String, String> {
    let store = context
        .store
        .ok_or("Plan storage is unavailable for this session.")?;
    let plan = session_plan::load(store, context.session)?;
    Ok(serde_json::to_string(&plan_json(context.session, plan)).unwrap_or_else(|_| "{}".into()))
}

fn plan_json(session: i64, plan: Option<SessionPlanView>) -> Value {
    match plan {
        Some(plan) => {
            let mut value = plan.to_json();
            if let Some(object) = value.as_object_mut() {
                object.insert("empty".into(), json!(false));
            }
            value
        }
        None => json!({
            "sessionId": session,
            "empty": true,
            "steps": [],
            "progress": {"done": 0, "total": 0, "percent": 0}
        }),
    }
}

/// Status label shown in UIs for an interactive question.
pub fn todo_status_label(status: TodoStatus) -> &'static str {
    status.label()
}

pub fn documentation_text() -> String {
    INTERACT_GUIDE.trim().to_owned()
}

fn empty_schema() -> Value {
    json!({"type": "object", "properties": {}, "additionalProperties": false})
}

fn option_schema() -> Value {
    json!({
        "anyOf": [
            {"type": "string"},
            {
                "type": "object",
                "properties": {
                    "id": {"type": "string", "maxLength": 80},
                    "label": {"type": "string", "maxLength": 160},
                    "description": {"type": "string", "maxLength": 500}
                },
                "required": ["label"],
                "additionalProperties": false
            }
        ]
    })
}

fn question_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": {"type": "string", "maxLength": 120},
            "question": {"type": "string", "maxLength": MAX_PROMPT},
            "prompt": {"type": "string", "maxLength": MAX_PROMPT},
            "header": {"type": "string", "maxLength": 120},
            "type": {"type": "string", "enum": ["text", "select", "multiselect", "confirm", "secret"]},
            "kind": {"type": "string", "enum": ["text", "select", "multiselect", "confirm", "secret"]},
            "description": {"type": "string", "maxLength": MAX_TEXT},
            "options": {"type": "array", "maxItems": MAX_OPTIONS, "items": option_schema()},
            "multiple": {"type": "boolean"},
            "allowOther": {"type": "boolean"},
            "allowCustom": {"type": "boolean"},
            "required": {"type": "boolean"},
            "placeholder": {"type": "string", "maxLength": 200},
            "name": {"type": "string", "maxLength": 120, "description": "Vault entry name for secret questions"},
            "entry_kind": {"type": "string", "enum": ["api_key", "password", "token", "connection_string", "custom"]},
            "env_name": {"type": "string", "maxLength": 64, "description": "Suggested environment variable for vault_exec"}
        },
        "additionalProperties": false
    })
}

pub fn definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "interact_docs",
            "description": "Read Native Code's guide for ask_user (native questions, forms and secret routing) and update_plan/get_plan (per-thread plan above the composer). Call once before using them.",
            "inputSchema": empty_schema(),
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        }),
        json!({
            "name": "ask_user",
            "description": "Ask the user a native question card in the conversation: confirm (Yes/No), single choice, multiple choice, free text, or a form of up to 20 questions. Include options and allowOther when relevant. Waits for the user's answer and returns it to you; cancel/deny/timeout returns an error. A single type:'secret' question routes to the Vault's inline credential card and returns a handle, never the value.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": {"type": "string", "maxLength": 160},
                    "description": {"type": "string", "maxLength": MAX_TEXT},
                    "question": {"type": "string", "maxLength": MAX_PROMPT, "description": "Single-question shorthand"},
                    "prompt": {"type": "string", "maxLength": MAX_PROMPT, "description": "Single-question shorthand"},
                    "type": {"type": "string", "enum": ["text", "select", "multiselect", "confirm", "secret"], "description": "Single-question shorthand kind"},
                    "kind": {"type": "string", "enum": ["text", "select", "multiselect", "confirm", "secret"], "description": "Single-question shorthand kind"},
                    "options": {"type": "array", "maxItems": MAX_OPTIONS, "items": option_schema()},
                    "multiple": {"type": "boolean"},
                    "allowOther": {"type": "boolean"},
                    "allowCustom": {"type": "boolean"},
                    "required": {"type": "boolean"},
                    "placeholder": {"type": "string", "maxLength": 200},
                    "questions": {"type": "array", "minItems": 1, "maxItems": MAX_ITEMS, "items": question_schema()},
                    "name": {"type": "string", "maxLength": 120},
                    "entry_kind": {"type": "string", "enum": ["api_key", "password", "token", "connection_string", "custom"]},
                    "reason": {"type": "string", "maxLength": MAX_TEXT},
                    "scope": {"type": "string", "enum": ["global", "project"]},
                    "project": {"type": "string", "maxLength": 4096},
                    "ttl_seconds": {"type": "integer", "minimum": 60, "maximum": 28800},
                    "env_name": {"type": "string", "maxLength": 64},
                    "wait_seconds": {"type": "integer", "minimum": MIN_WAIT_SECONDS, "maximum": MAX_WAIT_SECONDS}
                },
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}
        }),
        json!({
            "name": "update_plan",
            "description": "Create or update this thread's visible plan above the composer. Steps become real To-dos linked to the session and tagged session-plan. Send the current snapshot in steps (or items/plan/todos); reuse item ids to preserve them, or {clear:true}/[] to hide the plan. Show the step being worked on as in_progress and finished steps as completed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": {"type": "string", "maxLength": 120},
                    "explanation": {"type": "string", "maxLength": MAX_TEXT},
                    "summary": {"type": "string", "maxLength": MAX_TEXT},
                    "steps": {"type": "array", "maxItems": session_plan::MAX_STEPS, "items": {
                        "anyOf": [
                            {"type": "string"},
                            {
                                "type": "object",
                                "properties": {
                                    "id": {"type": "string", "maxLength": 200},
                                    "title": {"type": "string", "maxLength": 200},
                                    "content": {"type": "string", "maxLength": 200},
                                    "step": {"type": "string", "maxLength": 200},
                                    "status": {"type": "string", "enum": ["pending", "in_progress", "completed", "todo", "done", "doing"]},
                                    "detail": {"type": "string", "maxLength": MAX_TEXT},
                                    "body": {"type": "string", "maxLength": 100000},
                                    "description": {"type": "string", "maxLength": MAX_TEXT},
                                    "section": {"type": "string", "maxLength": 80}
                                },
                                "additionalProperties": false
                            }
                        ]
                    }},
                    "items": {"type": "array", "maxItems": session_plan::MAX_STEPS},
                    "plan": {"type": "array", "maxItems": session_plan::MAX_STEPS},
                    "todos": {"type": "array", "maxItems": session_plan::MAX_STEPS},
                    "clear": {"type": "boolean"}
                },
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}
        }),
        json!({
            "name": "get_plan",
            "description": "Read this thread's current plan (title, explanation, steps with ids/status/sections and progress). Returns empty:true when there is no plan.",
            "inputSchema": empty_schema(),
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        }),
    ]
}

/// Compact system-prompt section when the interaction bridge is active.
pub fn instructions(
    environment: &std::collections::HashMap<String, String>,
    deferred: bool,
) -> Option<String> {
    configured(environment).then(|| {
        let deferred_note = if deferred {
            " The native_code_interact tools may be deferred: load them with ToolSearch first."
        } else {
            ""
        };
        format!(
            "### Native questions and session plan\n\n\
             Ask the user with `ask_user` when there is real ambiguity or a decision only they can make (confirmations, choices, short forms); do not ask what you can inspect or infer safely, and do not ask obvious routine questions. The card appears natively in the conversation and your tool call waits for the answer; use its options and Other field when helpful. Never request passwords, API keys or tokens as ordinary chat text: use `vault_request` (or a single `type:\"secret\"` question), which opens the inline Vault card and returns only a handle. For multi-step work, keep the thread plan current with `update_plan` (steps as real To-dos) so the user sees the checklist, current step and progress above the composer; mark the active step in_progress and finished steps completed, and do not repeat the whole plan as prose. Read `interact_docs` once for the exact shapes.{deferred_note}"
        )
    })
}

/// Short prompt for transports that cannot refresh MCP servers per turn.
pub fn cli_hint(executable: &std::path::Path) -> String {
    let exe = executable.to_string_lossy();
    let quoted = if exe.contains(' ') {
        format!("\"{exe}\"")
    } else {
        exe.into_owned()
    };
    format!(
        "Native interaction: ask the user with `{quoted} interact ask_user --json '{{...}}'` for confirmations, choices, forms or a secret question; read `{quoted} interact docs` once for shapes. Use it when there is real ambiguity or a user decision, not for obvious steps; never ask for secrets in plain chat (secret questions or `vault request` open the inline Vault card and return only a handle). Keep your thread plan current with `{quoted} interact update_plan --json '{{\"title\":\"...\",\"steps\":[...]}}'`; it is reflected live above the composer as real To-dos."
    )
}

// ---------------------------------------------------------------------------
// Ephemeral per-turn capability bridge (MCP stdio + CLI over loopback).
// ---------------------------------------------------------------------------

pub const MCP_SERVER: &str = "native_code_interact";
pub const CLAUDE_ALLOWED_TOOLS: &str = "mcp__native_code_interact";
const ENV_ENDPOINT: &str = "NATIVE_CODE_INTERACT_ENDPOINT";
const ENV_TOKEN: &str = "NATIVE_CODE_INTERACT_TOKEN";
const ENV_SESSION: &str = "NATIVE_CODE_INTERACT_SESSION";
const ENV_EXECUTABLE: &str = "NATIVE_CODE_INTERACT_EXECUTABLE";
const ENV_KEYS: [&str; 4] = [ENV_ENDPOINT, ENV_TOKEN, ENV_SESSION, ENV_EXECUTABLE];
const MAX_WIRE_BYTES: usize = 4 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(960);

pub const HELP: &str = r#"Native Code interaction bridge
Usage:
  native-code interact docs
  native-code interact <tool> --json '{"...": ...}'
  native-code interact <tool> --input FILE|-
  native-code interact call <tool> --json '{...}'
Tools: interact_docs, ask_user, update_plan, get_plan.
ask_user opens a native card in the conversation and waits for the user; the
answer returns to the waiting agent. Secret questions route to the inline vault
credential card and return only a handle. update_plan keeps this thread's plan
(and real To-dos) current above the composer.
"#;

pub type Handler = Arc<dyn Fn(&str, &Value) -> Result<String, String> + Send + Sync>;

#[derive(Serialize, Deserialize)]
struct Wire {
    session: i64,
    token: String,
    request_id: String,
    tool: String,
    #[serde(default)]
    arguments: Value,
}

#[derive(Serialize, Deserialize)]
struct Reply {
    ok: bool,
    #[serde(default)]
    result: Option<String>,
    #[serde(default)]
    error: Option<String>,
    request_id: String,
}

pub struct Server {
    hub: Arc<crate::turn_hub::TurnHub>,
    session: i64,
    generation: u64,
    environment: HashMap<String, String>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.hub.detach(self.session, self.generation);
    }
}

static HUB: OnceLock<Mutex<Option<Arc<crate::turn_hub::TurnHub>>>> = OnceLock::new();

fn serve_connection(stream: TcpStream, hub: &Arc<crate::turn_hub::TurnHub>) {
    let _ = serve(stream, hub);
}

impl Server {
    /// Starts the per-turn interaction capability for `session`. Question
    /// waits never hold the store lock (so the UI stays responsive while the
    /// user answers); only plan tools briefly lock the store.
    pub fn start(
        store: Arc<std::sync::Mutex<Store>>,
        session: i64,
        provider: Option<String>,
        cwd: Option<PathBuf>,
    ) -> Result<Self, String> {
        let vault = crate::vault::global();
        let cwd = cwd.map(|path| path.to_string_lossy().into_owned());
        Self::start_with(
            session,
            Arc::new(move |tool, arguments| {
                execute_stored(
                    &store,
                    tool,
                    arguments,
                    ToolContext {
                        session,
                        store: None,
                        provider: provider.as_deref(),
                        cwd: cwd.as_deref(),
                        vault: vault.as_deref(),
                        machine: None,
                    },
                )
            }),
        )
    }

    pub fn start_with(session: i64, handler: Handler) -> Result<Self, String> {
        let hub = crate::turn_hub::TurnHub::get(&HUB, "interact", 16, serve_connection)?;
        let generation = hub.attach(session, handler)?;
        Ok(Self {
            hub,
            session,
            generation,
            environment: HashMap::new(),
        })
    }

    pub fn endpoint(&self) -> &str {
        self.hub.endpoint()
    }

    pub fn environment(&mut self, executable: &Path) -> HashMap<String, String> {
        self.environment = HashMap::from([
            (ENV_ENDPOINT.into(), self.hub.endpoint().to_owned()),
            (
                ENV_TOKEN.into(),
                self.hub.token(self.session).unwrap_or_default(),
            ),
            (ENV_SESSION.into(), self.session.to_string()),
            (
                ENV_EXECUTABLE.into(),
                executable.to_string_lossy().into_owned(),
            ),
        ]);
        self.environment.clone()
    }
}

fn serve(mut stream: TcpStream, hub: &Arc<crate::turn_hub::TurnHub>) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(REQUEST_TIMEOUT));
    let mut line = String::new();
    BufReader::new((&stream).take((MAX_WIRE_BYTES + 1) as u64))
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.len() > MAX_WIRE_BYTES || !line.ends_with('\n') {
        return Err("Invalid interaction request".into());
    }
    let wire: Wire = serde_json::from_str(&line).map_err(|_| "Invalid interaction request")?;
    let Some(authorized) = hub.authorize_with(wire.session, &wire.token) else {
        return Err("Invalid interaction capability".into());
    };
    if !authorized.active {
        return Err("Interaction capability requires an active session turn".into());
    }
    let handler = authorized.handler;
    if wire.request_id.is_empty()
        || wire.request_id.len() > 128
        || wire.tool.is_empty()
        || wire.tool.len() > 80
    {
        return Err("Invalid interaction capability".into());
    }
    let arguments = if wire.arguments.is_null() {
        json!({})
    } else {
        wire.arguments
    };
    if !arguments.is_object() {
        let reply = Reply {
            ok: false,
            result: None,
            error: Some("arguments must be a JSON object".into()),
            request_id: wire.request_id,
        };
        return writeln!(stream, "{}", serde_json::to_string(&reply).unwrap())
            .map_err(|e| e.to_string());
    }
    let reply = match handler(&wire.tool, &arguments) {
        Ok(text) => Reply {
            ok: true,
            result: Some(text),
            error: None,
            request_id: wire.request_id,
        },
        Err(error) => Reply {
            ok: false,
            result: None,
            error: Some(error),
            request_id: wire.request_id,
        },
    };
    writeln!(stream, "{}", serde_json::to_string(&reply).unwrap()).map_err(|e| e.to_string())
}

fn call_endpoint(
    endpoint: &str,
    session: i64,
    token: &str,
    tool: &str,
    arguments: Value,
    timeout: Duration,
) -> Result<String, String> {
    let address: SocketAddr = endpoint
        .parse()
        .map_err(|_| "Invalid interaction capability endpoint".to_owned())?;
    let mut stream =
        TcpStream::connect_timeout(&address, Duration::from_secs(3)).map_err(|_| {
            "The interaction capability is not reachable. Is Native Code still running in this chat?"
                .to_owned()
        })?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let wire = Wire {
        session,
        token: token.to_owned(),
        request_id: format!("s{:x}", rand::random::<u128>()),
        tool: tool.to_owned(),
        arguments,
    };
    writeln!(
        stream,
        "{}",
        serde_json::to_string(&wire).map_err(|e| e.to_string())?
    )
    .map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new((&stream).take((MAX_WIRE_BYTES + 1) as u64))
        .read_line(&mut line)
        .map_err(|_| {
            "The interaction tool call timed out or the app closed the capability.".to_owned()
        })?;
    if line.len() > MAX_WIRE_BYTES {
        return Err("Oversized interaction tool reply".into());
    }
    let reply: Reply = serde_json::from_str(&line).map_err(|_| "Invalid interaction tool reply")?;
    if reply.ok {
        Ok(reply.result.unwrap_or_default())
    } else {
        Err(reply
            .error
            .unwrap_or_else(|| "Interaction tool failed".into()))
    }
}

fn current_environment() -> HashMap<String, String> {
    ENV_KEYS
        .into_iter()
        .filter_map(|key| std::env::var(key).ok().map(|value| (key.to_owned(), value)))
        .collect()
}

fn call_with_environment(
    tool: &str,
    arguments: Value,
    environment: &HashMap<String, String>,
) -> Result<String, String> {
    if !configured(environment) {
        return Err(format!(
            "Interaction capability is unavailable. Start this chat from Native Code. Missing environment: {}.",
            ENV_KEYS
                .iter()
                .filter(|key| !environment.contains_key(**key))
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let session = environment[ENV_SESSION]
        .parse::<i64>()
        .map_err(|_| "Invalid interaction capability session".to_owned())?;
    if tool == "interact_docs" {
        return Ok(documentation_text());
    }
    if !TOOL_NAMES.contains(&tool) {
        return Err(format!(
            "Unknown interaction tool {tool:?}. Call interact_docs."
        ));
    }
    call_endpoint(
        &environment[ENV_ENDPOINT],
        session,
        &environment[ENV_TOKEN],
        tool,
        arguments,
        REQUEST_TIMEOUT,
    )
}

pub fn configured(environment: &HashMap<String, String>) -> bool {
    ENV_KEYS.iter().all(|key| environment.contains_key(*key))
}

pub fn mcp_server(environment: &HashMap<String, String>) -> Option<Value> {
    configured(environment).then(
        || json!({"type":"stdio","command":environment[ENV_EXECUTABLE],"args":["interact-mcp"]}),
    )
}

pub fn acp_servers(environment: &HashMap<String, String>) -> Value {
    let Some(mut server) = mcp_server(environment) else {
        return json!([]);
    };
    server.as_object_mut().unwrap().remove("type");
    server["name"] = MCP_SERVER.into();
    server["env"] = ENV_KEYS
        .into_iter()
        .map(|key| json!({"name": key, "value": environment[key]}))
        .collect::<Vec<_>>()
        .into();
    json!([server])
}

pub fn configure_codex(command: &mut std::process::Command, environment: &HashMap<String, String>) {
    if !configured(environment) {
        return;
    }
    for (key, value) in [
        ("command", json!(environment[ENV_EXECUTABLE])),
        ("args", json!(["interact-mcp"])),
        ("env_vars", json!(ENV_KEYS)),
    ] {
        command.args(["-c", &format!("mcp_servers.{MCP_SERVER}.{key}={value}")]);
    }
}

fn mcp_response(
    request: Value,
    handler: &dyn Fn(&str, Value) -> Result<String, String>,
) -> Option<Value> {
    let id = request.get("id")?.clone();
    let result = match request["method"].as_str().unwrap_or("") {
        "initialize" => Ok(json!({
            "protocolVersion": request["params"]["protocolVersion"].as_str().unwrap_or("2024-11-05"),
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": MCP_SERVER, "version": env!("CARGO_PKG_VERSION")},
            "instructions": "Use ask_user for real user decisions, confirmations, choices and short forms rendered natively in the conversation (answer returns to you; cancel/timeout returns an error). Never ask for passwords/API keys/tokens as ordinary chat text: use vault_request or a single type:\"secret\" question, which opens the inline Vault card and returns only a handle. Keep the thread plan current with update_plan (steps become linked To-dos shown above the composer); read interact_docs once for shapes."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": definitions()})),
        "tools/call" => {
            let name = request["params"]["name"].as_str().unwrap_or("").to_owned();
            let arguments = match &request["params"]["arguments"] {
                Value::Null => json!({}),
                value => value.clone(),
            };
            let result = if name == "interact_docs" {
                Ok(documentation_text())
            } else if TOOL_NAMES.contains(&name.as_str()) {
                handler(&name, arguments)
            } else {
                Err(format!(
                    "Unknown interaction tool {name:?}. Call interact_docs."
                ))
            };
            Ok(match result {
                Ok(text) => json!({
                    "content": [{"type": "text", "text": text}],
                    "isError": false
                }),
                Err(error) => json!({
                    "content": [{"type": "text", "text": error}],
                    "isError": true
                }),
            })
        }
        _ => Err(json!({"code": -32601, "message": "Method not found"})),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
    })
}

pub fn mcp_stdio() -> Result<(), String> {
    let environment = current_environment();
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    loop {
        let mut line = String::new();
        (&mut input)
            .take((MAX_WIRE_BYTES + 1) as u64)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if line.is_empty() {
            return Ok(());
        }
        if line.len() > MAX_WIRE_BYTES || !line.ends_with('\n') {
            return Err("Oversized or incomplete MCP frame".into());
        }
        let request: Value = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(_) => {
                writeln!(
                    output,
                    "{}",
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}})
                )
                .map_err(|e| e.to_string())?;
                output.flush().map_err(|e| e.to_string())?;
                continue;
            }
        };
        let Some(response) = mcp_response(request, &|tool, arguments| {
            call_with_environment(tool, arguments, &environment)
        }) else {
            continue;
        };
        writeln!(output, "{response}")
            .and_then(|_| output.flush())
            .map_err(|e| e.to_string())?;
    }
}

enum ClientInvocation {
    Help,
    Docs,
    Tool { tool: String, input: Value },
}

fn parse_client(args: &[String]) -> Result<ClientInvocation, String> {
    let mut args = args.iter().map(String::as_str).peekable();
    let Some(first) = args.peek().copied() else {
        return Ok(ClientInvocation::Help);
    };
    if matches!(first, "help" | "--help" | "-h") {
        return Ok(ClientInvocation::Help);
    }
    let mut action = first;
    if action == "call" {
        args.next();
        action = args
            .next()
            .ok_or("interact call needs a tool name (for example ask_user)")?;
    } else {
        args.next();
    }
    if action == "docs" {
        return Ok(ClientInvocation::Docs);
    }
    let tool = match action {
        "ask" | "ask_user" | "user" => "ask_user",
        "plan" | "update_plan" | "set_plan" => "update_plan",
        "get_plan" | "plan_get" => "get_plan",
        "interact_docs" | "docs_tool" => "interact_docs",
        other if TOOL_NAMES.contains(&other) => other,
        other => {
            return Err(format!(
                "Unknown interaction tool {other:?}. Run `native-code interact --help` or `native-code interact docs`."
            ));
        }
    }
    .to_owned();
    let mut input = json!({});
    while let Some(arg) = args.next() {
        match arg {
            "--json" => {
                let raw = args.next().ok_or("--json needs a JSON object")?;
                input =
                    serde_json::from_str(raw).map_err(|e| format!("Invalid --json input: {e}"))?;
            }
            "--input" => {
                let path = args.next().ok_or("--input needs a file path or -")?;
                let mut text = String::new();
                if path == "-" {
                    std::io::stdin()
                        .take((MAX_WIRE_BYTES + 1) as u64)
                        .read_to_string(&mut text)
                        .map_err(|e| e.to_string())?;
                } else {
                    text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
                }
                if text.len() > MAX_WIRE_BYTES {
                    return Err("Interaction tool input exceeds 4 MiB".into());
                }
                input = serde_json::from_str(&text)
                    .map_err(|e| format!("Invalid --input JSON: {e}"))?;
            }
            other if other.starts_with('{') => {
                input =
                    serde_json::from_str(other).map_err(|e| format!("Invalid JSON input: {e}"))?;
            }
            other => return Err(format!("Unknown interact argument: {other}")),
        }
    }
    if !input.is_object() {
        return Err("Interaction tool input must be a JSON object".into());
    }
    Ok(ClientInvocation::Tool { tool, input })
}

fn client_with_environment(
    args: &[String],
    environment: &HashMap<String, String>,
) -> Result<Value, String> {
    match parse_client(args)? {
        ClientInvocation::Help => Ok(json!({"help": HELP})),
        ClientInvocation::Docs => Ok(json!({"guide": documentation_text()})),
        ClientInvocation::Tool { tool, input } => {
            let text = call_with_environment(&tool, input, environment)?;
            Ok(json!({"tool": tool, "text": text}))
        }
    }
}

pub fn client(args: &[String]) -> Result<Value, String> {
    client_with_environment(args, &current_environment())
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    #[test]
    fn every_pending_watcher_wakes_on_a_change() {
        let first = watch_pending_changes();
        let second = watch_pending_changes();
        pending_changed();
        assert!(first.try_recv().is_ok());
        assert!(second.try_recv().is_ok());
    }

    fn service_ask(arguments: Value) -> (Result<AskOutcome, String>, Vec<String>) {
        let parsed = parse_ask(&arguments).unwrap();
        let items = parsed.input.items.clone();
        let worker =
            std::thread::spawn(move || ask_service().ask(7, parsed.input, Duration::from_secs(10)));
        let mut id = String::new();
        for _ in 0..200 {
            if let Some(request) = ask_service().pending_requests().into_iter().next() {
                id = request.id;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!id.is_empty(), "question never appeared");
        let answers: Vec<Vec<String>> = items
            .iter()
            .map(|item| match item.kind {
                AskKind::Confirm => vec!["Yes".into()],
                AskKind::Select => vec![item.options[1].label.clone()],
                AskKind::MultiSelect => item.options.iter().map(|o| o.label.clone()).collect(),
                _ => vec!["typed answer".into()],
            })
            .collect();
        ask_service()
            .resolve_request(&id, AskDecision::Answer { answers })
            .unwrap();
        (
            worker.join().unwrap(),
            items.iter().map(|i| i.id.clone()).collect(),
        )
    }

    #[test]
    fn ask_shapes_return_typed_answers_to_the_waiting_agent() {
        let _guard = TEST_LOCK.lock().unwrap();
        let (result, ids) = service_ask(json!({
            "title": "Release",
            "questions": [
                {"id": "go", "question": "Ship it?", "type": "confirm"},
                {"id": "db", "question": "Database?", "options": ["SQLite", "Postgres", "MySQL"]},
                {"id": "targets", "question": "Targets?", "type": "multiselect", "options": ["Web", "Desktop"]},
                {"id": "notes", "question": "Notes?", "type": "text"}
            ]
        }));
        let outcome = result.unwrap();
        assert_eq!(outcome.status, "answered");
        assert_eq!(ids, ["go", "db", "targets", "notes"]);
        assert_eq!(outcome.answers["go"], "Yes");
        assert_eq!(outcome.answers["db"], "Postgres");
        assert_eq!(outcome.answers["targets"], json!(["Web", "Desktop"]));
        assert_eq!(outcome.answers["notes"], "typed answer");
    }

    #[test]
    fn cancel_and_timeout_resolve_cleanly() {
        let _guard = TEST_LOCK.lock().unwrap();
        let parsed = parse_ask(&json!({"question": "Continue?", "type": "confirm"})).unwrap();
        let worker =
            std::thread::spawn(move || ask_service().ask(3, parsed.input, Duration::from_secs(10)));
        let mut request = None;
        for _ in 0..200 {
            request = ask_service().pending_requests().into_iter().next();
            if request.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let request = request.unwrap();
        ask_service()
            .resolve_request(&request.id, AskDecision::Cancel)
            .unwrap();
        assert!(worker.join().unwrap().unwrap_err().contains("cancelled"));

        let parsed = parse_ask(&json!({"question": "Still there?"})).unwrap();
        let error = ask_service()
            .ask(3, parsed.input, Duration::from_millis(30))
            .unwrap_err();
        assert!(error.contains("timed out"));
        assert!(ask_service().pending_requests().is_empty());
    }

    #[test]
    fn secret_question_routes_to_the_vault_card_and_never_returns_values() {
        // Use a real isolated VaultService so the secret path is exercised end to end.
        let dir = tempfile::tempdir().unwrap();
        let vault = std::sync::Arc::new(VaultService::start(dir.path().join("vault")).unwrap());
        vault.ensure_ready().unwrap();
        let worker = {
            let vault = vault.clone();
            std::thread::spawn(move || {
                execute_tool(
                    "ask_user",
                    &json!({
                        "question": "API key for Stripe?",
                        "type": "secret",
                        "name": "Stripe",
                        "entry_kind": "api_key",
                        "reason": "Run a billing check"
                    }),
                    ToolContext {
                        session: 9,
                        store: None,
                        provider: None,
                        cwd: None,
                        vault: Some(&vault),
                        machine: None,
                    },
                )
            })
        };
        let mut request = None;
        for _ in 0..200 {
            request = vault.pending_requests().into_iter().next();
            if request.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let request = request.unwrap();
        vault
            .resolve_request(
                &request.id,
                crate::vault::RequestDecision::Approve {
                    value: "fixture-secret-ask-0001".into(),
                    save: true,
                    ttl_seconds: 600,
                    env_name: "STRIPE_KEY".into(),
                },
            )
            .unwrap();
        let text = worker.join().unwrap().unwrap();
        assert!(text.contains("approved"));
        assert!(!text.contains("fixture-secret-ask-0001"));
        assert!(text.contains("handle"));
    }

    #[test]
    fn plan_tools_update_and_read_the_session_plan() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("plan.db")).unwrap();
        let context = ToolContext {
            session: 5,
            store: Some(&store),
            provider: Some("claude"),
            cwd: Some("/work/app"),
            vault: None,
            machine: None,
        };
        let updated = execute_tool(
            "update_plan",
            &json!({
                "title": "Rollout",
                "explanation": "Prepare and ship safely",
                "steps": [
                    {"title": "Draft", "status": "completed"},
                    {"title": "Review", "status": "in_progress", "section": "Gate"},
                    {"title": "Ship", "status": "pending", "section": "Gate"}
                ]
            }),
            ToolContext {
                session: 5,
                store: Some(&store),
                provider: Some("claude"),
                cwd: Some("/work/app"),
                vault: None,
                machine: None,
            },
        )
        .unwrap();
        let value: Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(value["empty"], false);
        assert_eq!(value["title"], "Rollout");
        assert_eq!(value["progress"]["done"], 1);
        assert_eq!(value["progress"]["total"], 3);
        assert_eq!(value["currentStepId"], value["steps"][1]["id"]);
        let first_id = value["steps"][0]["id"].as_str().unwrap().to_owned();
        let updated = execute_tool(
            "update_plan",
            &json!({
                "title": "Rollout",
                "steps": [
                    {"id": first_id, "title": "Draft", "status": "completed"},
                    {"title": "Review", "status": "completed", "section": "Gate"}
                ]
            }),
            ToolContext {
                session: 5,
                store: Some(&store),
                provider: Some("claude"),
                cwd: Some("/work/app"),
                vault: None,
                machine: None,
            },
        )
        .unwrap();
        let value: Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(value["progress"]["done"], 2);
        assert_eq!(value["progress"]["total"], 2);
        let read = execute_tool("get_plan", &json!({}), context).unwrap();
        let read: Value = serde_json::from_str(&read).unwrap();
        assert_eq!(read["steps"][0]["id"], first_id);
        // To-dos are real and linked to the session.
        let todos = store.list_todos().unwrap();
        assert_eq!(todos.len(), 2);
        assert!(todos.iter().all(|todo| todo.session_id == Some(5)));
    }

    #[test]
    fn definitions_cover_all_tools_and_guide_names_ask_and_plan() {
        let defs = definitions();
        assert_eq!(defs.len(), TOOL_NAMES.len());
        for name in TOOL_NAMES {
            assert!(defs.iter().any(|def| def["name"] == *name));
            assert!(INTERACT_GUIDE.contains(name));
        }
        assert!(INTERACT_GUIDE.contains("vault_request"));
        assert!(INTERACT_GUIDE.contains("in_progress"));
        assert!(
            defs.iter().find(|d| d["name"] == "ask_user").unwrap()["inputSchema"]["properties"]
                ["questions"]
                .is_object()
        );
    }

    #[test]
    fn bridge_round_trips_ask_over_loopback_and_rejects_bad_tokens() {
        let _guard = TEST_LOCK.lock().unwrap();
        let handler: Handler = Arc::new(|tool, arguments| {
            if tool == "ask_user" {
                let parsed = parse_ask(arguments)?;
                let worker = std::thread::spawn(move || {
                    ask_service().ask(4, parsed.input, Duration::from_secs(5))
                });
                let mut id = String::new();
                for _ in 0..200 {
                    if let Some(request) = ask_service().pending_requests().into_iter().next() {
                        id = request.id;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                ask_service()
                    .resolve_request(
                        &id,
                        AskDecision::Answer {
                            answers: vec![vec!["Yes".into()]],
                        },
                    )
                    .unwrap();
                let outcome = worker.join().unwrap()?;
                serde_json::to_string(&outcome).map_err(|e| e.to_string())
            } else {
                Ok("ok".into())
            }
        });
        let mut server = Server::start_with(4, handler).unwrap();
        let environment = server.environment(Path::new("/test/native-code"));
        let result = call_with_environment(
            "ask_user",
            json!({"question": "Proceed?", "type": "confirm"}),
            &environment,
        )
        .unwrap();
        assert!(result.contains("\"status\":\"answered\""));
        assert!(result.contains("\"q1\":\"Yes\""));
        let bad = call_endpoint(
            &environment[ENV_ENDPOINT],
            4,
            "not-the-token",
            "get_plan",
            json!({}),
            Duration::from_secs(3),
        );
        assert!(bad.is_err());
        assert!(
            call_with_environment("get_plan", json!({}), &HashMap::new())
                .unwrap_err()
                .contains(ENV_ENDPOINT)
        );
        let help = client(&[]).unwrap();
        assert!(help["help"].as_str().unwrap().contains("ask_user"));
        let docs = client(&["docs".into()]).unwrap();
        assert!(docs["guide"].as_str().unwrap().contains("update_plan"));
        assert!(configured(&environment));
        assert_eq!(
            mcp_server(&environment).unwrap()["args"],
            json!(["interact-mcp"])
        );
        assert_eq!(acp_servers(&environment)[0]["name"], MCP_SERVER);
        assert!(instructions(&environment, true)
            .unwrap()
            .contains("ToolSearch"));
        let mut command = std::process::Command::new("codex");
        configure_codex(&mut command, &environment);
        assert!(format!("{command:?}").contains("mcp_servers.native_code_interact"));
    }

    #[test]
    fn credentials_stay_stable_between_turns_and_die_with_the_turn() {
        let session = 910_001;
        let mut first = Server::start_with(session, Arc::new(|_, _| Ok("ok".into()))).unwrap();
        let before = first.environment(Path::new("/test/native-code"));
        drop(first);
        assert!(call_endpoint(
            &before[ENV_ENDPOINT],
            session,
            &before[ENV_TOKEN],
            "get_plan",
            json!({}),
            Duration::from_secs(3),
        )
        .is_err());
        let mut second = Server::start_with(session, Arc::new(|_, _| Ok("ok".into()))).unwrap();
        let after = second.environment(Path::new("/test/native-code"));
        assert_eq!(before[ENV_ENDPOINT], after[ENV_ENDPOINT]);
        assert_eq!(before[ENV_TOKEN], after[ENV_TOKEN]);
    }
}
