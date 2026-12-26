//! Shared project actions for ordinary Operator threads and resident Bots.
//! Visibility and Bot-only capabilities belong to the caller, not launch JSON.
use crate::{
    agent::{AccessMode, Settings},
    catalog::{Model, ModelControl},
    engines::Engine,
    provider::Kind,
    store::Store,
};
use serde_json::{json, Value};
use std::collections::HashMap;

#[cfg(test)]
mod tests;

pub fn validate_operator(action: &str, input: &Value) -> Result<(), String> {
    if !matches!(
        action,
        "logs.path"
            | "models.list"
            | "sessions.list"
            | "sessions.read"
            | "sessions.start"
            | "sessions.send"
            | "sessions.draft"
            | "sessions.stop"
            | "sessions.archive"
            | "sessions.delete"
            | "sessions.notes.list"
            | "sessions.notes.add"
            | "sessions.notes.update"
            | "sessions.notes.delete"
            | "folders.list"
            | "folders.move"
            | "notes.list"
            | "notes.read"
            | "notes.write"
            | "todos.list"
            | "todos.read"
            | "todos.create"
            | "todos.update"
            | "todos.complete"
            | "todos.delete"
            | "inbox.list"
            | "inbox.resolve"
            | "worktrees.list"
            | "worktrees.create"
            | "webhooks.list"
            | "webhooks.read"
            | "webhooks.create"
            | "webhooks.update"
            | "webhooks.delete"
            | "webhooks.rotate_secret"
            | "webhooks.test"
            | "webhooks.deliveries"
            | "mcp.list"
            | "mcp.add"
            | "mcp.update"
            | "mcp.remove"
            | "mcp.test"
            | "mcp.import"
            | "budgets.list"
            | "budgets.set"
            | "backup.inspect"
            | "backup.export"
            | "backup.restore"
    ) {
        return Err("Unknown Operator action. Run app help for project actions; To-dos use todos.*, documents use artifacts, and memory, habits, chat cards and Bot documents require a Bot.".into());
    }
    if action.starts_with("budgets.") {
        validate_budget_action(action, input)?;
    } else {
        crate::bot::api::validate(action, input)?;
    }
    if input["notifyOnComplete"] == true {
        return Err("Completion notifications are only available in a Bot's chat".into());
    }
    Ok(())
}

fn validate_budget_action(action: &str, input: &Value) -> Result<(), String> {
    let object = input.as_object().ok_or("Input must be an object")?;
    match action {
        "budgets.list" => {
            if !object.is_empty() {
                return Err("budgets.list does not take fields".into());
            }
            Ok(())
        }
        "budgets.set" => {
            for key in object.keys() {
                if ![
                    "scope",
                    "botId",
                    "botName",
                    "period",
                    "amountUsd",
                    "warningPercent",
                    "remove",
                    "resume",
                ]
                .contains(&key.as_str())
                {
                    return Err(format!("budgets.set does not take {key}"));
                }
            }
            match input.get("scope").and_then(Value::as_str) {
                Some("global") => {
                    if input.get("botId").is_some() {
                        return Err("budgets.set with scope global does not take botId".into());
                    }
                }
                Some("bot") => {
                    if input
                        .get("botId")
                        .and_then(Value::as_str)
                        .is_none_or(|id| id.trim().is_empty() || id.len() > 128)
                    {
                        return Err("budgets.set with scope bot needs botId".into());
                    }
                    if input
                        .get("botName")
                        .is_some_and(|value| value.as_str().is_none_or(|name| name.len() > 120))
                    {
                        return Err("botName must be a string of at most 120 bytes".into());
                    }
                }
                _ => return Err("budgets.set scope must be global or bot".into()),
            }
            let remove = match input.get("remove") {
                None => None,
                Some(value) => Some(value.as_bool().ok_or("remove must be true or false")?),
            };
            let resume = match input.get("resume") {
                None => None,
                Some(value) => Some(value.as_bool().ok_or("resume must be true or false")?),
            };
            if remove == Some(true) && resume == Some(true) {
                return Err("budgets.set cannot remove and resume at once".into());
            }
            if remove == Some(true) || resume == Some(true) {
                if input.get("amountUsd").is_some() || input.get("period").is_some() {
                    return Err(
                        "budgets.set remove/resume only accepts scope, botId and botName".into(),
                    );
                }
                return Ok(());
            }
            let amount = input
                .get("amountUsd")
                .and_then(Value::as_f64)
                .filter(|amount| amount.is_finite() && *amount > 0.)
                .ok_or("budgets.set needs a positive amountUsd")?;
            let warning = match input.get("warningPercent") {
                None => crate::usage_ledger::budget::DEFAULT_WARNING_PERCENT,
                Some(value) => value
                    .as_f64()
                    .filter(|value| value.is_finite())
                    .ok_or("warningPercent must be a number")?,
            };
            let period = match input.get("period") {
                None => crate::usage_ledger::BudgetPeriod::default(),
                Some(value) => value
                    .as_str()
                    .and_then(crate::usage_ledger::BudgetPeriod::parse)
                    .ok_or("period must be daily, weekly or monthly")?,
            };
            crate::usage_ledger::BudgetRule::new(period, amount, warning).validate()
        }
        _ => Err("Unknown Operator budget action".into()),
    }
}

pub fn text(input: &Value, key: &str, max: usize) -> Result<String, String> {
    input
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.len() <= max)
        .map(|s| s.trim().to_owned())
        .ok_or_else(|| format!("Provide {key} (up to {max} bytes)."))
}
pub fn optional_text(input: &Value, key: &str, max: usize) -> Result<Option<String>, String> {
    input.get(key).map(|_| text(input, key, max)).transpose()
}
pub fn prompt(input: &Value) -> Result<String, String> {
    let prompt = text(input, "prompt", 240_000)?;
    if crate::composer::consume_command(&prompt, "operator").is_some() {
        return Err("App calls cannot enable /operator in another session".into());
    }
    Ok(prompt)
}
pub fn fingerprint(action: &str, input: &Value) -> String {
    crate::bot::files::content_hash(&format!("{action}:{input}"))
}
pub fn receipt_key(caller: i64, request: &str) -> String {
    format!(
        "operator-app-receipt:{caller}:{}",
        crate::bot::files::content_hash(request)
    )
}

/// Advertise precisely the IDs and values accepted by launch_settings for any
/// harness id (built-in or `custom:<slug>`).
pub fn model_controls_for(harness: &str, model: &Model) -> Vec<ModelControl> {
    let mut controls = model.controls.clone();
    if !model.efforts.is_empty() && !controls.iter().any(|c| is_effort(&c.id)) {
        controls.push(ModelControl {
            id: if harness == Kind::Codex.id() {
                "reasoningEffort"
            } else {
                "effort"
            }
            .into(),
            name: "Effort".into(),
            current: model.default_effort.clone().unwrap_or_default(),
            choices: model
                .efforts
                .iter()
                .map(|e| (e.clone(), e.clone()))
                .collect(),
        });
    }
    for (enabled, id, name) in [
        (model.fast, "fast", "Fast mode"),
        (model.thinking, "thinking", "Thinking"),
    ] {
        if enabled && !controls.iter().any(|c| c.id == id) {
            controls.push(ModelControl {
                id: id.into(),
                name: name.into(),
                current: "false".into(),
                choices: vec![("false".into(), "Off".into()), ("true".into(), "On".into())],
            });
        }
    }
    if !model.tiers.is_empty() && !controls.iter().any(|c| c.id == "serviceTier") {
        controls.push(ModelControl {
            id: "serviceTier".into(),
            name: "Service tier".into(),
            current: "default".into(),
            choices: std::iter::once(("default".into(), "Default".into()))
                .chain(model.tiers.clone())
                .collect(),
        });
    }
    controls
}
/// Advertise precisely the IDs and values accepted by launch_settings.
pub fn model_controls(kind: Kind, model: &Model) -> Vec<ModelControl> {
    model_controls_for(kind.id(), model)
}
/// A model's effort levels as `sessions.start` accepts them, value and name.
pub fn effort_choices_for(harness: &str, model: &Model) -> Vec<(String, String)> {
    model_controls_for(harness, model)
        .into_iter()
        .find(|c| is_effort(&c.id))
        .map(|c| c.choices)
        .unwrap_or_default()
}
pub fn effort_choices(kind: Kind, model: &Model) -> Vec<(String, String)> {
    effort_choices_for(kind.id(), model)
}
fn is_effort(key: &str) -> bool {
    matches!(
        key,
        "effort" | "reasoning" | "reasoningEffort" | "reasoning_effort" | "variant"
    )
}
pub fn model_description_for(harness: &str, model: &Model) -> Value {
    json!({"id":model.id,"name":model.name,"settings":model_controls_for(harness,model).iter().map(|c| json!({"id":c.id,"label":c.name,"defaultValue":c.current,"options":c.choices.iter().map(|(value,label)|json!({"value":value,"label":label})).collect::<Vec<_>>()})).collect::<Vec<_>>()})
}
pub fn model_description(kind: Kind, model: &Model) -> Value {
    model_description_for(kind.id(), model)
}

/// Discovery runs on workers, independently of which provider views are open.
pub fn models_catalog(profiles: Vec<(Kind, crate::accounts::Profile)>) -> Result<Value, String> {
    models_catalog_with_engines(profiles, &[])
}

pub fn models_catalog_with_engines(
    profiles: Vec<(Kind, crate::accounts::Profile)>,
    engines: &[Engine],
) -> Result<Value, String> {
    let jobs:Vec<_>=profiles.into_iter().map(|(kind,profile)|std::thread::spawn(move|| {
        let available=crate::provider::resolve(kind).is_some();
        let result=if available {crate::catalog::models_for(kind,&profile)}else{Ok(Vec::new())};
        let (models,error)=match result {Ok(models)=>(models,None),Err(error)=>(Vec::new(),Some(error))};
        json!({"id":kind.id(),"available":available,"models":models.iter().map(|m|model_description(kind,m)).collect::<Vec<_>>(),"error":error})
    })).collect();
    let mut harnesses = jobs
        .into_iter()
        .map(|j| j.join().map_err(|_| "Model discovery failed".to_owned()))
        .collect::<Result<Vec<_>, _>>()?;
    let engine_jobs: Vec<_> = engines
        .iter()
        .cloned()
        .map(|engine| {
            std::thread::spawn(move || {
                let harness = engine.harness();
                let available = engine.is_available();
                let result = if available {
                    crate::catalog::models_for_engine(&engine)
                } else {
                    Ok(Vec::new())
                };
                let (models, error) = match result {
                    Ok(models) => (models, None),
                    Err(error) => (Vec::new(), Some(error)),
                };
                json!({
                    "id": harness,
                    "label": engine.name,
                    "available": available,
                    "models": models.iter().map(|m| model_description_for(&harness, m)).collect::<Vec<_>>(),
                    "error": error
                })
            })
        })
        .collect();
    harnesses.extend(
        engine_jobs
            .into_iter()
            .map(|j| j.join().map_err(|_| "Model discovery failed".to_owned()))
            .collect::<Result<Vec<_>, _>>()?,
    );
    Ok(json!({"harnesses":harnesses,"runtimeModes":[
        {"id":"read-only","label":"Read-only","description":"Inspect without changing files"},
        {"id":"supervised","label":"Supervised","description":"Ask before changes requiring approval"},
        {"id":"auto-accept-edits","label":"Auto-accept edits","description":"Allow file edits with approval for other actions"},
        {"id":"auto","label":"Auto","description":"Review approvals automatically"},
        {"id":"full-access","label":"Full access","description":"Allow actions with full access"}
    ]}))
}

/// Account choice is supplied by the caller; transports and credentials are never
/// inherited from a Bot or an Operator grant into its child.
pub fn launch_settings(
    input: &Value,
    source_provider: &str,
    settings: Settings,
    kind: Kind,
    models: &[Model],
) -> Result<Settings, String> {
    launch_settings_for(input, source_provider, settings, kind.id(), models)
}

/// Harness-id variant of [`launch_settings`] used for custom engines as well.
pub fn launch_settings_for(
    input: &Value,
    source_provider: &str,
    mut settings: Settings,
    harness: &str,
    models: &[Model],
) -> Result<Settings, String> {
    crate::bot::api::validate("sessions.start", input)?;
    let requested =
        optional_text(input, "model", 512)?.and_then(|m| crate::store::native_model(&m, harness));
    let changing = source_provider != harness
        || requested
            .as_ref()
            .is_some_and(|m| settings.model.as_ref() != Some(m));
    if changing {
        settings.model = None;
        settings.effort = None;
        settings.model_settings.clear();
        settings.fast = false;
        settings.thinking = None;
        settings.service_tier = None;
    }
    if let Some(model) = requested {
        settings.model = Some(model);
    }
    let selected = settings
        .model
        .as_deref()
        .and_then(|id| models.iter().find(|m| m.id == id))
        .or_else(|| models.iter().find(|m| m.default))
        .or_else(|| models.first());
    if input.get("model").is_some()
        && !models
            .iter()
            .any(|m| Some(m.id.as_str()) == settings.model.as_deref())
    {
        return Err("Unknown model; run models.list for exact model IDs".into());
    }
    if settings.model.is_none() {
        settings.model = selected.map(|m| m.id.clone());
    }
    let mut values: HashMap<String, String> = input
        .get("modelSettings")
        .map(|v| serde_json::from_value(v.clone()).map_err(|e| e.to_string()))
        .transpose()?
        .unwrap_or_default();
    if let Some(effort) = optional_text(input, "effort", 128)? {
        let model = selected.ok_or("No model settings available; run models.list first")?;
        let control = model_controls_for(harness, model)
            .into_iter()
            .find(|c| is_effort(&c.id))
            .ok_or("This model does not expose an effort setting")?;
        values.insert(control.id, effort);
    }
    if !values.is_empty() {
        let controls = model_controls_for(
            harness,
            selected.ok_or("No model settings available; run models.list first")?,
        );
        for (key, value) in &values {
            if !controls
                .iter()
                .any(|c| c.id == *key && c.choices.iter().any(|(id, _)| id == value))
            {
                return Err(format!(
                    "Invalid model setting {key}; run models.list for allowed values"
                ));
            }
            if is_effort(key) {
                settings.effort = Some(value.clone());
            }
            match key.as_str() {
                "fast" | "fastMode" => settings.fast = value == "true",
                "thinking" => settings.thinking = Some(value == "true"),
                "serviceTier" => {
                    settings.service_tier = (value != "default").then(|| value.clone())
                }
                _ => (),
            }
        }
        settings.model_settings.extend(values);
    }
    if let Some(mode) = input["runtimeMode"].as_str() {
        settings.access = AccessMode::from_id(mode);
    }
    let workspace = input["workspaceMode"].as_str().unwrap_or("current");
    if input.get("worktreeBase").is_some() && workspace != "worktree" {
        return Err("worktreeBase requires workspaceMode worktree".into());
    }
    if input.get("worktreeCwd").is_some() && workspace == "worktree" {
        return Err("worktreeCwd requires workspaceMode current".into());
    }
    settings.bot = None;
    settings.bot_message_id = None;
    settings.bot_sent_at = None;
    settings.operator = false;
    settings.operator_enabled = false;
    settings.orchestrator = false;
    settings.plan = false;
    settings.environment.clear();
    settings.attachments.clear();
    settings.turns.clear();
    settings.internal_message = false;
    settings.usage_limit = None;
    settings.handoff = None;
    settings.pending_provider_switch = None;
    settings.fallback = settings
        .fallback
        .take()
        .and_then(crate::agent::FallbackTarget::normalized)
        .filter(|fallback| fallback.harness == harness);
    settings.remote_action = None;
    settings.prepared_prompt = None;
    settings.turn_model = None;
    settings.engine = None;
    settings.text_only = false;
    settings.worktree_removed = false;
    settings.new_worktree = false;
    if workspace == "worktree" {
        settings.worktree_cwd = None;
    }
    Ok(settings)
}

/// Runs on a worker. Only a listed, existing checkout may be selected.
pub fn launch_checkout(
    input: &Value,
    project: &str,
    session: i64,
    settings: &mut Settings,
) -> Result<(), String> {
    if let Some(cwd) = optional_text(input, "worktreeCwd", 4096)? {
        let snapshot = crate::git::snapshot(std::path::Path::new(project))?;
        let selected = snapshot
            .worktrees
            .into_iter()
            .find(|w| !w.missing && crate::files::path_key(&w.path) == crate::files::path_key(&cwd))
            .ok_or("Worktree is unavailable in this project; run worktrees.list")?;
        settings.worktree_cwd = (crate::files::path_key(&selected.path)
            != crate::files::path_key(project))
        .then_some(selected.path);
    } else if input["workspaceMode"] == "worktree" {
        settings.worktree_cwd = Some(
            crate::git::create_worktree(
                std::path::Path::new(project),
                input["worktreeBase"].as_str().unwrap_or("HEAD"),
                session,
            )?
            .to_string_lossy()
            .into_owned(),
        );
    }
    Ok(())
}

fn bounded(
    input: &Value,
    key: &str,
    default: usize,
    min: usize,
    max: usize,
) -> Result<usize, String> {
    let value = input
        .get(key)
        .map(|v| {
            v.as_u64()
                .ok_or_else(|| format!("{key} must be an integer"))
        })
        .transpose()?
        .unwrap_or(default as u64);
    if value < min as u64 || value > max as u64 {
        return Err(format!("{key} must be from {min} to {max}"));
    }
    Ok(value as usize)
}
/// `offset` pages through a long message; `nextCharOffset` is set while more
/// remains. Text is counted as completion reports count it (see
/// `response::normalized`), so their offsets agree. Past the end, `pastEnd` says so.
fn capped(text: &str, max: usize, offset: usize) -> Value {
    let text = crate::response::normalized(text);
    let total = text.chars().count();
    let mut value = json!({"text":text.chars().skip(offset).take(max).collect::<String>(),"truncated":total>offset.saturating_add(max)});
    if offset > 0 {
        value["charOffset"] = json!(offset);
        value["totalChars"] = json!(total);
        if offset >= total {
            value["pastEnd"] = json!(true);
        }
    }
    if total > offset.saturating_add(max) {
        value["nextCharOffset"] = json!(offset + max);
        value["totalChars"] = json!(total);
    }
    value
}
/// Blocks the desktop projection shows as assistant prose (see
/// `store::shared::blocks`): plans, and task lists without a structured panel,
/// as well as assistant text. Completion reports read those projected rows,
/// so counting the same blocks here keeps their read-more call on their message.
fn assistant_message(block: &Value) -> bool {
    match block["role"].as_str() {
        Some("assistant") => true,
        Some("plan") => block["nativeRemotePlan"] != true,
        Some("tasks") => crate::tool::tasks::from_desktop(block).is_none(),
        _ => false,
    }
}
/// Tauri's prose-only exchanges, with canonical source block IDs as cursors.
pub fn conversation_page(blocks: &[Value], input: &Value) -> Result<Value, String> {
    let max = bounded(input, "maxChars", 1200, 200, 6000)?;
    let offset = bounded(input, "charOffset", 0, 0, usize::MAX)?;
    // Reading on through a long message defaults to the latest exchange, which
    // is the one completion reports cut; an explicit limit still pages several.
    let limit = bounded(input, "limit", if offset > 0 { 1 } else { 3 }, 1, 3)?;
    let mut turns: Vec<(&Value, Vec<&Value>)> = Vec::new();
    for block in blocks {
        let completion =
            block["botSessionCompletion"].is_object() || block["monoSessionCompletion"].is_object();
        if block["role"] == "user"
            && (block["internal"] != true || completion)
            && block["draft"] != true
        {
            turns.push((block, Vec::new()));
        } else if assistant_message(block)
            && block["internal"] != true
            && block["text"].as_str().is_some_and(|s| !s.trim().is_empty())
        {
            if let Some((_, answers)) = turns.last_mut() {
                answers.push(block);
            }
        }
    }
    let end = match input.get("before") {
        Some(Value::String(before)) => turns
            .iter()
            .position(|(b, _)| b["id"] == *before)
            .ok_or("before is not a turn ID in this session")?,
        Some(value) => value
            .as_u64()
            .ok_or("before must be a turn ID")?
            .min(turns.len() as u64) as usize,
        None => turns.len(),
    };
    let start = end.saturating_sub(limit);
    let selected = &turns[start..end];
    Ok(json!({"turns":selected.iter().map(|(user,answers)|{
        let text=user["text"].as_str().unwrap_or("");
        let text=crate::composer::consume_command(text,"operator").unwrap_or(text);
        json!({"turnId":user["id"],"user":capped(text,max,offset),"assistant":answers.last().map(|b|capped(b["text"].as_str().unwrap_or(""),max,offset)),"earlierAssistantMessages":answers.len().saturating_sub(1)})
    }).collect::<Vec<_>>(),"nextBefore":if start>0 {selected.first().map(|(b,_)|b["id"].clone())}else{None}}))
}

/// Per-thread fixed notes (`sessions.notes.*`): CRUD scoped by the caller's
/// already-resolved session. Text validation lives in `thread_notes`.
pub fn thread_notes_action(
    store: &Store,
    session: i64,
    action: &str,
    input: &Value,
) -> Result<Value, String> {
    let id = || {
        input
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| "Provide a thread note id".to_string())
    };
    match action {
        "sessions.notes.list" => Ok(json!({
            "sessionId": session,
            "notes": store.thread_notes(session)?,
        })),
        "sessions.notes.add" => {
            let text = text(input, "text", 2000)?;
            let note = store.add_thread_note(session, &text)?;
            Ok(json!({
                "sessionId": session,
                "note": note,
                "notes": store.thread_notes(session)?,
            }))
        }
        "sessions.notes.update" => {
            let id = id()?;
            let text = text(input, "text", 2000)?;
            let note = store.update_thread_note(session, &id, &text)?;
            Ok(json!({
                "sessionId": session,
                "note": note,
                "notes": store.thread_notes(session)?,
            }))
        }
        "sessions.notes.delete" => {
            let id = id()?;
            let removed = store.delete_thread_note(session, &id)?;
            Ok(json!({
                "sessionId": session,
                "deleted": true,
                "id": removed.id,
                "notes": store.thread_notes(session)?,
            }))
        }
        _ => Err("Unknown thread notes action".into()),
    }
}

/// Notes use their actual persisted string IDs, including desktop-created notes.
pub fn notes_action(
    store: &Store,
    caller: i64,
    request: &str,
    action: &str,
    input: &Value,
    projects: &[String],
) -> Result<Value, String> {
    let notes = store.list_notes()?;
    let allowed = |note: &crate::notes::Note| {
        note.source_cwd.as_deref().is_none_or(|cwd| {
            projects
                .iter()
                .any(|p| crate::files::path_key(p) == crate::files::path_key(cwd))
        })
    };
    let id = input
        .get("id")
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .or_else(|| v.as_u64().map(|id| id.to_string()))
                .ok_or("id must be a note ID")
        })
        .transpose()?;
    if action == "notes.list" {
        let limit = bounded(input, "limit", 30, 1, 100)?;
        let offset = bounded(input, "offset", 0, 0, usize::MAX)?;
        let notes: Vec<_> = notes.iter().filter(|n| allowed(n)).collect();
        return Ok(
            json!({"total":notes.len(),"offset":offset,"notes":notes.iter().skip(offset).take(limit).map(|n|json!({"id":n.id,"title":n.title,"preview":n.preview(),"tags":n.tags,"sourceCwd":n.source_cwd})).collect::<Vec<_>>() }),
        );
    }
    let current = id
        .as_deref()
        .map(|id| {
            notes
                .iter()
                .find(|n| {
                    (n.id == id
                        || n.id == format!("gpui-note-{id}")
                        || id.parse::<u64>().is_ok_and(|number| {
                            crate::store::desktop_session_handle(&n.id) as u64 == number
                        }))
                        && allowed(n)
                })
                .ok_or("Note not found in this project")
        })
        .transpose()?;
    if action == "notes.read" {
        return current.map(|note| json!(note)).ok_or("Provide id".into());
    }
    let title = optional_text(input, "title", crate::notes::MAX_TITLE)?;
    let body = input
        .get("body")
        .map(|v| {
            v.as_str()
                .filter(|s| s.len() <= 240_000)
                .map(|s| s.replace("\r\n", "\n").replace('\r', "\n"))
                .ok_or("body must be text under 240000 bytes")
        })
        .transpose()?;
    let tags = input
        .get("tags")
        .map(|v| serde_json::from_value::<Vec<String>>(v.clone()).map_err(|e| e.to_string()))
        .transpose()?;
    if current.is_some() && title.is_none() && body.is_none() && tags.is_none() {
        return Err("Supply title, body or tags to update a note".into());
    }
    if current.is_none() && body.is_none() {
        return Err("body is required to create a note".into());
    }
    let body = body.unwrap_or_else(|| current.unwrap().body.clone());
    let id = current.map(|n| n.id.clone()).or(id).unwrap_or_else(|| {
        format!(
            "app-note-{caller}-{}",
            crate::bot::files::content_hash(request)
        )
    });
    let note = store.upsert_note(&crate::notes::NoteUpsert {
        id,
        title: title
            .or_else(|| current.map(|n| n.title.clone()))
            .unwrap_or_else(|| crate::notes::title(&body)),
        body,
        tags: tags
            .or_else(|| current.map(|n| n.tags.clone()))
            .unwrap_or_default(),
        source_session_id: match current {
            Some(note) => note.source_session_id.clone(),
            None => Some(store.persisted_session_id(caller)?),
        },
        source_cwd: current
            .map(|n| n.source_cwd.clone())
            .unwrap_or_else(|| projects.first().cloned()),
        finalize_slug: true,
    })?;
    Ok(json!(note))
}

fn todo_project_arg(input: &Value) -> Result<Option<Option<String>>, String> {
    match input.get("project") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(raw)) => {
            let raw = raw.trim();
            if raw.is_empty() || raw == "~" {
                return Ok(Some(None));
            }
            if raw.len() > crate::todos::MAX_PROJECT {
                return Err(format!(
                    "project is too long (up to {} bytes)",
                    crate::todos::MAX_PROJECT
                ));
            }
            Ok(Some(Some(raw.to_owned())))
        }
        Some(_) => Err("project must be text".into()),
    }
}

fn todo_project_allowed(project: &str, scope: &crate::project_scope::ProjectScope<'_>) -> bool {
    scope.allows_path(project)
}

fn todo_status_arg(input: &Value) -> Result<Option<crate::todos::TodoStatus>, String> {
    input
        .get("status")
        .map(|value| {
            value
                .as_str()
                .and_then(crate::todos::TodoStatus::from_id)
                .ok_or_else(|| "status must be backlog, todo, in_progress or done".to_owned())
        })
        .transpose()
}

fn todo_priority_arg(input: &Value) -> Result<Option<crate::todos::TodoPriority>, String> {
    input
        .get("priority")
        .map(|value| {
            value
                .as_str()
                .and_then(crate::todos::TodoPriority::from_id)
                .ok_or_else(|| "priority must be none, low, medium, high or urgent".to_owned())
        })
        .transpose()
}

/// To-dos are actionable work shared by threads, Bots and the board. Callers
/// only address unassigned To-dos, those in their assigned projects or those
/// in a worktree of an assigned project.
pub fn todos_action(
    store: &Store,
    caller: i64,
    request: &str,
    action: &str,
    input: &Value,
    projects: &[String],
) -> Result<Value, String> {
    let scope = crate::project_scope::ProjectScope::new(store, projects);
    let allowed =
        |todo: &crate::todos::Todo| scope.allows(todo.project.as_deref(), todo.session_id);
    let missing = || "To-do not found in this project".to_owned();
    let current = |id: &str| -> Result<crate::todos::Todo, String> {
        let todo = store.get_todo(id)?.ok_or_else(missing)?;
        if allowed(&todo) {
            Ok(todo)
        } else {
            Err(missing())
        }
    };
    match action {
        "todos.list" => {
            let limit = bounded(input, "limit", 30, 1, 100)?;
            let offset = bounded(input, "offset", 0, 0, usize::MAX)?;
            let status = todo_status_arg(input)?;
            let project_filter = match todo_project_arg(input)? {
                Some(Some(project)) => {
                    if !todo_project_allowed(&project, &scope) {
                        return Err("Project is outside this scope".into());
                    }
                    Some(project)
                }
                Some(None) => return Err("Project filter must be an assigned project path".into()),
                None => None,
            };
            let todos: Vec<_> = store
                .list_todos()?
                .into_iter()
                .filter(|todo| allowed(todo))
                .filter(|todo| status.is_none_or(|status| todo.status == status))
                .filter(|todo| {
                    project_filter.as_deref().is_none_or(|project| {
                        scope.matches_filter(todo.project.as_deref(), todo.session_id, project)
                    })
                })
                .collect();
            let total = todos.len();
            let page: Vec<_> = todos
                .iter()
                .skip(offset)
                .take(limit)
                .map(|todo| {
                    json!({
                        "id": todo.id,
                        "title": todo.title,
                        "preview": todo.preview(),
                        "status": todo.status,
                        "priority": todo.priority,
                        "project": todo.project,
                        "tags": todo.tags,
                        "sessionId": todo.session_id,
                        "createdAt": todo.created_at,
                        "updatedAt": todo.updated_at,
                        "completedAt": todo.completed_at,
                    })
                })
                .collect();
            Ok(json!({"total": total, "offset": offset, "todos": page}))
        }
        "todos.read" => {
            let id = input
                .get("id")
                .and_then(Value::as_str)
                .ok_or("Provide id of the to-do")?;
            let todo = current(id)?;
            Ok(json!(todo))
        }
        "todos.create" => {
            let title = input
                .get("title")
                .and_then(Value::as_str)
                .ok_or("Provide title for the to-do")?
                .to_owned();
            let body = match input.get("body") {
                Some(Value::String(body)) => body.clone(),
                Some(_) => return Err("body must be text".into()),
                None => String::new(),
            };
            let status = todo_status_arg(input)?.unwrap_or_default();
            let priority = todo_priority_arg(input)?.unwrap_or_default();
            let project = match todo_project_arg(input)? {
                Some(Some(project)) => {
                    if !todo_project_allowed(&project, &scope) {
                        return Err("Project is outside this scope".into());
                    }
                    Some(project)
                }
                Some(None) => None,
                None => projects.first().cloned(),
            };
            let tags: Vec<String> = input
                .get("tags")
                .map(|value| serde_json::from_value(value.clone()).map_err(|e| e.to_string()))
                .transpose()?
                .unwrap_or_default();
            let hash = crate::bot::files::content_hash(request);
            let id = format!("app-todo-{caller}-{}", &hash[..16]);
            if let Some(existing) = store.get_todo(&id)? {
                if !allowed(&existing) {
                    return Err(missing());
                }
                return Ok(json!(existing));
            }
            let source_session_id = store.persisted_session_id(caller).ok();
            let todo = store.create_todo(&crate::todos::TodoCreate {
                id: Some(id),
                title,
                body,
                status,
                priority,
                project,
                tags,
                session_id: None,
                session_provider: None,
                source_session_id,
            })?;
            Ok(json!(todo))
        }
        "todos.update" => {
            let id = input
                .get("id")
                .and_then(Value::as_str)
                .ok_or("Provide id of the to-do")?;
            current(id)?;
            let title = input
                .get("title")
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_owned)
                        .ok_or("title must be text")
                })
                .transpose()?;
            let body = input
                .get("body")
                .map(|value| value.as_str().map(str::to_owned).ok_or("body must be text"))
                .transpose()?;
            let status = todo_status_arg(input)?;
            let priority = todo_priority_arg(input)?;
            let project_patch = todo_project_arg(input)?;
            if let Some(Some(project)) = &project_patch {
                if !todo_project_allowed(project, &scope) {
                    return Err("Project is outside this scope".into());
                }
            }
            let tags = input
                .get("tags")
                .map(|value| {
                    serde_json::from_value::<Vec<String>>(value.clone()).map_err(|e| e.to_string())
                })
                .transpose()?;
            let patch = crate::todos::TodoPatch {
                title,
                body,
                status,
                priority,
                project: project_patch,
                tags,
                session_id: None,
                session_provider: None,
                position: None,
            };
            if patch.is_empty() {
                return Err(
                    "Supply title, body, status, priority, project or tags to update a to-do"
                        .into(),
                );
            }
            Ok(json!(store.update_todo(id, &patch)?))
        }
        "todos.complete" => {
            let id = input
                .get("id")
                .and_then(Value::as_str)
                .ok_or("Provide id of the to-do")?;
            let done = match input.get("done") {
                Some(value) => value.as_bool().ok_or("done must be true or false")?,
                None => true,
            };
            current(id)?;
            Ok(json!(store.complete_todo(id, done)?))
        }
        "todos.delete" => {
            let id = input
                .get("id")
                .and_then(Value::as_str)
                .ok_or("Provide id of the to-do")?;
            current(id)?;
            store.delete_todo(id)?;
            Ok(json!({"id": id, "deleted": true}))
        }
        _ => Err("Unknown to-do action".into()),
    }
}
