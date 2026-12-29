//! Bot app actions and live chat cards for Automations.
//!
//! Bots only see and manage automations whose project is within their own
//! scope, and never create, edit, resume, run, delete or restore an
//! automation whose runtime mode exceeds the Bot's effective permission.

use crate::{
    agent::AccessMode,
    automations::{
        Automation, AutomationTrigger, AutomationUpsert, DueAutomationRun, Service,
        DEFAULT_ON_LIMIT,
    },
    bot::Bot,
    provider::Kind,
};
use serde_json::{json, Map, Value};
use std::{collections::HashMap, path::Path};

/// A live automation card stored in a Bot's chat transcript. It is patched in
/// place by id so a Bot keeps one card per automation.
pub fn card_view(automation: &Automation) -> Value {
    let trigger_kind = automation
        .triggers()
        .first()
        .map(|trigger| trigger.kind.clone())
        .unwrap_or_else(|| "time".into());
    json!({
        "id": format!("automation-{}", automation.id),
        "type": "automation",
        "automationId": automation.id,
        "title": automation.name,
        "trigger": automation.trigger_label(),
        "triggerKind": trigger_kind,
        "enabled": automation.enabled,
        "cwd": automation.cwd,
        "harness": automation.harness,
        "model": automation.model,
        "runtimeMode": automation.runtime_mode,
        "workspaceMode": automation.workspace_mode,
        "reuseSession": automation.reuse_session,
        "onLimit": automation.on_limit,
        "nextRunAt": automation.next_run_at,
        "lastRunAt": automation.last_run_at,
        "lastRunStatus": automation.last_run_status,
        "lastRunError": automation.last_run_error,
        "lastSessionId": automation.last_session_id,
        "deleted": false,
        "undoable": false,
    })
}

/// A removed automation card that still offers a real undo action.
pub fn deleted_card_view(automation: &Automation) -> Value {
    let mut card = card_view(automation);
    card["deleted"] = json!(true);
    card["undoable"] = json!(true);
    card
}

/// Full API view of an automation, matching the camelCase JSON the app exposes.
pub fn view(automation: &Automation) -> Value {
    json!({
        "id": automation.id,
        "name": automation.name,
        "prompt": automation.prompt,
        "harness": automation.harness,
        "model": automation.model,
        "modelSettings": automation.model_settings,
        "cwd": automation.cwd,
        "workspaceMode": automation.workspace_mode,
        "worktreeCwd": automation.worktree_cwd,
        "sessionFolderId": automation.session_folder_id,
        "reuseSession": automation.reuse_session,
        "runtimeMode": automation.runtime_mode,
        "triggerKind": automation.trigger_kind,
        "triggerEvent": automation.trigger_event,
        "scheduleKind": automation.schedule_kind,
        "minute": automation.minute,
        "time": automation.time,
        "dayOfWeek": automation.day_of_week,
        "triggers": automation.triggers(),
        "triggerLabel": automation.trigger_label(),
        "missedRunGraceMinutes": automation.missed_run_grace_minutes,
        "onLimit": automation.on_limit,
        "enabled": automation.enabled,
        "nextRunAt": automation.next_run_at,
        "lastRunAt": automation.last_run_at,
        "lastRunStatus": automation.last_run_status,
        "lastRunError": automation.last_run_error,
        "lastSessionId": automation.last_session_id,
        "createdAt": automation.created_at,
        "updatedAt": automation.updated_at,
    })
}

/// Everything a Bot action needs that comes from the caller's conversation.
pub struct BotContext<'a> {
    pub bot: &'a Bot,
    pub root: &'a Path,
    pub access: AccessMode,
    pub default_harness: &'a str,
    pub default_model: Option<&'a str>,
    /// Deterministic id for `automations.create`, derived from caller + request.
    pub new_id: &'a str,
    pub now: i64,
}

#[derive(Debug)]
pub struct ActionResult {
    pub value: Value,
    /// Card to upsert in the Bot's chat, when this action affects one.
    pub card: Option<Value>,
    /// Manual run to launch through the shell's automation engine.
    pub launch: Option<DueAutomationRun>,
}

impl ActionResult {
    fn plain(value: Value) -> Self {
        Self {
            value,
            card: None,
            launch: None,
        }
    }

    fn changed(value: Value, automation: &Automation) -> Self {
        Self {
            value,
            card: Some(card_view(automation)),
            launch: None,
        }
    }
}

fn access_rank(mode: AccessMode) -> u8 {
    match mode {
        AccessMode::ReadOnly => 0,
        AccessMode::Supervised => 1,
        AccessMode::AutoAcceptEdits => 2,
        AccessMode::Auto => 3,
        AccessMode::FullAccess => 4,
    }
}

fn parse_access(value: &str) -> Result<AccessMode, String> {
    match value {
        "read-only" => Ok(AccessMode::ReadOnly),
        "supervised" => Ok(AccessMode::Supervised),
        "auto-accept-edits" => Ok(AccessMode::AutoAcceptEdits),
        "auto" => Ok(AccessMode::Auto),
        "full-access" => Ok(AccessMode::FullAccess),
        _ => Err(
            "runtimeMode must be read-only, supervised, auto-accept-edits, auto or full-access"
                .into(),
        ),
    }
}

fn check_ceiling(mode: AccessMode, access: AccessMode) -> Result<(), String> {
    if access_rank(mode) > access_rank(access) {
        return Err(format!(
            "runtimeMode {} exceeds this Bot's {} permissions",
            mode.label(),
            access.label()
        ));
    }
    Ok(())
}

fn check_manageable(automation: &Automation, access: AccessMode) -> Result<(), String> {
    let mode = AccessMode::from_id(&automation.runtime_mode);
    if access_rank(mode) > access_rank(access) {
        return Err(format!(
            "This automation runs with {} permissions, above this Bot's {} permissions; this Bot cannot change, run or remove it",
            mode.label(),
            access.label()
        ));
    }
    Ok(())
}

fn not_found() -> String {
    "Automation not found in this Bot's projects".into()
}

fn required_text(input: &Value, key: &str, max: usize) -> Result<String, String> {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.len() <= max)
        .map(str::to_owned)
        .ok_or_else(|| format!("Provide {key} (up to {max} bytes)"))
}

fn required_prompt(input: &Value) -> Result<String, String> {
    input
        .get("prompt")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty() && text.len() <= 1_000_000)
        .map(str::to_owned)
        .ok_or_else(|| "Provide prompt (up to 1000000 bytes)".into())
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
        .map(|value| {
            value
                .as_u64()
                .ok_or_else(|| format!("{key} must be a non-negative integer"))
        })
        .transpose()?
        .unwrap_or(default as u64);
    let value = usize::try_from(value).unwrap_or(usize::MAX);
    if value < min || value > max {
        return Err(format!("{key} must be from {min} to {max}"));
    }
    Ok(value)
}

fn normalized_model(raw: &str, kind: Kind) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
        return Ok(String::new());
    }
    crate::store::native_model(trimmed, kind.id())
        .ok_or_else(|| "Unknown model; omit model to use the harness default".into())
}

fn valid_time(value: &str) -> bool {
    let Some((hour, minute)) = value.split_once(':') else {
        return false;
    };
    hour.len() == 2
        && minute.len() == 2
        && hour.parse::<u8>().is_ok_and(|value| value < 24)
        && minute.parse::<u8>().is_ok_and(|value| value < 60)
}

fn schedule_trigger(
    kind: &str,
    time: String,
    minute: i64,
    day_of_week: i64,
) -> Result<AutomationTrigger, String> {
    if !matches!(kind, "hourly" | "daily" | "weekdays" | "weekly") {
        return Err("schedule.kind must be hourly, daily, weekdays or weekly".into());
    }
    if !valid_time(&time) {
        return Err("schedule.time must be HH:MM".into());
    }
    if !(0..=59).contains(&minute) {
        return Err("schedule.minute must be 0–59".into());
    }
    if !(0..=6).contains(&day_of_week) {
        return Err("schedule.dayOfWeek must be 0–6".into());
    }
    let mut trigger = AutomationTrigger::new("time", kind);
    trigger.schedule_kind = kind.to_string();
    trigger.time = time;
    trigger.minute = minute;
    trigger.day_of_week = day_of_week;
    Ok(trigger)
}

fn trigger_time_fields(object: &Map<String, Value>) -> Result<(String, i64, i64), String> {
    let time = match object.get("time") {
        None | Some(Value::Null) => "09:00".to_string(),
        Some(value) => value
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or("schedule.time must be HH:MM")?
            .to_string(),
    };
    if !valid_time(&time) {
        return Err("schedule.time must be HH:MM".into());
    }
    let minute = match object.get("minute") {
        None | Some(Value::Null) => 0,
        Some(value) => value
            .as_i64()
            .filter(|value| (0..=59).contains(value))
            .ok_or("schedule.minute must be 0–59")?,
    };
    let day = match object
        .get("dayOfWeek")
        .or_else(|| object.get("day_of_week"))
    {
        None | Some(Value::Null) => 1,
        Some(value) => value
            .as_i64()
            .filter(|value| (0..=6).contains(value))
            .ok_or("schedule.dayOfWeek must be 0–6")?,
    };
    Ok((time, minute, day))
}

fn parse_schedule(value: &Value) -> Result<AutomationTrigger, String> {
    let object = value.as_object().ok_or("schedule must be an object")?;
    if let Some(key) = object.keys().find(|key| {
        !matches!(
            key.as_str(),
            "kind" | "time" | "minute" | "dayOfWeek" | "day_of_week"
        )
    }) {
        return Err(format!("schedule does not take {key}"));
    }
    let kind = match object.get("kind") {
        None | Some(Value::Null) => "daily",
        Some(value) => value.as_str().ok_or("schedule.kind must be text")?,
    };
    let (time, minute, day) = trigger_time_fields(object)?;
    schedule_trigger(kind, time, minute, day)
}

fn parse_trigger(value: &Value) -> Result<AutomationTrigger, String> {
    let object = value.as_object().ok_or("triggers must be objects")?;
    if let Some(key) = object.keys().find(|key| {
        !matches!(
            key.as_str(),
            "id" | "kind"
                | "event"
                | "scheduleKind"
                | "schedule_kind"
                | "time"
                | "minute"
                | "dayOfWeek"
                | "day_of_week"
                | "repos"
                | "repo"
                | "branch"
                | "actor"
                | "app"
                | "triggerConfig"
                | "trigger_config"
                | "account"
                | "filter"
                | "notifyBot"
                | "notify_bot"
                | "subscription"
        )
    }) {
        return Err(format!("trigger does not take {key}"));
    }
    let kind = match object.get("kind") {
        None | Some(Value::Null) => "time",
        Some(value) => value.as_str().ok_or("trigger kind must be text")?,
    };
    if !matches!(
        kind,
        "time"
            | "github"
            | "linear"
            | "jira"
            | "gitlab"
            | "gitea"
            | "azuredevops"
            | "webhook"
            | "app_event"
    ) {
        return Err(
            "trigger kind must be time, github, linear, jira, gitlab, gitea, azuredevops, webhook or app_event"
                .into(),
        );
    }
    let event = match object.get("event") {
        None | Some(Value::Null) => String::new(),
        Some(value) => value
            .as_str()
            .map(str::trim)
            .filter(|text| text.len() <= 200)
            .ok_or("trigger event must be text under 200 characters")?
            .to_string(),
    };
    let schedule_kind = match object
        .get("scheduleKind")
        .or_else(|| object.get("schedule_kind"))
    {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_str()
                .ok_or("trigger scheduleKind must be text")?
                .to_string(),
        ),
    };
    let (time, minute, day) = trigger_time_fields(object)?;
    let mut trigger = if kind == "time" {
        let schedule = schedule_kind.unwrap_or_else(|| {
            if matches!(event.as_str(), "hourly" | "daily" | "weekdays" | "weekly") {
                event.clone()
            } else {
                "weekdays".into()
            }
        });
        let mut trigger = schedule_trigger(&schedule, time, minute, day)?;
        if !event.is_empty() {
            trigger.event = event.clone();
        }
        trigger
    } else {
        if event.is_empty() {
            return Err("Event triggers need an event".into());
        }
        let mut trigger = AutomationTrigger::new(kind, &event);
        if let Some(schedule) = schedule_kind {
            if !matches!(
                schedule.as_str(),
                "hourly" | "daily" | "weekdays" | "weekly"
            ) {
                return Err(
                    "trigger scheduleKind must be hourly, daily, weekdays or weekly".into(),
                );
            }
            trigger.schedule_kind = schedule;
        }
        trigger.time = time;
        trigger.minute = minute;
        trigger.day_of_week = day;
        trigger
    };
    if kind == "app_event" {
        let app = match object.get("app") {
            None | Some(Value::Null) => {
                return Err("App event triggers need app (for example github)".into())
            }
            Some(value) => value
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty() && text.len() <= 80)
                .ok_or("trigger app must be text under 80 characters")?,
        };
        let config = match object
            .get("triggerConfig")
            .or_else(|| object.get("trigger_config"))
        {
            None | Some(Value::Null) => serde_json::json!({}),
            Some(value) if value.is_object() => value.clone(),
            Some(_) => return Err("triggerConfig must be a JSON object".into()),
        };
        let too_large = match serde_json::to_string(&config) {
            Ok(raw) => raw.len() > 16 * 1024,
            Err(_) => true,
        };
        if too_large {
            return Err("triggerConfig is too large (maximum 16 KiB)".into());
        }
        let account = match object.get("account") {
            None | Some(Value::Null) => String::new(),
            Some(value) => value
                .as_str()
                .map(str::trim)
                .filter(|text| text.len() <= 200 && !text.chars().any(|c| c.is_control()))
                .ok_or("trigger account must be text under 200 characters")?
                .to_string(),
        };
        let filter = match object.get("filter") {
            None | Some(Value::Null) => String::new(),
            Some(value) => value
                .as_str()
                .map(str::trim)
                .filter(|text| text.len() <= 400 && !text.chars().any(|c| c.is_control()))
                .ok_or("trigger filter must be text under 400 characters")?
                .to_string(),
        };
        let notify_bot = match object.get("notifyBot").or_else(|| object.get("notify_bot")) {
            None | Some(Value::Null) => true,
            Some(value) => value.as_bool().ok_or("notifyBot must be true or false")?,
        };
        let subscription = match object.get("subscription") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                serde_json::from_value::<crate::automations::AppEventSubscription>(value.clone())
                    .map_err(|error| format!("trigger subscription is invalid: {error}"))?,
            ),
        };
        trigger.app = app.to_ascii_lowercase();
        trigger.event = event.trim().to_ascii_uppercase();
        trigger.trigger_config = config;
        trigger.account = account;
        trigger.filter = filter;
        trigger.notify_bot = notify_bot;
        trigger.subscription = subscription;
    } else if [
        "app",
        "triggerConfig",
        "trigger_config",
        "account",
        "filter",
        "notifyBot",
        "notify_bot",
        "subscription",
    ]
    .iter()
    .any(|key| object.contains_key(*key))
    {
        return Err(
            "Only app_event triggers take app, triggerConfig, account, filter or notifyBot".into(),
        );
    }
    if let Some(value) = object.get("id") {
        let id = value
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty() && text.len() <= 200)
            .ok_or("trigger id must be text under 200 characters")?;
        trigger.id = id.to_string();
    }
    trigger.repo = match object.get("repo") {
        None | Some(Value::Null) => String::new(),
        Some(value) => value
            .as_str()
            .map(str::trim)
            .filter(|text| text.len() <= 400)
            .ok_or("trigger repo must be text under 400 characters")?
            .to_string(),
    };
    trigger.branch = match object.get("branch") {
        None | Some(Value::Null) => String::new(),
        Some(value) => value
            .as_str()
            .map(str::trim)
            .filter(|text| text.len() <= 400)
            .ok_or("trigger branch must be text under 400 characters")?
            .to_string(),
    };
    trigger.actor = match object.get("actor") {
        None | Some(Value::Null) => "anyone".into(),
        Some(value) => {
            let actor = value
                .as_str()
                .map(str::trim)
                .filter(|text| text.len() <= 200)
                .ok_or("trigger actor must be text under 200 characters")?;
            if actor.is_empty() {
                "anyone".into()
            } else {
                actor.to_string()
            }
        }
    };
    trigger.repos = match object.get("repos") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => {
            if items.len() > 50 {
                return Err("Too many trigger repositories (up to 50)".into());
            }
            items
                .iter()
                .map(|item| {
                    item.as_str()
                        .map(str::trim)
                        .filter(|text| !text.is_empty() && text.len() <= 400)
                        .map(str::to_owned)
                        .ok_or_else(|| "trigger repos must be short repository names".to_string())
                })
                .collect::<Result<Vec<_>, _>>()?
        }
        Some(_) => return Err("trigger repos must be an array of repository names".into()),
    };
    Ok(trigger)
}

fn parse_trigger_changes(input: &Value) -> Result<Option<Vec<AutomationTrigger>>, String> {
    let schedule = input.get("schedule").filter(|value| !value.is_null());
    let triggers = input.get("triggers").filter(|value| !value.is_null());
    match (schedule, triggers) {
        (Some(_), Some(_)) => Err("Provide schedule or triggers, not both".into()),
        (Some(schedule), None) => Ok(Some(vec![parse_schedule(schedule)?])),
        (None, Some(triggers)) => {
            let items = triggers.as_array().ok_or("triggers must be an array")?;
            if items.len() > 20 {
                return Err("Too many automation triggers (up to 20)".into());
            }
            let parsed = items
                .iter()
                .map(parse_trigger)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Some(parsed))
        }
        (None, None) => Ok(None),
    }
}

fn default_time_trigger() -> AutomationTrigger {
    AutomationTrigger::new("time", "weekdays")
}

fn scoped_existing(
    service: &mut Service,
    ctx: &BotContext<'_>,
    id: &str,
) -> Result<Automation, String> {
    let automation = service.get(id)?.ok_or_else(not_found)?;
    if !ctx.bot.works_on(ctx.root, &automation.cwd) {
        return Err(not_found());
    }
    Ok(automation)
}

fn list(
    service: &mut Service,
    ctx: &BotContext<'_>,
    input: &Value,
) -> Result<ActionResult, String> {
    let filter = match input.get("project") {
        None | Some(Value::Null) => None,
        Some(value) => Some(ctx.bot.project(
            ctx.root,
            Some(value.as_str().ok_or("project must be text")?),
        )?),
    };
    let limit = bounded(input, "limit", 30, 1, 100)?;
    let offset = bounded(input, "offset", 0, 0, usize::MAX)?;
    let filter_key = filter.as_deref().map(crate::files::path_key);
    let matches: Vec<Automation> = service
        .list()?
        .into_iter()
        .filter(|automation| ctx.bot.works_on(ctx.root, &automation.cwd))
        .filter(|automation| {
            filter_key
                .as_ref()
                .is_none_or(|key| crate::files::path_key(&automation.cwd) == *key)
        })
        .collect();
    let total = matches.len();
    let automations: Vec<Value> = matches.iter().skip(offset).take(limit).map(view).collect();
    Ok(ActionResult::plain(json!({
        "total": total,
        "offset": offset,
        "automations": automations,
    })))
}

fn read(
    service: &mut Service,
    ctx: &BotContext<'_>,
    input: &Value,
) -> Result<ActionResult, String> {
    let id = required_text(input, "id", 200)?;
    let automation = scoped_existing(service, ctx, &id)?;
    let runs: Vec<_> = service.runs(&id)?.into_iter().take(5).collect();
    Ok(ActionResult::plain(json!({
        "automation": view(&automation),
        "runs": runs,
    })))
}

fn create(
    service: &mut Service,
    ctx: &BotContext<'_>,
    input: &Value,
) -> Result<ActionResult, String> {
    if let Some(existing) = service.get(ctx.new_id)? {
        if !ctx.bot.works_on(ctx.root, &existing.cwd) {
            return Err("This automation ID belongs to a project outside this Bot".into());
        }
        // A retry whose receipt was lost lands on the same deterministic id.
        return Ok(ActionResult::changed(
            json!({"created": true, "existing": true, "automation": view(&existing)}),
            &existing,
        ));
    }
    let name = required_text(input, "name", 200)?;
    let prompt = required_prompt(input)?;
    let cwd = ctx
        .bot
        .project(ctx.root, input.get("project").and_then(Value::as_str))?;
    let default_kind = Kind::parse(ctx.default_harness).ok_or("Unknown harness")?;
    let kind = match input.get("harness") {
        None | Some(Value::Null) => default_kind,
        Some(value) => {
            Kind::parse(value.as_str().ok_or("harness must be text")?).ok_or("Unknown harness")?
        }
    };
    let model = match input.get("model") {
        None | Some(Value::Null) => {
            if kind == default_kind {
                ctx.default_model
                    .and_then(|model| normalized_model(model, kind).ok())
                    .unwrap_or_default()
            } else {
                String::new()
            }
        }
        Some(value) => normalized_model(value.as_str().ok_or("model must be text")?, kind)?,
    };
    let model_settings: HashMap<String, String> = match input.get("modelSettings") {
        None | Some(Value::Null) => HashMap::new(),
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|_| "modelSettings must be an object of strings")?,
    };
    let workspace_mode = match input.get("workspaceMode") {
        None | Some(Value::Null) => "worktree".to_string(),
        Some(value) => match value.as_str() {
            Some(mode @ ("current" | "worktree")) => mode.to_string(),
            _ => return Err("workspaceMode must be current or worktree".into()),
        },
    };
    let reuse_session = match input.get("reuseSession") {
        None | Some(Value::Null) => false,
        Some(value) => value
            .as_bool()
            .ok_or("reuseSession must be true or false")?,
    };
    if reuse_session && workspace_mode == "worktree" {
        return Err("reuseSession requires workspaceMode current".into());
    }
    let missed_run_grace_minutes = match input.get("missedRunGraceMinutes") {
        None | Some(Value::Null) => 720,
        Some(value) => value
            .as_i64()
            .filter(|value| (0..=43_200).contains(value))
            .ok_or("missedRunGraceMinutes must be from 0 to 43200")?,
    };
    let enabled = match input.get("enabled") {
        None | Some(Value::Null) => true,
        Some(value) => value.as_bool().ok_or("enabled must be true or false")?,
    };
    let mode = match input.get("runtimeMode") {
        None | Some(Value::Null) => ctx.access,
        Some(value) => parse_access(value.as_str().ok_or("runtimeMode must be text")?)?,
    };
    check_ceiling(mode, ctx.access)?;
    let triggers = match parse_trigger_changes(input)? {
        Some(triggers) => triggers,
        None => vec![default_time_trigger()],
    };
    let on_limit = match input.get("onLimit") {
        None | Some(Value::Null) => DEFAULT_ON_LIMIT.to_string(),
        Some(value) => match value.as_str() {
            Some(value @ ("queue" | "skip" | "fallback")) => value.to_string(),
            _ => return Err("onLimit must be queue, skip or fallback".into()),
        },
    };
    let mut draft = AutomationUpsert::new(cwd, kind.id().to_string(), model);
    draft.id = ctx.new_id.to_string();
    draft.name = name;
    draft.prompt = prompt;
    draft.model_settings = model_settings;
    draft.workspace_mode = workspace_mode;
    draft.reuse_session = reuse_session;
    draft.runtime_mode = mode.id().to_string();
    draft.missed_run_grace_minutes = missed_run_grace_minutes;
    draft.on_limit = on_limit;
    draft.bot_id = Some(ctx.bot.id.clone());
    draft.enabled = enabled;
    draft.triggers = Some(triggers);
    draft.sync_triggers(ctx.now);
    let saved = service.upsert(draft)?;
    Ok(ActionResult::changed(
        json!({"created": true, "automation": view(&saved)}),
        &saved,
    ))
}

fn update(
    service: &mut Service,
    ctx: &BotContext<'_>,
    input: &Value,
) -> Result<ActionResult, String> {
    let id = required_text(input, "id", 200)?;
    let existing = scoped_existing(service, ctx, &id)?;
    check_manageable(&existing, ctx.access)?;
    let mut draft = AutomationUpsert::from_automation(&existing);
    let mut changed = false;
    if input.get("name").is_some() {
        draft.name = required_text(input, "name", 200)?;
        changed = true;
    }
    if input.get("prompt").is_some() {
        draft.prompt = required_prompt(input)?;
        changed = true;
    }
    if let Some(value) = input.get("project") {
        let cwd = ctx.bot.project(
            ctx.root,
            Some(value.as_str().ok_or("project must be text")?),
        )?;
        if crate::files::path_key(&cwd) != crate::files::path_key(&existing.cwd) {
            draft.cwd = cwd;
            draft.session_folder_id.clear();
            draft.worktree_cwd.clear();
            changed = true;
        }
    }
    if let Some(value) = input.get("harness") {
        let kind =
            Kind::parse(value.as_str().ok_or("harness must be text")?).ok_or("Unknown harness")?;
        if kind.id() != existing.harness {
            draft.harness = kind.id().to_string();
            draft.model = match input.get("model") {
                Some(model) => normalized_model(model.as_str().ok_or("model must be text")?, kind)?,
                None => {
                    let default = Kind::parse(ctx.default_harness);
                    if default == Some(kind) {
                        ctx.default_model
                            .and_then(|model| normalized_model(model, kind).ok())
                            .unwrap_or_default()
                    } else {
                        String::new()
                    }
                }
            };
            draft.model_settings.clear();
        }
        changed = true;
    } else if let Some(value) = input.get("model") {
        let kind = Kind::parse(&draft.harness).ok_or("Unknown harness")?;
        draft.model = normalized_model(value.as_str().ok_or("model must be text")?, kind)?;
        changed = true;
    }
    if let Some(value) = input.get("modelSettings") {
        draft.model_settings = if value.is_null() {
            HashMap::new()
        } else {
            serde_json::from_value(value.clone())
                .map_err(|_| "modelSettings must be an object of strings")?
        };
        changed = true;
    }
    if let Some(value) = input.get("runtimeMode") {
        let mode = parse_access(value.as_str().ok_or("runtimeMode must be text")?)?;
        check_ceiling(mode, ctx.access)?;
        draft.runtime_mode = mode.id().to_string();
        changed = true;
    }
    if let Some(value) = input.get("workspaceMode") {
        let mode = match value.as_str() {
            Some(mode @ ("current" | "worktree")) => mode,
            _ => return Err("workspaceMode must be current or worktree".into()),
        };
        draft.workspace_mode = mode.to_string();
        draft.worktree_cwd.clear();
        changed = true;
    }
    if let Some(value) = input.get("reuseSession") {
        draft.reuse_session = value
            .as_bool()
            .ok_or("reuseSession must be true or false")?;
        changed = true;
    }
    if draft.reuse_session && draft.workspace_mode == "worktree" {
        return Err("reuseSession requires workspaceMode current".into());
    }
    if let Some(value) = input.get("missedRunGraceMinutes") {
        draft.missed_run_grace_minutes = value
            .as_i64()
            .filter(|value| (0..=43_200).contains(value))
            .ok_or("missedRunGraceMinutes must be from 0 to 43200")?;
        changed = true;
    }
    if let Some(value) = input.get("enabled") {
        draft.enabled = value.as_bool().ok_or("enabled must be true or false")?;
        changed = true;
    }
    if let Some(value) = input.get("onLimit") {
        draft.on_limit = match value.as_str() {
            Some(value @ ("queue" | "skip" | "fallback")) => value.to_string(),
            _ => return Err("onLimit must be queue, skip or fallback".into()),
        };
        changed = true;
    }
    if let Some(triggers) = parse_trigger_changes(input)? {
        draft.triggers = Some(triggers);
        changed = true;
    }
    if !changed {
        return Err(
            "Supply a field to update: name, prompt, project, schedule, triggers, harness, model, modelSettings, runtimeMode, workspaceMode, reuseSession, missedRunGraceMinutes, onLimit or enabled"
                .into(),
        );
    }
    draft.sync_triggers(ctx.now);
    let saved = service.upsert(draft)?;
    Ok(ActionResult::changed(
        json!({"updated": true, "automation": view(&saved)}),
        &saved,
    ))
}

fn set_enabled(
    service: &mut Service,
    ctx: &BotContext<'_>,
    id: &str,
    enabled: bool,
) -> Result<ActionResult, String> {
    let existing = scoped_existing(service, ctx, id)?;
    check_manageable(&existing, ctx.access)?;
    let saved = service.set_enabled(id, enabled)?;
    Ok(ActionResult::changed(
        json!({
            "id": id,
            "enabled": saved.enabled,
            "paused": !saved.enabled,
            "automation": view(&saved),
        }),
        &saved,
    ))
}

fn run(service: &mut Service, ctx: &BotContext<'_>, id: &str) -> Result<ActionResult, String> {
    let existing = scoped_existing(service, ctx, id)?;
    check_manageable(&existing, ctx.access)?;
    if let Some(active) = service
        .runs(id)?
        .into_iter()
        .find(|run| matches!(run.status.as_str(), "pending" | "running"))
    {
        return Ok(ActionResult::changed(
            json!({
                "alreadyRunning": true,
                "runId": active.id,
                "automation": view(&existing),
            }),
            &existing,
        ));
    }
    let run = service.run_now(id, ctx.now)?;
    let updated = service
        .get(id)?
        .ok_or_else(|| "Automation not found.".to_string())?;
    let mut result = ActionResult::changed(
        json!({"accepted": true, "runId": run.id, "automation": view(&updated)}),
        &updated,
    );
    result.launch = Some(DueAutomationRun {
        automation: updated,
        run,
    });
    Ok(result)
}

fn delete(service: &mut Service, ctx: &BotContext<'_>, id: &str) -> Result<ActionResult, String> {
    if let Some(existing) = service.get(id)? {
        if !ctx.bot.works_on(ctx.root, &existing.cwd) {
            return Err(not_found());
        }
        check_manageable(&existing, ctx.access)?;
        let removed = service.delete_undoable(id, ctx.now)?;
        return Ok(ActionResult {
            value: json!({"id": id, "deleted": true, "undoable": true}),
            card: Some(deleted_card_view(&removed)),
            launch: None,
        });
    }
    if let Some(snapshot) = service.deleted_snapshot(id)? {
        if !ctx.bot.works_on(ctx.root, &snapshot.cwd) {
            return Err(not_found());
        }
        check_manageable(&snapshot, ctx.access)?;
        return Ok(ActionResult {
            value: json!({"id": id, "deleted": true, "alreadyDeleted": true, "undoable": true}),
            card: Some(deleted_card_view(&snapshot)),
            launch: None,
        });
    }
    Err(not_found())
}

fn undo(service: &mut Service, ctx: &BotContext<'_>, id: &str) -> Result<ActionResult, String> {
    if let Some(existing) = service.get(id)? {
        if !ctx.bot.works_on(ctx.root, &existing.cwd) {
            return Err(not_found());
        }
        check_manageable(&existing, ctx.access)?;
        return Ok(ActionResult::changed(
            json!({"id": id, "restored": true, "alreadyRestored": true, "automation": view(&existing)}),
            &existing,
        ));
    }
    let snapshot = service
        .deleted_snapshot(id)?
        .ok_or_else(|| "Nothing to undo for this automation".to_string())?;
    if !ctx.bot.works_on(ctx.root, &snapshot.cwd) {
        return Err(not_found());
    }
    check_manageable(&snapshot, ctx.access)?;
    let restored = service
        .undo_delete(id)?
        .ok_or_else(|| "Nothing to undo for this automation".to_string())?;
    Ok(ActionResult::changed(
        json!({"id": id, "restored": true, "automation": view(&restored)}),
        &restored,
    ))
}

/// Runs one `automations.*` app action for a Bot.
pub fn action(
    service: &mut Service,
    ctx: &BotContext<'_>,
    action: &str,
    input: &Value,
) -> Result<ActionResult, String> {
    match action {
        "automations.list" => list(service, ctx, input),
        "automations.read" => read(service, ctx, input),
        "automations.create" => create(service, ctx, input),
        "automations.update" => update(service, ctx, input),
        "automations.pause" => set_enabled(service, ctx, &required_text(input, "id", 200)?, false),
        "automations.resume" => set_enabled(service, ctx, &required_text(input, "id", 200)?, true),
        "automations.run" => run(service, ctx, &required_text(input, "id", 200)?),
        "automations.delete" => delete(service, ctx, &required_text(input, "id", 200)?),
        "automations.undo" => undo(service, ctx, &required_text(input, "id", 200)?),
        _ => Err("Unknown automation action".into()),
    }
}

/// Runs one control from a live automation card in a Bot chat.
pub fn card_action(
    service: &mut Service,
    ctx: &BotContext<'_>,
    action: &str,
    id: &str,
) -> Result<ActionResult, String> {
    let id = id.trim();
    if id.is_empty() || id.len() > 200 {
        return Err("Provide an automation id".into());
    }
    match action {
        "toggle" => {
            let existing = scoped_existing(service, ctx, id)?;
            set_enabled(service, ctx, id, !existing.enabled)
        }
        "pause" => set_enabled(service, ctx, id, false),
        "resume" => set_enabled(service, ctx, id, true),
        "run" => run(service, ctx, id),
        "delete" => delete(service, ctx, id),
        "undo" => undo(service, ctx, id),
        _ => Err("Unknown automation card action".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Service, Bot, std::path::PathBuf, i64) {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("repo");
        std::fs::create_dir_all(&project).unwrap();
        let service = Service::open(&dir.path().join("sessions.sqlite")).unwrap();
        let bot = Bot {
            id: "bot-1".into(),
            projects: vec![project.to_string_lossy().into_owned()],
            ..Default::default()
        };
        let root = dir.path().join("bots");
        (dir, service, bot, root, crate::time::now_ms() as i64)
    }

    fn ctx<'a>(
        bot: &'a Bot,
        root: &'a Path,
        access: AccessMode,
        now: i64,
        id: &'a str,
    ) -> BotContext<'a> {
        BotContext {
            bot,
            root,
            access,
            default_harness: "codex",
            default_model: Some("gpt-6.1-sol"),
            new_id: id,
            now,
        }
    }

    fn create_input(project: &str) -> Value {
        json!({
            "name": "Morning digest",
            "prompt": "Summarize the repository",
            "project": project,
            "schedule": {"kind": "daily", "time": "09:00"},
            "workspaceMode": "current",
        })
    }

    #[test]
    fn creates_lists_updates_and_scopes_automations() {
        let (dir, mut service, bot, root, now) = setup();
        let project = bot.projects[0].clone();
        let context = ctx(&bot, &root, AccessMode::Auto, now, "bot-auto-1");
        let created = action(
            &mut service,
            &context,
            "automations.create",
            &create_input(&project),
        )
        .unwrap();
        let id = created.value["automation"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(id, "bot-auto-1");
        assert_eq!(created.value["automation"]["cwd"], project);
        assert_eq!(created.value["automation"]["runtimeMode"], "auto");
        assert_eq!(created.value["automation"]["model"], "gpt-6.1-sol");
        assert_eq!(
            created.value["automation"]["triggerLabel"],
            "Daily at 09:00"
        );
        assert_eq!(created.card.as_ref().unwrap()["type"], "automation");
        assert_eq!(created.card.as_ref().unwrap()["title"], "Morning digest");

        // Retrying create with the same deterministic id returns the same record.
        let retry = action(
            &mut service,
            &context,
            "automations.create",
            &create_input(&project),
        )
        .unwrap();
        assert_eq!(retry.value["existing"], true);
        assert_eq!(service.list().unwrap().len(), 1);

        // A different project is outside the Bot's scope.
        let other = dir.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        let denied = action(
            &mut service,
            &ctx(&bot, &root, AccessMode::Auto, now, "bot-auto-2"),
            "automations.create",
            &create_input(&other.to_string_lossy()),
        )
        .unwrap_err();
        assert!(denied.contains("assigned projects"));

        let listed = action(&mut service, &context, "automations.list", &json!({})).unwrap();
        assert_eq!(listed.value["total"], 1);
        assert_eq!(listed.value["automations"][0]["id"], id);

        let updated = action(
            &mut service,
            &context,
            "automations.update",
            &json!({"id": id, "name": "Evening digest", "missedRunGraceMinutes": 30}),
        )
        .unwrap();
        assert_eq!(updated.value["automation"]["name"], "Evening digest");
        assert_eq!(updated.value["automation"]["missedRunGraceMinutes"], 30);
        assert_eq!(updated.value["automation"]["runtimeMode"], "auto");

        let paused = action(
            &mut service,
            &context,
            "automations.pause",
            &json!({"id": id}),
        )
        .unwrap();
        assert_eq!(paused.value["automation"]["enabled"], false);
        assert_eq!(paused.value["paused"], true);
        let resumed = action(
            &mut service,
            &context,
            "automations.resume",
            &json!({"id": id}),
        )
        .unwrap();
        assert_eq!(resumed.value["automation"]["enabled"], true);

        let read = action(
            &mut service,
            &context,
            "automations.read",
            &json!({"id": id}),
        )
        .unwrap();
        assert_eq!(read.value["automation"]["name"], "Evening digest");
        assert!(read.value["runs"].as_array().unwrap().is_empty());
        drop((dir, root));
    }

    #[test]
    fn run_mode_ceiling_and_foreign_automations_are_enforced() {
        let (dir, mut service, bot, root, now) = setup();
        let project = bot.projects[0].clone();
        let admin = ctx(&bot, &root, AccessMode::FullAccess, now, "bot-admin");
        action(
            &mut service,
            &admin,
            "automations.create",
            &json!({
                "name": "Privileged review",
                "prompt": "Review",
                "project": project,
                "runtimeMode": "full-access",
                "schedule": {"kind": "daily", "time": "09:00"},
            }),
        )
        .unwrap();
        let read_only = ctx(&bot, &root, AccessMode::ReadOnly, now, "bot-readonly");
        let denied = action(
            &mut service,
            &ctx(
                &bot,
                &root,
                AccessMode::ReadOnly,
                now,
                "bot-readonly-elevated",
            ),
            "automations.create",
            &{
                let mut input = create_input(&project);
                input["runtimeMode"] = json!("full-access");
                input
            },
        )
        .unwrap_err();
        assert!(denied.contains("exceeds this Bot's Read-only permissions"));

        // Omitting runtimeMode inherits the Bot's own permission instead of
        // silently choosing a broader default.
        let created = action(
            &mut service,
            &read_only,
            "automations.create",
            &create_input(&project),
        )
        .unwrap();
        let own_id = created.value["automation"]["id"].as_str().unwrap();
        assert_eq!(created.value["automation"]["runtimeMode"], "read-only");

        // The ReadOnly Bot can see the FullAccess automation in its project but
        // cannot change, run, pause or delete it.
        let listed = action(&mut service, &read_only, "automations.list", &json!({})).unwrap();
        assert_eq!(listed.value["total"], 2);
        let privileged = listed.value["automations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|automation| automation["runtimeMode"] == "full-access")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        for action_name in [
            "automations.update",
            "automations.pause",
            "automations.resume",
            "automations.run",
            "automations.delete",
        ] {
            let mut input = json!({"id": privileged});
            if action_name == "automations.update" {
                input["name"] = json!("Hijacked");
            }
            let error = action(&mut service, &read_only, action_name, &input)
                .err()
                .unwrap_or_else(|| panic!("{action_name} must be refused"));
            assert!(
                error.contains("above this Bot's Read-only permissions"),
                "{error}"
            );
        }
        let error = card_action(&mut service, &read_only, "toggle", &privileged).unwrap_err();
        assert!(error.contains("Read-only"));
        // Pausing its own read-only automation is fine.
        let paused = card_action(&mut service, &read_only, "pause", own_id).unwrap();
        assert_eq!(paused.value["automation"]["enabled"], false);
        let toggled = card_action(&mut service, &read_only, "toggle", own_id).unwrap();
        assert_eq!(toggled.value["automation"]["enabled"], true);

        // A Bot that cannot see the project cannot address the automation.
        let outsider = Bot {
            id: "bot-2".into(),
            ..Default::default()
        };
        let outside = ctx(&outsider, &root, AccessMode::FullAccess, now, "bot-outside");
        let hidden = action(
            &mut service,
            &outside,
            "automations.pause",
            &json!({"id": privileged}),
        )
        .unwrap_err();
        assert!(hidden.contains("not found in this Bot's projects"));
        drop(dir);
    }

    #[test]
    fn schedule_and_event_triggers_are_validated() {
        let (dir, mut service, bot, root, now) = setup();
        let project = bot.projects[0].clone();
        let context = ctx(&bot, &root, AccessMode::Auto, now, "bot-triggers");
        let created = action(
            &mut service,
            &context,
            "automations.create",
            &json!({
                "name": "Review PRs",
                "prompt": "Review the PR",
                "project": project,
                "triggers": [
                    {"kind": "github", "event": "pull_request_opened", "repos": ["acme/app"]},
                    {"kind": "time", "scheduleKind": "weekly", "dayOfWeek": 1, "time": "10:00"}
                ],
            }),
        )
        .unwrap();
        let automation = &created.value["automation"];
        assert_eq!(automation["triggers"].as_array().unwrap().len(), 2);
        assert_eq!(automation["triggers"][0]["kind"], "github");
        assert_eq!(automation["triggers"][1]["scheduleKind"], "weekly");

        let bad_schedule = action(
            &mut service,
            &ctx(&bot, &root, AccessMode::Auto, now, "bot-bad-schedule"),
            "automations.create",
            &json!({
                "name": "Bad",
                "prompt": "Nope",
                "project": project,
                "schedule": {"kind": "monthly"},
            }),
        )
        .unwrap_err();
        assert!(bad_schedule.contains("schedule.kind"));
        let both = action(
            &mut service,
            &ctx(&bot, &root, AccessMode::Auto, now, "bot-both"),
            "automations.create",
            &json!({
                "name": "Both",
                "prompt": "Nope",
                "project": project,
                "schedule": {"kind": "daily"},
                "triggers": [],
            }),
        )
        .unwrap_err();
        assert!(both.contains("not both"));
        let bad_event = action(
            &mut service,
            &ctx(&bot, &root, AccessMode::Auto, now, "bot-bad-event"),
            "automations.create",
            &json!({
                "name": "Bad event",
                "prompt": "Nope",
                "project": project,
                "triggers": [{"kind": "github"}],
            }),
        )
        .unwrap_err();
        assert!(bad_event.contains("need an event"));
        drop(dir);
    }

    #[test]
    fn run_is_deduplicated_delete_undo_and_idempotent_listing() {
        let (dir, mut service, bot, root, now) = setup();
        let project = bot.projects[0].clone();
        let context = ctx(&bot, &root, AccessMode::Auto, now, "bot-run");
        let created = action(
            &mut service,
            &context,
            "automations.create",
            &create_input(&project),
        )
        .unwrap();
        let id = created.value["automation"]["id"]
            .as_str()
            .unwrap()
            .to_string();

        let first = action(
            &mut service,
            &context,
            "automations.run",
            &json!({"id": id}),
        )
        .unwrap();
        assert_eq!(first.value["accepted"], true);
        let launch = first.launch.as_ref().unwrap();
        assert_eq!(launch.run.status, "pending");
        assert_eq!(launch.automation.id, id);
        assert_eq!(first.card.as_ref().unwrap()["lastRunStatus"], "pending");
        let second = action(
            &mut service,
            &context,
            "automations.run",
            &json!({"id": id}),
        )
        .unwrap();
        assert_eq!(second.value["alreadyRunning"], true);
        assert!(second.launch.is_none());
        assert_eq!(service.runs(&id).unwrap().len(), 1);

        let deleted = action(
            &mut service,
            &context,
            "automations.delete",
            &json!({"id": id}),
        )
        .unwrap();
        assert_eq!(deleted.value["deleted"], true);
        assert_eq!(deleted.value["undoable"], true);
        let card = deleted.card.as_ref().unwrap();
        assert_eq!(card["deleted"], true);
        assert_eq!(card["undoable"], true);
        assert!(service.get(&id).unwrap().is_none());
        assert!(service.deleted_snapshot(&id).unwrap().is_some());
        // Repeating delete is idempotent instead of failing.
        let again = action(
            &mut service,
            &context,
            "automations.delete",
            &json!({"id": id}),
        )
        .unwrap();
        assert_eq!(again.value["alreadyDeleted"], true);

        let restored = card_action(&mut service, &context, "undo", &id).unwrap();
        assert_eq!(restored.value["restored"], true);
        assert_eq!(restored.value["automation"]["enabled"], true);
        let restored_automation = &restored.value["automation"];
        assert!(restored_automation["nextRunAt"].as_i64().unwrap() > now);
        assert!(service.get(&id).unwrap().is_some());
        assert!(service.deleted_snapshot(&id).unwrap().is_none());
        // Undoing again keeps the restored automation (idempotent).
        let undo_again = action(
            &mut service,
            &context,
            "automations.undo",
            &json!({"id": id}),
        )
        .unwrap();
        assert_eq!(undo_again.value["alreadyRestored"], true);
        let missing = action(
            &mut service,
            &context,
            "automations.undo",
            &json!({"id": "never-existed"}),
        )
        .unwrap_err();
        assert!(missing.contains("Nothing to undo"));
        drop(dir);
    }

    #[test]
    fn app_event_triggers_are_parsed_validated_and_exposed() {
        let (dir, mut service, bot, root, now) = setup();
        let project = bot.projects[0].clone();
        let context = ctx(&bot, &root, AccessMode::Auto, now, "bot-app-event");
        let created = action(
            &mut service,
            &context,
            "automations.create",
            &json!({
                "name": "Watch commits",
                "prompt": "Summarize the commit",
                "project": project,
                "triggers": [{
                    "kind": "app_event",
                    "app": "GitHub",
                    "event": "github_commit_event",
                    "triggerConfig": {"owner": "acme", "repo": "app"},
                    "account": "Personal",
                    "filter": "action=opened"
                }],
            }),
        )
        .unwrap();
        let automation = &created.value["automation"];
        assert_eq!(automation["triggerKind"], "app_event");
        assert_eq!(automation["triggerEvent"], "GITHUB_COMMIT_EVENT");
        let trigger = &automation["triggers"][0];
        assert_eq!(trigger["kind"], "app_event");
        assert_eq!(trigger["app"], "github");
        assert_eq!(trigger["event"], "GITHUB_COMMIT_EVENT");
        assert_eq!(trigger["triggerConfig"]["owner"], "acme");
        assert_eq!(trigger["account"], "Personal");
        assert_eq!(trigger["filter"], "action=opened");
        assert_eq!(trigger["notifyBot"], true);
        assert_eq!(automation["triggerLabel"], "App event: GITHUB_COMMIT_EVENT");

        let missing_app = action(
            &mut service,
            &ctx(&bot, &root, AccessMode::Auto, now, "bot-app-event-bad-1"),
            "automations.create",
            &json!({
                "name": "Bad",
                "prompt": "Nope",
                "project": project,
                "triggers": [{"kind": "app_event", "event": "GITHUB_COMMIT_EVENT"}],
            }),
        )
        .unwrap_err();
        assert!(missing_app.contains("need app"));
        let bad_config = action(
            &mut service,
            &ctx(&bot, &root, AccessMode::Auto, now, "bot-app-event-bad-2"),
            "automations.create",
            &json!({
                "name": "Bad",
                "prompt": "Nope",
                "project": project,
                "triggers": [{
                    "kind": "app_event",
                    "app": "github",
                    "event": "GITHUB_COMMIT_EVENT",
                    "triggerConfig": [1, 2]
                }],
            }),
        )
        .unwrap_err();
        assert!(bad_config.contains("JSON object"));
        let extra_on_time = action(
            &mut service,
            &ctx(&bot, &root, AccessMode::Auto, now, "bot-app-event-bad-3"),
            "automations.create",
            &json!({
                "name": "Bad",
                "prompt": "Nope",
                "project": project,
                "triggers": [{
                    "kind": "github",
                    "event": "issue_opened",
                    "app": "github"
                }],
            }),
        )
        .unwrap_err();
        assert!(extra_on_time.contains("Only app_event"), "{extra_on_time}");
        drop(dir);
    }
}
