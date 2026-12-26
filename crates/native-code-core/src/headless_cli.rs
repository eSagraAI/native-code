//! Headless convenience CLI over the running app's external grant server.
//!
//! Commands compose the same `external_bridge` actions (`sessions.*`,
//! `events.wait`, `bots.*`, `automations.*`) that `native-code mcp serve`
//! already exposes. They never read the database directly or open a listener:
//! the grant file remains the only capability, the token is never printed, and
//! the same loopback request/response protocol is used.

use crate::external_bridge::Client;
use serde_json::{json, Map, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const EXIT_OK: i32 = 0;
pub const EXIT_ERROR: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_TIMEOUT: i32 = 3;
/// The app is closed, has no grant file, or refuses the loopback connection.
pub const EXIT_UNAVAILABLE: i32 = 4;

const DEFAULT_TIMEOUT_SECONDS: u64 = 600;
const MAX_TIMEOUT_SECONDS: f64 = 31_536_000.0;
const POLL_INTERVAL: Duration = Duration::from_millis(500);
const EVENTS_WAIT_CAP_MS: u64 = 50_000;

pub const HELP: &str = "\
Native Code headless CLI (drives the running app through its grant file)
Usage:
  native-code run <prompt> [--project PATH] [--harness ID] [--model NAME] [--effort LEVEL]
      [--title TEXT] [--workspace current|worktree] [--draft] [--wait] [--timeout SECONDS] [--json] [--grant PATH]
  native-code run <prompt> --bot <id|name> [--mode auto|steer|queue] [--wait] [--timeout SECONDS] [--json] [--grant PATH]
  native-code send <session> <prompt> [--mode auto|steer|queue] [--json] [--grant PATH]
  native-code wait <session> [--timeout SECONDS] [--json] [--grant PATH]
  native-code status [--project PATH] [--all] [--json] [--grant PATH]
  native-code stop <session> [--json] [--grant PATH]
  native-code export <session> [dir] [--format md|json|both] [--json] [--grant PATH]
  native-code automations run <id> [--wait] [--timeout SECONDS] [--json] [--grant PATH]
  native-code thread-notes list <session> [--json] [--grant PATH]
  native-code thread-notes add <session> <text> [--json] [--grant PATH]
  native-code thread-notes update <session> <note-id> <text> [--json] [--grant PATH]
  native-code thread-notes delete <session> <note-id> [--json] [--grant PATH]
  native-code inbox list [--kind approval|question|choice|secret] [--bot ID] [--session ID] [--limit N] [--json] [--grant PATH]
  native-code inbox allow|deny|dismiss <item-id> [--json] [--grant PATH]
  native-code inbox choose <item-id> <reply> [--json] [--grant PATH]
  native-code inbox answer <item-id> <text> | --answers JSON [--json] [--grant PATH]

The app must be open; its grant file (external-access.json next to the database)
is discovered automatically, or pass --grant PATH / set NATIVE_CODE_MCP_GRANT.
`--timeout 0` waits without a limit; the default is 600 seconds.
Exit codes: 0 success, 1 error, 2 usage, 3 timeout, 4 app unavailable.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    Usage(String),
    Unavailable(String),
    Error { message: String, details: Value },
    Timeout { message: String, details: Value },
}

impl Failure {
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Usage(_) => EXIT_USAGE,
            Self::Unavailable(_) => EXIT_UNAVAILABLE,
            Self::Error { .. } => EXIT_ERROR,
            Self::Timeout { .. } => EXIT_TIMEOUT,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Usage(message)
            | Self::Unavailable(message)
            | Self::Error { message, .. }
            | Self::Timeout { message, .. } => message,
        }
    }
}

/// One authenticated request to the running app. Tests substitute a mock.
pub trait Access {
    fn call(&self, action: &str, input: Value) -> Result<Value, String>;
}

struct ClientAccess {
    client: Client,
}

impl Access for ClientAccess {
    fn call(&self, action: &str, input: Value) -> Result<Value, String> {
        self.client.call(action, input, &crate::bot::new_id())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunOptions {
    pub prompt: String,
    pub bot: Option<String>,
    pub mode: Option<String>,
    pub project: Option<String>,
    pub harness: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub title: Option<String>,
    pub workspace: Option<String>,
    pub draft: bool,
    pub wait: bool,
    pub timeout: Option<Duration>,
    pub json: bool,
    pub grant: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SendOptions {
    pub session: String,
    pub prompt: String,
    pub mode: Option<String>,
    pub json: bool,
    pub grant: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WaitOptions {
    pub session: String,
    pub timeout: Option<Duration>,
    pub json: bool,
    pub grant: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatusOptions {
    pub project: Option<String>,
    pub all: bool,
    pub json: bool,
    pub grant: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StopOptions {
    pub session: String,
    pub json: bool,
    pub grant: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Markdown,
    Json,
    Both,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExportOptions {
    pub session: String,
    pub dir: Option<PathBuf>,
    pub format: ExportFormat,
    pub json: bool,
    pub grant: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutomationsRunOptions {
    pub id: String,
    pub wait: bool,
    pub timeout: Option<Duration>,
    pub json: bool,
    pub grant: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadNotesOp {
    List,
    Add,
    Update,
    Delete,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThreadNotesOptions {
    pub op: ThreadNotesOp,
    pub session: String,
    pub id: Option<String>,
    pub text: Option<String>,
    pub json: bool,
    pub grant: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InboxOptions {
    /// `inbox.list` or `inbox.resolve`.
    pub action: &'static str,
    pub input: Value,
    pub json: bool,
    pub grant: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Run(RunOptions),
    Send(SendOptions),
    Wait(WaitOptions),
    Status(StatusOptions),
    Stop(StopOptions),
    Export(ExportOptions),
    AutomationsRun(AutomationsRunOptions),
    ThreadNotes(ThreadNotesOptions),
    Inbox(InboxOptions),
    Help(String),
}

impl Command {
    fn json(&self) -> bool {
        match self {
            Self::Run(options) => options.json,
            Self::Send(options) => options.json,
            Self::Wait(options) => options.json,
            Self::Status(options) => options.json,
            Self::Stop(options) => options.json,
            Self::Export(options) => options.json,
            Self::AutomationsRun(options) => options.json,
            Self::ThreadNotes(options) => options.json,
            Self::Inbox(options) => options.json,
            Self::Help(_) => false,
        }
    }

    fn grant(&self) -> Option<&Path> {
        match self {
            Self::Run(options) => options.grant.as_deref(),
            Self::Send(options) => options.grant.as_deref(),
            Self::Wait(options) => options.grant.as_deref(),
            Self::Status(options) => options.grant.as_deref(),
            Self::Stop(options) => options.grant.as_deref(),
            Self::Export(options) => options.grant.as_deref(),
            Self::AutomationsRun(options) => options.grant.as_deref(),
            Self::ThreadNotes(options) => options.grant.as_deref(),
            Self::Inbox(options) => options.grant.as_deref(),
            Self::Help(_) => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Timing {
    poll_interval: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            poll_interval: POLL_INTERVAL,
        }
    }
}

fn usage(message: impl Into<String>) -> Failure {
    Failure::Usage(message.into())
}

fn default_timeout() -> Option<Duration> {
    Some(Duration::from_secs(DEFAULT_TIMEOUT_SECONDS))
}

fn no_value(flag: &str, inline: Option<&str>) -> Result<(), Failure> {
    if inline.is_some() {
        Err(usage(format!("{flag} does not take a value")))
    } else {
        Ok(())
    }
}

fn flag_value(
    flag: &str,
    inline: Option<&str>,
    iter: &mut std::slice::Iter<'_, String>,
) -> Result<String, Failure> {
    match inline {
        Some(value) => Ok(value.to_owned()),
        None => iter
            .next()
            .cloned()
            .ok_or_else(|| usage(format!("{flag} needs a value"))),
    }
}

fn split_long(raw: &str) -> (String, Option<&str>) {
    let body = raw.trim_start_matches("--");
    match body.split_once('=') {
        Some((name, value)) => (format!("--{name}"), Some(value)),
        None => (format!("--{body}"), None),
    }
}

fn parse_seconds(flag: &str, value: &str) -> Result<Option<Duration>, Failure> {
    let seconds: f64 = value
        .parse()
        .map_err(|_| usage(format!("{flag} needs a number of seconds")))?;
    if !seconds.is_finite() || seconds < 0.0 || seconds > MAX_TIMEOUT_SECONDS {
        return Err(usage(format!(
            "{flag} must be from 0 to {MAX_TIMEOUT_SECONDS} seconds"
        )));
    }
    if seconds == 0.0 {
        return Ok(None);
    }
    Duration::try_from_secs_f64(seconds)
        .map(Some)
        .map_err(|_| usage(format!("{flag} is too large")))
}

fn duration_label(duration: Duration) -> String {
    format!("{}", duration.as_secs_f64())
}

fn session_value(raw: &str) -> Value {
    match raw.parse::<i64>() {
        Ok(id) => json!(id),
        Err(_) => json!(raw),
    }
}

fn id_label(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        other => other.to_string(),
    }
}

#[derive(Default)]
struct Positionals {
    items: Vec<String>,
}

impl Positionals {
    fn single(mut self, what: &str) -> Result<String, Failure> {
        if self.items.len() > 1 {
            return Err(usage(format!("{what} takes a single argument")));
        }
        self.items
            .pop()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| usage(format!("{what} is required")))
    }
    fn pair(self, first: &str, second: &str) -> Result<(String, String), Failure> {
        if self.items.len() != 2 {
            return Err(usage(format!("{first} and {second} are required")));
        }
        let mut items = self.items;
        let second_value = items.pop().unwrap_or_default();
        let first_value = items.pop().unwrap_or_default();
        if first_value.trim().is_empty() || second_value.trim().is_empty() {
            return Err(usage(format!("{first} and {second} cannot be empty")));
        }
        Ok((first_value, second_value))
    }
}

fn parse_mode_flag(value: String) -> Result<String, Failure> {
    if matches!(value.as_str(), "auto" | "steer" | "queue") {
        Ok(value)
    } else {
        Err(usage("--mode must be auto, steer or queue"))
    }
}

fn parse_run(args: &[String]) -> Result<Command, Failure> {
    let mut bot = None;
    let mut mode = None;
    let mut project = None;
    let mut harness = None;
    let mut model = None;
    let mut effort = None;
    let mut title = None;
    let mut workspace = None;
    let mut draft = false;
    let mut wait = false;
    let mut timeout = default_timeout();
    let mut json = false;
    let mut grant = None;
    let mut positionals = Positionals::default();
    let mut end_options = false;
    let mut iter = args.iter();
    while let Some(raw) = iter.next() {
        let raw = raw.as_str();
        if end_options {
            positionals.items.push(raw.to_owned());
            continue;
        }
        if raw == "--" {
            end_options = true;
            continue;
        }
        if raw == "-h" {
            return Ok(Command::Help(HELP.to_owned()));
        }
        if raw.starts_with("--") {
            let (flag, inline) = split_long(raw);
            match flag.as_str() {
                "--help" => return Ok(Command::Help(HELP.to_owned())),
                "--bot" => bot = Some(flag_value(&flag, inline, &mut iter)?),
                "--mode" => {
                    mode = Some(parse_mode_flag(flag_value(&flag, inline, &mut iter)?)?);
                }
                "--project" => project = Some(flag_value(&flag, inline, &mut iter)?),
                "--harness" => harness = Some(flag_value(&flag, inline, &mut iter)?),
                "--model" => model = Some(flag_value(&flag, inline, &mut iter)?),
                "--effort" => effort = Some(flag_value(&flag, inline, &mut iter)?),
                "--title" => title = Some(flag_value(&flag, inline, &mut iter)?),
                "--workspace" => {
                    let value = flag_value(&flag, inline, &mut iter)?;
                    if !matches!(value.as_str(), "current" | "worktree") {
                        return Err(usage("--workspace must be current or worktree"));
                    }
                    workspace = Some(value);
                }
                "--draft" => {
                    no_value(&flag, inline)?;
                    draft = true;
                }
                "--wait" => {
                    no_value(&flag, inline)?;
                    wait = true;
                }
                "--json" => {
                    no_value(&flag, inline)?;
                    json = true;
                }
                "--grant" => grant = Some(PathBuf::from(flag_value(&flag, inline, &mut iter)?)),
                "--timeout" => {
                    timeout = parse_seconds(&flag, &flag_value(&flag, inline, &mut iter)?)?;
                }
                _ => return Err(usage(format!("Unknown option: {flag}"))),
            }
        } else if raw.starts_with('-') && raw.len() > 1 {
            return Err(usage(format!("Unknown option: {raw}")));
        } else {
            positionals.items.push(raw.to_owned());
        }
    }
    let prompt = positionals.single("run prompt")?;
    Ok(Command::Run(RunOptions {
        prompt,
        bot,
        mode,
        project,
        harness,
        model,
        effort,
        title,
        workspace,
        draft,
        wait,
        timeout,
        json,
        grant,
    }))
}

fn parse_send(args: &[String]) -> Result<Command, Failure> {
    let mut mode = None;
    let mut json = false;
    let mut grant = None;
    let mut positionals = Positionals::default();
    let mut end_options = false;
    let mut iter = args.iter();
    while let Some(raw) = iter.next() {
        let raw = raw.as_str();
        if end_options {
            positionals.items.push(raw.to_owned());
            continue;
        }
        if raw == "--" {
            end_options = true;
            continue;
        }
        if raw == "-h" {
            return Ok(Command::Help(HELP.to_owned()));
        }
        if raw.starts_with("--") {
            let (flag, inline) = split_long(raw);
            match flag.as_str() {
                "--help" => return Ok(Command::Help(HELP.to_owned())),
                "--mode" => {
                    mode = Some(parse_mode_flag(flag_value(&flag, inline, &mut iter)?)?);
                }
                "--json" => {
                    no_value(&flag, inline)?;
                    json = true;
                }
                "--grant" => grant = Some(PathBuf::from(flag_value(&flag, inline, &mut iter)?)),
                _ => return Err(usage(format!("Unknown option: {flag}"))),
            }
        } else if raw.starts_with('-') && raw.len() > 1 {
            return Err(usage(format!("Unknown option: {raw}")));
        } else {
            positionals.items.push(raw.to_owned());
        }
    }
    let (session, prompt) = positionals.pair("send session", "send prompt")?;
    Ok(Command::Send(SendOptions {
        session,
        prompt,
        mode,
        json,
        grant,
    }))
}

fn parse_wait(args: &[String]) -> Result<Command, Failure> {
    let mut timeout = default_timeout();
    let mut json = false;
    let mut grant = None;
    let mut positionals = Positionals::default();
    let mut end_options = false;
    let mut iter = args.iter();
    while let Some(raw) = iter.next() {
        let raw = raw.as_str();
        if end_options {
            positionals.items.push(raw.to_owned());
            continue;
        }
        if raw == "--" {
            end_options = true;
            continue;
        }
        if raw == "-h" {
            return Ok(Command::Help(HELP.to_owned()));
        }
        if raw.starts_with("--") {
            let (flag, inline) = split_long(raw);
            match flag.as_str() {
                "--help" => return Ok(Command::Help(HELP.to_owned())),
                "--json" => {
                    no_value(&flag, inline)?;
                    json = true;
                }
                "--grant" => grant = Some(PathBuf::from(flag_value(&flag, inline, &mut iter)?)),
                "--timeout" => {
                    timeout = parse_seconds(&flag, &flag_value(&flag, inline, &mut iter)?)?;
                }
                _ => return Err(usage(format!("Unknown option: {flag}"))),
            }
        } else if raw.starts_with('-') && raw.len() > 1 {
            return Err(usage(format!("Unknown option: {raw}")));
        } else {
            positionals.items.push(raw.to_owned());
        }
    }
    Ok(Command::Wait(WaitOptions {
        session: positionals.single("wait session")?,
        timeout,
        json,
        grant,
    }))
}

fn parse_status(args: &[String]) -> Result<Command, Failure> {
    let mut project = None;
    let mut all = false;
    let mut json = false;
    let mut grant = None;
    let mut iter = args.iter();
    while let Some(raw) = iter.next() {
        let raw = raw.as_str();
        if raw == "-h" {
            return Ok(Command::Help(HELP.to_owned()));
        }
        if raw.starts_with("--") {
            let (flag, inline) = split_long(raw);
            match flag.as_str() {
                "--help" => return Ok(Command::Help(HELP.to_owned())),
                "--project" => project = Some(flag_value(&flag, inline, &mut iter)?),
                "--all" => {
                    no_value(&flag, inline)?;
                    all = true;
                }
                "--json" => {
                    no_value(&flag, inline)?;
                    json = true;
                }
                "--grant" => grant = Some(PathBuf::from(flag_value(&flag, inline, &mut iter)?)),
                _ => return Err(usage(format!("Unknown option: {flag}"))),
            }
        } else if raw.starts_with('-') && raw.len() > 1 {
            return Err(usage(format!("Unknown option: {raw}")));
        } else {
            return Err(usage(format!("status takes no argument: {raw}")));
        }
    }
    Ok(Command::Status(StatusOptions {
        project,
        all,
        json,
        grant,
    }))
}

fn parse_stop(args: &[String]) -> Result<Command, Failure> {
    let mut json = false;
    let mut grant = None;
    let mut positionals = Positionals::default();
    let mut end_options = false;
    let mut iter = args.iter();
    while let Some(raw) = iter.next() {
        let raw = raw.as_str();
        if end_options {
            positionals.items.push(raw.to_owned());
            continue;
        }
        if raw == "--" {
            end_options = true;
            continue;
        }
        if raw == "-h" {
            return Ok(Command::Help(HELP.to_owned()));
        }
        if raw.starts_with("--") {
            let (flag, inline) = split_long(raw);
            match flag.as_str() {
                "--help" => return Ok(Command::Help(HELP.to_owned())),
                "--json" => {
                    no_value(&flag, inline)?;
                    json = true;
                }
                "--grant" => grant = Some(PathBuf::from(flag_value(&flag, inline, &mut iter)?)),
                _ => return Err(usage(format!("Unknown option: {flag}"))),
            }
        } else if raw.starts_with('-') && raw.len() > 1 {
            return Err(usage(format!("Unknown option: {raw}")));
        } else {
            positionals.items.push(raw.to_owned());
        }
    }
    Ok(Command::Stop(StopOptions {
        session: positionals.single("stop session")?,
        json,
        grant,
    }))
}

fn parse_export_format(value: &str) -> Result<ExportFormat, Failure> {
    match value.to_ascii_lowercase().as_str() {
        "md" | "markdown" => Ok(ExportFormat::Markdown),
        "json" => Ok(ExportFormat::Json),
        "both" => Ok(ExportFormat::Both),
        _ => Err(usage("--format must be md, json or both")),
    }
}

fn parse_export(args: &[String]) -> Result<Command, Failure> {
    let mut dir: Option<PathBuf> = None;
    let mut format = ExportFormat::Both;
    let mut json = false;
    let mut grant = None;
    let mut positionals: Vec<String> = Vec::new();
    let mut end_options = false;
    let mut iter = args.iter();
    while let Some(raw) = iter.next() {
        let raw = raw.as_str();
        if end_options {
            positionals.push(raw.to_owned());
            continue;
        }
        if raw == "--" {
            end_options = true;
            continue;
        }
        if raw == "-h" {
            return Ok(Command::Help(HELP.to_owned()));
        }
        if raw.starts_with("--") {
            let (flag, inline) = split_long(raw);
            match flag.as_str() {
                "--help" => return Ok(Command::Help(HELP.to_owned())),
                "--format" => {
                    format = parse_export_format(&flag_value(&flag, inline, &mut iter)?)?;
                }
                "--json" => {
                    no_value(&flag, inline)?;
                    json = true;
                }
                "--grant" => grant = Some(PathBuf::from(flag_value(&flag, inline, &mut iter)?)),
                _ => return Err(usage(format!("Unknown option: {flag}"))),
            }
        } else if raw.starts_with('-') && raw.len() > 1 {
            return Err(usage(format!("Unknown option: {raw}")));
        } else {
            positionals.push(raw.to_owned());
        }
    }
    if positionals.len() > 2 {
        return Err(usage("export takes <session> and an optional directory"));
    }
    let mut positionals = positionals.into_iter();
    let session = positionals
        .next()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| usage("export session is required"))?;
    if let Some(value) = positionals.next() {
        if value.trim().is_empty() {
            return Err(usage("export directory cannot be empty"));
        }
        dir = Some(PathBuf::from(value));
    }
    Ok(Command::Export(ExportOptions {
        session,
        dir,
        format,
        json,
        grant,
    }))
}

fn parse_automations(args: &[String]) -> Result<Command, Failure> {
    let Some(first) = args.first() else {
        return Ok(Command::Help(HELP.to_owned()));
    };
    if matches!(first.as_str(), "help" | "--help" | "-h") {
        return Ok(Command::Help(HELP.to_owned()));
    }
    if first != "run" {
        return Err(usage(format!(
            "Unknown automations subcommand: {first} (expected run)"
        )));
    }
    let mut id: Option<String> = None;
    let mut wait = false;
    let mut timeout = default_timeout();
    let mut json = false;
    let mut grant = None;
    let mut end_options = false;
    let mut iter = args[1..].iter();
    while let Some(raw) = iter.next() {
        let raw = raw.as_str();
        if end_options {
            if id.is_some() {
                return Err(usage("automations run takes a single automation id"));
            }
            id = Some(raw.to_owned());
            continue;
        }
        if raw == "--" {
            end_options = true;
            continue;
        }
        if raw == "-h" {
            return Ok(Command::Help(HELP.to_owned()));
        }
        if raw.starts_with("--") {
            let (flag, inline) = split_long(raw);
            match flag.as_str() {
                "--help" => return Ok(Command::Help(HELP.to_owned())),
                "--wait" => {
                    no_value(&flag, inline)?;
                    wait = true;
                }
                "--json" => {
                    no_value(&flag, inline)?;
                    json = true;
                }
                "--grant" => grant = Some(PathBuf::from(flag_value(&flag, inline, &mut iter)?)),
                "--timeout" => {
                    timeout = parse_seconds(&flag, &flag_value(&flag, inline, &mut iter)?)?;
                }
                _ => return Err(usage(format!("Unknown option: {flag}"))),
            }
        } else if raw.starts_with('-') && raw.len() > 1 {
            return Err(usage(format!("Unknown option: {raw}")));
        } else if id.is_none() {
            id = Some(raw.to_owned());
        } else {
            return Err(usage("automations run takes a single automation id"));
        }
    }
    let id = id
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| usage("automations run needs an automation id"))?;
    Ok(Command::AutomationsRun(AutomationsRunOptions {
        id,
        wait,
        timeout,
        json,
        grant,
    }))
}

pub fn parse_command(command: &str, args: &[String]) -> Result<Command, Failure> {
    match command {
        "run" => parse_run(args),
        "send" => parse_send(args),
        "wait" => parse_wait(args),
        "status" => parse_status(args),
        "stop" => parse_stop(args),
        "export" => parse_export(args),
        "automations" => parse_automations(args),
        "thread-notes" => parse_thread_notes(args),
        "inbox" => parse_inbox(args),
        _ => Err(usage(format!("Unknown headless command: {command}"))),
    }
}

fn parse_inbox(args: &[String]) -> Result<Command, Failure> {
    let mut input = Map::new();
    let mut json = false;
    let mut grant = None;
    let mut positionals = Vec::new();
    let mut end_options = false;
    let mut iter = args.iter();
    while let Some(raw) = iter.next() {
        if end_options || !raw.starts_with('-') || raw.len() == 1 {
            positionals.push(raw.clone());
            continue;
        }
        if raw == "--" {
            end_options = true;
            continue;
        }
        if matches!(raw.as_str(), "--help" | "-h") {
            return Ok(Command::Help(HELP.to_owned()));
        }
        let (flag, inline) = split_long(raw);
        match flag.as_str() {
            "--json" => {
                no_value(&flag, inline)?;
                json = true;
            }
            "--grant" => grant = Some(PathBuf::from(flag_value(&flag, inline, &mut iter)?)),
            "--kind" => {
                input.insert("kind".into(), json!(flag_value(&flag, inline, &mut iter)?));
            }
            "--bot" => {
                input.insert("botId".into(), json!(flag_value(&flag, inline, &mut iter)?));
            }
            "--session" => {
                let value = flag_value(&flag, inline, &mut iter)?;
                input.insert("sessionId".into(), session_value(&value));
            }
            "--limit" => {
                let value: u64 = flag_value(&flag, inline, &mut iter)?
                    .parse()
                    .map_err(|_| usage("--limit needs a number"))?;
                input.insert("limit".into(), json!(value));
            }
            "--answers" => {
                let value = flag_value(&flag, inline, &mut iter)?;
                let answers: Value = serde_json::from_str(&value)
                    .map_err(|e| usage(format!("--answers needs JSON: {e}")))?;
                input.insert("answers".into(), answers);
            }
            _ => return Err(usage(format!("Unknown option: {raw}"))),
        }
    }
    let mut positionals = positionals.into_iter();
    let verb = positionals
        .next()
        .ok_or_else(|| usage("inbox needs list, allow, deny, dismiss, choose or answer"))?;
    let action = if verb == "list" {
        if positionals.next().is_some() {
            return Err(usage("inbox list takes only options"));
        }
        if input.contains_key("answers") {
            return Err(usage("--answers belongs to inbox answer"));
        }
        "inbox.list"
    } else {
        if !matches!(
            verb.as_str(),
            "allow" | "deny" | "dismiss" | "choose" | "answer"
        ) {
            return Err(usage(format!(
                "Unknown inbox action: {verb} (expected list, allow, deny, dismiss, choose or answer)"
            )));
        }
        if ["kind", "botId", "sessionId", "limit"]
            .iter()
            .any(|key| input.contains_key(*key))
        {
            return Err(usage("Filters belong to inbox list"));
        }
        let id = positionals
            .next()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| usage(format!("inbox {verb} needs an item id from inbox list")))?;
        let rest: Vec<String> = positionals.collect();
        let rest = (!rest.is_empty()).then(|| rest.join(" "));
        let flagged = input.contains_key("answers");
        match (verb.as_str(), rest) {
            ("choose", Some(text)) if !flagged => {
                input.insert("option".into(), json!(text));
            }
            ("choose", _) => return Err(usage("inbox choose needs the reply to send")),
            ("answer", Some(text)) if !flagged => {
                input.insert("answers".into(), json!(text));
            }
            ("answer", None) if flagged => {}
            ("answer", _) => return Err(usage("inbox answer needs text or --answers, not both")),
            (_, None) if !flagged => {}
            _ => return Err(usage(format!("inbox {verb} takes only the item id"))),
        }
        input.insert("id".into(), json!(id));
        input.insert("action".into(), json!(verb));
        "inbox.resolve"
    };
    Ok(Command::Inbox(InboxOptions {
        action,
        input: Value::Object(input),
        json,
        grant,
    }))
}

fn execute_inbox(options: &InboxOptions, access: &dyn Access) -> Result<(Value, String), Failure> {
    let value = call(access, options.action, options.input.clone())?;
    let text = if options.action == "inbox.resolve" {
        format!(
            "Resolved {} ({})",
            value["id"].as_str().unwrap_or_default(),
            value["action"].as_str().unwrap_or_default()
        )
    } else {
        inbox_text(&value)
    };
    Ok((value, text))
}

fn inbox_text(value: &Value) -> String {
    let items = value["items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if items.is_empty() {
        return "Nothing needs you.".to_owned();
    }
    let mut lines = Vec::new();
    for item in items {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let actions: Vec<&str> = item["actions"]
            .as_array()
            .map(|actions| actions.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        lines.push(format!(
            "{}  [{}] {} ({}, {})",
            text(&item["id"]),
            text(&item["kind"]),
            text(&item["title"]),
            text(&item["group"]["label"]),
            text(&item["age"]),
        ));
        let summary = text(&item["summary"]);
        if !summary.is_empty() {
            lines.push(format!("    {summary}"));
        }
        if !actions.is_empty() {
            lines.push(format!("    actions: {}", actions.join(", ")));
        }
    }
    let total = value["total"].as_u64().unwrap_or(items.len() as u64);
    if total > items.len() as u64 {
        lines.push(format!("{} more not shown", total - items.len() as u64));
    }
    lines.join("\n")
}

fn parse_thread_notes(args: &[String]) -> Result<Command, Failure> {
    let mut op = None;
    let mut session = None;
    let mut id = None;
    let mut text = None;
    let mut json = false;
    let mut grant = None;
    let mut positionals = Vec::new();
    let mut iter = args.iter();
    while let Some(raw) = iter.next() {
        if matches!(raw.as_str(), "--help" | "-h") {
            return Ok(Command::Help(HELP.to_owned()));
        }
        if raw.starts_with("--") {
            let (flag, inline) = split_long(raw);
            match flag.as_str() {
                "--json" => {
                    no_value(&flag, inline)?;
                    json = true;
                }
                "--grant" => {
                    grant = Some(PathBuf::from(flag_value(&flag, inline, &mut iter)?));
                }
                "--session" => {
                    session = Some(flag_value(&flag, inline, &mut iter)?);
                }
                "--id" => {
                    id = Some(flag_value(&flag, inline, &mut iter)?);
                }
                "--text" => {
                    text = Some(flag_value(&flag, inline, &mut iter)?);
                }
                _ => return Err(usage(format!("Unknown option: {raw}"))),
            }
        } else if op.is_none() {
            op = Some(match raw.as_str() {
                "list" => ThreadNotesOp::List,
                "add" => ThreadNotesOp::Add,
                "update" => ThreadNotesOp::Update,
                "delete" => ThreadNotesOp::Delete,
                other => {
                    return Err(usage(format!(
                        "Unknown thread-notes action: {other} (expected list, add, update or delete)"
                    )));
                }
            });
        } else if raw.starts_with('-') && raw.len() > 1 {
            return Err(usage(format!("Unknown option: {raw}")));
        } else {
            positionals.push(raw.clone());
        }
    }
    let op = op.ok_or_else(|| usage("thread-notes needs list, add, update or delete"))?;
    let mut positionals = positionals.into_iter();
    let take_text = |text: &mut Option<String>,
                     positionals: &mut std::vec::IntoIter<String>|
     -> Result<(), Failure> {
        if text.is_none() {
            let rest: Vec<String> = positionals.by_ref().collect();
            if !rest.is_empty() {
                *text = Some(rest.join(" "));
            }
        } else if positionals.next().is_some() {
            return Err(usage("thread-notes takes a single text argument"));
        }
        Ok(())
    };
    match op {
        ThreadNotesOp::List => {
            if session.is_none() {
                session = positionals.next();
            }
            if positionals.next().is_some() {
                return Err(usage("thread-notes list takes a single session"));
            }
        }
        ThreadNotesOp::Add => {
            if session.is_none() {
                session = positionals.next();
            }
            take_text(&mut text, &mut positionals)?;
        }
        ThreadNotesOp::Update => {
            if session.is_none() {
                session = positionals.next();
            }
            if id.is_none() {
                id = positionals.next();
            }
            take_text(&mut text, &mut positionals)?;
        }
        ThreadNotesOp::Delete => {
            if session.is_none() {
                session = positionals.next();
            }
            if id.is_none() {
                id = positionals.next();
            }
            if positionals.next().is_some() {
                return Err(usage("thread-notes delete takes a session and a note id"));
            }
        }
    }
    let session = session
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| usage("thread-notes needs a session id (--session or positional)"))?;
    if matches!(op, ThreadNotesOp::Add | ThreadNotesOp::Update) {
        if let Some(value) = &text {
            if value.trim().is_empty() {
                return Err(usage("thread-notes needs non-empty text"));
            }
        } else {
            return Err(usage("thread-notes needs note text"));
        }
    }
    if matches!(op, ThreadNotesOp::Update | ThreadNotesOp::Delete) {
        let note_id = id
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| usage("thread-notes needs a note id (--id or positional)"))?;
        id = Some(note_id);
    }
    Ok(Command::ThreadNotes(ThreadNotesOptions {
        op,
        session,
        id,
        text,
        json,
        grant,
    }))
}

fn classify_call_error(error: String) -> Failure {
    if error.starts_with("Cannot reach the running Native Code app")
        || error.starts_with("Invalid app endpoint in grant file")
        || error == "App response unavailable"
        || error == "App closed"
    {
        Failure::Unavailable(error)
    } else {
        Failure::Error {
            message: error,
            details: json!({}),
        }
    }
}

fn call(access: &dyn Access, action: &str, input: Value) -> Result<Value, Failure> {
    access.call(action, input).map_err(classify_call_error)
}

fn thread_reply(read: &Value) -> Option<String> {
    read["turns"]
        .as_array()
        .and_then(|turns| turns.last())
        .and_then(|turn| turn["assistant"]["text"].as_str())
        .map(str::to_owned)
}

fn last_turn(chat: &Value) -> Option<&Value> {
    chat["turns"].as_array().and_then(|turns| turns.last())
}

fn read_thread(access: &dyn Access, session: &Value) -> Result<Value, Failure> {
    call(
        access,
        "sessions.read",
        json!({"sessionId": session.clone(), "limit": 1, "maxChars": 6000}),
    )
}

fn timeout_error(timeout: Duration, what: &str, id: &Value, details: Value) -> Failure {
    Failure::Timeout {
        message: format!(
            "Timed out after {}s waiting for {what} {}.",
            duration_label(timeout),
            id_label(id)
        ),
        details,
    }
}

fn wait_for_thread(
    access: &dyn Access,
    session: &Value,
    timeout: Option<Duration>,
    require_reply: bool,
) -> Result<Value, Failure> {
    let start = Instant::now();
    let deadline = timeout.map(|duration| start + duration);
    loop {
        let read = read_thread(access, session)?;
        let busy = read["busy"].as_bool().unwrap_or(false);
        let reply = thread_reply(&read);
        let settled = if require_reply {
            !busy && reply.is_some()
        } else {
            let has_turns = read["turns"]
                .as_array()
                .is_some_and(|turns| !turns.is_empty());
            !busy && (reply.is_some() || !has_turns)
        };
        if settled {
            return Ok(read);
        }
        let remaining = match deadline {
            Some(deadline) => {
                let now = Instant::now();
                if now >= deadline {
                    return Err(timeout_error(
                        timeout.unwrap(),
                        "session",
                        read.get("sessionId").unwrap_or(session),
                        json!({
                            "sessionId": read.get("sessionId").cloned().unwrap_or_else(|| session.clone()),
                            "title": read.get("title").cloned().unwrap_or(Value::Null),
                        }),
                    ));
                }
                Some(deadline.saturating_duration_since(now))
            }
            None => None,
        };
        if remaining.is_some_and(|remaining| remaining < Duration::from_millis(1_000)) {
            std::thread::sleep(remaining.unwrap());
            continue;
        }
        let cap = if require_reply && !busy {
            1_500
        } else {
            EVENTS_WAIT_CAP_MS
        };
        let wait_ms = match remaining {
            Some(remaining) => remaining
                .as_millis()
                .min(u128::from(cap))
                .clamp(1, 55_000u128) as u64,
            None => cap,
        };
        let wait_ms = wait_ms.clamp(1_000, 55_000);
        call(
            access,
            "events.wait",
            json!({"sessionId": session.clone(), "timeoutMs": wait_ms}),
        )?;
    }
}

fn execute_run(
    options: &RunOptions,
    access: &dyn Access,
    timing: &Timing,
) -> Result<(Value, String), Failure> {
    if options.wait && options.draft {
        return Err(usage("--wait cannot be used with --draft"));
    }
    if options.bot.is_some() {
        if options.project.is_some()
            || options.harness.is_some()
            || options.model.is_some()
            || options.effort.is_some()
            || options.title.is_some()
            || options.workspace.is_some()
            || options.draft
        {
            return Err(usage(
                "--bot cannot be combined with --project, --harness, --model, --effort, --title, --workspace or --draft",
            ));
        }
        return run_bot(options, access, timing);
    }
    if options.mode.is_some() {
        return Err(usage(
            "--mode is only valid with --bot; use `native-code send` for an existing thread",
        ));
    }
    run_thread(options, access, timing)
}

fn execute_send(options: &SendOptions, access: &dyn Access) -> Result<(Value, String), Failure> {
    let mut input = json!({
        "sessionId": session_value(&options.session),
        "prompt": options.prompt,
    });
    if let Some(mode) = &options.mode {
        input["mode"] = json!(mode);
    }
    let sent = call(access, "sessions.send", input)?;
    let status = sent["status"].as_str().unwrap_or("queued");
    let value = json!({
        "ok": true,
        "kind": "thread",
        "sessionId": sent.get("sessionId").cloned().unwrap_or_else(|| session_value(&options.session)),
        "submitted": sent["submitted"].as_bool().unwrap_or(true),
        "status": status,
        "mode": sent.get("mode").cloned().unwrap_or(Value::Null),
        "messageId": sent.get("messageId").cloned().unwrap_or(Value::Null),
        "duplicate": sent["duplicate"].as_bool().unwrap_or(false),
        "steered": sent["steered"].as_bool().unwrap_or(status == "steered"),
        "queued": sent["queued"].as_bool().unwrap_or(status == "queued"),
        "delivered": sent["delivered"].as_bool().unwrap_or(status == "delivered"),
        "steerUnavailable": sent.get("steerUnavailable").cloned().unwrap_or(Value::Null),
    });
    let text = format!(
        "Sent message to session {} ({status}).",
        id_label(&value["sessionId"])
    );
    Ok((value, text))
}

fn run_thread(
    options: &RunOptions,
    access: &dyn Access,
    timing: &Timing,
) -> Result<(Value, String), Failure> {
    let _ = timing;
    let project = match &options.project {
        Some(project) => project.clone(),
        None => std::env::current_dir()
            .map_err(|error| Failure::Error {
                message: format!("Cannot resolve the current directory: {error}"),
                details: json!({}),
            })?
            .to_string_lossy()
            .into_owned(),
    };
    let mut input = json!({"prompt": options.prompt, "project": project});
    if let Some(harness) = &options.harness {
        input["harness"] = json!(harness);
    }
    if let Some(model) = &options.model {
        input["model"] = json!(model);
    }
    if let Some(effort) = &options.effort {
        input["effort"] = json!(effort);
    }
    if let Some(title) = &options.title {
        input["title"] = json!(title);
    }
    if let Some(workspace) = &options.workspace {
        input["workspaceMode"] = json!(workspace);
    }
    if options.draft {
        input["draft"] = json!(true);
    }
    let started = call(access, "sessions.start", input)?;
    let session_id = started["sessionId"].clone();
    let title = started["title"].as_str().unwrap_or_default().to_owned();
    let mut result = json!({
        "ok": true,
        "kind": "thread",
        "sessionId": session_id,
        "title": title,
        "project": started["cwd"].as_str().unwrap_or(project.as_str()),
        "harness": started["harness"].clone(),
        "model": started["model"].clone(),
        "submitted": started["submitted"].as_bool().unwrap_or(!options.draft),
        "draft": started["draft"].as_bool().unwrap_or(options.draft),
        "waited": false,
        "completed": false,
        "reply": Value::Null,
    });
    let mut text = if options.draft {
        format!("Saved draft in thread {}.", id_label(&session_id))
    } else {
        format!("Started thread {}: {}.", id_label(&session_id), title)
    };
    if options.wait {
        let read = wait_for_thread(access, &session_id, options.timeout, true)?;
        let reply = thread_reply(&read);
        let final_title = read["title"]
            .as_str()
            .filter(|title| !title.is_empty())
            .map(str::to_owned)
            .unwrap_or(title);
        result["title"] = json!(final_title);
        result["waited"] = json!(true);
        result["completed"] = json!(true);
        result["reply"] = json!(reply);
        text = format!(
            "Completed thread {}: {}",
            id_label(&session_id),
            final_title
        );
        if let Some(reply) = reply {
            text.push('\n');
            text.push_str(&reply);
        }
    }
    Ok((result, text))
}

fn resolve_bot(access: &dyn Access, target: &str) -> Result<(String, String, Value), Failure> {
    let listed = call(access, "bots.list", json!({}))?;
    let bots = listed["bots"].as_array().cloned().unwrap_or_default();
    let by_id = bots
        .iter()
        .find(|bot| bot["id"].as_str() == Some(target))
        .cloned();
    let bot = match by_id {
        Some(bot) => bot,
        None => {
            let named: Vec<Value> = bots
                .into_iter()
                .filter(|bot| {
                    bot["name"]
                        .as_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case(target))
                })
                .collect();
            match named.len() {
                0 => {
                    return Err(Failure::Error {
                        message: format!("Bot not found: {target}"),
                        details: json!({}),
                    });
                }
                1 => named.into_iter().next().unwrap(),
                _ => {
                    return Err(Failure::Error {
                        message: format!(
                            "Multiple Bots are named {target}; pass the Bot id instead"
                        ),
                        details: json!({}),
                    });
                }
            }
        }
    };
    let id = bot["id"].as_str().unwrap_or_default().to_owned();
    let name = bot["name"].as_str().unwrap_or("?").to_owned();
    Ok((id, name, bot))
}

fn run_bot(
    options: &RunOptions,
    access: &dyn Access,
    timing: &Timing,
) -> Result<(Value, String), Failure> {
    let target = options.bot.as_deref().unwrap_or_default();
    let (bot_id, name, bot) = resolve_bot(access, target)?;
    let before = match access.call(
        "bots.chat",
        json!({"id": bot_id, "limit": 1, "maxChars": 200}),
    ) {
        Ok(chat) => last_turn(&chat).map(|turn| turn["turnId"].clone()),
        Err(error) if error.contains("no conversation yet") => None,
        Err(error) => return Err(classify_call_error(error)),
    };
    let mut input = json!({"id": bot_id, "text": options.prompt});
    if let Some(mode) = &options.mode {
        input["mode"] = json!(mode);
    }
    let sent = call(access, "bots.send", input)?;
    let mut result = json!({
        "ok": true,
        "kind": "bot",
        "botId": bot_id,
        "name": name,
        "sessionId": bot["sessionId"].clone(),
        "queued": sent["queued"].as_bool().unwrap_or(true),
        "status": sent.get("status").cloned().unwrap_or_else(|| json!("queued")),
        "mode": sent.get("mode").cloned().unwrap_or(Value::Null),
        "messageId": sent.get("messageId").cloned().unwrap_or(Value::Null),
        "steerUnavailable": sent.get("steerUnavailable").cloned().unwrap_or(Value::Null),
        "waited": false,
        "completed": false,
        "reply": Value::Null,
    });
    let mut text = format!("Sent message to Bot {name} ({bot_id}).");
    if options.wait {
        let chat = wait_for_bot(access, &bot_id, before.as_ref(), options.timeout, timing)?;
        let reply = last_turn(&chat)
            .and_then(|turn| turn["assistant"]["text"].as_str())
            .map(str::to_owned);
        result["sessionId"] = chat.get("sessionId").cloned().unwrap_or(Value::Null);
        result["title"] = chat.get("title").cloned().unwrap_or(Value::Null);
        result["waited"] = json!(true);
        result["completed"] = json!(true);
        result["reply"] = json!(reply);
        text = format!(
            "Bot {name} replied (session {}).",
            id_label(&result["sessionId"])
        );
        if let Some(reply) = reply {
            text.push('\n');
            text.push_str(&reply);
        }
    }
    Ok((result, text))
}

fn wait_for_bot(
    access: &dyn Access,
    bot_id: &str,
    before: Option<&Value>,
    timeout: Option<Duration>,
    timing: &Timing,
) -> Result<Value, Failure> {
    let start = Instant::now();
    let deadline = timeout.map(|duration| start + duration);
    loop {
        match access.call(
            "bots.chat",
            json!({"id": bot_id, "limit": 1, "maxChars": 6000}),
        ) {
            Ok(chat) => {
                let latest = last_turn(&chat);
                let new_turn = match (before, latest) {
                    (Some(before), Some(turn)) => turn["turnId"] != *before,
                    (None, Some(_)) => true,
                    _ => false,
                };
                let has_reply = latest.is_some_and(|turn| !turn["assistant"].is_null());
                let busy = chat["busy"].as_bool().unwrap_or(false);
                if new_turn && !busy && has_reply {
                    return Ok(chat);
                }
                if let Some(deadline) = deadline {
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(timeout_error(
                            timeout.unwrap(),
                            "Bot",
                            &json!(bot_id),
                            json!({
                                "botId": bot_id,
                                "sessionId": chat.get("sessionId").cloned().unwrap_or(Value::Null),
                                "title": chat.get("title").cloned().unwrap_or(Value::Null),
                            }),
                        ));
                    }
                    let remaining = deadline.saturating_duration_since(now);
                    std::thread::sleep(timing.poll_interval.min(remaining));
                } else {
                    std::thread::sleep(timing.poll_interval);
                }
            }
            Err(error) if error.contains("no conversation yet") => {
                if let Some(deadline) = deadline {
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(timeout_error(
                            timeout.unwrap(),
                            "Bot",
                            &json!(bot_id),
                            json!({"botId": bot_id}),
                        ));
                    }
                    let remaining = deadline.saturating_duration_since(now);
                    std::thread::sleep(timing.poll_interval.min(remaining));
                } else {
                    std::thread::sleep(timing.poll_interval);
                }
            }
            Err(error) => return Err(classify_call_error(error)),
        }
    }
}

fn execute_wait(options: &WaitOptions, access: &dyn Access) -> Result<(Value, String), Failure> {
    let id = session_value(&options.session);
    let read = wait_for_thread(access, &id, options.timeout, false)?;
    let session_id = read.get("sessionId").cloned().unwrap_or(id);
    let title = read.get("title").cloned().unwrap_or(Value::Null);
    let value = json!({
        "ok": true,
        "sessionId": session_id,
        "title": title,
        "busy": false,
        "settled": true,
    });
    let text = match title.as_str().filter(|title| !title.is_empty()) {
        Some(title) => format!("Session {} settled: {title}.", id_label(&session_id)),
        None => format!("Session {} settled.", id_label(&session_id)),
    };
    Ok((value, text))
}

fn execute_status(
    options: &StatusOptions,
    access: &dyn Access,
) -> Result<(Value, String), Failure> {
    let mut input = json!({});
    if let Some(project) = &options.project {
        input["project"] = json!(project);
    }
    let listed = call(access, "sessions.list", input)?;
    let sessions = listed["sessions"].as_array().cloned().unwrap_or_default();
    let bots_listed = call(access, "bots.list", json!({}))?;
    let bots = bots_listed["bots"].as_array().cloned().unwrap_or_default();
    let threads: Vec<Value> = sessions
        .into_iter()
        .filter(|session| options.all || session["busy"].as_bool().unwrap_or(false))
        .map(|session| {
            json!({
                "id": session["id"].clone(),
                "sessionId": session["sessionId"].clone(),
                "title": session["title"].clone(),
                "project": session["project"].clone(),
                "harness": session["harness"].clone(),
                "model": session["model"].clone(),
                "busy": session["busy"].as_bool().unwrap_or(false),
                "hasDraft": session["hasDraft"].as_bool().unwrap_or(false),
                "bot": session["bot"].clone(),
            })
        })
        .collect();
    let bots: Vec<Value> = bots
        .into_iter()
        .filter(|bot| {
            !bot["archived"].as_bool().unwrap_or(false)
                && (options.all || bot["busy"].as_bool().unwrap_or(false))
        })
        .map(|bot| {
            json!({
                "id": bot["id"].clone(),
                "name": bot["name"].clone(),
                "sessionId": bot["sessionId"].clone(),
                "busy": bot["busy"].as_bool().unwrap_or(false),
                "archived": bot["archived"].as_bool().unwrap_or(false),
                "heartbeatMinutes": bot["heartbeatMinutes"].clone(),
                "launches": bot["launches"].clone(),
                "projects": bot["projects"].clone(),
            })
        })
        .collect();
    let mut lines = Vec::new();
    if threads.is_empty() {
        lines.push("No running threads.".to_owned());
    } else {
        lines.push(format!("Threads ({}):", threads.len()));
        for thread in &threads {
            let state = if thread["busy"].as_bool().unwrap_or(false) {
                "busy"
            } else {
                "idle"
            };
            lines.push(format!(
                "  {}  {}  {}  [{}]",
                id_label(&thread["sessionId"]),
                state,
                thread["title"].as_str().unwrap_or_default(),
                thread["project"].as_str().unwrap_or_default()
            ));
        }
    }
    if bots.is_empty() {
        lines.push("No running Bots.".to_owned());
    } else {
        lines.push(format!("Bots ({}):", bots.len()));
        for bot in &bots {
            let state = if bot["busy"].as_bool().unwrap_or(false) {
                "busy"
            } else {
                "idle"
            };
            lines.push(format!(
                "  {}  {}  {}",
                bot["id"].as_str().unwrap_or_default(),
                state,
                bot["name"].as_str().unwrap_or_default()
            ));
        }
    }
    let value = json!({
        "ok": true,
        "threads": threads,
        "bots": bots,
    });
    Ok((value, lines.join("\n")))
}

fn execute_stop(options: &StopOptions, access: &dyn Access) -> Result<(Value, String), Failure> {
    let id = session_value(&options.session);
    let stopped = call(access, "sessions.stop", json!({"sessionId": id}))?;
    let session_id = stopped.get("sessionId").cloned().unwrap_or(id);
    let value = json!({
        "ok": true,
        "sessionId": session_id,
        "stopped": stopped["stopped"].as_bool().unwrap_or(true),
    });
    let text = format!("Stopped session {}.", id_label(&session_id));
    Ok((value, text))
}

struct ExportTurn {
    turn_id: Value,
    user: String,
    assistant: Option<String>,
    earlier: u64,
}

fn fetch_transcript(
    access: &dyn Access,
    session: &Value,
) -> Result<(Value, String, Vec<ExportTurn>), Failure> {
    let mut cursor: Option<Value> = None;
    let mut turns: Vec<ExportTurn> = Vec::new();
    let mut title: Option<String> = None;
    let mut resolved_id = session.clone();
    let mut page_guard = 0u32;
    loop {
        page_guard += 1;
        if page_guard > 2_000 {
            return Err(Failure::Error {
                message: "Transcript has too many pages to export".into(),
                details: json!({}),
            });
        }
        let mut input = json!({
            "sessionId": resolved_id.clone(),
            "limit": 1,
            "maxChars": 6000,
        });
        if let Some(before) = &cursor {
            input["before"] = before.clone();
        }
        let page = call(access, "sessions.read", input.clone())?;
        if page_guard == 1 {
            if let Some(id) = page.get("sessionId").filter(|id| !id.is_null()) {
                resolved_id = id.clone();
            }
        }
        if let Some(value) = page.get("title").and_then(Value::as_str) {
            if !value.trim().is_empty() {
                title = Some(value.to_owned());
            }
        }
        let page_turns = page["turns"].as_array().cloned().unwrap_or_default();
        for turn in &page_turns {
            let turn_id = turn["turnId"].clone();
            let earlier = turn["earlierAssistantMessages"].as_u64().unwrap_or(0);
            let mut user = String::new();
            let mut assistant: Option<String> = None;
            let mut offset: Option<u64> = None;
            let mut char_guard = 0u32;
            loop {
                char_guard += 1;
                if char_guard > 2_000 {
                    return Err(Failure::Error {
                        message: "A transcript message is too long to export".into(),
                        details: json!({}),
                    });
                }
                let current = match offset {
                    None => turn.clone(),
                    Some(offset) => {
                        let mut next_input = input.clone();
                        next_input["charOffset"] = json!(offset);
                        let next_page = call(access, "sessions.read", next_input)?;
                        let Some(next_turn) = next_page["turns"]
                            .as_array()
                            .and_then(|turns| turns.first())
                            .cloned()
                        else {
                            break;
                        };
                        next_turn
                    }
                };
                if let Some(text) = current["user"]["text"].as_str() {
                    user.push_str(text);
                }
                if let Some(text) = current["assistant"]["text"].as_str() {
                    assistant.get_or_insert_with(String::new).push_str(text);
                }
                let next = [
                    current["user"]["nextCharOffset"].as_u64(),
                    current["assistant"]["nextCharOffset"].as_u64(),
                ]
                .into_iter()
                .flatten()
                .max();
                match next {
                    Some(next) if Some(next) != offset => offset = Some(next),
                    _ => break,
                }
            }
            turns.push(ExportTurn {
                turn_id,
                user,
                assistant,
                earlier,
            });
        }
        let next = page
            .get("nextBefore")
            .cloned()
            .filter(|value| !value.is_null());
        match next {
            Some(next) if Some(&next) != cursor.as_ref() => cursor = Some(next),
            _ => break,
        }
    }
    turns.reverse();
    let title = title.unwrap_or_else(|| format!("Thread {}", id_label(&resolved_id)));
    Ok((resolved_id, title, turns))
}

fn sanitize_file_id(label: &str) -> String {
    let sanitized: String = label
        .chars()
        .take(80)
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() {
        "session".to_owned()
    } else {
        sanitized
    }
}

fn markdown_transcript(session: &str, title: &str, turns: &[ExportTurn]) -> String {
    let mut out = String::new();
    out.push_str(&format!("# {title}\n\n"));
    out.push_str(&format!("- Session: `{session}`\n"));
    out.push_str(&format!("- Turns: {}\n", turns.len()));
    for (index, turn) in turns.iter().enumerate() {
        out.push_str("\n---\n\n");
        out.push_str(&format!("## Turn {}\n\n", index + 1));
        out.push_str("### User\n\n");
        out.push_str(turn.user.trim_end());
        out.push_str("\n\n### Assistant\n\n");
        match turn.assistant.as_deref() {
            Some(text) if !text.trim().is_empty() => {
                out.push_str(text.trim_end());
                out.push('\n');
            }
            _ => out.push_str("_No assistant response._\n"),
        }
    }
    out
}

fn export_json(session: &Value, title: &str, turns: &[ExportTurn]) -> Value {
    json!({
        "sessionId": session,
        "title": title,
        "turns": turns.iter().map(|turn| json!({
            "turnId": turn.turn_id,
            "user": turn.user,
            "assistant": turn.assistant,
            "earlierAssistantMessages": turn.earlier,
        })).collect::<Vec<_>>(),
    })
}

fn write_export_file(path: &Path, contents: &str) -> Result<(), Failure> {
    std::fs::write(path, contents).map_err(|error| Failure::Error {
        message: format!("Cannot write {}: {error}", path.display()),
        details: json!({}),
    })
}

fn execute_export(
    options: &ExportOptions,
    access: &dyn Access,
) -> Result<(Value, String), Failure> {
    let id = session_value(&options.session);
    let (session_id, title, turns) = fetch_transcript(access, &id)?;
    let dir = match &options.dir {
        Some(dir) => dir.clone(),
        None => std::env::current_dir().map_err(|error| Failure::Error {
            message: format!("Cannot resolve the current directory: {error}"),
            details: json!({}),
        })?,
    };
    std::fs::create_dir_all(&dir).map_err(|error| Failure::Error {
        message: format!("Cannot create export directory {}: {error}", dir.display()),
        details: json!({}),
    })?;
    let label = id_label(&session_id);
    let file_id = sanitize_file_id(&label);
    let mut files = Vec::new();
    if matches!(options.format, ExportFormat::Markdown | ExportFormat::Both) {
        let path = dir.join(format!("thread-{file_id}.md"));
        write_export_file(&path, &markdown_transcript(&label, &title, &turns))?;
        files.push(path.display().to_string());
    }
    if matches!(options.format, ExportFormat::Json | ExportFormat::Both) {
        let path = dir.join(format!("thread-{file_id}.json"));
        let document = export_json(&session_id, &title, &turns);
        let contents = serde_json::to_string_pretty(&document).map_err(|error| Failure::Error {
            message: format!("Cannot encode export: {error}"),
            details: json!({}),
        })?;
        write_export_file(&path, &format!("{contents}\n"))?;
        files.push(path.display().to_string());
    }
    let value = json!({
        "ok": true,
        "sessionId": session_id,
        "title": title,
        "turns": turns.len(),
        "files": files,
    });
    Ok((value, files.join("\n")))
}

fn wait_for_automation(
    access: &dyn Access,
    automation_id: &str,
    run_id: &Value,
    timeout: Option<Duration>,
    timing: &Timing,
) -> Result<Value, Failure> {
    let start = Instant::now();
    let deadline = timeout.map(|duration| start + duration);
    let mut last_status: Option<String> = None;
    loop {
        let read = call(access, "automations.read", json!({"id": automation_id}))?;
        let runs = read["runs"].as_array().cloned().unwrap_or_default();
        if let Some(run) = runs.into_iter().find(|run| run["id"] == *run_id) {
            let status = run["status"].as_str().unwrap_or_default().to_owned();
            last_status = Some(status.clone());
            if matches!(
                status.as_str(),
                "succeeded" | "failed" | "cancelled" | "skipped"
            ) {
                return Ok(run);
            }
        }
        let now = Instant::now();
        if let Some(deadline) = deadline {
            if now >= deadline {
                let mut details = json!({"automationId": automation_id, "runId": run_id});
                if let Some(status) = &last_status {
                    details["status"] = json!(status);
                }
                return Err(timeout_error(
                    timeout.unwrap(),
                    "automation",
                    &json!(automation_id),
                    details,
                ));
            }
            let remaining = deadline.saturating_duration_since(now);
            std::thread::sleep(timing.poll_interval.min(remaining));
        } else {
            std::thread::sleep(timing.poll_interval);
        }
    }
}

fn execute_automations_run(
    options: &AutomationsRunOptions,
    access: &dyn Access,
    timing: &Timing,
) -> Result<(Value, String), Failure> {
    let id = options.id.trim().to_owned();
    let started = call(access, "automations.run", json!({"id": id}))?;
    let run_id = started["runId"].clone();
    if run_id.as_str().is_none_or(|value| value.is_empty()) {
        return Err(Failure::Error {
            message: "The app did not return an automation run ID".into(),
            details: json!({"automationId": id}),
        });
    }
    let run_label = id_label(&run_id);
    let already = started["alreadyRunning"].as_bool().unwrap_or(false);
    let accepted = started["accepted"].as_bool().unwrap_or(!already);
    let name = started["automation"]["name"].as_str().map(str::to_owned);
    let mut value = json!({
        "ok": true,
        "automationId": id,
        "name": name,
        "runId": run_id,
        "alreadyRunning": already,
        "accepted": accepted,
        "waited": false,
        "completed": false,
    });
    let mut text = if already {
        format!("Automation {id} already has an active run ({run_label}).")
    } else {
        format!("Started automation {id} (run {run_label}).")
    };
    if options.wait {
        let run = wait_for_automation(access, &id, &run_id, options.timeout, timing)?;
        let status = run["status"].as_str().unwrap_or("unknown").to_owned();
        let session_id = run.get("sessionId").cloned().unwrap_or(Value::Null);
        if status == "succeeded" {
            value["waited"] = json!(true);
            value["completed"] = json!(true);
            value["status"] = json!(status);
            value["sessionId"] = session_id;
            text = format!("Automation {id} finished: {status} (run {run_label}).");
        } else {
            let error = run["error"]
                .as_str()
                .filter(|error| !error.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Automation run ended with status {status}"));
            return Err(Failure::Error {
                message: error,
                details: json!({
                    "automationId": id,
                    "name": name,
                    "runId": run_id,
                    "status": status,
                    "sessionId": session_id,
                }),
            });
        }
    }
    Ok((value, text))
}

fn execute_command(
    command: &Command,
    access: &dyn Access,
    timing: &Timing,
) -> Result<(Value, String), Failure> {
    match command {
        Command::Run(options) => execute_run(options, access, timing),
        Command::Send(options) => execute_send(options, access),
        Command::Wait(options) => execute_wait(options, access),
        Command::Status(options) => execute_status(options, access),
        Command::Stop(options) => execute_stop(options, access),
        Command::Export(options) => execute_export(options, access),
        Command::AutomationsRun(options) => execute_automations_run(options, access, timing),
        Command::ThreadNotes(options) => execute_thread_notes(options, access),
        Command::Inbox(options) => execute_inbox(options, access),
        Command::Help(help) => Ok((json!({"ok":true,"help":help}), help.clone())),
    }
}

fn execute_thread_notes(
    options: &ThreadNotesOptions,
    access: &dyn Access,
) -> Result<(Value, String), Failure> {
    let session = session_value(&options.session);
    let (action, input) = match options.op {
        ThreadNotesOp::List => ("sessions.notes.list", json!({"sessionId": session})),
        ThreadNotesOp::Add => (
            "sessions.notes.add",
            json!({"sessionId": session, "text": options.text.clone().unwrap_or_default()}),
        ),
        ThreadNotesOp::Update => (
            "sessions.notes.update",
            json!({
                "sessionId": session,
                "id": options.id.clone().unwrap_or_default(),
                "text": options.text.clone().unwrap_or_default(),
            }),
        ),
        ThreadNotesOp::Delete => (
            "sessions.notes.delete",
            json!({
                "sessionId": session,
                "id": options.id.clone().unwrap_or_default(),
            }),
        ),
    };
    let result = call(access, action, input)?;
    let session_id = result.get("sessionId").cloned().unwrap_or(session);
    let notes = result["notes"].as_array().cloned().unwrap_or_default();
    match options.op {
        ThreadNotesOp::List => {
            let mut lines = Vec::new();
            if notes.is_empty() {
                lines.push("No thread notes.".to_owned());
            } else {
                lines.push(format!("Thread notes ({}):", notes.len()));
                for note in &notes {
                    lines.push(format!(
                        "  {}  {}",
                        id_label(&note["id"]),
                        note["text"].as_str().unwrap_or_default()
                    ));
                }
            }
            Ok((
                json!({"ok": true, "sessionId": session_id, "notes": notes}),
                lines.join("\n"),
            ))
        }
        ThreadNotesOp::Add | ThreadNotesOp::Update => {
            let note = result["note"].clone();
            let verb = if options.op == ThreadNotesOp::Add {
                "Added"
            } else {
                "Updated"
            };
            let text = format!(
                "{verb} thread note {}: {}",
                id_label(&note["id"]),
                note["text"].as_str().unwrap_or_default()
            );
            Ok((
                json!({"ok": true, "sessionId": session_id, "note": note, "notes": notes}),
                text,
            ))
        }
        ThreadNotesOp::Delete => {
            let id = result["id"].clone();
            Ok((
                json!({
                    "ok": true,
                    "sessionId": session_id,
                    "deleted": true,
                    "id": id,
                    "notes": notes,
                }),
                format!("Deleted thread note {}.", id_label(&id)),
            ))
        }
    }
}

fn failure_json(failure: &Failure) -> Value {
    let mut object = match failure {
        Failure::Error { details, .. } | Failure::Timeout { details, .. } => match details {
            Value::Object(map) => map.clone(),
            _ => Map::new(),
        },
        Failure::Usage(_) | Failure::Unavailable(_) => Map::new(),
    };
    object.insert("ok".into(), Value::Bool(false));
    object.insert("error".into(), Value::String(failure.message().to_owned()));
    if matches!(failure, Failure::Timeout { .. }) {
        object.insert("timeout".into(), Value::Bool(true));
    }
    Value::Object(object)
}

fn write_failure(failure: &Failure, json: bool, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    if json {
        let _ = writeln!(out, "{}", failure_json(failure));
    } else {
        let _ = writeln!(err, "{}", failure.message());
        if matches!(failure, Failure::Usage(_)) {
            let _ = writeln!(err, "\n{HELP}");
        }
    }
    failure.exit_code()
}

type Connector<'a> = dyn FnMut(Option<&Path>) -> Result<Box<dyn Access>, String> + 'a;

fn connect_real(grant: Option<&Path>) -> Result<Box<dyn Access>, String> {
    Client::discover(grant).map(|client| Box::new(ClientAccess { client }) as Box<dyn Access>)
}

/// Runs a headless subcommand and returns its process exit code.
/// `command` is the subcommand name (`run`, `wait`, `status`, `stop`, `export`,
/// `automations`); `args` are the remaining arguments.
pub fn cli_main(command: &str, args: &[String]) -> i32 {
    let mut out = std::io::stdout().lock();
    let mut err = std::io::stderr().lock();
    let mut connect = connect_real;
    run_cli(
        command,
        args,
        &mut connect,
        &mut out,
        &mut err,
        Timing::default(),
    )
}

fn run_cli<'a>(
    command: &str,
    args: &[String],
    connect: &mut Connector<'a>,
    out: &mut dyn Write,
    err: &mut dyn Write,
    timing: Timing,
) -> i32 {
    let json_requested = args
        .iter()
        .any(|arg| arg == "--json" || arg.starts_with("--json="));
    let parsed = match parse_command(command, args) {
        Ok(parsed) => parsed,
        Err(failure) => return write_failure(&failure, json_requested, out, err),
    };
    if let Command::Help(help) = parsed {
        let _ = writeln!(out, "{help}");
        return EXIT_OK;
    }
    let json = parsed.json();
    let access = match connect(parsed.grant()) {
        Ok(access) => access,
        Err(error) => {
            return write_failure(&Failure::Unavailable(error), json, out, err);
        }
    };
    match execute_command(&parsed, access.as_ref(), &timing) {
        Ok((value, text)) => {
            if json {
                let _ = writeln!(out, "{value}");
            } else if !text.is_empty() {
                let _ = writeln!(out, "{text}");
            }
            EXIT_OK
        }
        Err(failure) => write_failure(&failure, json, out, err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{cell::RefCell, collections::VecDeque, rc::Rc};

    type Responder = dyn Fn(&str, &Value) -> Result<Value, String>;

    #[derive(Clone)]
    struct MockAccess {
        calls: Rc<RefCell<Vec<(String, Value)>>>,
        respond: Rc<Responder>,
    }

    impl MockAccess {
        fn sequence(responses: Vec<Result<Value, String>>) -> Self {
            let queue = Rc::new(RefCell::new(VecDeque::from(responses)));
            Self {
                calls: Rc::new(RefCell::new(Vec::new())),
                respond: Rc::new(move |action, _| {
                    queue
                        .borrow_mut()
                        .pop_front()
                        .unwrap_or_else(|| Err(format!("unexpected bridge call: {action}")))
                }),
            }
        }

        fn handler(respond: impl Fn(&str, &Value) -> Result<Value, String> + 'static) -> Self {
            Self {
                calls: Rc::new(RefCell::new(Vec::new())),
                respond: Rc::new(respond),
            }
        }

        fn calls(&self) -> Vec<(String, Value)> {
            self.calls.borrow().clone()
        }
    }

    impl Access for MockAccess {
        fn call(&self, action: &str, input: Value) -> Result<Value, String> {
            self.calls
                .borrow_mut()
                .push((action.to_owned(), input.clone()));
            (self.respond)(action, &input)
        }
    }

    struct Runner {
        code: i32,
        stdout: String,
        stderr: String,
    }

    fn run_mock(mock: MockAccess, command: &str, args: &[&str]) -> Runner {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut connect = move |_: Option<&Path>| Ok(Box::new(mock.clone()) as Box<dyn Access>);
        let code = run_cli(
            command,
            &args,
            &mut connect,
            &mut stdout,
            &mut stderr,
            Timing {
                poll_interval: Duration::from_millis(1),
            },
        );
        Runner {
            code,
            stdout: String::from_utf8(stdout).unwrap(),
            stderr: String::from_utf8(stderr).unwrap(),
        }
    }

    fn run_unavailable(command: &str, args: &[&str], message: &str) -> Runner {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut connect =
            |_: Option<&Path>| -> Result<Box<dyn Access>, String> { Err(message.to_owned()) };
        let code = run_cli(
            command,
            &args,
            &mut connect,
            &mut stdout,
            &mut stderr,
            Timing::default(),
        );
        Runner {
            code,
            stdout: String::from_utf8(stdout).unwrap(),
            stderr: String::from_utf8(stderr).unwrap(),
        }
    }

    fn parse_json(text: &str) -> Value {
        serde_json::from_str(text.trim()).expect("stdout must be one JSON document")
    }

    #[test]
    fn parses_run_flags_defaults_and_errors() {
        let args: Vec<String> = [
            "Fix the tests",
            "--project",
            "/repo",
            "--harness",
            "codex",
            "--model",
            "gpt-5.1",
            "--effort",
            "high",
            "--title",
            "Tests",
            "--workspace",
            "worktree",
            "--wait",
            "--timeout",
            "2.5",
            "--json",
            "--grant",
            "/tmp/grant.json",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let Ok(Command::Run(options)) = parse_command("run", &args) else {
            panic!("run arguments should parse");
        };
        assert_eq!(options.prompt, "Fix the tests");
        assert_eq!(options.project.as_deref(), Some("/repo"));
        assert_eq!(options.harness.as_deref(), Some("codex"));
        assert_eq!(options.model.as_deref(), Some("gpt-5.1"));
        assert_eq!(options.effort.as_deref(), Some("high"));
        assert_eq!(options.title.as_deref(), Some("Tests"));
        assert_eq!(options.workspace.as_deref(), Some("worktree"));
        assert!(options.wait);
        assert_eq!(options.timeout, Some(Duration::from_millis(2500)));
        assert!(options.json);
        assert_eq!(options.grant, Some(PathBuf::from("/tmp/grant.json")));

        let Ok(Command::Run(defaults)) = parse_command("run", &["hi".to_owned()]) else {
            panic!("defaults should parse");
        };
        assert_eq!(defaults.timeout, Some(Duration::from_secs(600)));
        assert!(!defaults.wait);
        assert!(!defaults.json);

        let Ok(Command::Run(endless)) =
            parse_command("run", &["--".to_owned(), "--not-a-flag".to_owned()])
        else {
            panic!("-- should stop option parsing");
        };
        assert_eq!(endless.prompt, "--not-a-flag");

        let Ok(Command::Run(zero)) =
            parse_command("run", &["hi".to_owned(), "--timeout=0".to_owned()])
        else {
            panic!("timeout 0 should parse");
        };
        assert_eq!(zero.timeout, None);

        for bad in [
            vec![],
            vec!["hi".to_owned(), "--bogus".to_owned()],
            vec!["hi".to_owned(), "--timeout".to_owned(), "-1".to_owned()],
            vec!["hi".to_owned(), "--timeout".to_owned(), "soon".to_owned()],
            vec!["hi".to_owned(), "--workspace".to_owned(), "nope".to_owned()],
            vec!["hi".to_owned(), "--json=true".to_owned()],
        ] {
            let failure = parse_command("run", &bad).unwrap_err();
            assert_eq!(failure.exit_code(), EXIT_USAGE);
            assert!(matches!(failure, Failure::Usage(_)));
        }
    }

    #[test]
    fn parses_wait_status_stop_export_and_automations() {
        let Ok(Command::Wait(wait)) = parse_command(
            "wait",
            &[
                "42".to_owned(),
                "--timeout=3".to_owned(),
                "--json".to_owned(),
            ],
        ) else {
            panic!("wait should parse");
        };
        assert_eq!(wait.session, "42");
        assert_eq!(wait.timeout, Some(Duration::from_secs(3)));
        assert!(wait.json);

        let Ok(Command::Status(status)) = parse_command(
            "status",
            &[
                "--project".to_owned(),
                "/repo".to_owned(),
                "--all".to_owned(),
                "--json".to_owned(),
            ],
        ) else {
            panic!("status should parse");
        };
        assert_eq!(status.project.as_deref(), Some("/repo"));
        assert!(status.all);
        assert!(status.json);

        let Ok(Command::Stop(stop)) =
            parse_command("stop", &["thread-uuid".to_owned(), "--json".to_owned()])
        else {
            panic!("stop should parse");
        };
        assert_eq!(stop.session, "thread-uuid");
        assert!(stop.json);

        let Ok(Command::Export(export)) = parse_command(
            "export",
            &[
                "7".to_owned(),
                "out".to_owned(),
                "--format".to_owned(),
                "markdown".to_owned(),
            ],
        ) else {
            panic!("export should parse");
        };
        assert_eq!(export.session, "7");
        assert_eq!(export.dir, Some(PathBuf::from("out")));
        assert_eq!(export.format, ExportFormat::Markdown);
        assert!(!export.json);

        let Ok(Command::AutomationsRun(run)) = parse_command(
            "automations",
            &[
                "run".to_owned(),
                "auto-1".to_owned(),
                "--wait".to_owned(),
                "--timeout".to_owned(),
                "1".to_owned(),
                "--json".to_owned(),
            ],
        ) else {
            panic!("automations run should parse");
        };
        assert_eq!(run.id, "auto-1");
        assert!(run.wait);
        assert_eq!(run.timeout, Some(Duration::from_secs(1)));
        assert!(run.json);

        assert!(matches!(
            parse_command("automations", &[]),
            Ok(Command::Help(_))
        ));
        assert!(parse_command("automations", &["bogus".to_owned()]).is_err());
        assert!(parse_command("automations", &["run".to_owned()]).is_err());
        assert!(
            parse_command("export", &["1".to_owned(), "2".to_owned(), "3".to_owned()]).is_err()
        );
        assert!(parse_command("status", &["extra".to_owned()]).is_err());
    }

    #[test]
    fn help_never_connects_and_usage_errors_respect_json() {
        let args = vec!["--help".to_owned()];
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut connect = |_: Option<&Path>| -> Result<Box<dyn Access>, String> {
            panic!("help must not connect to the app");
        };
        let code = run_cli(
            "run",
            &args,
            &mut connect,
            &mut stdout,
            &mut stderr,
            Timing::default(),
        );
        assert_eq!(code, EXIT_OK);
        assert!(String::from_utf8(stdout)
            .unwrap()
            .contains("native-code run"));

        let runner = run_mock(MockAccess::sequence(Vec::new()), "run", &["--json"]);
        assert_eq!(runner.code, EXIT_USAGE);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], false);
        assert!(value["error"].as_str().unwrap().contains("run prompt"));
        assert!(runner.stderr.is_empty());

        let runner = run_mock(MockAccess::sequence(Vec::new()), "run", &[]);
        assert_eq!(runner.code, EXIT_USAGE);
        assert!(runner.stdout.is_empty());
        assert!(runner.stderr.contains("run prompt"));
        assert!(runner.stderr.contains("Exit codes"));
    }

    #[test]
    fn app_unavailable_uses_exit_four_and_clear_message() {
        let message =
            "Native Code is not running (no external-access.json found). Open Native Code and try again.";
        let json_runner = run_unavailable("status", &["--json"], message);
        assert_eq!(json_runner.code, EXIT_UNAVAILABLE);
        let value = parse_json(&json_runner.stdout);
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"], message);
        assert!(json_runner.stderr.is_empty());

        let text_runner = run_unavailable("stop", &["12"], message);
        assert_eq!(text_runner.code, EXIT_UNAVAILABLE);
        assert!(text_runner.stdout.is_empty());
        assert_eq!(text_runner.stderr.trim(), message);
    }

    #[test]
    fn run_wait_json_waits_for_idle_and_returns_reply() {
        let mock = MockAccess::sequence(vec![
            Ok(json!({
                "id": 7,
                "sessionId": 7,
                "cwd": "/repo",
                "harness": "codex",
                "model": "gpt-5.1",
                "title": "Fix tests",
                "submitted": true,
                "draft": false,
            })),
            Ok(json!({
                "sessionId": 7,
                "title": "Fix tests",
                "busy": true,
                "turns": [{"turnId":"u1","user":{"text":"Fix tests"},"assistant":null}],
                "nextBefore": "u1",
            })),
            Ok(json!({"event": {"type":"session.idle","sessionId":7,"title":"Fix tests"}})),
            Ok(json!({
                "sessionId": 7,
                "title": "Fix tests",
                "busy": false,
                "turns": [{"turnId":"u1","user":{"text":"Fix tests"},"assistant":{"text":"Done."}}],
                "nextBefore": null,
            })),
        ]);
        let runner = run_mock(
            mock.clone(),
            "run",
            &[
                "Fix tests",
                "--project",
                "/repo",
                "--harness",
                "codex",
                "--model",
                "gpt-5.1",
                "--wait",
                "--timeout",
                "5",
                "--json",
            ],
        );
        assert_eq!(runner.code, EXIT_OK, "{}", runner.stdout + &runner.stderr);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["kind"], "thread");
        assert_eq!(value["sessionId"], 7);
        assert_eq!(value["title"], "Fix tests");
        assert_eq!(value["submitted"], true);
        assert_eq!(value["waited"], true);
        assert_eq!(value["completed"], true);
        assert_eq!(value["reply"], "Done.");
        let calls = mock.calls();
        let actions: Vec<&str> = calls.iter().map(|(action, _)| action.as_str()).collect();
        assert_eq!(
            actions,
            [
                "sessions.start",
                "sessions.read",
                "events.wait",
                "sessions.read"
            ]
        );
        assert_eq!(
            calls[0].1,
            json!({
                "prompt":"Fix tests",
                "project":"/repo",
                "harness":"codex",
                "model":"gpt-5.1",
            })
        );
        assert_eq!(calls[2].1["sessionId"], 7);
        let wait_ms = calls[2].1["timeoutMs"].as_u64().unwrap();
        assert!((1..=5000).contains(&wait_ms));
    }

    #[test]
    fn run_without_wait_prints_text_and_rejects_incompatible_flags() {
        let mock = MockAccess::sequence(vec![Ok(json!({
            "id": 8,
            "sessionId": 8,
            "cwd": "/repo",
            "harness": "codex",
            "model": "m",
            "title": "Quick",
            "submitted": true,
            "draft": false,
        }))]);
        let runner = run_mock(
            mock.clone(),
            "run",
            &["Quick", "--project", "/repo", "--draft"],
        );
        assert_eq!(runner.code, EXIT_OK, "{}", runner.stderr);
        assert!(runner.stdout.contains("Saved draft in thread 8"));
        assert_eq!(mock.calls()[0].1["draft"], json!(true));

        let empty = MockAccess::sequence(Vec::new());
        let runner = run_mock(empty.clone(), "run", &["hi", "--wait", "--draft"]);
        assert_eq!(runner.code, EXIT_USAGE);
        assert!(runner.stderr.contains("--wait"));
        assert!(empty.calls().is_empty());

        let runner = run_mock(
            empty.clone(),
            "run",
            &["hi", "--bot", "Helper", "--project", "/repo"],
        );
        assert_eq!(runner.code, EXIT_USAGE);
        assert!(runner.stderr.contains("--bot"));
        assert!(empty.calls().is_empty());
    }

    #[test]
    fn send_and_bot_run_forward_delivery_mode_and_report_status() {
        let mock = MockAccess::sequence(vec![Ok(json!({
            "sessionId": 9,
            "submitted": true,
            "status": "steered",
            "mode": "steer",
            "messageId": "msg-9",
            "steered": true,
            "queued": false,
            "delivered": false,
        }))]);
        let runner = run_mock(
            mock.clone(),
            "send",
            &["9", "Change course", "--mode", "steer", "--json"],
        );
        assert_eq!(runner.code, EXIT_OK, "{}", runner.stdout + &runner.stderr);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["status"], "steered");
        assert_eq!(value["steered"], true);
        assert_eq!(value["sessionId"], 9);
        let calls = mock.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "sessions.send");
        assert_eq!(
            calls[0].1,
            json!({"sessionId": 9, "prompt": "Change course", "mode": "steer"})
        );

        let bad = MockAccess::handler(|_, _| Err("unexpected bridge call".into()));
        let runner = run_mock(bad, "send", &["9", "Hi", "--mode", "later"]);
        assert_eq!(runner.code, EXIT_USAGE);
        assert!(runner
            .stderr
            .contains("--mode must be auto, steer or queue"));

        let bot_mock = MockAccess::sequence(vec![
            Ok(json!({
                "count": 1,
                "bots": [{
                    "id": "bot-1",
                    "name": "Helper",
                    "sessionId": 10,
                    "busy": false,
                    "archived": false,
                    "heartbeatMinutes": 0,
                    "launches": 0,
                    "projects": ["/repo"],
                }],
            })),
            Ok(json!({
                "sessionId": 10,
                "busy": false,
                "turns": [],
            })),
            Ok(json!({
                "id": "bot-1",
                "queued": true,
                "status": "queued",
                "mode": "queue",
                "messageId": "bot-msg",
                "steerUnavailable": "This harness cannot steer an active turn; queued for the next turn.",
            })),
        ]);
        let runner = run_mock(
            bot_mock.clone(),
            "run",
            &["Hello", "--bot", "Helper", "--mode", "queue", "--json"],
        );
        assert_eq!(runner.code, EXIT_OK, "{}", runner.stdout + &runner.stderr);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["status"], "queued");
        assert_eq!(value["mode"], "queue");
        assert_eq!(
            bot_mock.calls()[2].1,
            json!({"id": "bot-1", "text": "Hello", "mode": "queue"})
        );
    }

    #[test]
    fn run_bot_resolves_name_sends_and_waits_for_new_reply() {
        let mock = MockAccess::sequence(vec![
            Ok(json!({
                "count": 1,
                "bots": [{
                    "id": "bot-1",
                    "name": "Helper",
                    "sessionId": 10,
                    "busy": false,
                    "archived": false,
                    "heartbeatMinutes": 0,
                    "launches": 0,
                    "projects": ["/repo"],
                }],
            })),
            Ok(json!({
                "sessionId": 10,
                "busy": false,
                "turns": [{"turnId":"u1","user":{"text":"old"},"assistant":{"text":"old answer"}}],
            })),
            Ok(json!({"id": "bot-1", "queued": true})),
            Ok(json!({
                "sessionId": 10,
                "title": "Helper chat",
                "busy": false,
                "turns": [{"turnId":"u2","user":{"text":"Hello"},"assistant":{"text":"Hi there"}}],
            })),
        ]);
        let runner = run_mock(
            mock.clone(),
            "run",
            &["Hello", "--bot", "Helper", "--wait", "--json"],
        );
        assert_eq!(runner.code, EXIT_OK, "{}", runner.stdout + &runner.stderr);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["kind"], "bot");
        assert_eq!(value["botId"], "bot-1");
        assert_eq!(value["name"], "Helper");
        assert_eq!(value["sessionId"], 10);
        assert_eq!(value["title"], "Helper chat");
        assert_eq!(value["queued"], true);
        assert_eq!(value["waited"], true);
        assert_eq!(value["completed"], true);
        assert_eq!(value["reply"], "Hi there");
        let calls = mock.calls();
        let actions: Vec<&str> = calls.iter().map(|(action, _)| action.as_str()).collect();
        assert_eq!(
            actions,
            ["bots.list", "bots.chat", "bots.send", "bots.chat"]
        );
        assert_eq!(calls[2].1, json!({"id":"bot-1","text":"Hello"}));
        assert_eq!(calls[1].1["maxChars"], 200);
        assert_eq!(calls[3].1["maxChars"], 6000);

        let empty = MockAccess::handler(|action, _| match action {
            "bots.list" => Ok(json!({"count": 0, "bots": []})),
            _ => Err(format!("unexpected bridge call: {action}")),
        });
        let runner = run_mock(empty, "run", &["Hello", "--bot", "Missing"]);
        assert_eq!(runner.code, EXIT_ERROR);
        assert!(runner.stderr.contains("Bot not found: Missing"));
    }

    #[test]
    fn status_lists_running_and_all_entries() {
        let sessions = json!({
            "sessions": [
                {"id":1,"sessionId":1,"title":"Busy","project":"/a","harness":"codex","model":"m","busy":true,"hasDraft":false,"bot":null,"archived":false},
                {"id":2,"sessionId":2,"title":"Idle","project":"/a","harness":"codex","model":"m","busy":false,"hasDraft":false,"bot":null,"archived":false},
            ],
        });
        let bots = json!({
            "count": 2,
            "bots": [
                {"id":"b1","name":"BusyBot","sessionId":11,"busy":true,"archived":false,"heartbeatMinutes":5,"launches":1,"projects":["/a"]},
                {"id":"b2","name":"IdleBot","sessionId":null,"busy":false,"archived":false,"heartbeatMinutes":0,"launches":0,"projects":[]},
            ],
        });
        let make_mock = || {
            let sessions = sessions.clone();
            let bots = bots.clone();
            MockAccess::handler(move |action, input| match action {
                "sessions.list" => {
                    assert!(input.get("force").is_none());
                    Ok(sessions.clone())
                }
                "bots.list" => Ok(bots.clone()),
                _ => Err(format!("unexpected bridge call: {action}")),
            })
        };

        let mock = make_mock();
        let runner = run_mock(mock.clone(), "status", &["--project", "/a", "--json"]);
        assert_eq!(runner.code, EXIT_OK, "{}", runner.stderr);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], true);
        let threads = value["threads"].as_array().unwrap();
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0]["id"], 1);
        let listed_bots = value["bots"].as_array().unwrap();
        assert_eq!(listed_bots.len(), 1);
        assert_eq!(listed_bots[0]["id"], "b1");
        assert_eq!(mock.calls()[0].1, json!({"project":"/a"}));

        let mock = make_mock();
        let runner = run_mock(mock.clone(), "status", &["--all", "--json"]);
        assert_eq!(runner.code, EXIT_OK);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["threads"].as_array().unwrap().len(), 2);
        assert_eq!(value["bots"].as_array().unwrap().len(), 2);
        assert_eq!(mock.calls()[0].1, json!({}));
    }

    #[test]
    fn stop_and_wait_timeout_map_exit_codes_and_json() {
        let mock = MockAccess::sequence(vec![Ok(json!({"sessionId":5,"stopped":true}))]);
        let runner = run_mock(mock.clone(), "stop", &["5", "--json"]);
        assert_eq!(runner.code, EXIT_OK);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["sessionId"], 5);
        assert_eq!(value["stopped"], true);
        assert_eq!(
            mock.calls()[0],
            ("sessions.stop".into(), json!({"sessionId":5}))
        );

        let busy = json!({
            "sessionId": 9,
            "title": "Stuck",
            "busy": true,
            "turns": [{"turnId":"u1","user":{"text":"go"},"assistant":null}],
            "nextBefore": null,
        });
        let mock = MockAccess::handler(move |action, _| match action {
            "sessions.read" => Ok(busy.clone()),
            _ => Err(format!("unexpected bridge call: {action}")),
        });
        let runner = run_mock(mock, "wait", &["9", "--timeout", "0.02", "--json"]);
        assert_eq!(
            runner.code,
            EXIT_TIMEOUT,
            "{}",
            runner.stdout + &runner.stderr
        );
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], false);
        assert_eq!(value["timeout"], true);
        assert_eq!(value["sessionId"], 9);
        assert!(value["error"]
            .as_str()
            .unwrap()
            .contains("Timed out after 0.02s"));
    }

    #[test]
    fn wait_settles_through_events_run_and_reports_errors() {
        let mock = MockAccess::sequence(vec![
            Ok(json!({
                "sessionId": 9,
                "title": "Work",
                "busy": true,
                "turns": [{"turnId":"u1","user":{"text":"go"},"assistant":null}],
                "nextBefore": null,
            })),
            Ok(json!({"event": {"type":"session.idle","sessionId":9,"title":"Work"}})),
            Ok(json!({
                "sessionId": 9,
                "title": "Work",
                "busy": false,
                "turns": [{"turnId":"u1","user":{"text":"go"},"assistant":{"text":"All done"}}],
                "nextBefore": null,
            })),
        ]);
        let runner = run_mock(mock, "wait", &["9", "--timeout", "5", "--json"]);
        assert_eq!(runner.code, EXIT_OK, "{}", runner.stdout + &runner.stderr);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["sessionId"], 9);
        assert_eq!(value["title"], "Work");
        assert_eq!(value["busy"], false);
        assert_eq!(value["settled"], true);

        let mock = MockAccess::sequence(vec![Err("Project directory does not exist: /x".into())]);
        let runner = run_mock(mock, "run", &["hi", "--project", "/x", "--json"]);
        assert_eq!(runner.code, EXIT_ERROR);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"], "Project directory does not exist: /x");
        assert!(runner.stderr.is_empty());
    }

    #[test]
    fn export_paginates_long_messages_and_writes_both_formats() {
        let long = format!("{}END", "a".repeat(6000));
        let first_chunk: String = long.chars().take(6000).collect();
        let second_chunk: String = long.chars().skip(6000).collect();
        let page_newest = json!({
            "sessionId": 12,
            "title": "Fix bug",
            "busy": false,
            "turns": [{
                "turnId": "u2",
                "user": {"text": "Second"},
                "assistant": {
                    "text": first_chunk,
                    "truncated": true,
                    "nextCharOffset": 6000,
                    "totalChars": 6003,
                },
                "earlierAssistantMessages": 0,
            }],
            "nextBefore": "u2",
        });
        let page_rest = json!({
            "sessionId": 12,
            "title": "Fix bug",
            "turns": [{
                "turnId": "u2",
                "user": {"text": ""},
                "assistant": {"text": second_chunk, "truncated": false},
                "earlierAssistantMessages": 0,
            }],
        });
        let page_oldest = json!({
            "sessionId": 12,
            "title": "Fix bug",
            "turns": [{
                "turnId": "u1",
                "user": {"text": "First"},
                "assistant": {"text": "Old answer"},
                "earlierAssistantMessages": 2,
            }],
            "nextBefore": null,
        });
        let responses = vec![Ok(page_newest), Ok(page_rest), Ok(page_oldest)];
        let mock = MockAccess::sequence(responses);
        let dir = std::env::temp_dir().join(format!("native-cli-export-{}", crate::bot::new_id()));
        let dir_arg = dir.to_string_lossy().into_owned();
        let runner = run_mock(
            mock.clone(),
            "export",
            &["12", &dir_arg, "--format", "both", "--json"],
        );
        assert_eq!(runner.code, EXIT_OK, "{}", runner.stdout + &runner.stderr);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["sessionId"], 12);
        assert_eq!(value["title"], "Fix bug");
        assert_eq!(value["turns"], 2);
        let files = value["files"].as_array().unwrap();
        assert_eq!(files.len(), 2);
        let md_path = dir.join("thread-12.md");
        let json_path = dir.join("thread-12.json");
        assert!(md_path.exists());
        assert!(json_path.exists());
        let markdown = std::fs::read_to_string(&md_path).unwrap();
        assert!(markdown.starts_with("# Fix bug\n"));
        assert!(markdown.contains("## Turn 1"));
        assert!(markdown.contains("Old answer"));
        assert!(markdown.contains("## Turn 2"));
        assert!(markdown.contains(&long));
        let document: Value =
            serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
        assert_eq!(document["sessionId"], 12);
        let turns = document["turns"].as_array().unwrap();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0]["turnId"], "u1");
        assert_eq!(turns[0]["earlierAssistantMessages"], 2);
        assert_eq!(turns[1]["user"], "Second");
        assert_eq!(turns[1]["assistant"], long);

        let calls = mock.calls();
        assert_eq!(calls.len(), 3);
        assert!(calls[0].1.get("before").is_none());
        assert_eq!(calls[1].1["charOffset"], 6000);
        assert!(calls[1].1.get("before").is_none());
        assert_eq!(calls[2].1["before"], "u2");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn automations_run_waits_reports_failures_and_times_out() {
        let mock = MockAccess::sequence(vec![
            Ok(json!({
                "accepted": true,
                "alreadyRunning": false,
                "runId": "run-1",
                "automationId": "a1",
                "automation": {"id": "a1", "name": "Nightly"},
            })),
            Ok(json!({"automation": {}, "runs": [{"id":"run-1","status":"running"}]})),
            Ok(
                json!({"automation": {}, "runs": [{"id":"run-1","status":"succeeded","sessionId":"12"}]}),
            ),
        ]);
        let runner = run_mock(
            mock.clone(),
            "automations",
            &["run", "a1", "--wait", "--timeout", "5", "--json"],
        );
        assert_eq!(runner.code, EXIT_OK, "{}", runner.stdout + &runner.stderr);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["automationId"], "a1");
        assert_eq!(value["name"], "Nightly");
        assert_eq!(value["runId"], "run-1");
        assert_eq!(value["waited"], true);
        assert_eq!(value["completed"], true);
        assert_eq!(value["status"], "succeeded");
        assert_eq!(value["sessionId"], "12");
        let calls = mock.calls();
        let actions: Vec<&str> = calls.iter().map(|(action, _)| action.as_str()).collect();
        assert_eq!(
            actions,
            ["automations.run", "automations.read", "automations.read"]
        );

        let mock = MockAccess::sequence(vec![
            Ok(json!({
                "accepted": true,
                "alreadyRunning": false,
                "runId": "run-2",
                "automationId": "a1",
                "automation": {"id": "a1", "name": "Nightly"},
            })),
            Ok(
                json!({"automation": {}, "runs": [{"id":"run-2","status":"failed","error":"boom"}]}),
            ),
        ]);
        let runner = run_mock(mock, "automations", &["run", "a1", "--wait", "--json"]);
        assert_eq!(runner.code, EXIT_ERROR);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"], "boom");
        assert_eq!(value["status"], "failed");
        assert_eq!(value["runId"], "run-2");

        let mock = MockAccess::handler(|action, _| match action {
            "automations.run" => Ok(json!({
                "accepted": true,
                "alreadyRunning": false,
                "runId": "run-3",
                "automationId": "a1",
                "automation": {"id": "a1", "name": "Nightly"},
            })),
            "automations.read" => Ok(json!({
                "automation": {},
                "runs": [{"id":"run-3","status":"running"}],
            })),
            _ => Err(format!("unexpected bridge call: {action}")),
        });
        let runner = run_mock(
            mock,
            "automations",
            &["run", "a1", "--wait", "--timeout", "0.03", "--json"],
        );
        assert_eq!(
            runner.code,
            EXIT_TIMEOUT,
            "{}",
            runner.stdout + &runner.stderr
        );
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], false);
        assert_eq!(value["timeout"], true);
        assert_eq!(value["runId"], "run-3");
        assert_eq!(value["status"], "running");

        let mock = MockAccess::sequence(vec![Ok(json!({
            "accepted": true,
            "alreadyRunning": false,
            "runId": "run-4",
            "automationId": "a1",
            "automation": {"id": "a1", "name": "Nightly"},
        }))]);
        let runner = run_mock(mock, "automations", &["run", "a1", "--json"]);
        assert_eq!(runner.code, EXIT_OK);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["runId"], "run-4");
        assert_eq!(value["waited"], false);
        assert_eq!(value["completed"], false);
    }

    #[test]
    fn thread_notes_cli_lists_adds_updates_and_deletes() {
        let Ok(Command::ThreadNotes(list)) = parse_command(
            "thread-notes",
            &["list".to_owned(), "7".to_owned(), "--json".to_owned()],
        ) else {
            panic!("thread-notes list should parse");
        };
        assert_eq!(list.op, ThreadNotesOp::List);
        assert_eq!(list.session, "7");
        assert!(list.json);

        let Ok(Command::ThreadNotes(update)) = parse_command(
            "thread-notes",
            &[
                "update".to_owned(),
                "--session".to_owned(),
                "7".to_owned(),
                "--id".to_owned(),
                "tnote-1".to_owned(),
                "--text".to_owned(),
                "Keep the API stable".to_owned(),
                "--json".to_owned(),
            ],
        ) else {
            panic!("thread-notes update should parse flags");
        };
        assert_eq!(update.op, ThreadNotesOp::Update);
        assert_eq!(update.session, "7");
        assert_eq!(update.id.as_deref(), Some("tnote-1"));
        assert_eq!(update.text.as_deref(), Some("Keep the API stable"));

        let Ok(Command::ThreadNotes(delete)) = parse_command(
            "thread-notes",
            &[
                "delete".to_owned(),
                "thread-uuid".to_owned(),
                "tnote-2".to_owned(),
            ],
        ) else {
            panic!("thread-notes delete should parse positionals");
        };
        assert_eq!(delete.op, ThreadNotesOp::Delete);
        assert_eq!(delete.session, "thread-uuid");
        assert_eq!(delete.id.as_deref(), Some("tnote-2"));

        assert!(matches!(
            parse_command("thread-notes", &["--help".to_owned()]),
            Ok(Command::Help(_))
        ));
        assert!(parse_command("thread-notes", &["bogus".to_owned()]).is_err());
        assert!(parse_command("thread-notes", &["add".to_owned(), "7".to_owned()]).is_err());
        assert!(parse_command(
            "thread-notes",
            &["delete".to_owned(), "7".to_owned(), "tnote-1".to_owned()]
        )
        .is_ok());
        assert!(parse_command(
            "thread-notes",
            &[
                "update".to_owned(),
                "7".to_owned(),
                "--text".to_owned(),
                "x".to_owned()
            ]
        )
        .is_err());

        let mock = MockAccess::handler(|action, input| {
            assert_eq!(action, "sessions.notes.list");
            assert_eq!(input, &json!({"sessionId": 7}));
            Ok(json!({"sessionId": 7, "notes": [{"id": "tnote-1", "text": "Keep the API stable"}]}))
        });
        let runner = run_mock(mock, "thread-notes", &["list", "7", "--json"]);
        assert_eq!(runner.code, EXIT_OK, "{}", runner.stderr);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["notes"][0]["id"], "tnote-1");

        let mock = MockAccess::handler(|action, input| {
            assert_eq!(action, "sessions.notes.add");
            assert_eq!(input, &json!({"sessionId": 7, "text": "Keep API stable"}));
            Ok(json!({
                "sessionId": 7,
                "note": {"id": "tnote-1", "text": "Keep API stable"},
                "notes": [{"id": "tnote-1", "text": "Keep API stable"}],
            }))
        });
        let runner = run_mock(
            mock,
            "thread-notes",
            &["add", "7", "Keep API stable", "--json"],
        );
        assert_eq!(runner.code, EXIT_OK, "{}", runner.stderr);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["note"]["id"], "tnote-1");

        let mock = MockAccess::handler(|action, input| {
            assert_eq!(action, "sessions.notes.update");
            assert_eq!(
                input,
                &json!({"sessionId": 7, "id": "tnote-1", "text": "Keep API documented"})
            );
            Ok(json!({
                "sessionId": 7,
                "note": {"id": "tnote-1", "text": "Keep API documented"},
                "notes": [{"id": "tnote-1", "text": "Keep API documented"}],
            }))
        });
        let runner = run_mock(
            mock,
            "thread-notes",
            &[
                "update",
                "--session",
                "7",
                "--id",
                "tnote-1",
                "--text",
                "Keep API documented",
                "--json",
            ],
        );
        assert_eq!(runner.code, EXIT_OK, "{}", runner.stderr);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["note"]["text"], "Keep API documented");

        let mock = MockAccess::handler(|action, input| {
            assert_eq!(action, "sessions.notes.delete");
            assert_eq!(input, &json!({"sessionId": "thread-uuid", "id": "tnote-2"}));
            Ok(json!({"sessionId": 9, "deleted": true, "id": "tnote-2", "notes": []}))
        });
        let runner = run_mock(
            mock,
            "thread-notes",
            &["delete", "thread-uuid", "tnote-2", "--json"],
        );
        assert_eq!(runner.code, EXIT_OK, "{}", runner.stderr);
        let value = parse_json(&runner.stdout);
        assert_eq!(value["deleted"], true);
        assert_eq!(value["sessionId"], 9);
    }

    #[test]
    fn inbox_commands_map_to_the_two_actions() {
        let parse = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
            parse_command("inbox", &args)
        };
        let Ok(Command::Inbox(list)) = parse(&["list", "--kind", "approval", "--session", "7"])
        else {
            panic!("inbox list should parse");
        };
        assert_eq!(list.action, "inbox.list");
        assert_eq!(list.input, json!({"kind":"approval","sessionId":7}));
        let Ok(Command::Inbox(choose)) = parse(&["choose", "chat_card:1:c", "Ship", "it"]) else {
            panic!("inbox choose should parse");
        };
        assert_eq!(
            choose.input,
            json!({"id":"chat_card:1:c","action":"choose","option":"Ship it"})
        );
        let Ok(Command::Inbox(answer)) = parse(&[
            "answer",
            "ask_user:1:q",
            "--answers",
            r#"{"channel":"beta"}"#,
        ]) else {
            panic!("inbox answer should parse");
        };
        assert_eq!(answer.input["answers"], json!({"channel":"beta"}));
        for bad in [
            &[][..],
            &["approve", "x"],
            &["allow"],
            &["allow", "x", "extra"],
            &["answer", "x"],
            &["choose", "x"],
            &["list", "extra"],
            &["deny", "x", "--kind", "approval"],
        ] {
            assert!(matches!(parse(bad), Err(Failure::Usage(_))), "{bad:?}");
        }
        assert_eq!(inbox_text(&json!({"items":[]})), "Nothing needs you.");
        let text = inbox_text(&json!({"total":2,"items":[{
            "id":"provider:1:a","kind":"approval","title":"Run a command?","age":"4m",
            "group":{"label":"Deploy"},"summary":"git push","actions":["deny"]
        }]}));
        assert!(text.contains("provider:1:a  [approval] Run a command? (Deploy, 4m)"));
        assert!(text.contains("actions: deny"));
        assert!(text.contains("1 more not shown"));
    }
}
