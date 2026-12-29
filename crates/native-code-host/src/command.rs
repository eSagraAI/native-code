//! Commands a paired desktop sends to a session. Everything is checked here,
//! before it can touch stored state.
use crate::attachments::{self, Reference};
use native_code_core::{
    agent::{AccessMode, FallbackTarget},
    provider::Kind,
    transcript::Row,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    sync::LazyLock,
};

pub const MAX_TEXT: usize = 256_000;
const MAX_CONTEXT: usize = 512 * 1024;
const MAX_POST: usize = 1024 * 1024;
const MAX_MCP: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Intent {
    #[default]
    Default,
    Plan,
    Build,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Tools {
    pub browser: bool,
    pub computer: bool,
}

/// Who is talking when a Bot works on this machine. Its soul and memory stay
/// on the desktop; `context` is the copy this turn needs.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BotTurn {
    pub id: String,
    pub name: String,
    pub projects: Vec<String>,
    pub context: String,
    pub disabled_skills: Vec<String>,
    pub proactivity: native_code_core::bot::Proactivity,
    pub notes_per_turn: u32,
    pub unattended: bool,
    pub internal: bool,
    pub fallback: Option<FallbackTarget>,
}

#[derive(Clone, Debug, Default)]
pub struct Send {
    pub text: String,
    /// Asks the provider to compact its context instead of answering.
    pub compact: bool,
    /// What the provider reads instead of `text`, when the desktop prepared it.
    pub prepared: Option<String>,
    pub attachments: Vec<Reference>,
    pub intent: Intent,
    pub draft: Option<String>,
    pub plan: Option<String>,
    pub tools: Tools,
    pub bot: Option<BotTurn>,
    /// Desktop services this turn may reach through the paired connection.
    pub bridges: Vec<String>,
    /// MCP servers the desktop answers for, by name.
    pub mcp: Vec<String>,
}

#[derive(Clone, Debug)]
pub enum Reply {
    Answered {
        answers: HashMap<String, Vec<String>>,
        custom: HashMap<String, String>,
    },
    Skipped,
}

#[derive(Clone, Debug)]
pub struct Configuration {
    pub model: String,
    pub settings: BTreeMap<String, String>,
    pub access: AccessMode,
}

#[derive(Clone, Debug)]
pub enum Command {
    Create {
        project: String,
        worktree: Option<String>,
        harness: Kind,
        configuration: Configuration,
        bot: Option<String>,
        title: Option<String>,
    },
    Configure(Configuration),
    Send(Box<Send>),
    Draft {
        text: String,
        attachments: Vec<Reference>,
    },
    RemoveDraft(String),
    /// What the app itself writes in a Bot's chat, such as a report.
    Post(Vec<Row>),
    /// A card of a Bot's chat, added or brought up to date.
    Card(Row),
    Compact,
    Cancel {
        run: String,
    },
    Steer {
        run: String,
        text: String,
        prepared: Option<String>,
        attachments: Vec<Reference>,
    },
    Approve {
        run: String,
        request: i64,
        allow: bool,
    },
    Answer {
        run: String,
        request: i64,
        reply: Reply,
    },
}

pub struct Envelope {
    pub id: String,
    /// Empty only while creating a session.
    pub session: String,
    pub command: Command,
}

pub(crate) fn text<'a>(value: &'a Value, label: &str, max: usize) -> Result<&'a str, String> {
    value
        .as_str()
        .filter(|text| {
            !text.trim().is_empty() && text.encode_utf16().count() <= max && !text.contains('\0')
        })
        .ok_or_else(|| format!("Invalid {label}"))
}

fn owned(value: &Value, label: &str) -> Result<String, String> {
    text(value, label, 128).map(str::to_owned)
}

fn configuration(value: &Value) -> Result<Configuration, String> {
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[a-zA-Z][a-zA-Z0-9_]{0,63}$").unwrap());
    let mode = value["runtimeMode"].as_str().unwrap_or_default();
    let access = AccessMode::from_id(mode);
    if access.id() != mode {
        return Err("Invalid permission mode".into());
    }
    let settings: BTreeMap<String, String> = match &value["modelSettings"] {
        Value::Null => BTreeMap::new(),
        settings => {
            serde_json::from_value(settings.clone()).map_err(|_| "Invalid model settings")?
        }
    };
    if settings.len() > 20
        || settings
            .iter()
            .any(|(key, value)| !KEY.is_match(key) || value.len() > 128 || value.contains('\0'))
    {
        return Err("Invalid model settings".into());
    }
    Ok(Configuration {
        model: text(&value["model"], "model", 200)?.to_owned(),
        settings,
        access,
    })
}

fn prompt(value: &Value, attachments: &[Reference], optional: bool) -> Result<String, String> {
    value["text"]
        .as_str()
        .filter(|text| text.encode_utf16().count() <= MAX_TEXT && !text.contains('\0'))
        .filter(|text| optional || !attachments.is_empty() || !text.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "Invalid prompt".into())
}

fn prepared(value: &Value) -> Result<Option<String>, String> {
    match &value["prepared"] {
        Value::Null => Ok(None),
        value => value
            .as_str()
            .filter(|text| text.len() <= 4 * MAX_TEXT && !text.contains('\0'))
            .map(|text| Some(text.to_owned()))
            .ok_or_else(|| "Invalid prompt".into()),
    }
}

pub fn bot_id(value: &Value) -> Result<String, String> {
    value
        .as_str()
        .filter(|id| {
            (1..=64).contains(&id.len())
                && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        .map(str::to_owned)
        .ok_or_else(|| "Invalid Bot".into())
}

fn bot(value: &Value) -> Result<Option<BotTurn>, String> {
    if value.is_null() {
        return Ok(None);
    }
    bot_id(&value["id"])?;
    let bot: BotTurn =
        serde_json::from_value(value.clone()).map_err(|_| "Invalid Bot turn".to_owned())?;
    if bot.name.len() > 400
        || bot.context.len() > MAX_CONTEXT
        || bot.projects.len() > 200
        || bot.disabled_skills.len() > 2_000
    {
        return Err("Invalid Bot turn".into());
    }
    Ok(Some(bot))
}

fn send(value: &Value) -> Result<Send, String> {
    let attachments = attachments::references(&value["attachments"])?;
    let intent = match value["intent"].as_str() {
        None if value["intent"].is_null() => Intent::Default,
        Some("default") => Intent::Default,
        Some("plan") => Intent::Plan,
        Some("build") => Intent::Build,
        _ => return Err("Invalid turn intent".into()),
    };
    let optional = |key: &str, label: &str| -> Result<Option<String>, String> {
        match &value[key] {
            Value::Null => Ok(None),
            value => owned(value, label).map(Some),
        }
    };
    let draft = optional("draftBlockId", "draft block ID")?;
    let plan = optional("planBlockId", "plan block ID")?;
    if plan.is_some() && intent != Intent::Build {
        return Err("Invalid plan build".into());
    }
    let bridges: Vec<String> = match &value["bridges"] {
        Value::Null => Vec::new(),
        bridges => serde_json::from_value(bridges.clone()).map_err(|_| "Invalid bridges")?,
    };
    let mcp: Vec<String> = match &value["mcp"] {
        Value::Null => Vec::new(),
        names => serde_json::from_value(names.clone()).map_err(|_| "Invalid MCP servers")?,
    };
    if mcp.len() > MAX_MCP
        || mcp
            .iter()
            .any(|name| name.is_empty() || name.len() > 200 || name.chars().any(char::is_control))
    {
        return Err("Invalid MCP servers".into());
    }
    Ok(Send {
        text: prompt(value, &attachments, draft.is_some())?,
        compact: false,
        prepared: prepared(value)?,
        attachments,
        intent,
        draft,
        plan,
        tools: serde_json::from_value(value["tools"].clone()).unwrap_or_default(),
        bot: bot(&value["bot"])?,
        bridges,
        mcp,
    })
}

fn post(value: &Value) -> Result<Vec<Row>, String> {
    let rows: Vec<Row> =
        serde_json::from_value(value.clone()).map_err(|_| "Invalid message".to_owned())?;
    let known = |row: &Row| matches!(row.role.as_str(), "assistant" | "bot-system");
    if rows.is_empty()
        || !rows.iter().all(known)
        || rows.iter().map(|row| row.text.len()).sum::<usize>() > MAX_POST
    {
        return Err("Invalid message".into());
    }
    Ok(rows)
}

fn card(value: &Value) -> Result<Row, String> {
    let card = value
        .as_object()
        .filter(|_| value.to_string().len() <= MAX_POST)
        .ok_or("Invalid card")?;
    text(card.get("id").unwrap_or(&Value::Null), "card", 128)?;
    Ok(Row {
        role: "bot-card".into(),
        text: value.to_string(),
        first: true,
        sent_at: None,
    })
}

fn reply(value: &Value) -> Result<Reply, String> {
    #[derive(Deserialize)]
    struct Answers {
        answers: HashMap<String, Vec<String>>,
        custom: Option<HashMap<String, String>>,
    }
    match value["kind"].as_str() {
        Some("skipped") => Ok(Reply::Skipped),
        Some("answered") => {
            let parsed: Answers =
                serde_json::from_value(value.clone()).map_err(|_| "Invalid question answers")?;
            let custom = parsed.custom.unwrap_or_default();
            if parsed.answers.len() > 50
                || parsed
                    .answers
                    .iter()
                    .any(|(key, values)| key.len() > 200 || values.len() > 50)
                || parsed
                    .answers
                    .values()
                    .flatten()
                    .chain(custom.values())
                    .any(|answer| answer.chars().count() > 10_000)
            {
                return Err("Invalid question answers".into());
            }
            Ok(Reply::Answered {
                answers: parsed.answers,
                custom,
            })
        }
        _ => Err("Invalid question answers".into()),
    }
}

pub fn parse(value: &Value) -> Result<Envelope, String> {
    if !value.is_object() {
        return Err("Invalid command".into());
    }
    let id = owned(&value["commandId"], "command ID")?;
    let kind = value["type"].as_str().unwrap_or_default();
    if kind == "create" {
        return Ok(Envelope {
            id,
            session: String::new(),
            command: Command::Create {
                project: owned(&value["projectId"], "project ID")?,
                worktree: match &value["worktreeCwd"] {
                    Value::Null => None,
                    cwd => Some(text(cwd, "working copy", 4096)?.to_owned()),
                },
                harness: value["harness"]
                    .as_str()
                    .and_then(Kind::parse)
                    .ok_or("Invalid provider")?,
                configuration: configuration(value)?,
                bot: match &value["botId"] {
                    Value::Null => None,
                    bot => Some(bot_id(bot)?),
                },
                title: match &value["title"] {
                    Value::Null => None,
                    title => Some(text(title, "session title", 200)?.trim().to_owned()),
                },
            },
        });
    }
    let session = owned(&value["sessionId"], "session ID")?;
    let run = || owned(&value["runId"], "run ID");
    let request = || {
        value["requestId"]
            .as_i64()
            .filter(|id| *id >= 0)
            .ok_or_else(|| "Invalid request ID".to_owned())
    };
    let command = match kind {
        "configure" => Command::Configure(configuration(value)?),
        "send" => Command::Send(Box::new(send(value)?)),
        "draft" => {
            let attachments = attachments::references(&value["attachments"])?;
            Command::Draft {
                text: prompt(value, &attachments, false)?,
                attachments,
            }
        }
        "removeDraft" => Command::RemoveDraft(owned(&value["draftBlockId"], "draft block ID")?),
        "post" => Command::Post(post(&value["rows"])?),
        "card" => Command::Card(card(&value["card"])?),
        "compact" => Command::Compact,
        "cancel" => Command::Cancel { run: run()? },
        "steer" => {
            let attachments = attachments::references(&value["attachments"])?;
            Command::Steer {
                run: run()?,
                text: prompt(value, &attachments, false)?,
                prepared: prepared(value)?,
                attachments,
            }
        }
        "approve" => Command::Approve {
            run: run()?,
            request: request()?,
            allow: match value["decision"].as_str() {
                Some("allow") => true,
                Some("deny") => false,
                _ => return Err("Invalid decision".into()),
            },
        },
        "answer" => Command::Answer {
            run: run()?,
            request: request()?,
            reply: reply(&value["reply"])?,
        },
        _ => return Err("Unsupported command".into()),
    };
    Ok(Envelope {
        id,
        session,
        command,
    })
}
