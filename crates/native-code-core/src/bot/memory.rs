//! Dated memory edits, secret redaction and budgeted prompt context.
//!
//! MEMORY.md stays a plain Markdown file of dated bullets; structured
//! metadata rides along as optional `@key:value` markers (see [`meta`]), so
//! existing files, hand edits and older versions keep working with no
//! migration. A derived SQLite FTS5 index (see [`index`]) adds ranked hybrid
//! search without becoming a second source of truth.
//!
//! Prompt-cache rules this module obeys: [`within_budget`] is a pure function
//! of the file text (no clock, no index), and volatile state such as
//! `last_used` lives only in the index, never in the Markdown.

pub mod index;
pub mod meta;
pub mod revisions;

pub use meta::{Kind, Meta, MetaPatch, Scope, Source};
pub use revisions::{Action as RevisionAction, History as RevisionHistory, Origin, Revision};

use super::files;
use chrono::{Local, NaiveDate};
use regex::Regex;
use serde::Serialize;
use std::{
    path::Path,
    sync::{LazyLock, Mutex},
};

/// Serializes in-process memory edits so read-modify-write, consolidation and
/// revision capture cannot interleave. Hash-checked saves still protect
/// against another process writing the same file.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

fn write_guard() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    WRITE_LOCK
        .lock()
        .map_err(|_| "Memory writer lock is unavailable".to_string())
}

pub const MAX_LINES: usize = 200;
pub const MAX_BYTES: usize = 24 * 1024;
/// The archive is history, not prompt context, but it is bounded too so a
/// Bot's folder cannot grow without limit. The consolidation summary line
/// records how much was trimmed.
pub const ARCHIVE_MAX_LINES: usize = 1000;
pub const ARCHIVE_MAX_BYTES: usize = 128 * 1024;

static SECRETS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----",
        r"\b(?:sk|pk|rk)-[A-Za-z0-9_-]{16,}",
        r"\bgh[pousr]_[A-Za-z0-9]{20,}",
        r"\bgithub_pat_[A-Za-z0-9_]{20,}",
        r"\bxox[abprs]-[A-Za-z0-9-]{10,}",
        r"\bAKIA[0-9A-Z]{16}\b",
        r"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}",
        r"(?i)\b(?:password|passwd|secret|token|api[_-]?key)\s*[:=]\s*\S+",
        r"(?i)\bbearer\s+[A-Za-z0-9._~+/-]{16,}",
    ]
    .iter()
    .map(|p| Regex::new(p).unwrap())
    .collect()
});
pub fn redact(text: &str) -> String {
    SECRETS.iter().fold(text.into(), |s, re| {
        re.replace_all(&s, |c: &regex::Captures<'_>| {
            format!("«redacted {} chars»", c[0].chars().count())
        })
        .into_owned()
    })
}
/// Whether text carries something shaped like a credential or private key.
/// Export redacts it; template/service validation refuses it.
pub fn contains_secret(text: &str) -> bool {
    SECRETS.iter().any(|re| re.is_match(text))
}
pub fn date() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

/// The write pipeline every saved fact goes through: forged context tags are
/// neutralized, instruction-shaped content from untrusted sources is refused,
/// secrets are redacted and whitespace is normalized.
fn clean_fact(fact: &str, source: Source) -> Result<String, String> {
    let guarded = meta::guard(fact, source)?;
    let cleaned = redact(&guarded)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() || cleaned.chars().count() > 1000 {
        return Err("A memory fact must contain 1–1000 characters".into());
    }
    Ok(cleaned)
}

/// The legacy entry builder: no metadata markers, byte-identical to the
/// original format.
pub fn entry(fact: &str, day: &str, until: Option<&str>) -> Result<String, String> {
    entry_full(fact, day, until, &Meta::default())
}

/// Builds a memory line with structured metadata.
pub fn entry_full(
    fact: &str,
    day: &str,
    until: Option<&str>,
    meta: &Meta,
) -> Result<String, String> {
    let cleaned = clean_fact(fact, meta.source)?;
    if until.is_some_and(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").is_err()) {
        return Err("until must be a date like 2026-10-31".into());
    }
    Ok(meta::render_line(day, &cleaned, until, meta))
}

pub fn topic(value: &str) -> Result<String, String> {
    let name = value.trim().trim_end_matches(".md");
    if name.is_empty()
        || name.len() > 80
        || name.starts_with('.')
        || name.eq_ignore_ascii_case("archive")
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " ._-".contains(c))
    {
        return Err("Use a topic name containing letters, numbers, spaces, dots or dashes".into());
    }
    Ok(name.into())
}

/// Fits a legacy or hand-edited memory into the prompt budget.
///
/// Files without any structured metadata keep the classic size rule: when
/// over budget, the newest lines win. Structured files are trimmed by priority
/// instead — pinned entries and non-entry lines (headers, blanks) are never
/// dropped, struck history goes first, then plain facts, then preferences and
/// decisions, each by ascending importance and date. Independently, live
/// near-duplicate facts (Jaccard ≥ 0.85) are collapsed to one entry — the
/// pinned or newest copy — and unstructured struck history is only dropped
/// when the file exceeds the budget, so legacy files without duplicates stay
/// byte-identical. The result keeps the file order and is a pure function of
/// the text, so the prompt fingerprint only moves when the file does.
pub fn within_budget(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let parsed: Vec<meta::Parsed> = lines.iter().map(|line| meta::parse_line(line)).collect();
    let structured = parsed.iter().any(|p| p.meta.is_structured());
    let keep = live_dedupe_mask(&lines, &parsed);
    let changed = keep.iter().any(|keep| !*keep);
    if !changed && lines.len() <= MAX_LINES && text.len() <= MAX_BYTES {
        return text.to_string();
    }
    let ends_with_newline = text.ends_with('\n');
    let finish = |rows: Vec<&str>| -> String {
        let mut out = rows.join("\n");
        if ends_with_newline && !out.is_empty() {
            out.push('\n');
        }
        out
    };
    if !structured {
        let mut kept: Vec<&str> = Vec::new();
        let mut bytes = 0;
        for (index, line) in lines.iter().enumerate().rev() {
            if !keep[index] {
                continue;
            }
            if kept.len() >= MAX_LINES {
                break;
            }
            let next = line.len() + usize::from(!kept.is_empty());
            if bytes + next > MAX_BYTES {
                break;
            }
            bytes += next;
            kept.push(line);
        }
        kept.reverse();
        return finish(kept);
    }
    #[derive(PartialEq)]
    enum Class {
        Struck,
        Plain,
        PrefDec,
        Keep,
    }
    impl Class {
        fn rank(&self) -> u8 {
            match self {
                Class::Struck => 0,
                Class::Plain => 1,
                Class::PrefDec => 2,
                Class::Keep => 3,
            }
        }
    }
    struct Row<'a> {
        line: &'a str,
        class: Class,
        importance: u8,
        day: String,
        index: usize,
    }
    let mut rows: Vec<Row> = lines
        .iter()
        .zip(parsed.iter())
        .enumerate()
        .filter(|(index, (line, parsed))| {
            keep[*index] && !(parsed.struck && !parsed.meta.pinned && !line.trim().is_empty())
        })
        .map(|(index, (line, parsed))| {
            let is_entry = line.trim_start().starts_with("- ") && !parsed.text.is_empty();
            let class = if !is_entry || parsed.meta.pinned {
                Class::Keep
            } else if parsed.struck {
                Class::Struck
            } else if parsed.meta.kind.tier() == 1 {
                Class::PrefDec
            } else {
                Class::Plain
            };
            Row {
                line,
                class,
                importance: parsed.meta.importance,
                day: parsed.date.clone().unwrap_or_default(),
                index,
            }
        })
        .collect();
    loop {
        let bytes: usize =
            rows.iter().map(|r| r.line.len()).sum::<usize>() + rows.len().saturating_sub(1);
        if rows.len() <= MAX_LINES && bytes <= MAX_BYTES {
            break;
        }
        let pick = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.class != Class::Keep)
            .min_by_key(|(_, r)| (r.class.rank(), r.importance, r.day.clone(), r.index))
            .map(|(i, _)| i);
        let Some(index) = pick else { break };
        rows.remove(index);
    }
    finish(rows.iter().map(|r| r.line).collect::<Vec<_>>())
}

/// Marks live entry lines that survive near-duplicate collapsing. Struck lines
/// and non-entry lines are always kept here (structured trimming drops struck
/// history itself); a pinned copy wins over an unpinned one, and the newest
/// copy wins among equally pinned duplicates (one pinned copy survives).
fn live_dedupe_mask(lines: &[&str], parsed: &[meta::Parsed]) -> Vec<bool> {
    let mut keep = vec![true; lines.len()];
    let is_live = |index: usize| -> bool {
        lines[index].trim_start().starts_with("- ")
            && !parsed[index].struck
            && !parsed[index].text.is_empty()
    };
    for i in 0..lines.len() {
        if !keep[i] || !is_live(i) {
            continue;
        }
        for j in (i + 1)..lines.len() {
            if !keep[j] || !is_live(j) {
                continue;
            }
            let a = &parsed[i].text;
            let b = &parsed[j].text;
            let (shorter, longer) = if a.len() <= b.len() { (a, b) } else { (b, a) };
            if longer.len() > shorter.len().saturating_mul(2) + 8 {
                continue;
            }
            if meta::similarity(a, b) >= 0.85 {
                // A pinned copy beats an unpinned one; among copies with the
                // same pinned state the newest (later) wins.
                if parsed[i].meta.pinned && !parsed[j].meta.pinned {
                    keep[j] = false;
                } else {
                    keep[i] = false;
                    break;
                }
            }
        }
    }
    keep
}

/// The fact text of a line, with dates, expiry, supersede marks and metadata
/// markers stripped.
pub fn fact(line: &str) -> String {
    meta::parse_line(line).text
}

/// Edits one exact line, carrying its metadata over to the replacement. The
/// line date moves to today and the original date is kept as `@created`.
pub fn edit_line(text: &str, original: &str, replacement: Option<&str>) -> Result<String, String> {
    let mut rows = lines(text);
    let found = rows
        .iter()
        .enumerate()
        .filter(|(_, l)| l.as_str() == original)
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    let [index] = found.as_slice() else {
        return Err("Memory changed; reload before editing this fact".into());
    };
    if let Some(replacement) = replacement {
        let parsed = meta::parse_line(original);
        let mut carried = parsed.meta.clone();
        if carried.created.is_none() {
            carried.created = parsed.date.clone();
        }
        rows[*index] = entry_full(replacement, &date(), parsed.until.as_deref(), &carried)?;
    } else {
        rows.remove(*index);
    }
    Ok(join(&rows))
}

fn lines(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        Vec::new()
    } else {
        text.trim_end().lines().map(str::to_string).collect()
    }
}
fn join(lines: &[String]) -> String {
    if lines.is_empty() {
        String::new()
    } else {
        lines.join("\n") + "\n"
    }
}

/// Appends an entry unless a live line already carries the same normalized
/// fact. Case-insensitive and punctuation-insensitive, so retries and
/// rephrasings with only cosmetic differences stay idempotent.
pub fn add(text: &str, entry: &str) -> String {
    let mut rows = lines(text);
    let wanted = meta::normalize_text(&fact(entry));
    if !rows.iter().any(|line| {
        let parsed = meta::parse_line(line);
        !parsed.struck && meta::normalize_text(&parsed.text) == wanted
    }) {
        rows.push(entry.into());
    }
    join(&rows)
}

/// The low-level replace primitive: strike the old line through and splice in
/// the new one. High-level callers should prefer [`replace_fact`], which also
/// carries metadata over.
pub fn replace(text: &str, find: &str, entry: Option<&str>, day: &str) -> Result<String, String> {
    if find.trim().is_empty() {
        return Err("find must not be empty".into());
    }
    let mut rows = lines(text);
    let found: Vec<_> = rows
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains(find.trim()) && !line.contains("~~"))
        .map(|(i, _)| i)
        .collect();
    let [index] = found.as_slice() else {
        return Err("Read memory and quote text matching exactly one live entry".into());
    };
    if let Some(entry) = entry {
        let old = rows[*index].trim_start_matches("- ");
        rows.splice(
            *index..=*index,
            [format!("- ~~{old}~~ · superseded {day}"), entry.into()],
        );
    } else {
        rows.remove(*index);
    }
    Ok(join(&rows))
}

/// How eagerly consolidation archives lines.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FitMode {
    /// On every write: expired entries always, struck history and overflow
    /// only under budget pressure.
    OnWrite,
    /// A manual `memory.fit`: expired and struck entries always, plus
    /// overflow.
    Full,
}

/// Consolidates a memory file, returning the kept text and the moved lines.
///
/// Pinned entries are never moved. Expired entries (`until` before `day`)
/// always move: a fact that expired is stale regardless of budget. Struck
/// history and overflow move under budget pressure on writes, and always on a
/// manual fit. Overflow drops plain facts before preferences and decisions,
/// each by ascending importance and date. Non-entry lines (headers) stay.
pub fn fit(text: &str, keep: Option<&str>, day: &str) -> (String, Vec<String>) {
    fit_mode(text, keep, day, FitMode::OnWrite)
}

fn fit_mode(text: &str, keep: Option<&str>, day: &str, mode: FitMode) -> (String, Vec<String>) {
    let mut rows = lines(text);
    let mut moved = Vec::new();
    let over_budget = |rows: &[String]| rows.len() > MAX_LINES || join(rows).len() > MAX_BYTES;
    let removable = |line: &str| {
        let parsed = meta::parse_line(line);
        line.trim_start().starts_with("- ")
            && !parsed.text.is_empty()
            && !parsed.meta.pinned
            && Some(line) != keep
    };
    // Expired entries always move.
    let mut index = 0;
    while index < rows.len() {
        let parsed = meta::parse_line(&rows[index]);
        let expired = parsed.until.as_deref().is_some_and(|until| until < day);
        if expired && removable(&rows[index]) {
            moved.push(rows.remove(index));
        } else {
            index += 1;
        }
    }
    // Struck history: always on a manual fit, under pressure on writes. A
    // struck line is superseded history, so the pin inside the strike does
    // not protect it — the live replacement carries the pin forward.
    loop {
        if mode == FitMode::OnWrite && !over_budget(&rows) {
            break;
        }
        let pick = rows.iter().position(|line| {
            let parsed = meta::parse_line(line);
            parsed.struck
                && line.trim_start().starts_with("- ")
                && !parsed.text.is_empty()
                && Some(line.as_str()) != keep
        });
        let Some(index) = pick else { break };
        moved.push(rows.remove(index));
    }
    // Overflow: plain facts first, then preferences and decisions, each by
    // ascending importance and date.
    loop {
        if !over_budget(&rows) {
            break;
        }
        let pick = rows
            .iter()
            .enumerate()
            .filter(|(_, line)| removable(line))
            .min_by_key(|(index, line)| {
                let parsed = meta::parse_line(line);
                (
                    parsed.meta.kind.tier(),
                    parsed.meta.importance,
                    parsed.date.clone().unwrap_or_default(),
                    *index,
                )
            })
            .map(|(index, _)| index);
        let Some(index) = pick else { break };
        moved.push(rows.remove(index));
    }
    (join(&rows), moved)
}

/// The archive's running summary line, rewritten on each consolidation.
static SUMMARY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^- Last consolidation (\d{4}-\d{2}-\d{2}) · \+(\d+) moved · (\d+) in archive(?: · (\d+) trimmed)?$").unwrap()
});

/// Appends moved lines to `memory/archive.md` under a fresh consolidation
/// summary, and bounds the archive so history cannot grow without limit.
/// Retries of the same write on the same day produce the same lines and are
/// deduplicated.
fn archive_moved(root: &Path, id: &str, moved: &[String], day: &str) -> Result<(), String> {
    if moved.is_empty() {
        return Ok(());
    }
    let archive = files::read(root, id, None, "memory/archive.md")?;
    let mut rows = lines(archive.text.as_deref().unwrap_or("# Archive\n"));
    let mut trimmed_before = 0usize;
    rows.retain(|line| {
        if let Some(captures) = SUMMARY.captures(line) {
            trimmed_before = captures
                .get(4)
                .and_then(|m| m.as_str().parse().ok())
                .unwrap_or(0);
            false
        } else {
            true
        }
    });
    for line in moved {
        let line = format!("{line} · moved {day}");
        if !rows.contains(&line) {
            rows.push(line);
        }
    }
    // Bound the archive: drop the oldest entry lines beyond the caps. The
    // summary line and the header are not entries.
    let is_entry =
        |line: &str| line.starts_with("- ") && !line.starts_with("- Last consolidation ");
    let mut trimmed = trimmed_before;
    loop {
        let entries = rows.iter().filter(|line| is_entry(line)).count();
        let bytes = join(&rows).len();
        if entries <= ARCHIVE_MAX_LINES && bytes <= ARCHIVE_MAX_BYTES {
            break;
        }
        let Some(index) = rows.iter().position(|line| is_entry(line)) else {
            break;
        };
        rows.remove(index);
        trimmed += 1;
    }
    let total = rows.iter().filter(|line| is_entry(line)).count();
    let summary = format!(
        "- Last consolidation {day} · +{} moved · {total} in archive{}",
        moved.len(),
        if trimmed > 0 {
            format!(" · {trimmed} trimmed")
        } else {
            String::new()
        }
    );
    let at = rows
        .iter()
        .position(|line| line.starts_with("# "))
        .map(|i| i + 1)
        .unwrap_or(0);
    rows.insert(at, summary);
    files::save(
        root,
        id,
        None,
        "memory/archive.md",
        &join(&rows),
        Some(&archive.hash),
    )?;
    Ok(())
}

fn edit_target(topic_name: Option<&str>) -> Result<(String, String), String> {
    Ok(match topic_name {
        Some(name) => {
            let name = topic(name)?;
            (format!("memory/{name}.md"), name)
        }
        None => ("MEMORY.md".into(), String::new()),
    })
}

pub fn read(root: &Path, id: &str, topic_name: Option<&str>) -> Result<files::AgentFile, String> {
    if topic_name == Some("archive") {
        return files::read(root, id, None, "memory/archive.md");
    }
    let (path, _) = edit_target(topic_name)?;
    files::read(root, id, None, &path)
}

/// Reads, changes and saves a memory file with hash-checked retries, running
/// consolidation on every write. Topic files are bounded like MEMORY.md.
pub fn edit(
    root: &Path,
    id: &str,
    topic_name: Option<&str>,
    change: impl Fn(&str) -> Result<String, String>,
) -> Result<String, String> {
    edit_recorded(
        root,
        id,
        topic_name,
        Origin::Api,
        RevisionAction::Edit,
        "",
        change,
    )
}

/// Like [`edit`], but records the revision with its origin, action and
/// affected entry. Every write goes through this pipeline.
pub fn edit_recorded(
    root: &Path,
    id: &str,
    topic_name: Option<&str>,
    origin: Origin,
    action: RevisionAction,
    entry: &str,
    change: impl Fn(&str) -> Result<String, String>,
) -> Result<String, String> {
    let (path, topic_key) = edit_target(topic_name)?;
    let _guard = write_guard()?;
    let day = date();
    for _ in 0..5 {
        let file = files::read(root, id, None, &path)?;
        let before = file.text.as_deref().unwrap_or_default().to_string();
        let changed = change(&before)?;
        let keep = changed.lines().last().map(str::to_owned);
        let (text, moved) = fit(&changed, keep.as_deref(), &day);
        archive_moved(root, id, &moved, &day)?;
        match files::save(root, id, None, &path, &text, Some(&file.hash)) {
            Ok(hash) => {
                let entry = if entry.trim().is_empty() {
                    default_entry(&before, &text)
                } else {
                    entry.trim().to_string()
                };
                record(
                    root, id, &topic_key, origin, action, &entry, &before, &text, None,
                )?;
                return Ok(hash);
            }
            Err(e) if e == files::CONFLICT => continue,
            Err(e) => return Err(e),
        }
    }
    Err("Memory kept changing; try again".into())
}

fn default_entry(before: &str, after: &str) -> String {
    let (added, removed) = revisions::diff_lines(before, after);
    added
        .first()
        .or_else(|| removed.first())
        .map(|line| line.chars().take(500).collect())
        .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
fn record(
    root: &Path,
    id: &str,
    topic_key: &str,
    origin: Origin,
    action: RevisionAction,
    entry: &str,
    before: &str,
    after: &str,
    reverted_from: Option<&str>,
) -> Result<String, String> {
    revisions::append(
        root,
        id,
        revisions::NewRevision {
            timestamp: crate::time::now_ms(),
            action,
            origin,
            topic: topic_key.to_string(),
            entry: entry.chars().take(500).collect(),
            before: before.to_string(),
            after: after.to_string(),
            reverted_from: reverted_from.map(str::to_string),
        },
    )
}

/// A near-duplicate or possible contradiction found while adding.
#[derive(Clone, Debug, Serialize)]
pub struct SimilarHit {
    pub line: String,
    pub score: f64,
}

#[derive(Serialize)]
pub struct AddOutcome {
    pub hash: String,
    pub added: bool,
    pub entry: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub similar: Vec<SimilarHit>,
}

/// Adds a fact through the full write pipeline: guard, redaction, metadata,
/// dedupe and near-duplicate detection, then consolidation. Retrying the same
/// add is a no-op; a near-duplicate (Jaccard ≥ 0.85) is treated as the same
/// fact, and possible contradictions (0.5–0.85) are reported so the caller
/// can replace instead of accumulating.
pub fn add_fact(
    root: &Path,
    id: &str,
    topic_name: Option<&str>,
    fact: &str,
    until: Option<&str>,
    patch: MetaPatch,
    origin: Origin,
) -> Result<AddOutcome, String> {
    let meta = patch.apply(Meta {
        source: Source::Bot,
        ..Meta::default()
    });
    let day = date();
    let entry_line = entry_full(fact, &day, until, &meta)?;
    let wanted = meta::normalize_text(&meta::parse_line(&entry_line).text);
    let (path, topic_key) = edit_target(topic_name)?;
    let _guard = write_guard()?;
    for _ in 0..5 {
        let file = files::read(root, id, None, &path)?;
        let before = file.text.as_deref().unwrap_or_default().to_string();
        let mut rows = lines(&before);
        let mut duplicate = None;
        let mut similar: Vec<SimilarHit> = Vec::new();
        for line in &rows {
            let parsed = meta::parse_line(line);
            if parsed.struck || parsed.text.is_empty() {
                continue;
            }
            if meta::normalize_text(&parsed.text) == wanted {
                duplicate = Some(line.clone());
                break;
            }
            let score = meta::similarity(&parsed.text, &wanted);
            if score >= 0.85 {
                duplicate = Some(line.clone());
                break;
            }
            if score >= 0.5 {
                similar.push(SimilarHit {
                    line: line.clone(),
                    score: (score * 1000.0).round() / 1000.0,
                });
            }
        }
        if let Some(existing) = duplicate {
            return Ok(AddOutcome {
                hash: file.hash,
                added: false,
                entry: existing.clone(),
                duplicate_of: Some(existing),
                similar: Vec::new(),
            });
        }
        similar.sort_by(|a, b| b.score.total_cmp(&a.score));
        similar.truncate(3);
        rows.push(entry_line.clone());
        let changed = join(&rows);
        let (text, moved) = fit(&changed, Some(&entry_line), &day);
        archive_moved(root, id, &moved, &day)?;
        match files::save(root, id, None, &path, &text, Some(&file.hash)) {
            Ok(hash) => {
                record(
                    root,
                    id,
                    &topic_key,
                    origin,
                    RevisionAction::Add,
                    &entry_line,
                    &before,
                    &text,
                    None,
                )?;
                return Ok(AddOutcome {
                    hash,
                    added: true,
                    entry: entry_line,
                    duplicate_of: None,
                    similar,
                });
            }
            Err(e) if e == files::CONFLICT => continue,
            Err(e) => return Err(e),
        }
    }
    Err("Memory kept changing; try again".into())
}

#[derive(Serialize)]
pub struct ReplaceOutcome {
    pub hash: String,
    pub entry: String,
    pub replaced: String,
}

/// Replaces the one live entry matching `find`: the old line is struck
/// through as superseded and the new line carries the old entry's metadata
/// unless the patch overrides it. The original creation date survives as
/// `@created`.
#[allow(clippy::too_many_arguments)]
pub fn replace_fact(
    root: &Path,
    id: &str,
    topic_name: Option<&str>,
    find: &str,
    fact: &str,
    until: Option<&str>,
    patch: MetaPatch,
    origin: Origin,
) -> Result<ReplaceOutcome, String> {
    if find.trim().is_empty() {
        return Err("find must not be empty".into());
    }
    let day = date();
    let (path, topic_key) = edit_target(topic_name)?;
    let _guard = write_guard()?;
    for _ in 0..5 {
        let file = files::read(root, id, None, &path)?;
        let before = file.text.as_deref().unwrap_or_default().to_string();
        let mut rows = lines(&before);
        let found: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, line)| line.contains(find.trim()) && !line.contains("~~"))
            .map(|(i, _)| i)
            .collect();
        let [index] = found.as_slice() else {
            return Err("Read memory and quote text matching exactly one live entry".into());
        };
        let original = rows[*index].clone();
        let parsed = meta::parse_line(&original);
        let mut carried = parsed.meta.clone();
        if carried.created.is_none() {
            carried.created = parsed.date.clone();
        }
        let meta = patch.apply(carried);
        let entry_line = entry_full(fact, &day, until, &meta)?;
        let struck = format!(
            "- ~~{}~~ · superseded {day}",
            original.trim_start_matches("- ")
        );
        rows.splice(*index..=*index, [struck, entry_line.clone()]);
        let changed = join(&rows);
        let (text, moved) = fit(&changed, Some(&entry_line), &day);
        archive_moved(root, id, &moved, &day)?;
        match files::save(root, id, None, &path, &text, Some(&file.hash)) {
            Ok(hash) => {
                record(
                    root,
                    id,
                    &topic_key,
                    origin,
                    RevisionAction::Replace,
                    &entry_line,
                    &before,
                    &text,
                    None,
                )?;
                return Ok(ReplaceOutcome {
                    hash,
                    entry: entry_line,
                    replaced: original,
                });
            }
            Err(e) if e == files::CONFLICT => continue,
            Err(e) => return Err(e),
        }
    }
    Err("Memory kept changing; try again".into())
}

/// Removes the one live entry matching `find`. Retries are made idempotent by
/// the app's request receipts; a second remove with a new request id fails
/// with the same "quote exactly one live entry" error as before.
pub fn remove_fact(
    root: &Path,
    id: &str,
    topic_name: Option<&str>,
    find: &str,
    origin: Origin,
) -> Result<String, String> {
    if find.trim().is_empty() {
        return Err("find must not be empty".into());
    }
    let day = date();
    let (path, topic_key) = edit_target(topic_name)?;
    let _guard = write_guard()?;
    for _ in 0..5 {
        let file = files::read(root, id, None, &path)?;
        let before = file.text.as_deref().unwrap_or_default().to_string();
        let mut rows = lines(&before);
        let found: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, line)| line.contains(find.trim()) && !line.contains("~~"))
            .map(|(i, _)| i)
            .collect();
        let [index] = found.as_slice() else {
            return Err("Read memory and quote text matching exactly one live entry".into());
        };
        let removed_line = rows.remove(*index);
        let changed = join(&rows);
        let (text, moved) = fit(&changed, None, &day);
        archive_moved(root, id, &moved, &day)?;
        match files::save(root, id, None, &path, &text, Some(&file.hash)) {
            Ok(hash) => {
                record(
                    root,
                    id,
                    &topic_key,
                    origin,
                    RevisionAction::Remove,
                    &removed_line,
                    &before,
                    &text,
                    None,
                )?;
                return Ok(hash);
            }
            Err(e) if e == files::CONFLICT => continue,
            Err(e) => return Err(e),
        }
    }
    Err("Memory kept changing; try again".into())
}

/// Toggles the pin on the one live entry matching `find`. Pinning never
/// triggers consolidation of other lines, and re-pinning the same state is a
/// no-op that returns the current hash.
pub fn set_pinned(
    root: &Path,
    id: &str,
    topic_name: Option<&str>,
    find: &str,
    pinned: bool,
    origin: Origin,
) -> Result<(String, bool), String> {
    if find.trim().is_empty() {
        return Err("find must not be empty".into());
    }
    let day = date();
    let (path, topic_key) = edit_target(topic_name)?;
    let _guard = write_guard()?;
    for _ in 0..5 {
        let file = files::read(root, id, None, &path)?;
        let before = file.text.as_deref().unwrap_or_default().to_string();
        let mut rows = lines(&before);
        let found: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, line)| line.contains(find.trim()) && !line.contains("~~"))
            .map(|(i, _)| i)
            .collect();
        let [index] = found.as_slice() else {
            return Err("Read memory and quote text matching exactly one live entry".into());
        };
        let parsed = meta::parse_line(&rows[*index]);
        if parsed.text.is_empty() {
            return Err("Read memory and quote text matching exactly one live entry".into());
        }
        let mut meta = parsed.meta.clone();
        meta.pinned = pinned;
        let line_date = parsed.date.clone().unwrap_or_else(|| day.clone());
        let new_line = meta::render_line(&line_date, &parsed.text, parsed.until.as_deref(), &meta);
        if new_line == rows[*index] {
            return Ok((file.hash, pinned));
        }
        let entry_line = new_line.clone();
        rows[*index] = new_line;
        let changed = join(&rows);
        match files::save(root, id, None, &path, &changed, Some(&file.hash)) {
            Ok(hash) => {
                record(
                    root,
                    id,
                    &topic_key,
                    origin,
                    RevisionAction::Pin,
                    &entry_line,
                    &before,
                    &changed,
                    None,
                )?;
                return Ok((hash, pinned));
            }
            Err(e) if e == files::CONFLICT => continue,
            Err(e) => return Err(e),
        }
    }
    Err("Memory kept changing; try again".into())
}

#[derive(Serialize)]
pub struct FitOutcome {
    pub hash: String,
    pub moved: usize,
    pub file: String,
}

/// Manual consolidation (`memory.fit`): archives expired and struck entries
/// and trims overflow, never pinned entries.
pub fn fit_file(
    root: &Path,
    id: &str,
    topic_name: Option<&str>,
    origin: Origin,
) -> Result<FitOutcome, String> {
    let day = date();
    let (path, topic_key) = edit_target(topic_name)?;
    let _guard = write_guard()?;
    for _ in 0..5 {
        let file = files::read(root, id, None, &path)?;
        let old = file.text.as_deref().unwrap_or_default().to_string();
        let (text, moved) = fit_mode(&old, None, &day, FitMode::Full);
        if moved.is_empty() {
            return Ok(FitOutcome {
                hash: file.hash,
                moved: 0,
                file: path,
            });
        }
        archive_moved(root, id, &moved, &day)?;
        match files::save(root, id, None, &path, &text, Some(&file.hash)) {
            Ok(hash) => {
                let entry: String = moved
                    .iter()
                    .map(|line| line.as_str())
                    .collect::<Vec<_>>()
                    .join(" · ")
                    .chars()
                    .take(500)
                    .collect();
                record(
                    root,
                    id,
                    &topic_key,
                    origin,
                    RevisionAction::Fit,
                    &entry,
                    &old,
                    &text,
                    None,
                )?;
                return Ok(FitOutcome {
                    hash,
                    moved: moved.len(),
                    file: path,
                });
            }
            Err(e) if e == files::CONFLICT => continue,
            Err(e) => return Err(e),
        }
    }
    Err("Memory kept changing; try again".into())
}

/// Newest-first revision history, optionally filtered by topic. Omitted or
/// empty means every memory file; `main` / `MEMORY.md` address `MEMORY.md`.
pub fn history(
    root: &Path,
    id: &str,
    topic_name: Option<&str>,
    limit: usize,
) -> Result<revisions::History, String> {
    let filter = history_topic(topic_name)?;
    revisions::list(
        root,
        id,
        filter.as_deref(),
        limit.clamp(1, revisions::MAX_REVISIONS),
    )
}

fn history_topic(topic_name: Option<&str>) -> Result<Option<String>, String> {
    match topic_name.map(str::trim) {
        None | Some("") | Some("*") => Ok(None),
        Some("main") | Some("MEMORY.md") => Ok(Some(String::new())),
        Some("archive") => {
            Err("The archive is not revisioned; history covers MEMORY.md and topic files".into())
        }
        Some(name) => Ok(Some(topic(name)?)),
    }
}

/// Full revision content (before/after snapshots and hashes).
pub fn show_revision(root: &Path, id: &str, revision_id: &str) -> Result<Revision, String> {
    if revision_id.trim().is_empty() {
        return Err("Provide a memory revision id".into());
    }
    revisions::get(root, id, revision_id.trim())
}

/// Simple line diff for one revision.
pub fn diff_revision(root: &Path, id: &str, revision_id: &str) -> Result<Revision, String> {
    if revision_id.trim().is_empty() {
        return Err("Provide a memory revision id".into());
    }
    revisions::diff(root, id, revision_id.trim())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevertOutcome {
    pub hash: String,
    pub reverted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    pub reverted_revision: String,
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
}

/// Restores the snapshot before `revision_id` atomically under the memory
/// writer lock and records a new `revert` revision. Repeating the revert once
/// the file already equals the snapshot is a no-op with `reverted: false`.
pub fn revert_revision(
    root: &Path,
    id: &str,
    revision_id: &str,
    origin: Origin,
) -> Result<RevertOutcome, String> {
    let revision_id = revision_id.trim();
    if revision_id.is_empty() {
        return Err("Provide a memory revision id".into());
    }
    let _guard = write_guard()?;
    let revision = revisions::get(root, id, revision_id)?;
    let target = revision.topic.clone();
    let (path, topic_key) = edit_target(target.as_deref())?;
    let restore = revision.before.clone().unwrap_or_default();
    for _ in 0..5 {
        let file = files::read(root, id, None, &path)?;
        let current = file.text.as_deref().unwrap_or_default().to_string();
        if current == restore {
            return Ok(RevertOutcome {
                hash: file.hash,
                reverted: false,
                revision: None,
                reverted_revision: revision.id.clone(),
                file: path,
                topic: target,
            });
        }
        match files::save(root, id, None, &path, &restore, Some(&file.hash)) {
            Ok(hash) => {
                let entry = format!("reverted {} ({})", revision.id, revision.action.as_str());
                let recorded = record(
                    root,
                    id,
                    &topic_key,
                    origin,
                    RevisionAction::Revert,
                    &entry,
                    &current,
                    &restore,
                    Some(&revision.id),
                )?;
                return Ok(RevertOutcome {
                    hash,
                    reverted: true,
                    revision: Some(recorded),
                    reverted_revision: revision.id.clone(),
                    file: path,
                    topic: target,
                });
            }
            Err(e) if e == files::CONFLICT => continue,
            Err(e) => return Err(e),
        }
    }
    Err("Memory kept changing; try again".into())
}

#[derive(Debug, Serialize)]
pub struct Hit {
    pub file: String,
    pub line: String,
    pub date: Option<String>,
    pub id: String,
    pub kind: Kind,
    pub tags: Vec<String>,
    pub importance: u8,
    pub pinned: bool,
    pub source: Source,
    pub score: f64,
}

/// Query terms shared by the indexed and the legacy scan: lowercase words of
/// at least two characters, stopwords removed.
fn query_terms(query: &str) -> Result<Vec<String>, String> {
    let words: Vec<String> = query
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && !"_.-".contains(c))
        .filter(|w| w.chars().count() >= 2 && !meta::STOPWORDS.contains(w))
        .map(str::to_owned)
        .collect();
    if words.is_empty() {
        return Err("Use a few specific words to search memory".into());
    }
    Ok(words)
}

/// Parses the `since` filter: a date, or a duration like `7d`, `24h`, `2w`.
fn since_date(since: Option<&str>) -> Result<Option<String>, String> {
    since
        .map(|value| {
            if NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok() {
                return Ok(value.to_string());
            }
            let (digits, unit) = value.split_at(
                value
                    .char_indices()
                    .next_back()
                    .map(|(i, _)| i)
                    .unwrap_or(0),
            );
            let count = digits
                .parse::<i64>()
                .map_err(|_| "since must be YYYY-MM-DD, 7d, 24h or 2w")?;
            if !(0..=876_000).contains(&count) {
                return Err("since must be a recent positive duration".into());
            }
            let hours = match unit {
                "h" => count,
                "d" => count * 24,
                "w" => count * 168,
                _ => return Err("since must be YYYY-MM-DD, 7d, 24h or 2w".into()),
            };
            Ok((Local::now() - chrono::Duration::hours(hours))
                .format("%Y-%m-%d")
                .to_string())
        })
        .transpose()
}

fn file_for_topic(topic: &str) -> String {
    match topic {
        "" => "MEMORY.md".into(),
        "archive" => "memory/archive.md".into(),
        topic => format!("memory/{topic}.md"),
    }
}

/// The legacy substring scan, kept as the fallback when the index is
/// unavailable or FTS finds nothing (mid-word substrings its prefixes cannot
/// see). Returns rows with a flat text score; ranking comes from the other
/// signals.
fn search_legacy_rows(
    root: &Path,
    id: &str,
    terms: &[String],
    since: Option<&str>,
) -> Result<Vec<(index::Row, f64)>, String> {
    let loaded = files::load(root, id, None)?;
    let mut paths = vec![("MEMORY.md".to_string(), String::new())];
    paths.push(("memory/archive.md".to_string(), "archive".to_string()));
    paths.extend(
        loaded
            .topics
            .iter()
            .map(|t| (format!("memory/{t}.md"), t.clone())),
    );
    let mut out = Vec::new();
    for (path, topic) in paths {
        let text = files::read(root, id, None, &path)?.text.unwrap_or_default();
        for line in text.lines() {
            if !line.trim_start().starts_with("- ") {
                continue;
            }
            let parsed = meta::parse_line(line);
            if parsed.struck || parsed.text.is_empty() {
                continue;
            }
            let lower = line.to_lowercase();
            if !terms.iter().all(|w| lower.contains(w.as_str())) {
                continue;
            }
            let Some(row) = index::Row::from_parsed(&topic, &parsed) else {
                continue;
            };
            if since.is_some_and(|since| row.updated.is_empty() || row.updated.as_str() < since) {
                continue;
            }
            out.push((row, 1.0));
            if out.len() == 200 {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

/// Days between two `YYYY-MM-DD` dates, saturating at zero.
fn days_between(from: &str, to: &str) -> i64 {
    let Ok(from) = NaiveDate::parse_from_str(from, "%Y-%m-%d") else {
        return 365;
    };
    let Ok(to) = NaiveDate::parse_from_str(to, "%Y-%m-%d") else {
        return 365;
    };
    (to - from).num_days().max(0)
}

/// Hybrid search over the Bot's memory: FTS5 text ranking combined with
/// recency, importance, tag/topic overlap and pins. Falls back to the legacy
/// substring scan when the index is unavailable or finds nothing. `last_used`
/// is stamped on the returned entries in the index only, so searching never
/// moves the prompt fingerprint.
pub fn search(root: &Path, id: &str, query: &str, since: Option<&str>) -> Result<Vec<Hit>, String> {
    search_with_limit(root, id, query, since, 50)
}

pub fn search_with_limit(
    root: &Path,
    id: &str,
    query: &str,
    since: Option<&str>,
    limit: usize,
) -> Result<Vec<Hit>, String> {
    let terms = query_terms(query)?;
    let since = since_date(since)?;
    let limit = limit.clamp(1, 50);
    let today = date();
    let mut candidates: Vec<(index::Row, f64)> = Vec::new();
    let mut opened = None;
    if let Ok(index) = index::reconcile(root, id) {
        if let Ok(found) = index.search(&terms, 200) {
            let best = found.iter().map(|c| c.rank).fold(f64::INFINITY, f64::min);
            let worst = found
                .iter()
                .map(|c| c.rank)
                .fold(f64::NEG_INFINITY, f64::max);
            for candidate in found {
                // bm25 lower is better; min-max normalize across the candidate
                // set, then compress into [0.5, 1.0] so text orders results
                // without letting a small candidate set drown the metadata
                // signals (recency, importance, overlap, pins).
                let normalized = if (worst - best).abs() < f64::EPSILON {
                    1.0
                } else {
                    (worst - candidate.rank) / (worst - best)
                };
                candidates.push((candidate.row, 0.5 + 0.5 * normalized));
            }
        }
        opened = Some(index);
    }
    if candidates.is_empty() {
        candidates = search_legacy_rows(root, id, &terms, since.as_deref())?;
    }
    let mut scored: Vec<(index::Row, f64)> = candidates
        .into_iter()
        .filter(|(row, _)| {
            if row.struck {
                return false;
            }
            if row
                .expires
                .as_deref()
                .is_some_and(|expires| expires < today.as_str())
            {
                return false;
            }
            if since.as_ref().is_some_and(|since| {
                row.updated.is_empty() || row.updated.as_str() < since.as_str()
            }) {
                return false;
            }
            true
        })
        .map(|(row, text_score)| {
            let reference = row.last_used.as_deref().unwrap_or(&row.updated);
            let days = days_between(reference, &today);
            let recency = 0.5f64.powf(days as f64 / 30.0);
            let importance = row.importance as f64 / 10.0;
            let haystack = format!("{} {}", row.tags.join(" "), row.topic).to_lowercase();
            let overlap = terms
                .iter()
                .filter(|term| haystack.contains(term.as_str()))
                .count() as f64
                / terms.len() as f64;
            let pinned = if row.pinned { 1.0 } else { 0.0 };
            let score = 0.40 * text_score
                + 0.20 * recency
                + 0.15 * importance
                + 0.15 * overlap
                + 0.10 * pinned;
            (row, score)
        })
        .collect();
    scored.sort_by(|(a_row, a), (b_row, b)| {
        b.total_cmp(a)
            .then_with(|| b_row.updated.cmp(&a_row.updated))
            .then_with(|| a_row.id.cmp(&b_row.id))
    });
    scored.truncate(limit);
    let ids: Vec<String> = scored.iter().map(|(row, _)| row.id.clone()).collect();
    if let Some(index) = opened {
        let _ = index.touch(&ids, &today);
    } else {
        index::touch(root, id, &ids, &today);
    }
    Ok(scored
        .into_iter()
        .map(|(row, score)| Hit {
            file: file_for_topic(&row.topic),
            line: row.line,
            date: (!row.updated.is_empty()).then(|| row.updated.clone()),
            id: row.id,
            kind: row.kind,
            tags: row.tags,
            importance: row.importance,
            pinned: row.pinned,
            source: row.source,
            score: (score * 1000.0).round() / 1000.0,
        })
        .collect())
}
