//! Human-readable interpretation of provider-injected transcript notices.
//!
//! OMP (and compatible providers) deliver background job results and
//! supervised-process updates as custom messages. Their wire text mixes
//! `<system-notice>` XML, raw shell commands and process exit codes. This
//! module turns those payloads into a small semantic card without touching
//! the stored transcript. Unrecognized text is preserved verbatim.
use super::Interjection;
use crate::tool::{ToolCall, ToolState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Job,
    Process,
    Advisor,
    Reminder,
    Info,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeStatus {
    Info,
    Running,
    Completed,
    Failed,
    Cancelled,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeCard {
    pub kind: NoticeKind,
    /// Generic card heading kept for the transcript and ARIA fallbacks.
    pub title: String,
    /// Human title derived from the command (`Cargo check`, `npm run build`),
    /// or the job/process name when no command is known.
    pub job_title: Option<String>,
    pub subject: Option<String>,
    pub status: NoticeStatus,
    pub status_label: String,
    pub summary: String,
    pub command: Option<String>,
    pub detail: String,
    pub exit_code: Option<i32>,
    pub hint: Option<String>,
    pub meta: Option<String>,
}

/// The call that sent a job to the background. A job's report only carries
/// its name, so this is where an evaluated script keeps its title and code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobLaunch {
    /// The job's name, as its later report repeats it.
    pub name: String,
    pub title: Option<String>,
    pub command: String,
    /// Set for an evaluated script, `None` for a shell command.
    pub language: Option<String>,
}

impl JobLaunch {
    pub fn read(call: &ToolCall) -> Option<Self> {
        let receipt = call
            .output
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())?
            .trim()
            .strip_prefix("[backgrounded as ")?;
        let end = [",", " (", "]"]
            .iter()
            .filter_map(|mark| receipt.find(mark))
            .min()?;
        let name = receipt[..end].trim();
        let input: serde_json::Value = serde_json::from_str(&call.input).ok()?;
        let text = |key: &str| {
            input[key]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        let (command, language) = match text("command") {
            Some(command) => (command, None),
            None => (text("code")?, text("language")),
        };
        (!name.is_empty()).then(|| Self {
            name: name.to_owned(),
            title: text("title"),
            command,
            language,
        })
    }
}

/// The part of a script that says what it does, on one line: the first
/// command after the directory changes, exports and shell options.
pub fn readable_command(command: &str) -> Option<String> {
    const MAX_CHARS: usize = 200;
    let mut fallback = None;
    for raw in command.lines() {
        let mut rest = raw.trim();
        if rest.is_empty() || rest.starts_with('#') {
            continue;
        }
        fallback.get_or_insert(rest);
        while !rest.is_empty() {
            let segment = first_simple_segment(rest);
            let tokens = command_tokens(&segment);
            let setup = tokens.iter().all(|token| is_env_assignment(token))
                || matches!(
                    tokens[0].as_str(),
                    "cd" | "export" | "set" | "source" | "pushd"
                );
            if !setup {
                return Some(shorten(rest, MAX_CHARS));
            }
            let after = &rest[segment.len()..];
            // A pipe or an alternative belongs to the command before it.
            let Some(next) = after.strip_prefix("&&").or_else(|| after.strip_prefix(';')) else {
                break;
            };
            rest = next.trim_start();
        }
    }
    fallback.map(|line| shorten(line, MAX_CHARS))
}

pub fn interpret(note: &Interjection) -> NoticeCard {
    let stripped = unwrap_system_tags(&note.text);
    let unwrapped = stripped != note.text;
    let inner = stripped.trim();
    let custom = note.custom_type.trim();
    let kind = custom.to_ascii_lowercase();

    if kind == "advisor" {
        let (status, status_label) = match note.severity.as_deref() {
            Some("blocker") => (NoticeStatus::Failed, "Blocker"),
            Some("concern") => (NoticeStatus::Warning, "Concern"),
            Some("nit") => (NoticeStatus::Info, "Nit"),
            _ => (NoticeStatus::Info, "Review"),
        };
        return NoticeCard {
            kind: NoticeKind::Advisor,
            title: "Advisor".into(),
            job_title: Some("Advisor".into()),
            subject: None,
            status,
            status_label: status_label.into(),
            summary: String::new(),
            command: None,
            detail: if unwrapped {
                inner.to_owned()
            } else {
                note.text.clone()
            },
            exit_code: None,
            hint: None,
            meta: None,
        };
    }

    if matches!(
        kind.as_str(),
        "async-result" | "async-notify" | "custom" | "" | "notice"
    ) && inner.starts_with("Background job ")
    {
        if let Some(card) = parse_job(inner, &kind) {
            return card;
        }
    }
    if kind == "launch-completion" || kind.is_empty() {
        if let Some(card) = parse_process(inner) {
            return card;
        }
    }

    let plain_detail = if unwrapped {
        inner.to_owned()
    } else {
        note.text.clone()
    };
    let title = match kind.as_str() {
        "async-result" | "async-notify" => "Background job".to_owned(),
        "launch-completion" => "Supervised process".to_owned(),
        "custom" | "" | "notice" => "Notice".to_owned(),
        "system-notice" | "system-reminder" => "Notice".to_owned(),
        other => humanize(other),
    };
    let kind = match kind.as_str() {
        "async-result" | "async-notify" => NoticeKind::Job,
        "launch-completion" => NoticeKind::Process,
        "system-reminder" => NoticeKind::Reminder,
        _ => NoticeKind::Info,
    };
    NoticeCard {
        kind,
        title: if title.is_empty() {
            "Notice".into()
        } else {
            title
        },
        job_title: None,
        subject: None,
        status: NoticeStatus::Info,
        status_label: "Notice".into(),
        summary: String::new(),
        command: None,
        detail: plain_detail,
        exit_code: None,
        hint: None,
        meta: None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phrase {
    Running,
    Completed,
    Failed,
    Cancelled,
}

/// Phrases OMP appends after `Background job <name> (<command>)`.
const JOB_PHRASES: &[(&str, Phrase)] = &[
    ("is still running.", Phrase::Running),
    ("is still running", Phrase::Running),
    ("is running.", Phrase::Running),
    ("has completed.", Phrase::Completed),
    ("has completed", Phrase::Completed),
    ("completed.", Phrase::Completed),
    ("completed", Phrase::Completed),
    ("has finished.", Phrase::Completed),
    ("finished.", Phrase::Completed),
    ("has failed.", Phrase::Failed),
    ("has failed", Phrase::Failed),
    ("failed.", Phrase::Failed),
    ("failed", Phrase::Failed),
    ("has been cancelled.", Phrase::Cancelled),
    ("was cancelled.", Phrase::Cancelled),
    ("was canceled.", Phrase::Cancelled),
    ("was stopped.", Phrase::Cancelled),
    ("stopped.", Phrase::Cancelled),
];

fn match_job_phrase(rest: &str) -> Option<(Phrase, &str)> {
    for &(prefix, status) in JOB_PHRASES {
        if let Some(tail) = rest.strip_prefix(prefix) {
            // Avoid treating "failed" inside a longer word (e.g. "failures")
            // as the status phrase.
            let next = tail.chars().next();
            if next.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            return Some((status, tail));
        }
    }
    None
}

fn parse_job(inner: &str, custom_type: &str) -> Option<NoticeCard> {
    let after = inner.strip_prefix("Background job ")?;
    // A job without a command has its status right after the name; whatever
    // parentheses follow belong to its output.
    let name_end = after.find(['(', '\n']).unwrap_or(after.len());
    let mut split = after[..name_end]
        .char_indices()
        .filter(|(ix, ch)| *ix > 0 && ch.is_whitespace())
        .find_map(|(ix, _)| {
            let (status, rest) = match_job_phrase(after[ix..].trim_start())?;
            Some((ix, status, rest))
        });
    // The command can span several lines, so look for the status phrase after
    // its closing parenthesis anywhere before the output.
    if split.is_none() {
        split = after
            .char_indices()
            .filter(|(_, ch)| *ch == ')')
            .find_map(|(ix, _)| {
                let (status, rest) = match_job_phrase(after[ix + 1..].trim_start())?;
                Some((ix + 1, status, rest))
            });
    }
    let (before_end, phrase_status, rest) = split?;
    let before = after[..before_end].trim_end();
    let (name, command) = if let Some(open) = before.find('(') {
        let name = before[..open].trim();
        let inside = &before[open + 1..];
        let command = inside.strip_suffix(')').unwrap_or(inside).trim();
        (
            if name.is_empty() {
                "Background job"
            } else {
                name
            },
            (!command.is_empty()).then(|| command.to_owned()),
        )
    } else {
        (
            if before.trim().is_empty() {
                "Background job"
            } else {
                before.trim()
            },
            None,
        )
    };

    let mut remaining = rest.trim_start();
    let mut meta = None;
    if remaining.starts_with("Its output matched ") {
        // The matched-output descriptor lives on the rest of the status line;
        // only the output lines beneath it belong to the card detail.
        let line_end = remaining.find('\n').unwrap_or(remaining.len());
        let head = &remaining[..line_end];
        if let Some(spec) = head.strip_prefix("Its output matched ") {
            let pattern = if let Some(body) = spec.strip_prefix('/') {
                body.rfind("/:")
                    .map(|close| body[..close].to_owned())
                    .unwrap_or_else(|| spec.trim_end_matches(':').to_owned())
            } else {
                spec.trim_end_matches(':').to_owned()
            };
            let pattern = pattern.trim();
            meta = Some(if pattern.is_empty() {
                "Matched output".to_owned()
            } else {
                pattern.to_owned()
            });
        }
        remaining = if line_end < remaining.len() {
            &remaining[line_end..]
        } else {
            ""
        };
    }

    let mut lines = Vec::new();
    for line in remaining.lines() {
        let trimmed = line.trim();
        if trimmed == "Resume your work using the result below."
            || trimmed.starts_with("Its output matched ")
        {
            continue;
        }
        lines.push(line.trim_end_matches('\r').trim_end());
    }
    while lines.first().is_some_and(|line| line.trim().is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    let detail = lines.join("\n");
    let exit_code = trailing_exit_code(&detail);
    let status = match phrase_status {
        Phrase::Running => NoticeStatus::Running,
        Phrase::Cancelled => NoticeStatus::Cancelled,
        Phrase::Failed => NoticeStatus::Failed,
        Phrase::Completed => match exit_code {
            Some(code) if code != 0 => NoticeStatus::Failed,
            _ => NoticeStatus::Completed,
        },
    };
    let status_label = match status {
        NoticeStatus::Running => "Running",
        NoticeStatus::Completed => "Completed",
        NoticeStatus::Failed => "Failed",
        NoticeStatus::Cancelled => "Stopped",
        NoticeStatus::Warning => "Warning",
        NoticeStatus::Info => "Update",
    };
    let title = match status {
        NoticeStatus::Running => "Background job running",
        NoticeStatus::Completed => "Background job completed",
        NoticeStatus::Failed => "Background job failed",
        NoticeStatus::Cancelled => "Background job stopped",
        _ => "Background job",
    };
    let summary = match status {
        NoticeStatus::Running => {
            if custom_type == "async-notify" {
                format!("{name} is still running")
            } else {
                format!("{name} is running")
            }
        }
        NoticeStatus::Completed => format!("{name} completed"),
        NoticeStatus::Failed => match exit_code {
            Some(code) => format!("{name} failed with exit code {code}"),
            None => format!("{name} failed"),
        },
        NoticeStatus::Cancelled => format!("{name} was stopped"),
        _ => name.to_owned(),
    };
    let job_title = derive_job_title(name, command.as_deref());
    Some(NoticeCard {
        kind: NoticeKind::Job,
        title: title.into(),
        job_title: Some(job_title),
        subject: Some(name.into()),
        status,
        status_label: status_label.into(),
        summary,
        command,
        detail,
        exit_code,
        hint: exit_code.and_then(exit_hint).map(str::to_owned),
        meta,
    })
}

fn parse_process(inner: &str) -> Option<NoticeCard> {
    let mut lines = inner.lines();
    let first = loop {
        let line = lines.next()?;
        if !line.trim().is_empty() {
            break line.trim();
        }
    };
    let after = first
        .strip_prefix("Supervised process ")
        .or_else(|| first.strip_prefix("Background process "))?;
    let (name, phrase) = match after.find(char::is_whitespace) {
        Some(at) => (&after[..at], after[at..].trim()),
        None => (after.trim(), ""),
    };
    if name.is_empty() {
        return None;
    }
    let phrase = phrase.trim_end_matches('.').trim();
    let lower = phrase.to_ascii_lowercase();
    let exit_code = extract_exit_code(phrase);
    let status = if lower.starts_with("failed") {
        NoticeStatus::Failed
    } else if lower.starts_with("completed")
        || lower.starts_with("succeeded")
        || lower.starts_with("finished")
    {
        NoticeStatus::Completed
    } else if lower.starts_with("stopped")
        || lower.starts_with("cancelled")
        || lower.starts_with("canceled")
        || lower.starts_with("terminated")
    {
        NoticeStatus::Cancelled
    } else if lower.starts_with("started") || lower.starts_with("running") {
        NoticeStatus::Running
    } else if let Some(code) = exit_code {
        if code == 0 {
            NoticeStatus::Completed
        } else {
            NoticeStatus::Failed
        }
    } else {
        NoticeStatus::Info
    };
    let status_label = match status {
        NoticeStatus::Completed => "Completed",
        NoticeStatus::Failed => "Failed",
        NoticeStatus::Cancelled => "Stopped",
        NoticeStatus::Running => "Running",
        NoticeStatus::Warning => "Warning",
        NoticeStatus::Info => "Update",
    };
    let title = match status {
        NoticeStatus::Completed => "Supervised process completed",
        NoticeStatus::Failed => "Supervised process failed",
        NoticeStatus::Cancelled => "Supervised process stopped",
        NoticeStatus::Running => "Supervised process started",
        _ => "Supervised process",
    };
    let summary = match status {
        NoticeStatus::Completed => match exit_code {
            Some(0) => format!("{name} exited with code 0"),
            Some(code) => format!("{name} completed with exit code {code}"),
            None => format!("{name} completed"),
        },
        NoticeStatus::Failed => match exit_code {
            Some(code) => format!("{name} exited with code {code}"),
            None => format!("{name} failed"),
        },
        NoticeStatus::Cancelled => match exit_code {
            Some(code) => format!("{name} stopped with exit code {code}"),
            None => format!("{name} was stopped"),
        },
        NoticeStatus::Running => format!("{name} is running"),
        _ => {
            if phrase.is_empty() {
                format!("{name} updated")
            } else {
                format!("{name} {phrase}")
            }
        }
    };
    let detail_lines: Vec<&str> = lines
        .map(|line| line.trim_end_matches('\r').trim_end())
        .collect();
    let detail = detail_lines.join("\n").trim().to_owned();
    Some(NoticeCard {
        kind: NoticeKind::Process,
        title: title.into(),
        job_title: Some(name.to_owned()),
        subject: Some(name.into()),
        status,
        status_label: status_label.into(),
        summary,
        command: None,
        detail,
        exit_code,
        hint: exit_code.and_then(exit_hint).map(str::to_owned),
        meta: None,
    })
}

impl NoticeCard {
    /// Whether this notice reports work the agent sent to the background, as
    /// opposed to a note someone wrote.
    pub fn is_job(&self) -> bool {
        matches!(self.kind, NoticeKind::Job | NoticeKind::Process)
    }

    /// The job as the shell call it stands for, so background work reads in
    /// the same words as the commands beside it. Output is left out.
    pub fn as_call(&self) -> ToolCall {
        let mut call = ToolCall::new(self.subject.as_deref().unwrap_or("job"), "Bash");
        if let Some(command) = &self.command {
            call.input = serde_json::json!({ "command": command }).to_string();
        }
        call.state = match self.status {
            NoticeStatus::Running => ToolState::Running,
            NoticeStatus::Failed => ToolState::Failed,
            NoticeStatus::Cancelled => ToolState::Cancelled,
            _ => ToolState::Completed,
        };
        call
    }

    /// What a finished job came to, in one line: its test counts, Cargo's
    /// `Finished` line or the last thing it printed.
    pub fn outcome(&self) -> Option<String> {
        let lines = self.highlights();
        if let Some(tests) = lines
            .iter()
            .find_map(|line| line.split_once("test result:").map(|(_, rest)| rest))
        {
            let counts = tests.split_once(". ").map_or(tests, |(_, counts)| counts);
            let counts: Vec<&str> = counts
                .split(';')
                .map(str::trim)
                .filter(|count| {
                    !count.is_empty()
                        && (count.ends_with(" passed") || !count.starts_with("0 "))
                        && !count.ends_with(" filtered out")
                        && !count.starts_with("finished in")
                })
                .collect();
            if !counts.is_empty() {
                return Some(counts.join(" \u{b7} "));
            }
        }
        lines
            .iter()
            .find(|line| line.starts_with("Finished "))
            .or(lines.last())
            .filter(|line| !is_exit_line(line))
            .cloned()
    }

    /// Key lines from the output for the collapsed preview: test summaries,
    /// Cargo's `Finished` line, error/panic lines and the last meaningful
    /// line. Never dumps the full output.
    pub fn highlights(&self) -> Vec<String> {
        const MAX_LINES: usize = 3;
        const MAX_CHARS: usize = 140;
        if !matches!(self.kind, NoticeKind::Job | NoticeKind::Process)
            || self.detail.trim().is_empty()
        {
            return Vec::new();
        }
        let cleaned: Vec<String> = self
            .detail
            .lines()
            .map(|line| strip_ansi(line).trim().to_owned())
            .filter(|line| !line.is_empty())
            .collect();
        if cleaned.is_empty() {
            return Vec::new();
        }
        let substantive: Vec<&str> = cleaned
            .iter()
            .map(String::as_str)
            .filter(|line| !is_exit_line(line))
            .collect();
        let source = if substantive.is_empty() {
            cleaned.iter().map(String::as_str).collect()
        } else {
            substantive
        };
        let mut picked: Vec<String> = Vec::new();
        if let Some(line) = source
            .iter()
            .rev()
            .find(|line| line.to_ascii_lowercase().contains("test result:"))
        {
            push_highlight(&mut picked, line, MAX_CHARS, MAX_LINES);
        }
        if let Some(line) = source
            .iter()
            .rev()
            .find(|line| line.starts_with("Finished ") || line.starts_with("Finished`"))
        {
            push_highlight(&mut picked, line, MAX_CHARS, MAX_LINES);
        }
        if self.status == NoticeStatus::Failed {
            if let Some(line) = source.iter().find(|line| is_error_line(line)) {
                push_highlight(&mut picked, line, MAX_CHARS, MAX_LINES);
            }
            if let Some(line) = source.iter().rev().find(|line| is_error_line(line)) {
                push_highlight(&mut picked, line, MAX_CHARS, MAX_LINES);
            }
        }
        if picked.len() < 2 {
            if let Some(line) = source.iter().rev().find(|line| is_error_line(line)) {
                push_highlight(&mut picked, line, MAX_CHARS, MAX_LINES);
            }
        }
        if let Some(line) = source.last() {
            push_highlight(&mut picked, line, MAX_CHARS, MAX_LINES);
        }
        if picked.is_empty() {
            if let Some(line) = cleaned.last() {
                push_highlight(&mut picked, line, MAX_CHARS, MAX_LINES);
            }
        }
        picked
    }
}

fn push_highlight(picked: &mut Vec<String>, line: &str, max_chars: usize, max_lines: usize) {
    let text = shorten(line.trim(), max_chars);
    if !text.is_empty() && picked.len() < max_lines && !picked.contains(&text) {
        picked.push(text);
    }
}

fn shorten(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for code in chars.by_ref() {
                if code.is_ascii_alphabetic() || code == '~' {
                    break;
                }
            }
        } else if ch != '\r' {
            out.push(ch);
        }
    }
    out
}

fn is_exit_line(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("exit") else {
        return false;
    };
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    rest.parse::<i32>().is_ok()
}

fn is_error_line(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    lower.starts_with("error")
        || lower.contains("error[")
        || lower.contains("panicked at")
        || lower.starts_with("fatal")
        || lower.starts_with("failures:")
        || lower == "failed"
        || lower.starts_with("failed ")
        || lower.ends_with(" failed")
        || lower.contains(": error")
        || lower.contains("syntaxerror")
        || lower.contains("cannot find")
        || lower.contains("not found")
        || lower.contains("exception")
}

fn is_env_assignment(token: &str) -> bool {
    let Some((key, _)) = token.split_once('=') else {
        return false;
    };
    let mut chars = key.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn first_simple_segment(line: &str) -> String {
    let mut out = String::new();
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
                out.push(ch);
            }
            Some(_) => out.push(ch),
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
                out.push(ch);
            }
            None if ch == ';' || ch == '|' => break,
            None if ch == '&' && chars.peek() == Some(&'&') => break,
            None => out.push(ch),
        }
    }
    out
}

fn command_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in line.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => current.push(ch),
            None if ch == '\'' || ch == '"' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn command_segment(command: &str) -> Option<Vec<String>> {
    for raw in command.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("set -")
            || lower.starts_with("export ")
            || lower.starts_with("cd ")
            || lower.starts_with("source ")
            || lower.starts_with("pushd ")
        {
            continue;
        }
        let segment = first_simple_segment(line);
        let mut tokens = command_tokens(&segment);
        while let Some(first) = tokens.first() {
            if is_env_assignment(first)
                || matches!(
                    first.as_str(),
                    "env" | "exec" | "command" | "time" | "sudo" | "nohup"
                )
            {
                tokens.remove(0);
                while tokens
                    .first()
                    .is_some_and(|token| token.starts_with('-') || is_env_assignment(token))
                {
                    tokens.remove(0);
                }
            } else {
                break;
            }
        }
        if tokens.first().is_some_and(|token| !token.is_empty()) {
            return Some(tokens);
        }
    }
    None
}

fn derive_job_title(name: &str, command: Option<&str>) -> String {
    if let Some(title) = command.and_then(command_title) {
        return title;
    }
    let name = name.trim();
    if name.is_empty() {
        "Background job".into()
    } else {
        humanize(name)
    }
}

fn command_title(command: &str) -> Option<String> {
    let tokens = command_segment(command)?;
    let exe = tokens.first()?.trim();
    let raw_base = exe.rsplit(['/', '\\']).next().unwrap_or(exe);
    let base = raw_base
        .trim_end_matches(".exe")
        .trim_end_matches(".cmd")
        .trim_end_matches(".bat")
        .to_ascii_lowercase();
    if base.is_empty() {
        return None;
    }
    let sub = |ix: usize| {
        tokens
            .get(ix)
            .map(String::as_str)
            .filter(|arg| !arg.starts_with('-'))
    };
    let title = match base.as_str() {
        "cargo" => {
            const KNOWN: &[&str] = &[
                "check", "test", "build", "clippy", "fmt", "run", "doc", "bench", "update",
                "install", "add", "remove", "publish", "nextest",
            ];
            match sub(1) {
                Some(command) if KNOWN.contains(&command.to_ascii_lowercase().as_str()) => {
                    format!("Cargo {}", command.to_ascii_lowercase())
                }
                _ => "Cargo".into(),
            }
        }
        "npm" | "pnpm" | "yarn" | "bun" => match (sub(1), sub(2)) {
            (Some("run"), Some(script)) => format!("{base} run {script}"),
            (Some(command), _) => format!("{base} {command}"),
            _ => base.clone(),
        },
        "npx" | "bunx" => match sub(1) {
            Some(pkg) => format!("npx {}", pkg.rsplit('/').next().unwrap_or(pkg)),
            None => "npx".into(),
        },
        "node" => match sub(1) {
            Some(script) => format!(
                "node {}",
                script.rsplit(['/', '\\']).next().unwrap_or(script)
            ),
            None => "node".into(),
        },
        "git" => match sub(1) {
            Some(command) => format!("Git {}", command.to_ascii_lowercase()),
            None => "Git".into(),
        },
        "python" | "python3" | "py" => match sub(1) {
            Some(script) => format!(
                "python {}",
                script.rsplit(['/', '\\']).next().unwrap_or(script)
            ),
            _ => "Python".into(),
        },
        "go" => match sub(1) {
            Some(command) => format!("Go {}", command.to_ascii_lowercase()),
            None => "Go".into(),
        },
        "make" => match sub(1) {
            Some(target) => format!("make {target}"),
            None => "make".into(),
        },
        "pytest" => "Pytest".into(),
        "rustc" => "Rustc".into(),
        other => humanize(other),
    };
    let title = title.trim();
    (!title.is_empty()).then(|| shorten(title, 48))
}

fn trailing_exit_code(detail: &str) -> Option<i32> {
    for line in detail.lines().rev().take(12) {
        let trimmed = line.trim();
        let Some(rest) = trimmed
            .strip_prefix("exit")
            .or_else(|| trimmed.strip_prefix("Exit"))
        else {
            continue;
        };
        let rest = rest.trim_start();
        let rest = rest.strip_prefix('=').unwrap_or(rest).trim();
        let rest = rest.trim_end_matches(['.', ',', ';']);
        if let Ok(code) = rest.parse::<i32>() {
            return Some(code);
        }
        if let Some(code) = extract_exit_code(trimmed) {
            return Some(code);
        }
    }
    None
}

fn extract_exit_code(text: &str) -> Option<i32> {
    let lower = text.to_ascii_lowercase();
    for marker in ["exit code", "with code", "exit"] {
        let Some(at) = lower.find(marker) else {
            continue;
        };
        let rest = text[at + marker.len()..].trim_start_matches([' ', '=', ':']);
        let mut chars = rest.chars().peekable();
        let mut number = String::new();
        if chars.peek() == Some(&'-') {
            number.push('-');
            chars.next();
        }
        while let Some(&ch) = chars.peek() {
            if ch.is_ascii_digit() {
                number.push(ch);
                chars.next();
            } else {
                break;
            }
        }
        if let Ok(code) = number.parse::<i32>() {
            return Some(code);
        }
    }
    None
}

fn exit_hint(code: i32) -> Option<&'static str> {
    match code {
        1 => Some("General error"),
        2 => Some("Invalid arguments or misuse"),
        126 => Some("Command could not be executed"),
        127 => Some("Command not found"),
        130 => Some("Interrupted by the user"),
        137 => Some("Killed or forced to stop"),
        255 => Some("Process exited with an error"),
        _ => None,
    }
}

fn humanize(raw: &str) -> String {
    let mut words = Vec::new();
    let mut current = String::new();
    for ch in raw.chars() {
        if matches!(ch, '-' | '_' | '.' | ':' | '/') || ch.is_whitespace() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
        } else {
            if ch.is_uppercase() && !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            current.push(ch);
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    let out = words
        .into_iter()
        .enumerate()
        .filter_map(|(ix, word)| {
            let lowered = word.to_lowercase();
            if ix == 0 {
                let mut chars = lowered.chars();
                let first = chars.next()?;
                Some(format!("{}{}", first.to_uppercase(), chars.as_str()))
            } else {
                Some(lowered)
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if out.is_empty() {
        "Notice".into()
    } else {
        out
    }
}

fn unwrap_system_tags(text: &str) -> String {
    const CLOSERS: [&str; 3] = ["</system-notice>", "</system-reminder>", "</instruction>"];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((start, open_end, close)) = next_open_tag(rest) {
        out.push_str(&rest[..start]);
        let inner = &rest[open_end..];
        if let Some(close_at) = inner.find(close) {
            let content = &inner[..close_at];
            out.push_str(&strip_known_tags(content, &CLOSERS));
            rest = &inner[close_at + close.len()..];
        } else {
            // An unclosed notice still hides its opening tag.
            rest = inner;
        }
    }
    out.push_str(rest);
    out
}

fn strip_known_tags(content: &str, closers: &[&str]) -> String {
    let mut out = content.to_owned();
    for closer in closers {
        out = out.replace(closer, "");
    }
    for opener in ["<instruction>", "<system-notice>", "<system-reminder>"] {
        out = out.replace(opener, "");
    }
    out
}

fn next_open_tag(text: &str) -> Option<(usize, usize, &'static str)> {
    let mut best: Option<(usize, usize, &'static str)> = None;
    for (name, close) in [
        ("<system-notice", "</system-notice>"),
        ("<system-reminder", "</system-reminder>"),
    ] {
        let Some(at) = text.find(name) else {
            continue;
        };
        let after = text[at + name.len()..].chars().next();
        if !after.is_some_and(|c| c == '>' || c.is_whitespace()) {
            continue;
        }
        let Some(gt) = text[at + name.len()..].find('>') else {
            continue;
        };
        let open_end = at + name.len() + gt + 1;
        if best.is_none_or(|(current, _, _)| at < current) {
            best = Some((at, open_end, close));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(custom_type: &str, text: &str) -> Interjection {
        Interjection {
            text: text.into(),
            custom_type: custom_type.into(),
            severity: None,
        }
    }

    #[test]
    fn a_background_search_reads_as_the_search_it_is() {
        let card = interpret(&Interjection {
            text: "<system-notice>\nBackground job grep-app (grep -rn \"connector_card\" src) has completed.\nsrc/a.rs:1\n\nexit=0\n</system-notice>".into(),
            custom_type: "async-result".into(),
            severity: None,
        });
        assert!(card.is_job());
        let call = card.as_call();
        assert_eq!(call.state, ToolState::Completed);
        let shown = call.presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Find", "connector_card")
        );
        assert!(call.output.is_empty());
    }

    #[test]
    fn system_notice_xml_is_hidden_and_async_result_becomes_a_job_card() {
        let raw = "<system-notice>\nBackground job cargo-check (\"$HOME/.cargo/bin/cargo.exe\" check -p av-app 2>&1 | tail -80; echo \"exit=${PIPESTATUS[0]}\") has completed.\nResume your work using the result below.\nnote: required by a bound in `gpui::InteractiveElement::id`\n   --> src/lib.rs:10\n\nexit=0\n</system-notice>";
        let card = note("async-result", raw).card();
        assert_eq!(card.kind, NoticeKind::Job);
        assert_eq!(card.status, NoticeStatus::Completed);
        assert_eq!(card.status_label, "Completed");
        assert_eq!(card.title, "Background job completed");
        assert_eq!(card.job_title.as_deref(), Some("Cargo check"));
        assert_eq!(card.subject.as_deref(), Some("cargo-check"));
        assert_eq!(card.exit_code, Some(0));
        assert_eq!(card.summary, "cargo-check completed");
        assert_eq!(
            card.command.as_deref(),
            Some(
                "\"$HOME/.cargo/bin/cargo.exe\" check -p av-app 2>&1 | tail -80; echo \"exit=${PIPESTATUS[0]}\""
            )
        );
        assert!(card.detail.starts_with("note: required by a bound"));
        assert!(card.detail.ends_with("exit=0"));
        assert!(!card.detail.contains("<system-notice>"));
        assert!(!card.detail.contains("</system-notice>"));
        assert!(!card.detail.contains("Resume your work"));
        assert!(!card.title.contains("async-result"));
    }

    #[test]
    fn async_result_with_multiline_command_and_nonzero_exit_is_failed() {
        let raw = "<system-notice>\nBackground job cargo-test (set -e\ncargo test -p native-code-gpui 2>&1\ncargo clippy --all-targets) has completed.\nResume your work using the result below.\nthread 'foo' panicked at test\nfailures:\n    foo\n\nexit=1\n</system-notice>";
        let card = note("async-result", raw).card();
        assert_eq!(card.status, NoticeStatus::Failed);
        assert_eq!(card.status_label, "Failed");
        assert_eq!(card.job_title.as_deref(), Some("Cargo test"));
        assert_eq!(card.exit_code, Some(1));
        assert_eq!(card.summary, "cargo-test failed with exit code 1");
        assert_eq!(
            card.command.as_deref(),
            Some("set -e\ncargo test -p native-code-gpui 2>&1\ncargo clippy --all-targets")
        );
        assert!(card.detail.contains("thread 'foo' panicked"));
        assert_eq!(card.hint.as_deref(), Some("General error"));
    }

    #[test]
    fn async_notify_keeps_running_job_status_and_matched_output() {
        let raw = "<system-notice>\nBackground job npm-check-3 (npm run check) is still running. Its output matched /Comprobación completa|error|FAILED|failed|test result/:\n✔ failed macOS packaging keeps the current app running (574.763ms)\n</system-notice>";
        let card = note("async-notify", raw).card();
        assert_eq!(card.kind, NoticeKind::Job);
        assert_eq!(card.status, NoticeStatus::Running);
        assert_eq!(card.status_label, "Running");
        assert_eq!(card.subject.as_deref(), Some("npm-check-3"));
        assert_eq!(card.job_title.as_deref(), Some("npm run check"));
        assert_eq!(card.command.as_deref(), Some("npm run check"));
        assert_eq!(card.summary, "npm-check-3 is still running");
        assert_eq!(
            card.meta.as_deref(),
            Some("Comprobación completa|error|FAILED|failed|test result")
        );
        assert!(card.detail.contains("✔ failed macOS packaging"));
        assert!(!card.detail.contains("/Comprobación completa"));
    }

    #[test]
    fn launch_completion_exit_zero_and_255_are_humanized() {
        let ok = note(
            "launch-completion",
            "Supervised process nc-app completed with exit code 0.",
        )
        .card();
        assert_eq!(ok.kind, NoticeKind::Process);
        assert_eq!(ok.status, NoticeStatus::Completed);
        assert_eq!(ok.status_label, "Completed");
        assert_eq!(ok.title, "Supervised process completed");
        assert_eq!(ok.job_title.as_deref(), Some("nc-app"));
        assert_eq!(ok.subject.as_deref(), Some("nc-app"));
        assert_eq!(ok.summary, "nc-app exited with code 0");
        assert_eq!(ok.exit_code, Some(0));
        assert_eq!(ok.detail, "");

        let failed = note(
            "launch-completion",
            "Supervised process nc-app failed with exit code 255.",
        )
        .card();
        assert_eq!(failed.kind, NoticeKind::Process);
        assert_eq!(failed.status, NoticeStatus::Failed);
        assert_eq!(failed.status_label, "Failed");
        assert_eq!(failed.title, "Supervised process failed");
        assert_eq!(failed.subject.as_deref(), Some("nc-app"));
        assert_eq!(failed.summary, "nc-app exited with code 255");
        assert_eq!(failed.exit_code, Some(255));
        assert_eq!(failed.hint.as_deref(), Some("Process exited with an error"));
        assert!(!failed.summary.contains("Supervised process"));

        let not_found = note(
            "launch-completion",
            "Supervised process nc-app-missing failed with exit code 127.",
        )
        .card();
        assert_eq!(not_found.hint.as_deref(), Some("Command not found"));

        let stopped = note(
            "launch-completion",
            "Supervised process nc-app stopped without an exit code.",
        )
        .card();
        assert_eq!(stopped.status, NoticeStatus::Cancelled);
        assert_eq!(stopped.status_label, "Stopped");
        assert_eq!(stopped.summary, "nc-app was stopped");
    }

    #[test]
    fn plain_text_and_unknown_custom_types_are_not_rewritten() {
        let plain = "Heads up: no changes were made.  \nVisit https://example.com/<id>.";
        let card = note("custom", plain).card();
        assert_eq!(card.kind, NoticeKind::Info);
        assert_eq!(card.detail, plain);
        assert_eq!(card.title, "Notice");
        assert_eq!(card.summary, "");
        assert_eq!(card.command, None);
        assert_eq!(card.status, NoticeStatus::Info);

        let advisor = Interjection {
            text: "Check the error handling in src/lib.rs".into(),
            custom_type: "advisor".into(),
            severity: Some("concern".into()),
        }
        .card();
        assert_eq!(advisor.kind, NoticeKind::Advisor);
        assert_eq!(advisor.status, NoticeStatus::Warning);
        assert_eq!(advisor.status_label, "Concern");
        assert_eq!(advisor.detail, "Check the error handling in src/lib.rs");

        let generic = note("mid-run-todo-nudge", "Still 3 tasks open").card();
        assert_eq!(generic.title, "Mid run todo nudge");
        assert_eq!(generic.detail, "Still 3 tasks open");
    }

    #[test]
    fn wrapped_plain_notice_loses_tags_but_keeps_its_body() {
        let card = note(
            "custom",
            "<system-notice id=\"x\">\nKeep this note intact.\n</system-notice>",
        )
        .card();
        assert_eq!(card.detail, "Keep this note intact.");
        assert!(!card.detail.contains("system-notice"));
    }

    #[test]
    fn job_titles_derive_from_the_command_and_fall_back_to_the_job_name() {
        let title = |name: &str, command: &str| {
            Interjection {
                text: format!(
                    "<system-notice>\nBackground job {name} ({command}) has completed.\n</system-notice>"
                ),
                custom_type: "async-result".into(),
                severity: None,
            }
            .card()
            .job_title
        };
        assert_eq!(
            title("cargo-check", "cargo check -p native-code-core").as_deref(),
            Some("Cargo check")
        );
        assert_eq!(
            title("build", "npm run build -- --watch").as_deref(),
            Some("npm run build")
        );
        assert_eq!(
            title("status", "git status --short").as_deref(),
            Some("Git status")
        );
        assert_eq!(
            title("tests", "set -e\ncd repo\ncargo test -p app").as_deref(),
            Some("Cargo test")
        );
        assert_eq!(
            title(
                "quoted",
                "\"$HOME/.cargo/bin/cargo.exe\" clippy --all-targets"
            )
            .as_deref(),
            Some("Cargo clippy")
        );
        assert_eq!(
            title("script", "FOO=1 RUST_LOG=debug node scripts/check.mjs").as_deref(),
            Some("node check.mjs")
        );
        let no_command = note(
            "async-notify",
            "<system-notice>\nBackground job npm-check-3 is still running.\n</system-notice>",
        )
        .card();
        assert_eq!(no_command.command, None);
        assert_eq!(no_command.job_title.as_deref(), Some("Npm check 3"));
    }

    #[test]
    fn a_backgrounded_call_keeps_what_its_report_leaves_out() {
        let launch = |input: serde_json::Value, output: &str| {
            let mut call = ToolCall::new("t", "eval");
            call.input = input.to_string();
            call.output = output.into();
            JobLaunch::read(&call)
        };
        let script =
            serde_json::json!({"language": "js", "code": "await audit()", "title": "Audit links"});
        assert_eq!(
            launch(
                script.clone(),
                "started\n[backgrounded as eval-js, deadline 600s total; result arrives as follow-up; never poll]\n",
            ),
            Some(JobLaunch {
                name: "eval-js".into(),
                title: Some("Audit links".into()),
                command: "await audit()".into(),
                language: Some("js".into()),
            })
        );
        let shell = launch(
            serde_json::json!({"command": "cargo check"}),
            "[backgrounded as cargo-check (incoming message), result arrives as follow-up]",
        )
        .unwrap();
        assert_eq!((shell.name.as_str(), shell.language), ("cargo-check", None));
        // A call that finished in place, or only quotes a receipt, sent nothing.
        assert_eq!(launch(script.clone(), "done"), None);
        assert_eq!(
            launch(script, "[backgrounded as x, never poll]\ndone"),
            None
        );
    }

    #[test]
    fn parentheses_in_the_output_do_not_hide_a_job_without_a_command() {
        let card = note(
            "async-result",
            "Background job eval-js has completed.\nResume your work using the result below.\nlog():\n1159 902",
        )
        .card();
        assert_eq!(card.subject.as_deref(), Some("eval-js"));
        assert_eq!(card.status, NoticeStatus::Completed);
        assert_eq!(card.command, None);
        assert_eq!(card.detail, "log():\n1159 902");
    }

    #[test]
    fn a_command_reads_without_its_setup() {
        let read = |command: &str| readable_command(command).unwrap_or_default();
        assert_eq!(
            read("export PATH=\"$HOME/.cargo/bin:$PATH\"\ncd repo\ncargo check --locked"),
            "cargo check --locked"
        );
        assert_eq!(
            read("cd '/work/a && b' && FOO=1; cargo test 2>&1 | tail -5"),
            "cargo test 2>&1 | tail -5"
        );
        assert_eq!(read("RUST_LOG=debug cargo run"), "RUST_LOG=debug cargo run");
        assert_eq!(read("cd /work"), "cd /work");
        assert_eq!(read("; ; &&"), "; ; &&");
        assert_eq!(read("cd /foo && && cargo build"), "cargo build");
        assert_eq!(read(" \n# only a note\n"), "");
    }

    #[test]
    fn a_finished_job_says_what_it_came_to() {
        let outcome = |output: &str| {
            note(
                "async-result",
                &format!("Background job x (run) has completed.\n{output}\n\nexit=0"),
            )
            .card()
            .outcome()
        };
        assert_eq!(
            outcome("test result: ok. 6 passed; 0 failed; 1 ignored; 0 measured; 9 filtered out; finished in 0.42s").as_deref(),
            Some("6 passed \u{b7} 1 ignored")
        );
        assert_eq!(
            outcome("0 errors, nothing not found\n    Finished `dev` in 1.2s").as_deref(),
            Some("Finished `dev` in 1.2s")
        );
        assert_eq!(outcome("one\ntwo").as_deref(), Some("two"));
        assert_eq!(outcome(""), None);
    }

    #[test]
    fn highlights_pick_key_result_lines_instead_of_dumping_output() {
        let ok = note(
            "async-result",
            "<system-notice>\nBackground job cargo-check (cargo check -p app) has completed.\nResume your work using the result below.\n   Compiling app v0.1.0\n    Finished `dev` profile [unoptimized] target(s) in 1.24s\n</system-notice>",
        )
        .card();
        assert_eq!(
            ok.highlights(),
            vec!["Finished `dev` profile [unoptimized] target(s) in 1.24s".to_string()]
        );

        let tests = note(
            "async-result",
            "<system-notice>\nBackground job cargo-test (cargo test) has completed.\nResume your work using the result below.\nrunning 6 tests\ntest one ... ok\ntest two ... ok\n\ntest result: ok. 6 passed; 0 failed; 0 ignored\n\nexit=0\n</system-notice>",
        )
        .card();
        assert_eq!(
            tests.highlights(),
            vec!["test result: ok. 6 passed; 0 failed; 0 ignored".to_string()]
        );
        assert!(!tests.highlights().iter().any(|line| line == "exit=0"));

        let failed = note(
            "async-result",
            "<system-notice>\nBackground job cargo-test (cargo test) has completed.\nResume your work using the result below.\nerror[E0425]: cannot find value `x` in this scope\nerror: could not compile `app` (test \"unit\")\n\nexit=101\n</system-notice>",
        )
        .card();
        let highlights = failed.highlights();
        assert!(highlights.iter().any(|line| line.contains("error[E0425]")));
        assert!(highlights
            .iter()
            .any(|line| line.starts_with("error: could not compile")));
        assert!(!highlights.iter().any(|line| line == "exit=101"));
        assert!(highlights.len() <= 3);

        let plain = note("custom", "Nothing to preview.").card();
        assert!(plain.highlights().is_empty());
        let process = note(
            "launch-completion",
            "Supervised process nc-app failed with exit code 255.",
        )
        .card();
        assert!(process.highlights().is_empty());
    }
}
