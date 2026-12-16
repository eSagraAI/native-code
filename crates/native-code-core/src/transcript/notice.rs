//! Human-readable interpretation of provider-injected transcript notices.
//!
//! OMP (and compatible providers) deliver background job results and
//! supervised-process updates as custom messages. Their wire text mixes
//! `<system-notice>` XML, raw shell commands and process exit codes. This
//! module turns those payloads into a small semantic card without touching
//! the stored transcript. Unrecognized text is preserved verbatim.
use super::Interjection;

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
    pub title: String,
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
    let mut split: Option<(usize, Phrase, &str)> = None;
    // The command can span several lines, so look for the status phrase after
    // its closing parenthesis anywhere before the output.
    for (ix, ch) in after.char_indices() {
        if ch != ')' {
            continue;
        }
        let tail = after[ix + 1..].trim_start();
        if let Some((status, rest)) = match_job_phrase(tail) {
            split = Some((ix + 1, status, rest));
            break;
        }
    }
    if split.is_none() && !after.trim_start().contains('(') {
        for (ix, ch) in after.char_indices() {
            if ix == 0 || !ch.is_whitespace() {
                continue;
            }
            let tail = after[ix..].trim_start();
            if let Some((status, rest)) = match_job_phrase(tail) {
                split = Some((ix, status, rest));
                break;
            }
        }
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
    Some(NoticeCard {
        kind: NoticeKind::Job,
        title: title.into(),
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
    fn system_notice_xml_is_hidden_and_async_result_becomes_a_job_card() {
        let raw = "<system-notice>\nBackground job cargo-check (\"$HOME/.cargo/bin/cargo.exe\" check -p av-app 2>&1 | tail -80; echo \"exit=${PIPESTATUS[0]}\") has completed.\nResume your work using the result below.\nnote: required by a bound in `gpui::InteractiveElement::id`\n   --> src/lib.rs:10\n\nexit=0\n</system-notice>";
        let card = note("async-result", raw).card();
        assert_eq!(card.kind, NoticeKind::Job);
        assert_eq!(card.status, NoticeStatus::Completed);
        assert_eq!(card.status_label, "Completed");
        assert_eq!(card.title, "Background job completed");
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
}
