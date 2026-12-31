//! Voluntary feedback and opt-in crash reports.
//!
//! Nothing here runs on its own: the app only calls [`send_to`] after the
//! user presses Send, and only includes the anonymous install id persisted by
//! [`ensure_install_id`] in the payload the dialog previewed.
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};

/// The single endpoint for feedback and crash reports (schema 1).
pub const ENDPOINT: &str = "https://hooks.zeryn.pro/nc-feedback/v1/feedback";
/// Environment override for tests and staging builds.
pub const ENDPOINT_ENV: &str = "NATIVE_CODE_FEEDBACK_URL";
pub const SCHEMA: u32 = 1;
pub const MAX_MESSAGE_CHARS: usize = 4000;
pub const MAX_CONTACT_CHARS: usize = 200;
/// Upper bound for a serialized report payload; the dialogs show an inline
/// error instead of truncating anything silently.
pub const MAX_REPORT_BYTES: usize = 256 * 1024;
/// Backtrace kept in the crash marker (visible `[truncated]` suffix when hit).
pub const MAX_BACKTRACE_CHARS: usize = 6_000;
/// Log tail kept in the crash marker (visible omission header when hit).
pub const MAX_LOG_TAIL_CHARS: usize = 10_000;
/// Serialized size ceiling for `<data>/crash/last-crash.json`.
pub const MAX_MARKER_BYTES: usize = 16_000;
const INSTALL_ID_FILE: &str = "install_id";
const CRASH_DIR: &str = "crash";
const CRASH_FILE: &str = "last-crash.json";
const TRUNCATED_SUFFIX: &str = "\n… [truncated]";
const LOG_OMITTED_HEADER: &str = "… [earlier log lines omitted]";

/// The URL a report is posted to: `NATIVE_CODE_FEEDBACK_URL` when set.
pub fn endpoint() -> String {
    std::env::var(ENDPOINT_ENV)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| ENDPOINT.to_owned())
}

pub fn os_name() -> String {
    match std::env::consts::OS {
        "windows" => "windows",
        "macos" => "macos",
        "linux" => "linux",
        other => other,
    }
    .to_owned()
}

pub fn arch_name() -> String {
    match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        other => other,
    }
    .to_owned()
}

/// RFC 3339 timestamp in UTC, seconds precision.
pub fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Feedback,
    Crash,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Feedback => "feedback",
            Kind::Crash => "crash",
        }
    }
}

/// Schema 1 payload. Field names and order are the wire contract.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Payload {
    pub schema: u32,
    pub kind: Kind,
    pub install_id: String,
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub message: String,
    pub contact: String,
    pub occurred_at: String,
    pub details: serde_json::Value,
}

impl Payload {
    pub fn new(
        kind: Kind,
        install_id: impl Into<String>,
        app_version: impl Into<String>,
        message: impl Into<String>,
        contact: impl Into<String>,
        occurred_at: impl Into<String>,
        details: serde_json::Value,
    ) -> Self {
        Self {
            schema: SCHEMA,
            kind,
            install_id: install_id.into(),
            app_version: app_version.into(),
            os: os_name(),
            arch: arch_name(),
            message: message.into(),
            contact: contact.into(),
            occurred_at: occurred_at.into(),
            details,
        }
    }
}

/// Validates a feedback message and optional contact before building a payload.
/// Nothing is trimmed on the way out, so the preview matches the wire exactly.
pub fn validate_feedback(message: &str, contact: &str) -> Result<(), String> {
    validate_message(Kind::Feedback, message)?;
    if contact.chars().count() > MAX_CONTACT_CHARS {
        return Err(format!(
            "Contact is too long ({} characters; the limit is {MAX_CONTACT_CHARS}).",
            contact.chars().count()
        ));
    }
    Ok(())
}

pub fn validate_message(kind: Kind, message: &str) -> Result<(), String> {
    let count = message.chars().count();
    if count > MAX_MESSAGE_CHARS {
        return Err(format!(
            "Message is too long ({count} characters; the limit is {MAX_MESSAGE_CHARS})."
        ));
    }
    if kind == Kind::Feedback && message.trim().is_empty() {
        return Err("Write a message before sending.".into());
    }
    if kind == Kind::Crash && message.trim().is_empty() {
        return Err("The crash report has no message.".into());
    }
    Ok(())
}

pub fn build_feedback(
    install_id: impl Into<String>,
    app_version: impl Into<String>,
    message: impl Into<String>,
    contact: impl Into<String>,
    occurred_at: impl Into<String>,
) -> Result<Payload, String> {
    let message = message.into();
    let contact = contact.into();
    validate_feedback(&message, &contact)?;
    Ok(Payload::new(
        Kind::Feedback,
        install_id,
        app_version,
        message,
        contact,
        occurred_at,
        serde_json::json!({}),
    ))
}

/// Builds a crash payload whose `details.crash` is exactly the edited preview.
pub fn build_crash(
    install_id: impl Into<String>,
    app_version: impl Into<String>,
    note: impl Into<String>,
    contact: impl Into<String>,
    occurred_at: impl Into<String>,
    crash: CrashMarker,
) -> Result<Payload, String> {
    let note = note.into();
    if note.chars().count() > MAX_MESSAGE_CHARS {
        return Err(format!(
            "Message is too long ({} characters; the limit is {MAX_MESSAGE_CHARS}).",
            note.chars().count()
        ));
    }
    let contact = contact.into();
    if contact.chars().count() > MAX_CONTACT_CHARS {
        return Err(format!(
            "Contact is too long ({} characters; the limit is {MAX_CONTACT_CHARS}).",
            contact.chars().count()
        ));
    }
    let message = if note.trim().is_empty() {
        crash_summary(&crash)
    } else {
        note
    };
    let payload = Payload::new(
        Kind::Crash,
        install_id,
        app_version,
        message,
        contact,
        occurred_at,
        serde_json::json!({ "crash": crash }),
    );
    let size = serde_json::to_string(&payload)
        .map_err(|error| format!("Could not encode the report: {error}"))?
        .len();
    if size > MAX_REPORT_BYTES {
        return Err(format!(
            "The report is too large ({size} bytes; the limit is {MAX_REPORT_BYTES}). Remove some lines from the preview."
        ));
    }
    Ok(payload)
}

pub fn crash_summary(crash: &CrashMarker) -> String {
    if crash.location.trim().is_empty() {
        crash.message.clone()
    } else {
        format!("{} at {}", crash.message, crash.location)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendReceipt {
    /// Server-assigned id, when the response included one.
    pub id: Option<String>,
}

/// Posts one report to the configured endpoint. Blocking; call it off the UI
/// thread. Never retries and never follows redirects.
pub fn send(payload: &Payload) -> Result<SendReceipt, String> {
    send_to(&endpoint(), payload)
}

pub fn send_to(url: &str, payload: &Payload) -> Result<SendReceipt, String> {
    let body = serde_json::to_string(payload)
        .map_err(|error| format!("Could not encode the report: {error}"))?;
    if body.len() > MAX_REPORT_BYTES {
        return Err(format!(
            "The report is too large ({} bytes; the limit is {MAX_REPORT_BYTES}).",
            body.len()
        ));
    }
    let user_agent = format!("NativeCode/{}", payload.app_version);
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .timeout_connect(Duration::from_secs(5))
        .redirects(0)
        .build();
    let response = agent
        .post(url)
        .set("Content-Type", "application/json")
        .set("Accept", "application/json")
        .set("User-Agent", &user_agent)
        .send_string(&body);
    match response {
        Ok(response) => {
            let text = response.into_string().unwrap_or_default();
            let id = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|value| match value.get("id") {
                    Some(serde_json::Value::String(id)) => Some(id.clone()),
                    Some(serde_json::Value::Number(id)) => Some(id.to_string()),
                    _ => None,
                })
                .filter(|id| !id.trim().is_empty());
            Ok(SendReceipt { id })
        }
        Err(ureq::Error::Status(code, response)) => {
            let detail = response
                .into_string()
                .ok()
                .map(|text| text.trim().chars().take(200).collect::<String>())
                .unwrap_or_default();
            if detail.is_empty() {
                Err(format!("The feedback server returned HTTP {code}."))
            } else {
                Err(format!(
                    "The feedback server returned HTTP {code}: {detail}"
                ))
            }
        }
        Err(ureq::Error::Transport(error)) => {
            Err(format!("Could not reach the feedback server: {error}"))
        }
    }
}

/// The persistent random UUID v4 stored at `<data_dir>/install_id`.
pub fn install_id_path(data_dir: &Path) -> PathBuf {
    data_dir.join(INSTALL_ID_FILE)
}

/// Reads the stored install id, or generates and persists a new UUID v4 once.
pub fn ensure_install_id(data_dir: &Path) -> Result<String, String> {
    let path = install_id_path(data_dir);
    if let Ok(text) = fs::read_to_string(&path) {
        let trimmed = text.trim();
        if let Ok(parsed) = uuid::Uuid::parse_str(trimmed) {
            if parsed.get_version_num() == 4 {
                return Ok(parsed.hyphenated().to_string());
            }
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    fs::create_dir_all(data_dir)
        .map_err(|error| format!("Cannot create {}: {error}", data_dir.display()))?;
    fs::write(&path, format!("{id}\n"))
        .map_err(|error| format!("Cannot write {}: {error}", path.display()))?;
    Ok(id)
}

// ---------------------------------------------------------------------------
// Redaction and sanitization shared with the panic hook.
// ---------------------------------------------------------------------------

static REDACTOR: LazyLock<Redactor> = LazyLock::new(|| {
    let patterns = [
        // Header-style values may contain spaces and cookies (';'), so the
        // unquoted branch consumes the rest of the line. Quoted JSON values
        // stop at their closing quote.
        r#"(?i)(["']?\b(?:proxy[-_]?authorization|authorization|set[-_]?cookie|cookie|x[-_]?api[-_]?key)\b["']?\s*[:=]\s*)(?:"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|[^\r\n]+)"#,
        // Named secrets in query strings, JSON, environment dumps and loose
        // log lines.
        r#"(?i)(["']?\b(?:api[-_]?key|apikey|access[-_]?token|accesstoken|refresh[-_]?token|refreshtoken|id[-_]?token|idtoken|auth[-_]?token|authtoken|token|client[-_]?secret|clientsecret|secret[-_]?key|secretkey|secret|password|passwd|pwd|session[-_]?id|sessionid|private[-_]?key|privatekey)\b["']?\s*[:=]\s*)(?:"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|[^\s,;&"'\r\n]+)"#,
        // Standalone bearer/basic credentials, even without a header name.
        r#"(?i)\b(Bearer|Basic|Digest)\s+[^\s,;"']+"#,
        // Credentials embedded in URLs.
        r#"(?i)((?:https?|wss?|ftp|ssh|socks5?)://)[^/\s:@]+:[^/\s@]+@"#,
        // JWTs.
        r#"\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+"#,
        // PEM private key blocks (multiline).
        r#"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----"#,
    ]
    .into_iter()
    .map(|pattern| Regex::new(pattern).expect("valid log redaction pattern"))
    .collect();
    let prefixes = Regex::new(
        r#"\b(?:sk-(?:ant-|proj-)?[A-Za-z0-9_-]{10,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|xox[abprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|ASIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{20,}|glpat-[A-Za-z0-9_-]{10,}|npm_[A-Za-z0-9]{20,})"#,
    )
    .expect("valid log token pattern");
    Redactor { patterns, prefixes }
});

struct Redactor {
    patterns: Vec<Regex>,
    prefixes: Regex,
}

/// Replaces credentials, keys and tokens with `[REDACTED]`.
pub fn redact_secrets(input: &str) -> String {
    let mut text = input.to_owned();
    for pattern in REDACTOR.patterns.iter() {
        text = pattern.replace_all(&text, "${1}[REDACTED]").into_owned();
    }
    REDACTOR
        .prefixes
        .replace_all(&text, "[REDACTED]")
        .into_owned()
}

/// Redacts credentials and then strips the user's home directory and user
/// name when they appear.
pub fn sanitize_text(input: &str, home: Option<&str>, user: Option<&str>) -> String {
    let mut text = redact_secrets(input);
    if let Some(home) = home.map(str::trim).filter(|home| !home.is_empty()) {
        text = strip_identity(&text, home, "~");
        let alternate = home.replace('\\', "/");
        if alternate != home {
            text = strip_identity(&text, &alternate, "~");
        }
        let windows = home.replace('/', "\\");
        if windows != home && windows != alternate {
            text = strip_identity(&text, &windows, "~");
        }
    }
    if let Some(user) = user.map(str::trim).filter(|user| user.chars().count() >= 3) {
        text = strip_identity(&text, user, "[user]");
    }
    text
}

/// Case-insensitive literal replacement while preserving the rest of the text.
fn strip_identity(text: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() || !contains_ignore_ascii_case(text, needle) {
        return text.to_owned();
    }
    let lower_text = text.to_lowercase();
    let lower_needle = needle.to_lowercase();
    if lower_text.len() != text.len() {
        // Non-ASCII case folding changed the byte layout: fall back to an
        // exact-case replacement so slices stay valid.
        return text.replace(needle, replacement);
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    while let Some(offset) = lower_text[cursor..].find(&lower_needle) {
        let start = cursor + offset;
        out.push_str(&text[cursor..start]);
        out.push_str(replacement);
        cursor = start + needle.len();
    }
    out.push_str(&text[cursor..]);
    out
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

/// Bounds a backtrace from the end, keeping the top frames and adding a
/// visible suffix when truncated.
pub fn bound_backtrace(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let keep = max_chars.saturating_sub(TRUNCATED_SUFFIX.chars().count());
    let mut out: String = text.chars().take(keep).collect();
    out.push_str(TRUNCATED_SUFFIX);
    out
}

/// Keeps the most recent `max_chars` characters of a log tail, aligning to a
/// line start and marking the omission with a visible header line.
pub fn bound_log_tail(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let header = format!("{LOG_OMITTED_HEADER}\n");
    let budget = max_chars.saturating_sub(header.chars().count());
    let tail: String = text.chars().skip(count - budget).collect();
    let tail = match tail.find('\n') {
        Some(index) if index + 1 < tail.len() => tail[index + 1..].to_owned(),
        _ => tail,
    };
    format!("{header}{tail}")
}

// ---------------------------------------------------------------------------
// Crash marker stored at `<data_dir>/crash/last-crash.json`.
// ---------------------------------------------------------------------------

/// Sanitized crash data. The preview edits these exact fields and sends them
/// unchanged, so nothing reaches the server that the dialog did not show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashMarker {
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub occurred_at: String,
    pub message: String,
    pub location: String,
    pub backtrace: String,
    pub log_tail: String,
}

impl CrashMarker {
    /// Rebuilds a marker from the preview's edited fields, keeping the
    /// metadata the user cannot edit.
    pub fn with_edits(&self, backtrace: String, log_tail: String) -> Self {
        Self {
            backtrace,
            log_tail,
            ..self.clone()
        }
    }
}

pub fn crash_marker_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CRASH_DIR).join(CRASH_FILE)
}

/// Sanitizes and bounds everything the panic hook captured. Truncation is
/// always visible in the stored text.
#[allow(clippy::too_many_arguments)]
pub fn build_crash_marker(
    app_version: &str,
    occurred_at: &str,
    panic_message: &str,
    location: &str,
    backtrace: &str,
    log_tail: &str,
    home: Option<&str>,
    user: Option<&str>,
) -> CrashMarker {
    let marker = CrashMarker {
        app_version: app_version.to_owned(),
        os: os_name(),
        arch: arch_name(),
        occurred_at: occurred_at.to_owned(),
        message: sanitize_text(panic_message, home, user),
        location: sanitize_text(location, home, user),
        backtrace: bound_backtrace(&sanitize_text(backtrace, home, user), MAX_BACKTRACE_CHARS),
        log_tail: bound_log_tail(&sanitize_text(log_tail, home, user), MAX_LOG_TAIL_CHARS),
    };
    fit_marker(marker)
}

/// Shrinks the editable fields until the serialized marker fits
/// [`MAX_MARKER_BYTES`], keeping visible omission markers.
fn fit_marker(mut marker: CrashMarker) -> CrashMarker {
    let size = |marker: &CrashMarker| serde_json::to_string(marker).map(|s| s.len()).unwrap_or(0);
    while size(&marker) > MAX_MARKER_BYTES {
        if marker.log_tail.chars().count() > 200 {
            let next = marker.log_tail.chars().count() * 3 / 4;
            marker.log_tail = bound_log_tail(&marker.log_tail, next);
        } else if marker.backtrace.chars().count() > 200 {
            let next = marker.backtrace.chars().count() * 3 / 4;
            marker.backtrace = bound_backtrace(&marker.backtrace, next);
        } else {
            break;
        }
    }
    marker
}

/// Parses a marker, returning `None` for corrupt JSON or invalid metadata and
/// removing the broken file so it cannot trigger a startup loop.
pub fn read_crash_marker(data_dir: &Path) -> Option<CrashMarker> {
    let path = crash_marker_path(data_dir);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(_) => return None,
    };
    let valid = serde_json::from_str::<CrashMarker>(&text)
        .ok()
        .filter(|marker| {
            !marker.app_version.trim().is_empty()
                && !marker.occurred_at.trim().is_empty()
                && !marker.message.trim().is_empty()
                && serde_json::to_string(marker)
                    .map(|json| json.len() <= MAX_MARKER_BYTES)
                    .unwrap_or(false)
        });
    if valid.is_none() {
        let _ = fs::remove_file(&path);
    }
    valid
}

pub fn write_crash_marker(data_dir: &Path, marker: &CrashMarker) -> Result<PathBuf, String> {
    let path = crash_marker_path(data_dir);
    let marker = fit_marker(marker.clone());
    let body = serde_json::to_string(&marker)
        .map_err(|error| format!("Could not encode the crash marker: {error}"))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Cannot create {}: {error}", parent.display()))?;
    }
    fs::write(&path, body).map_err(|error| format!("Cannot write {}: {error}", path.display()))?;
    Ok(path)
}

/// Deletes the pending crash marker, if any.
pub fn clear_crash_marker(data_dir: &Path) -> Result<(), String> {
    let path = crash_marker_path(data_dir);
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Cannot remove {}: {error}", path.display())),
    }
    if let Some(parent) = path.parent() {
        let _ = fs::remove_dir(parent);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "native-code-feedback-{tag}-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn endpoint_defaults_to_the_documented_url() {
        assert_eq!(ENDPOINT, "https://hooks.zeryn.pro/nc-feedback/v1/feedback");
        // No other test sets the override process-wide.
        if std::env::var_os(ENDPOINT_ENV).is_none() {
            assert_eq!(endpoint(), ENDPOINT);
        }
    }

    #[test]
    fn install_id_is_created_once_persisted_and_is_uuid_v4() {
        let dir = temp_dir("install-id");
        let first = ensure_install_id(&dir).expect("create install id");
        let parsed = uuid::Uuid::parse_str(&first).expect("valid uuid");
        assert_eq!(parsed.get_version_num(), 4);
        assert_eq!(first.len(), 36);
        let on_disk = fs::read_to_string(install_id_path(&dir)).unwrap();
        assert_eq!(on_disk.trim(), first);
        let second = ensure_install_id(&dir).expect("reuse install id");
        assert_eq!(first, second);
        // Other characters in the file are normalized, not regenerated.
        fs::write(install_id_path(&dir), format!("  {first}\r\n")).unwrap();
        assert_eq!(ensure_install_id(&dir).unwrap(), first);
        // Corrupt content is replaced with a fresh v4 id.
        fs::write(install_id_path(&dir), "not-a-uuid").unwrap();
        let replaced = ensure_install_id(&dir).unwrap();
        assert_ne!(replaced, first);
        assert_eq!(
            uuid::Uuid::parse_str(&replaced).unwrap().get_version_num(),
            4
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn feedback_payload_matches_schema_one_field_for_field() {
        let payload = build_feedback(
            "11111111-1111-4111-8111-111111111111",
            "0.9.4",
            "The button did nothing",
            "me@example.com",
            "2026-12-31T10:00:00Z",
        )
        .unwrap();
        let value = serde_json::to_value(&payload).unwrap();
        assert_eq!(value["schema"], 1);
        assert_eq!(value["kind"], "feedback");
        assert_eq!(value["install_id"], "11111111-1111-4111-8111-111111111111");
        assert_eq!(value["app_version"], "0.9.4");
        assert_eq!(value["os"], os_name());
        assert_eq!(value["arch"], arch_name());
        assert_eq!(value["message"], "The button did nothing");
        assert_eq!(value["contact"], "me@example.com");
        assert_eq!(value["occurred_at"], "2026-12-31T10:00:00Z");
        assert_eq!(value["details"], serde_json::json!({}));
        assert_eq!(
            value.as_object().unwrap().keys().collect::<Vec<_>>(),
            vec![
                "app_version",
                "arch",
                "contact",
                "details",
                "install_id",
                "kind",
                "message",
                "occurred_at",
                "os",
                "schema"
            ]
        );
        let expected_os = match std::env::consts::OS {
            "windows" | "macos" | "linux" => std::env::consts::OS,
            _ => std::env::consts::OS,
        };
        assert_eq!(os_name(), expected_os);
        assert_eq!(arch_name(), std::env::consts::ARCH);
    }

    #[test]
    fn feedback_validation_enforces_lengths_and_required_message() {
        assert!(validate_feedback("   ", "").is_err());
        let max = "a".repeat(MAX_MESSAGE_CHARS);
        assert!(validate_feedback(&max, "").is_ok());
        let too_long = "a".repeat(MAX_MESSAGE_CHARS + 1);
        assert!(validate_feedback(&too_long, "").is_err());
        let contact = "c".repeat(MAX_CONTACT_CHARS);
        assert!(validate_feedback("hi", &contact).is_ok());
        let contact = "c".repeat(MAX_CONTACT_CHARS + 1);
        assert!(validate_feedback("hi", &contact).is_err());
        // Multi-byte characters count as characters, not bytes.
        let multibyte = "é".repeat(MAX_MESSAGE_CHARS);
        assert!(validate_feedback(&multibyte, "").is_ok());
        // Validation never trims the previewed text.
        let payload = build_feedback("id", "1.0.0", "  padded  ", "", "now").unwrap();
        assert_eq!(payload.message, "  padded  ");
    }

    #[test]
    fn redaction_and_identity_stripping_keep_secrets_and_users_out() {
        let home = r"C:\Users\eSagra";
        let user = "eSagra";
        let pass_name = ["pass", "word"].concat();
        let hunter = ["hun", "ter2"].concat();
        let input = format!(
            "panic at {home}\\Projects\\app.rs\nuser {user} opened {pass_name}={hunter}\nAuthorization: Bearer abc123"
        );
        let out = sanitize_text(&input, Some(home), Some(user));
        assert!(!out.contains(home), "{out}");
        assert!(!out.contains(user), "{out}");
        assert!(!out.contains(&hunter), "{out}");
        assert!(!out.contains("abc123"), "{out}");
        assert!(out.contains("~\\Projects\\app.rs"), "{out}");
        assert!(out.contains("[user]"), "{out}");
        assert!(out.contains("[REDACTED]"), "{out}");
        // Slash variants of the home directory are stripped as well.
        let slash_home = home.replace('\\', "/");
        let out = sanitize_text(&format!("in {slash_home}/file"), Some(home), None);
        assert!(!out.contains(&slash_home), "{out}");
    }

    #[test]
    fn backtrace_and_log_tail_truncation_is_visible_and_bounded() {
        let lines: String = (0..500).map(|index| format!("line-{index:03}\n")).collect();
        let bounded = bound_log_tail(&lines, 200);
        assert!(bounded.starts_with(LOG_OMITTED_HEADER));
        assert!(bounded.contains("line-499"));
        assert!(!bounded.contains("line-000"));
        assert!(bounded.chars().count() <= 200 + 1);
        assert_eq!(bound_log_tail("short", 200), "short");
        let backtrace = "frame\n".repeat(500);
        let bounded = bound_backtrace(&backtrace, 100);
        assert!(bounded.ends_with("[truncated]"));
        assert!(bounded.chars().count() <= 100);
        assert_eq!(bound_backtrace("frame", 100), "frame");
    }

    #[test]
    fn crash_marker_round_trips_redacted_and_corrupt_markers_are_removed() {
        let dir = temp_dir("marker");
        let home = "/home/alice";
        let marker = build_crash_marker(
            "0.9.4",
            "2026-12-31T10:00:00Z",
            &format!("boom in {home}/app token=secret123"),
            &format!("{home}/src/main.rs:1:1"),
            "backtrace line",
            &format!("log {home}\ntoken=secret123"),
            Some(home),
            Some("alice"),
        );
        assert!(!marker.message.contains("secret123"));
        assert!(!marker.log_tail.contains("secret123"));
        assert!(!marker.message.contains(home));
        assert!(!marker.location.contains(home));
        assert!(!marker.log_tail.contains(home));
        write_crash_marker(&dir, &marker).unwrap();
        let read = read_crash_marker(&dir).expect("marker reads back");
        assert_eq!(read, marker);
        let serialized = fs::read_to_string(crash_marker_path(&dir)).unwrap();
        assert!(serialized.len() <= MAX_MARKER_BYTES);

        // A huge marker is still bounded when written.
        let big = build_crash_marker(
            "0.9.4",
            "2026-12-31T10:00:00Z",
            "boom",
            "main.rs:1:1",
            &"x".repeat(50_000),
            &"y".repeat(100_000),
            None,
            None,
        );
        write_crash_marker(&dir, &big).unwrap();
        let raw = fs::read_to_string(crash_marker_path(&dir)).unwrap();
        assert!(raw.len() <= MAX_MARKER_BYTES, "{}", raw.len());
        let read = read_crash_marker(&dir).unwrap();
        assert!(read.backtrace.contains("[truncated]") || read.log_tail.contains("omitted"));

        // Corrupt JSON and missing metadata are dropped and cleaned up.
        fs::write(crash_marker_path(&dir), "{not json").unwrap();
        assert!(read_crash_marker(&dir).is_none());
        assert!(!crash_marker_path(&dir).exists());
        fs::write(
            crash_marker_path(&dir),
            serde_json::json!({
                "app_version": "",
                "os": "windows",
                "arch": "x86_64",
                "occurred_at": "now",
                "message": "boom",
                "location": "",
                "backtrace": "",
                "log_tail": ""
            })
            .to_string(),
        )
        .unwrap();
        assert!(read_crash_marker(&dir).is_none());
        assert!(!crash_marker_path(&dir).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn crash_payload_uses_the_exact_edited_details() {
        let marker = CrashMarker {
            app_version: "0.9.4".into(),
            os: "windows".into(),
            arch: "x86_64".into(),
            occurred_at: "2026-12-31T10:00:00Z".into(),
            message: "boom".into(),
            location: "main.rs:1:1".into(),
            backtrace: "frame a\nframe b".into(),
            log_tail: "line 1\nline 2".into(),
        };
        let edited = marker.with_edits("frame a".into(), "line 2".into());
        let payload = build_crash(
            "11111111-1111-4111-8111-111111111111",
            "0.9.4",
            "",
            "",
            "2026-12-31T10:00:00Z",
            edited.clone(),
        )
        .unwrap();
        let value = serde_json::to_value(&payload).unwrap();
        assert_eq!(value["schema"], 1);
        assert_eq!(value["kind"], "crash");
        assert_eq!(value["message"], "boom at main.rs:1:1");
        assert_eq!(value["contact"], "");
        assert_eq!(value["details"]["crash"]["backtrace"], "frame a");
        assert_eq!(value["details"]["crash"]["log_tail"], "line 2");
        // A user note replaces the summary message.
        let noted =
            build_crash("id", "0.9.4", "I was opening a project", "", "now", edited).unwrap();
        assert_eq!(noted.message, "I was opening a project");
        assert!(build_crash("id", "0.9.4", &"n".repeat(4001), "", "now", marker).is_err());
    }

    fn serve_once(response: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            let mut header_end = None;
            let mut expected = 0usize;
            loop {
                let read = std::io::Read::read(&mut stream, &mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                if header_end.is_none() {
                    if let Some(index) = request.windows(4).position(|window| window == b"\r\n\r\n")
                    {
                        header_end = Some(index + 4);
                        let head = String::from_utf8_lossy(&request[..index]);
                        expected = head
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|value| value.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                    }
                }
                if let Some(end) = header_end {
                    if request.len() >= end + expected {
                        break;
                    }
                }
            }
            let _ = std::io::Write::write_all(&mut stream, response.as_bytes());
            String::from_utf8_lossy(&request).into_owned()
        });
        (format!("http://{address}/nc-feedback/v1/feedback"), handle)
    }

    #[test]
    fn send_posts_one_schema_one_json_request_with_minimal_headers() {
        let body = r#"{"id":"fb_123"}"#;
        let response = format!(
            "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (url, server) = serve_once(Box::leak(response.into_boxed_str()));
        let payload = build_feedback(
            "11111111-1111-4111-8111-111111111111",
            "0.9.4",
            "hello",
            "",
            "2026-12-31T10:00:00Z",
        )
        .unwrap();
        let receipt = send_to(&url, &payload).expect("send succeeds");
        assert_eq!(receipt.id.as_deref(), Some("fb_123"));
        let request = server.join().unwrap();
        let (head, sent_body) = request.split_once("\r\n\r\n").unwrap();
        assert!(
            head.starts_with("POST /nc-feedback/v1/feedback HTTP/1.1"),
            "{head}"
        );
        let lower = head.to_ascii_lowercase();
        assert!(lower.contains("content-type: application/json"), "{head}");
        assert!(lower.contains("user-agent: nativecode/0.9.4"), "{head}");
        assert!(!lower.contains("cookie"), "{head}");
        let sent: serde_json::Value = serde_json::from_str(sent_body).unwrap();
        assert_eq!(sent["schema"], 1);
        assert_eq!(sent["kind"], "feedback");
        assert_eq!(sent["message"], "hello");
        assert_eq!(sent["details"], serde_json::json!({}));
    }

    #[test]
    fn send_reports_http_errors_without_retrying() {
        let body = r#"{"error":"bad schema"}"#;
        let response = format!(
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (url, server) = serve_once(Box::leak(response.into_boxed_str()));
        let payload = build_feedback("id", "0.9.4", "hello", "", "now").unwrap();
        let error = send_to(&url, &payload).unwrap_err();
        assert!(error.contains("400"), "{error}");
        let request = server.join().unwrap();
        assert!(request.starts_with("POST "));
    }
}
