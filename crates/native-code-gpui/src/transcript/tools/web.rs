//! Native card for the built-in `web_search` / `web_fetch` / `web_docs`
//! tools: running, completed results, failures and cancellations, with
//! clickable result links that open in the user's browser. Web content is
//! rendered as plain text or sanitized Markdown only — never as HTML.
use crate::markdown::{self, Part};
use crate::theme::*;
use crate::transcript::TranscriptView;
use gpui::{
    AnyElement, BoxShadow, Context, Div, FontWeight, IntoElement, Render, Role, SharedString,
    Stateful, Transformation, Window, div, percentage, prelude::*, px, relative,
};
use native_code_core::tool::{ToolCall, ToolState, WebStep};
use native_code_core::web::{FetchProvider, SearchProvider};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};

const COLLAPSED_RESULTS: usize = 3;
const COLLAPSED_PREVIEW_CHARS: usize = 700;
const EXPANDED_PREVIEW_CHARS: usize = 3600;
const COLLAPSED_PREVIEW_ROWS: usize = 10;
const EXPANDED_PREVIEW_ROWS: usize = 90;
const COLLAPSED_RAW_CHARS: usize = 700;
const EXPANDED_RAW_CHARS: usize = 3600;

#[derive(Clone, Debug, Default, Deserialize)]
struct SearchResultView {
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    snippet: Option<String>,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    source: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct SearchView {
    #[serde(default)]
    provider: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    results: Vec<SearchResultView>,
    #[serde(default, alias = "nextOffset")]
    next_offset: Option<usize>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct FetchView {
    #[serde(default)]
    provider: String,
    #[serde(default, alias = "finalUrl")]
    final_url: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    title: String,
    #[serde(default, alias = "contentType")]
    content_type: String,
    #[serde(default)]
    markdown: String,
    #[serde(default)]
    offset: usize,
    #[serde(default, alias = "totalChars")]
    total_chars: Option<usize>,
    #[serde(default)]
    truncated: bool,
    #[serde(default, alias = "nextOffset")]
    next_offset: Option<usize>,
    #[serde(default, alias = "wordCount")]
    word_count: Option<usize>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default, alias = "siteName")]
    site_name: Option<String>,
    #[serde(default)]
    published: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct RequestInfo {
    query: String,
    url: String,
    provider: String,
    offset: usize,
}

/// What a search asked and how much it found, read once from its call.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WebSearchFacts {
    query: String,
    key: String,
    results: usize,
}

impl WebSearchFacts {
    pub(crate) fn read(call: &ToolCall) -> Self {
        let info = request_info(call);
        let query = normalized_query(&info.query);
        let key = if query.is_empty() {
            format!("id:{}", call.id)
        } else {
            format!("{}:{query}", info.offset)
        };
        let query = match (query.is_empty(), info.offset) {
            (true, _) => "Untitled search".to_owned(),
            (false, 0) => query,
            (false, offset) => format!("{query} \u{00b7} from {}", offset + 1),
        };
        Self {
            query,
            key,
            results: search_result_count(call, &info),
        }
    }
}

/// One web search call in a group, kept with its source row so its card
/// selectors and timings stay stable across rebuilds.
#[derive(Clone, Debug)]
pub(crate) struct WebSearchItem {
    pub at: usize,
    pub call: std::sync::Arc<ToolCall>,
    pub facts: std::sync::Arc<WebSearchFacts>,
}

impl WebSearchItem {
    /// Whether both calls ask for the same page of the same query.
    pub(crate) fn repeats(&self, other: &Self) -> bool {
        self.facts.key == other.facts.key
    }
}

#[derive(Clone, Debug)]
struct WebSearchEntry {
    at: usize,
    call: std::sync::Arc<ToolCall>,
    repeat: usize,
    facts: std::sync::Arc<WebSearchFacts>,
}

impl PartialEq for WebSearchEntry {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at
            && self.repeat == other.repeat
            && self.facts == other.facts
            && (Arc::ptr_eq(&self.call, &other.call) || self.call == other.call)
    }
}

/// Presentation summary for the web searches one card stands for:
/// deduplicated by query and page, with aggregated result and state counts.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct WebSearchSummary {
    pub total: usize,
    pub results: usize,
    pub running: usize,
    pub failed: usize,
    pub cancelled: usize,
    entries: Vec<WebSearchEntry>,
}

#[derive(Clone, Debug, Default)]
struct Analysis {
    search: Option<SearchView>,
    fetch: Option<FetchView>,
    error: Option<String>,
    text: Option<String>,
    provider: String,
    is_error: bool,
}

struct Failure {
    title: &'static str,
    detail: String,
    settings_cta: bool,
}

fn selector_fn(selector: String) -> impl Fn() -> String + 'static {
    move || selector.clone()
}

fn format_elapsed(duration: Duration) -> String {
    let ms = duration.as_millis();
    if ms < 1000 {
        return format!("{}ms", ms.max(1));
    }
    let secs = duration.as_secs_f32();
    if secs < 60. {
        if secs < 10. {
            format!("{secs:.1}s")
        } else {
            format!("{:.0}s", secs)
        }
    } else {
        let whole = duration.as_secs();
        format!("{}m {}s", whole / 60, whole % 60)
    }
}

fn format_int(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn take_chars(text: &str, max: usize) -> (String, bool) {
    let mut out = String::new();
    let mut truncated = false;
    for (index, ch) in text.chars().enumerate() {
        if index >= max {
            truncated = true;
            break;
        }
        out.push(ch);
    }
    (out, truncated)
}

fn truncate_message(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > max {
        let mut out: String = chars.into_iter().take(max - 1).collect();
        out.push('…');
        out
    } else {
        text.to_owned()
    }
}

fn humanize_message(message: &str) -> String {
    message
        .trim()
        .replace("Settings -> Web", "Settings → Web")
        .replace("Settings -> Vault", "Settings → Vault")
        .replace("Settings -> Images", "Settings → Images")
        .replace("Settings -> MCP", "Settings → MCP")
}

fn clean_snippet(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn display_url(url: &str) -> String {
    let rest = url
        .trim()
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url.trim());
    rest.trim_start_matches("www.").to_owned()
}

fn number_header(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('[')?;
    let close = rest.find(']')?;
    let number = &rest[..close];
    if number.is_empty() || !number.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let title = rest[close + 1..].strip_prefix(' ')?;
    if title.trim().is_empty() {
        return None;
    }
    Some((number, title))
}

/// Some harnesses (notably a built-in `web_search` tool) return numbered
/// plain-text results instead of the core JSON shape:
///
/// ```text
/// [1] Title
///     https://example.com/page
///     Snippet…
/// ```
fn parse_numbered_search(text: &str, query: &str) -> Option<SearchView> {
    let lines: Vec<&str> = text.lines().collect();
    let mut results = Vec::new();
    let mut index = 0usize;
    while index < lines.len() {
        let line = lines[index];
        if line.trim_start().starts_with("Full excerpts") {
            break;
        }
        if let Some((_, title)) = number_header(line)
            && let Some(url) = lines
                .get(index + 1)
                .map(|line| line.trim())
                .filter(|line| line.starts_with("http://") || line.starts_with("https://"))
        {
            let mut next = index + 2;
            let mut snippet = Vec::new();
            while next < lines.len() {
                if lines[next].trim_start().starts_with("Full excerpts") {
                    break;
                }
                if number_header(lines[next]).is_some()
                    && lines
                        .get(next + 1)
                        .map(|line| line.trim())
                        .is_some_and(|line| {
                            line.starts_with("http://") || line.starts_with("https://")
                        })
                {
                    break;
                }
                snippet.push(lines[next]);
                next += 1;
            }
            results.push(SearchResultView {
                title: title.trim().to_owned(),
                url: url.to_owned(),
                snippet: Some(snippet.join("\n").trim().to_owned())
                    .filter(|value| !value.is_empty()),
                date: None,
                source: None,
            });
            index = next;
            continue;
        }
        index += 1;
    }
    (!results.is_empty()).then(|| SearchView {
        provider: String::new(),
        query: query.to_owned(),
        results,
        next_offset: None,
    })
}

fn first_json(text: &str) -> Option<Value> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    let value = Value::deserialize(&mut deserializer).ok()?;
    matches!(value, Value::Object(_) | Value::Array(_)).then_some(value)
}

fn parse_any_json(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        return Some(value);
    }
    for (index, ch) in trimmed.char_indices() {
        if (ch == '{' || ch == '[')
            && let Some(value) = first_json(&trimmed[index..])
        {
            return Some(value);
        }
    }
    None
}

fn content_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .map(content_text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                text.to_owned()
            } else if let Some(content) = map.get("content") {
                content_text(content)
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

fn unwrap_nested(value: Value) -> (Value, bool) {
    let mut value = value;
    let mut is_error = false;
    for _ in 0..8 {
        value = match value {
            Value::String(text) => match parse_any_json(&text) {
                Some(inner) => inner,
                None => return (Value::String(text), is_error),
            },
            Value::Array(items) => {
                let text = content_text(&Value::Array(items));
                if text.is_empty() {
                    return (Value::Array(Vec::new()), is_error);
                }
                match parse_any_json(&text) {
                    Some(inner) => inner,
                    None => return (Value::String(text), is_error),
                }
            }
            Value::Object(map) => {
                if map.get("isError").and_then(Value::as_bool) == Some(true)
                    || map.get("ok").and_then(Value::as_bool) == Some(false)
                    || map.get("error").is_some_and(|error| !error.is_null())
                {
                    is_error = true;
                }
                let native = map.contains_key("results") || map.contains_key("markdown");
                let next = if native {
                    None
                } else if let Some(content) = map.get("content") {
                    let text = content_text(content);
                    if text.is_empty() {
                        None
                    } else if let Some(inner) = parse_any_json(&text) {
                        Some(inner)
                    } else {
                        return (Value::String(text), is_error);
                    }
                } else if let Some(result) = map.get("result") {
                    match result {
                        Value::String(text) => {
                            if let Some(inner) = parse_any_json(text) {
                                Some(inner)
                            } else {
                                return (Value::String(text.clone()), is_error);
                            }
                        }
                        Value::Object(_) | Value::Array(_) => Some(result.clone()),
                        _ => None,
                    }
                } else if let Some(text) = map
                    .get("text")
                    .or_else(|| map.get("output"))
                    .or_else(|| map.get("detail"))
                    .and_then(Value::as_str)
                {
                    if let Some(inner) = parse_any_json(text) {
                        Some(inner)
                    } else {
                        return (Value::String(text.to_owned()), is_error);
                    }
                } else {
                    None
                };
                match next {
                    Some(inner) => inner,
                    None => return (Value::Object(map), is_error),
                }
            }
            other => return (other, is_error),
        };
    }
    (value, is_error)
}

/// Unwraps CLI/harness envelopes (`{"tool":"web_search","text":…}`,
/// MCP `content` blocks, JSON-RPC `result` envelopes and double-encoded
/// strings) before looking for the tool's JSON.
fn unwrap_output(text: &str) -> String {
    let raw = text.trim();
    if raw.is_empty() {
        return String::new();
    }
    let Some(value) = parse_any_json(raw) else {
        return raw.to_owned();
    };
    let (value, _) = unwrap_nested(value);
    match value {
        Value::String(text) => text,
        other => serde_json::to_string(&other).unwrap_or_else(|_| raw.to_owned()),
    }
}

#[cfg(test)]
fn parse_json<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    let raw = text.trim();
    if let Ok(value) = serde_json::from_str::<T>(raw) {
        return Some(value);
    }
    let unwrapped = unwrap_output(raw);
    if let Ok(value) = serde_json::from_str::<T>(&unwrapped) {
        return Some(value);
    }
    let value = parse_any_json(&unwrapped)?;
    serde_json::from_value(value).ok()
}

fn error_from_value(value: &Value) -> Option<String> {
    let map = value.as_object()?;
    if let Some(error) = map.get("error").filter(|error| !error.is_null()) {
        if let Some(text) = error.as_str() {
            return Some(text.to_owned());
        }
        if let Some(text) = error.get("message").and_then(Value::as_str) {
            return Some(text.to_owned());
        }
        return Some(error.to_string());
    }
    if map.get("isError").and_then(Value::as_bool) == Some(true)
        || map.get("ok").and_then(Value::as_bool) == Some(false)
    {
        if let Some(text) = map.get("message").and_then(Value::as_str) {
            return Some(text.to_owned());
        }
        return Some("The provider reported an error.".into());
    }
    if map.len() <= 2
        && !map.contains_key("results")
        && !map.contains_key("markdown")
        && let Some(text) = map.get("message").and_then(Value::as_str)
    {
        return Some(text.to_owned());
    }
    None
}

fn error_text(text: &str) -> String {
    let unwrapped = unwrap_output(text);
    let trimmed = unwrapped.trim();
    if trimmed.is_empty() {
        return "The web tool failed without a message.".into();
    }
    let message = parse_any_json(trimmed)
        .and_then(|value| error_from_value(&value))
        .unwrap_or_else(|| trimmed.to_owned());
    truncate_message(&humanize_message(&message), 600)
}

fn get_str(map: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| map.get(*key).and_then(Value::as_str))
        .map(str::to_owned)
}

fn get_usize(map: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<usize> {
    keys.iter().find_map(|key| {
        map.get(*key)
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
    })
}

fn search_from_value(value: &Value, query: &str) -> Option<SearchView> {
    let map = value.as_object()?;
    let results = map.get("results")?.as_array()?;
    let mut parsed = Vec::with_capacity(results.len());
    for item in results {
        let Some(item) = item.as_object() else {
            continue;
        };
        parsed.push(SearchResultView {
            title: get_str(item, &["title"]).unwrap_or_default(),
            url: get_str(item, &["url", "link"]).unwrap_or_default(),
            snippet: get_str(item, &["snippet", "description", "content"]),
            date: get_str(item, &["date", "published", "age"]),
            source: get_str(item, &["source", "site", "domain"]),
        });
    }
    let mut view = SearchView {
        provider: get_str(map, &["provider"]).unwrap_or_default(),
        query: get_str(map, &["query"]).unwrap_or_default(),
        results: parsed,
        next_offset: get_usize(map, &["next_offset", "nextOffset"]),
    };
    if view.query.trim().is_empty() {
        view.query = query.to_owned();
    }
    Some(view)
}

fn fetch_from_value(value: &Value, info: &RequestInfo) -> Option<FetchView> {
    let map = value.as_object()?;
    let markdown = map.get("markdown")?.as_str()?.to_owned();
    let known = [
        "url",
        "final_url",
        "finalUrl",
        "title",
        "provider",
        "content_type",
        "contentType",
        "total_chars",
        "totalChars",
        "offset",
    ];
    if !known.iter().any(|key| map.contains_key(*key)) {
        return None;
    }
    let url = get_str(map, &["url"])
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| info.url.clone());
    let final_url = get_str(map, &["final_url", "finalUrl"])
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| url.clone());
    Some(FetchView {
        provider: get_str(map, &["provider"]).unwrap_or_default(),
        final_url,
        url,
        title: get_str(map, &["title"]).unwrap_or_default(),
        content_type: get_str(map, &["content_type", "contentType"]).unwrap_or_default(),
        markdown,
        offset: get_usize(map, &["offset"]).unwrap_or(0),
        total_chars: get_usize(map, &["total_chars", "totalChars"]),
        truncated: map
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        next_offset: get_usize(map, &["next_offset", "nextOffset"]),
        word_count: get_usize(map, &["word_count", "wordCount"]),
        note: get_str(map, &["note"]),
        site_name: get_str(map, &["site_name", "siteName"]),
        published: get_str(map, &["published"]),
        author: get_str(map, &["author"]),
        description: get_str(map, &["description"]),
    })
}

fn analyze_output(text: &str, step: WebStep, info: &RequestInfo) -> Analysis {
    let raw = text.trim();
    let mut analysis = Analysis::default();
    if raw.is_empty() {
        return analysis;
    }
    let (value, is_error) = match parse_any_json(raw) {
        Some(value) => unwrap_nested(value),
        None => (Value::String(raw.to_owned()), false),
    };
    analysis.is_error = is_error;
    analysis.error = error_from_value(&value);
    match step {
        WebStep::Search => {
            if analysis.error.is_none()
                && let Some(view) = search_from_value(&value, &info.query)
            {
                analysis.provider = view.provider.trim().to_owned();
                analysis.search = Some(view);
                return analysis;
            }
            let text_candidate = match &value {
                Value::String(text) => text.clone(),
                _ => raw.to_owned(),
            };
            if analysis.error.is_none()
                && let Some(view) = parse_numbered_search(&text_candidate, &info.query)
            {
                analysis.search = Some(view);
                return analysis;
            }
            if analysis.error.is_none() {
                analysis.text = Some(text_candidate);
            }
        }
        WebStep::Fetch => {
            if analysis.error.is_none()
                && let Some(view) = fetch_from_value(&value, info)
            {
                analysis.provider = view.provider.trim().to_owned();
                analysis.fetch = Some(view);
                return analysis;
            }
            if analysis.error.is_none() {
                let text_candidate = match &value {
                    Value::String(text) => text.clone(),
                    Value::Object(_) => String::new(),
                    _ => raw.to_owned(),
                };
                if !text_candidate.trim().is_empty() {
                    analysis.fetch = Some(FetchView {
                        url: info.url.clone(),
                        final_url: info.url.clone(),
                        markdown: text_candidate,
                        ..Default::default()
                    });
                    return analysis;
                }
                analysis.text = Some(raw.to_owned());
            }
        }
        WebStep::Docs => {
            if analysis.error.is_none() {
                analysis.text = Some(match &value {
                    Value::String(text) => text.clone(),
                    _ => raw.to_owned(),
                });
            }
        }
    }
    if analysis.is_error && analysis.error.is_none() {
        let message = match &value {
            Value::String(text) => text.clone(),
            _ => unwrap_output(raw),
        };
        analysis.error = Some(message);
    }
    analysis
}

fn failure_view(step: WebStep, message: &str) -> Failure {
    let detail = truncate_message(&humanize_message(message), 600);
    let lower = detail.to_lowercase();
    let settings_cta = lower.contains("api key")
        || lower.contains("vault")
        || lower.contains("settings → web")
        || lower.contains("settings -> web")
        || lower.contains("settings → vault")
        || lower.contains("unknown search provider")
        || lower.contains("unknown fetch provider");
    let title = if lower.contains("needs an api key")
        || lower.contains("api key is unavailable")
        || lower.contains("vault entry")
        || lower.contains("vault is not initialized")
    {
        "API key required"
    } else if lower.contains("401")
        || lower.contains("403")
        || lower.contains("unauthorized")
        || lower.contains("invalid key")
        || lower.contains("api key")
    {
        "Provider rejected the credentials"
    } else if lower.contains("429") || lower.contains("rate limit") || lower.contains("quota") {
        "Provider rate limit reached"
    } else if lower.contains("blocked url") || lower.contains("not a public internet address") {
        "Blocked URL"
    } else if lower.contains("timed out") || lower.contains("timeout") {
        "Request timed out"
    } else if lower.contains("dns")
        || lower.contains("connection")
        || lower.contains("network")
        || lower.contains("transport")
    {
        "Network error"
    } else {
        match step {
            WebStep::Search => "Web search failed",
            WebStep::Fetch => "Page read failed",
            WebStep::Docs => "Web guide unavailable",
        }
    };
    Failure {
        title,
        detail,
        settings_cta,
    }
}

fn parse_input(call: &ToolCall) -> Value {
    serde_json::from_str(&call.input).unwrap_or(Value::Null)
}

fn command_from_value(value: &Value) -> Option<String> {
    let raw = value
        .get("rawInput")
        .filter(|raw| raw.is_object())
        .unwrap_or(value);
    for key in ["command", "cmd", "script"] {
        match raw.get(key) {
            Some(Value::String(command)) if !command.trim().is_empty() => {
                return Some(command.clone());
            }
            Some(Value::Array(parts)) => {
                let command = parts
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" ");
                if !command.trim().is_empty() {
                    return Some(command);
                }
            }
            _ => {}
        }
    }
    None
}

fn clean_provider(raw: &str) -> Option<String> {
    let raw = raw.trim().trim_matches(|ch| ch == '\'' || ch == '"');
    (!raw.is_empty() && !raw.eq_ignore_ascii_case("auto")).then(|| raw.to_owned())
}

fn merge_request(info: &mut RequestInfo, map: &serde_json::Map<String, Value>, overwrite: bool) {
    for (key, value) in map {
        match key.as_str() {
            "query" if overwrite || info.query.is_empty() => {
                if let Some(query) = value.as_str() {
                    info.query = query.trim().to_owned();
                }
            }
            "url" if overwrite || info.url.is_empty() => {
                if let Some(url) = value.as_str() {
                    info.url = url.trim().to_owned();
                }
            }
            "provider" if overwrite || info.provider.is_empty() => {
                if let Some(provider) = value.as_str().and_then(clean_provider) {
                    info.provider = provider;
                }
            }
            "offset" if overwrite || info.offset == 0 => {
                if let Some(offset) = value.as_u64().and_then(|value| usize::try_from(value).ok()) {
                    info.offset = offset;
                }
            }
            _ => {}
        }
    }
}

fn parse_cli_command(command: &str, info: &mut RequestInfo) {
    if let Some(value) = parse_any_json(command)
        && let Some(map) = value.as_object()
    {
        merge_request(info, map, false);
    }
    let tokens: Vec<&str> = command.split_whitespace().collect();
    let mut index = 0usize;
    while index < tokens.len() {
        let token = tokens[index];
        let (flag, inline) = token
            .split_once('=')
            .map_or((token, None), |(flag, value)| (flag, Some(value)));
        let next = if let Some(value) = inline {
            Some(value.to_owned())
        } else {
            tokens.get(index + 1).map(|value| (*value).to_owned())
        };
        match flag {
            "--provider" => {
                if let Some(provider) = next.as_deref().and_then(clean_provider) {
                    info.provider = provider;
                }
                if inline.is_none() {
                    index += 1;
                }
            }
            "--offset" => {
                if let Some(offset) = next.as_deref().and_then(|raw| {
                    raw.trim_matches(|ch| ch == '\'' || ch == '"')
                        .parse::<usize>()
                        .ok()
                }) {
                    info.offset = offset;
                }
                if inline.is_none() {
                    index += 1;
                }
            }
            "--query" if info.query.is_empty() => {
                if let Some(value) = next {
                    let value = value.trim_matches(|ch| ch == '\'' || ch == '"');
                    if !value.is_empty() {
                        info.query = value.to_owned();
                    }
                }
                if inline.is_none() {
                    index += 1;
                }
            }
            "--url" if info.url.is_empty() => {
                if let Some(value) = next {
                    let value = value.trim_matches(|ch| ch == '\'' || ch == '"');
                    if !value.is_empty() {
                        info.url = value.to_owned();
                    }
                }
                if inline.is_none() {
                    index += 1;
                }
            }
            _ => {}
        }
        index += 1;
    }
}

fn normalized_query(query: &str) -> String {
    query.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn search_result_count(call: &ToolCall, info: &RequestInfo) -> usize {
    if call.state != ToolState::Completed || call.output.trim().is_empty() {
        return 0;
    }
    analyze_output(&call.output, WebStep::Search, info)
        .search
        .map_or(0, |view| view.results.len())
}

fn representative_rank(call: &ToolCall, facts: &WebSearchFacts) -> (u8, usize) {
    match call.state {
        ToolState::Completed => (3, facts.results),
        ToolState::Running => (2, 0),
        ToolState::Failed => (1, 0),
        ToolState::Cancelled => (0, 0),
    }
}

impl WebSearchSummary {
    pub(crate) fn from_items(items: &[WebSearchItem]) -> Self {
        let mut summary = Self {
            total: items.len(),
            ..Default::default()
        };
        for item in items {
            if item.call.state == ToolState::Running {
                summary.running += 1;
            }
            if let Some(entry) = summary
                .entries
                .iter_mut()
                .find(|entry| entry.facts.key == item.facts.key)
            {
                entry.repeat += 1;
                if representative_rank(&item.call, &item.facts)
                    >= representative_rank(&entry.call, &entry.facts)
                {
                    entry.call = item.call.clone();
                    entry.facts = item.facts.clone();
                }
            } else {
                summary.entries.push(WebSearchEntry {
                    at: item.at,
                    call: item.call.clone(),
                    repeat: 1,
                    facts: item.facts.clone(),
                });
            }
        }
        // A search that worked on a second try is not a failure.
        for entry in &summary.entries {
            match entry.call.state {
                ToolState::Failed => summary.failed += 1,
                ToolState::Cancelled => summary.cancelled += 1,
                ToolState::Running | ToolState::Completed => {}
            }
            summary.results += entry.facts.results;
        }
        summary
    }

    pub(crate) fn title(&self) -> String {
        let searches = if self.total == 1 {
            "1 web search".to_owned()
        } else {
            format!("{} web searches", self.total)
        };
        let results = if self.results == 1 {
            "1 result".to_owned()
        } else {
            format!("{} results", self.results)
        };
        format!("{searches} \u{00b7} {results}")
    }

    pub(crate) fn state(&self) -> ToolState {
        if self.running > 0 {
            ToolState::Running
        } else if self.failed > 0 {
            ToolState::Failed
        } else if self.cancelled > 0 {
            ToolState::Cancelled
        } else {
            ToolState::Completed
        }
    }
}

fn request_info(call: &ToolCall) -> RequestInfo {
    let value = parse_input(call);
    let raw = value
        .get("rawInput")
        .filter(|raw| raw.is_object())
        .unwrap_or(&value);
    let mut info = RequestInfo::default();
    if let Some(map) = raw.as_object() {
        merge_request(&mut info, map, false);
    }
    if let Some(command) = command_from_value(&value) {
        parse_cli_command(&command, &mut info);
    }
    if info.query.is_empty() && info.url.is_empty() {
        let target = call.presentation().target;
        match call.web_step().unwrap_or(WebStep::Search) {
            WebStep::Search => info.query = target,
            WebStep::Fetch => info.url = target,
            WebStep::Docs => {}
        }
    }
    info
}

fn host_label(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host);
    host.trim_start_matches("www.").to_owned()
}

fn http_url(url: &str) -> Option<String> {
    let url = url.trim();
    (url.starts_with("http://") || url.starts_with("https://")).then(|| url.to_owned())
}

fn provider_label(step: WebStep, id: &str) -> Option<String> {
    let id = id.trim();
    if id.is_empty() {
        return None;
    }
    match step {
        WebStep::Search => Some(
            SearchProvider::from_id(id)
                .map(|provider| provider.label().to_owned())
                .unwrap_or_else(|| id.to_owned()),
        ),
        WebStep::Fetch => Some(
            FetchProvider::from_id(id)
                .map(|provider| provider.label().to_owned())
                .unwrap_or_else(|| id.to_owned()),
        ),
        WebStep::Docs => None,
    }
}

fn content_type_label(raw: &str) -> String {
    let base = raw
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "text/html" | "application/xhtml+xml" => "HTML".into(),
        "text/markdown" => "Markdown".into(),
        "text/plain" => "Text".into(),
        "application/json" => "JSON".into(),
        "application/pdf" => "PDF".into(),
        "" => String::new(),
        _ => base,
    }
}

fn site_initial(host: &str) -> Option<char> {
    host.chars()
        .find(|ch| ch.is_alphanumeric())
        .map(|ch| ch.to_ascii_uppercase())
}

fn pill_button(
    id: SharedString,
    selector: String,
    label: impl Into<SharedString>,
    glyph: &'static str,
    emphasized: bool,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let aria = label.to_string();
    div()
        .id(id)
        .debug_selector(selector_fn(selector))
        .role(Role::Button)
        .aria_label(aria)
        .tab_index(0)
        .focusable()
        .focus(crate::primitives::focus_ring)
        .cursor_pointer()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.))
        .h(px(26.))
        .px(px(8.))
        .rounded(px(7.))
        .border_1()
        .border_color(content(if emphasized { 0.14 } else { 0.09 }))
        .bg(content(if emphasized { 0.06 } else { 0.03 }))
        .text_size(px(11.5))
        .line_height(px(15.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(content(0.78))
        .hover(|style| style.bg(content(0.09)).border_color(content(0.2)))
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(glyph, 12.).text_color(content(0.6)))
        .child(label)
}

pub(crate) struct WebCard {
    call: std::sync::Arc<ToolCall>,
    start: usize,
    started_at: Instant,
    finished_elapsed: Option<Duration>,
    expanded: bool,
    embedded: bool,
    repeat: usize,
}

impl WebCard {
    pub(crate) fn new(
        call: std::sync::Arc<ToolCall>,
        start: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_mode(call, start, false, 1, cx)
    }

    pub(crate) fn new_embedded(
        call: std::sync::Arc<ToolCall>,
        start: usize,
        repeat: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_mode(call, start, true, repeat, cx)
    }

    fn with_mode(
        call: std::sync::Arc<ToolCall>,
        start: usize,
        embedded: bool,
        repeat: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            call,
            start,
            started_at: Instant::now(),
            finished_elapsed: None,
            expanded: false,
            embedded,
            repeat,
        };
        this.settle(cx);
        this
    }

    pub(crate) fn set_mode(&mut self, embedded: bool, repeat: usize, cx: &mut Context<Self>) {
        if self.embedded == embedded && self.repeat == repeat {
            return;
        }
        self.embedded = embedded;
        self.repeat = repeat;
        cx.notify();
    }

    pub(crate) fn set_call(&mut self, call: std::sync::Arc<ToolCall>, cx: &mut Context<Self>) {
        if std::sync::Arc::ptr_eq(&self.call, &call) || self.call == call {
            return;
        }
        if self.call.id != call.id {
            self.started_at = Instant::now();
            self.finished_elapsed = None;
            self.expanded = false;
        }
        self.call = call;
        self.settle(cx);
        cx.notify();
    }

    fn settle(&mut self, _cx: &mut Context<Self>) {
        if self.call.state != ToolState::Running && self.finished_elapsed.is_none() {
            self.finished_elapsed = Some(self.started_at.elapsed());
        }
    }

    fn step(&self) -> WebStep {
        self.call.web_step().unwrap_or(WebStep::Search)
    }

    fn meta_chip(&self, text: impl Into<SharedString>) -> AnyElement {
        div()
            .flex_shrink_0()
            .rounded(px(5.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.05))
            .px(px(6.))
            .py(px(2.))
            .text_size(px(10.5))
            .line_height(px(14.))
            .text_color(content(0.55))
            .child(text.into())
            .into_any_element()
    }

    fn meta_chip_at(&self, text: impl Into<SharedString>, selector: String) -> AnyElement {
        div()
            .debug_selector(selector_fn(selector))
            .flex_shrink_0()
            .rounded(px(5.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.05))
            .px(px(6.))
            .py(px(2.))
            .text_size(px(10.5))
            .line_height(px(14.))
            .text_color(content(0.55))
            .child(text.into())
            .into_any_element()
    }

    fn status_icon(&self, state: &ToolState, cx: &Context<Self>) -> AnyElement {
        match state {
            ToolState::Running => {
                if cx.reduce_motion() {
                    icon("search-01", 14.)
                        .text_color(content(0.5))
                        .into_any_element()
                } else {
                    div()
                        .size(px(14.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::session_mark::spinner(
                            SharedString::from(format!("web-card-spinner-{}", self.start)),
                            crate::pulse::Rate::Half,
                        ))
                        .into_any_element()
                }
            }
            ToolState::Completed => icon("check", 14.)
                .text_color(status_ok())
                .into_any_element(),
            ToolState::Failed => icon("alert-circle", 14.)
                .text_color(status_fail())
                .into_any_element(),
            ToolState::Cancelled => icon("minus", 14.)
                .text_color(content(0.45))
                .into_any_element(),
        }
    }

    fn title(&self, state: &ToolState) -> String {
        match self.step() {
            WebStep::Search => match state {
                ToolState::Running => "Searching the web…".into(),
                ToolState::Completed => "Searched the web".into(),
                ToolState::Failed => "Web search failed".into(),
                ToolState::Cancelled => "Web search cancelled".into(),
            },
            WebStep::Fetch => match state {
                ToolState::Running => "Reading the page…".into(),
                ToolState::Completed => "Read the page".into(),
                ToolState::Failed => "Page read failed".into(),
                ToolState::Cancelled => "Reading cancelled".into(),
            },
            WebStep::Docs => match state {
                ToolState::Running => "Loading the web guide…".into(),
                ToolState::Completed => "Web guide ready".into(),
                ToolState::Failed => "Web guide unavailable".into(),
                ToolState::Cancelled => "Web guide cancelled".into(),
            },
        }
    }

    fn settings_button(&self) -> AnyElement {
        pill_button(
            SharedString::from(format!("web-settings-btn-{}", self.start)),
            format!("web-settings-{}", self.start),
            "Open Settings → Web",
            "settings",
            true,
        )
        .on_click(|_, window, cx| {
            window.dispatch_action(Box::new(crate::shell::OpenWebSettings), cx);
        })
        .into_any_element()
    }

    fn status_panel(
        &self,
        suffix: &str,
        glyph: &'static str,
        title: &str,
        detail: &str,
        settings: bool,
    ) -> AnyElement {
        let selector = format!("web-card-{}-{}", self.start, suffix);
        let title = title.to_owned();
        let detail = detail.to_owned();
        div()
            .debug_selector(selector_fn(selector))
            .flex()
            .items_start()
            .gap(px(9.))
            .w_full()
            .min_w_0()
            .rounded(px(11.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.02))
            .px(px(11.))
            .py(px(10.))
            .child(
                div()
                    .size(px(26.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(content(0.09))
                    .bg(content(0.04))
                    .child(icon(glyph, 14.).text_color(content(0.55))),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(17.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.86))
                            .child(title),
                    )
                    .when(!detail.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(17.))
                                .text_color(content(0.55))
                                .child(detail),
                        )
                    })
                    .when(settings, |d| {
                        d.child(div().mt(px(5.)).child(self.settings_button()))
                    }),
            )
            .into_any_element()
    }

    fn result_row(&self, index: usize, result: &SearchResultView) -> AnyElement {
        let start = self.start;
        let row_selector = format!("web-result-{start}-{index}");
        let title_selector = format!("web-result-title-{start}-{index}");
        let snippet_selector = format!("web-result-snippet-{start}-{index}");
        let url = http_url(&result.url);
        let title = if result.title.trim().is_empty() {
            result.url.clone()
        } else {
            result.title.trim().to_owned()
        };
        let host = result
            .source
            .as_deref()
            .map(str::trim)
            .filter(|source| !source.is_empty())
            .map(|source| {
                if source.contains("://") {
                    host_label(source)
                } else {
                    source.trim_start_matches("www.").to_owned()
                }
            })
            .unwrap_or_else(|| host_label(&result.url));
        let mut meta = display_url(&result.url);
        if meta.is_empty() {
            meta = host.clone();
        }
        if let Some(date) = result
            .date
            .as_deref()
            .map(str::trim)
            .filter(|date| !date.is_empty())
        {
            if meta.is_empty() {
                meta = date.to_owned();
            } else {
                meta = format!("{meta} · {date}");
            }
        }
        let glyph: AnyElement = site_initial(&host).map_or_else(
            || {
                icon("globe", 12.)
                    .text_color(content(0.55))
                    .into_any_element()
            },
            |initial| {
                div()
                    .text_size(px(10.5))
                    .line_height(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.72))
                    .child(initial.to_string())
                    .into_any_element()
            },
        );
        let snippet = result
            .snippet
            .as_deref()
            .map(clean_snippet)
            .filter(|snippet| !snippet.is_empty());
        let aria = format!("Open {title} — {}", result.url);
        let row_id = SharedString::from(row_selector.clone());
        div()
            .id(row_id)
            .debug_selector(selector_fn(row_selector))
            .role(Role::Button)
            .aria_label(aria)
            .tab_index(0)
            .focusable()
            .focus(crate::primitives::focus_ring)
            .when(url.is_some(), |d| d.cursor_pointer())
            .w_full()
            .min_w_0()
            .flex()
            .items_start()
            .gap(px(9.))
            .px(px(9.))
            .py(px(8.))
            .when(index > 0, |d| d.border_t_1().border_color(content(0.055)))
            .hover(|style| style.bg(content(0.045)))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(url, |d, url| d.on_click(move |_, _, cx| cx.open_url(&url)))
            .child(
                div()
                    .size(px(24.))
                    .mt(px(1.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.05))
                    .child(glyph),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .debug_selector(selector_fn(title_selector))
                            .text_size(px(12.5))
                            .line_height(px(17.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.94))
                            .line_clamp(2)
                            .child(title),
                    )
                    .when(!meta.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(10.5))
                                .line_height(px(14.))
                                .text_color(content(0.45))
                                .line_clamp(1)
                                .child(meta),
                        )
                    })
                    .when_some(snippet, |d, snippet| {
                        d.child(
                            div()
                                .debug_selector(selector_fn(snippet_selector))
                                .mt(px(2.))
                                .text_size(px(11.5))
                                .line_height(px(16.5))
                                .text_color(content(0.66))
                                .line_clamp(3)
                                .child(snippet),
                        )
                    }),
            )
            .when(result.url.starts_with("http"), |d| {
                d.child(
                    icon("external-link", 12.)
                        .mt(px(2.))
                        .flex_shrink_0()
                        .text_color(content(0.3)),
                )
            })
            .into_any_element()
    }

    fn header(
        &self,
        title: String,
        state: &ToolState,
        info: &RequestInfo,
        analysis: Option<&Analysis>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let step = self.step();
        let provider = analysis
            .map(|analysis| analysis.provider.trim().to_owned())
            .filter(|provider| !provider.is_empty())
            .or_else(|| (!info.provider.is_empty()).then(|| info.provider.clone()));
        let mut chips: Vec<AnyElement> = Vec::new();
        if self.repeat > 1 {
            chips.push(self.meta_chip_at(
                format!("\u{00d7}{}", self.repeat),
                format!("web-repeat-{}", self.start),
            ));
        }
        if let Some(provider) = provider.and_then(|id| provider_label(step, &id)) {
            chips.push(self.meta_chip(provider));
        }
        let subtitle: Option<String> = match step {
            WebStep::Search => {
                let query = analysis
                    .and_then(|analysis| analysis.search.as_ref())
                    .map(|view| view.query.trim().to_owned())
                    .filter(|query| !query.is_empty())
                    .unwrap_or_else(|| info.query.trim().to_owned());
                (!query.is_empty()).then(|| format!("\u{201c}{query}\u{201d}"))
            }
            WebStep::Fetch => {
                let view = analysis.and_then(|analysis| analysis.fetch.as_ref());
                let fallback = view
                    .map(|view| {
                        if !view.final_url.trim().is_empty() {
                            view.final_url.clone()
                        } else {
                            view.url.clone()
                        }
                    })
                    .filter(|url| !url.trim().is_empty())
                    .unwrap_or_else(|| info.url.clone());
                let host = host_label(&fallback);
                (!host.is_empty()).then_some(host)
            }
            WebStep::Docs => (*state != ToolState::Running)
                .then(|| "Workflow, tools, arguments and safety rules".to_owned()),
        };
        if *state == ToolState::Completed {
            match step {
                WebStep::Search => {
                    if let Some(view) = analysis.and_then(|analysis| analysis.search.as_ref()) {
                        let count = view.results.len();
                        chips.push(self.meta_chip(format!(
                            "{count} result{}",
                            if count == 1 { "" } else { "s" }
                        )));
                        if info.offset > 0 {
                            chips.push(self.meta_chip(format!("from #{}", info.offset + 1)));
                        }
                    }
                }
                WebStep::Fetch => {
                    if let Some(view) = analysis.and_then(|analysis| analysis.fetch.as_ref()) {
                        let kind = content_type_label(&view.content_type);
                        if !kind.is_empty() {
                            chips.push(self.meta_chip(kind));
                        }
                        if let Some(words) = view.word_count.filter(|words| *words > 0) {
                            chips.push(self.meta_chip(format!("{words} words")));
                        }
                        if view.truncated {
                            chips.push(self.meta_chip("excerpt"));
                        }
                        if view.offset > 0 {
                            chips.push(
                                self.meta_chip(format!("from {}", format_int(view.offset + 1))),
                            );
                        }
                    }
                }
                WebStep::Docs => chips.push(self.meta_chip("Guide")),
            }
        }
        let elapsed = self
            .finished_elapsed
            .map(format_elapsed)
            .filter(|_| *state != ToolState::Running);
        let glyph = match step {
            WebStep::Search => "search-01",
            WebStep::Fetch => "globe",
            WebStep::Docs => "note",
        };
        let failed = *state == ToolState::Failed;
        let status = self.status_icon(state, cx);
        div()
            .flex()
            .items_start()
            .gap(px(10.))
            .child(
                div()
                    .size(px(30.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(9.))
                    .border_1()
                    .border_color(if failed {
                        status_fail().opacity(0.3)
                    } else {
                        content(0.12)
                    })
                    .bg(if failed {
                        status_fail().opacity(if is_light() { 0.05 } else { 0.09 })
                    } else {
                        content(0.06)
                    })
                    .child(icon(glyph, 16.).text_color(if failed {
                        status_fail()
                    } else {
                        content(0.82)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w_0()
                            .child(
                                div()
                                    .debug_selector({
                                        let start = self.start;
                                        move || format!("web-card-title-{start}")
                                    })
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if failed { content(0.85) } else { content(0.95) })
                                    .child(title),
                            )
                            .child(status)
                            .when_some(elapsed, |d, elapsed| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(11.))
                                        .line_height(px(16.))
                                        .text_color(content(0.4))
                                        .font_features(crate::right_panel::tabular())
                                        .child(elapsed),
                                )
                            }),
                    )
                    .when_some(subtitle, |d, subtitle| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(content(0.55))
                                .line_clamp(1)
                                .child(subtitle),
                        )
                    })
                    .when(!chips.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(5.))
                                .children(chips),
                        )
                    }),
            )
            .into_any_element()
    }

    fn running_body(&self, info: &RequestInfo, cx: &mut Context<Self>) -> AnyElement {
        let step = self.step();
        let provider = (!info.provider.is_empty())
            .then(|| provider_label(step, &info.provider))
            .flatten();
        let target = match step {
            WebStep::Fetch => {
                let host = host_label(&info.url);
                if host.is_empty() {
                    info.url.clone()
                } else {
                    host
                }
            }
            WebStep::Search => info.query.clone(),
            WebStep::Docs => String::new(),
        };
        let label = match step {
            WebStep::Fetch => {
                let target = if target.is_empty() {
                    "the page".to_owned()
                } else {
                    target
                };
                match provider {
                    Some(provider) => format!("Reading {target} with {provider}…"),
                    None => format!("Reading {target}…"),
                }
            }
            WebStep::Docs => "Loading the web tool guide…".to_owned(),
            WebStep::Search => match (provider, target.is_empty()) {
                (Some(provider), false) => {
                    format!("Searching with {provider} for \u{201c}{target}\u{201d}…")
                }
                (Some(provider), true) => format!("Searching with {provider}…"),
                (None, false) => format!("Searching for \u{201c}{target}\u{201d}…"),
                (None, true) => "Searching the web…".to_owned(),
            },
        };
        let loader: AnyElement = if cx.reduce_motion() {
            let glyph = match step {
                WebStep::Search => "search-01",
                WebStep::Fetch => "globe",
                WebStep::Docs => "note",
            };
            div()
                .size(px(16.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(glyph, 14.).text_color(content(0.45)))
                .into_any_element()
        } else {
            crate::session_mark::spinner(
                SharedString::from(format!("web-card-loading-{}", self.start)),
                crate::pulse::Rate::Half,
            )
            .into_any_element()
        };
        let bars: Vec<f32> = if step == WebStep::Fetch {
            vec![0.45, 0.65, 0.9, 0.72, 0.84]
        } else if step == WebStep::Search {
            vec![0.55, 0.4, 0.88]
        } else {
            vec![0.4, 0.85]
        };
        let skeleton = crate::pulse::looping(
            SharedString::from(format!("web-skeleton-{}", self.start)),
            Duration::from_millis(1400),
            crate::pulse::Rate::Half,
            move |phase| {
                let wave = 0.5 + 0.5 * (phase * std::f32::consts::TAU).sin();
                let alpha = 0.045 + 0.035 * wave;
                let mut column = div().w_full().min_w_0().flex().flex_col().gap(px(9.));
                for (index, width) in bars.iter().enumerate() {
                    let first = index == 0;
                    column = column.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_start()
                            .gap(px(9.))
                            .when(first, |d| {
                                d.child(
                                    div()
                                        .size(px(24.))
                                        .flex_shrink_0()
                                        .rounded(px(6.))
                                        .bg(content(alpha * 1.4)),
                                )
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .h(px(9.))
                                            .w(relative(*width))
                                            .rounded(px(4.))
                                            .bg(content(alpha)),
                                    )
                                    .when(first && bars.len() > 1, |d| {
                                        let second = bars[1] * 0.7;
                                        d.child(
                                            div()
                                                .h(px(8.))
                                                .w(relative(second))
                                                .rounded(px(4.))
                                                .bg(content(alpha * 0.8)),
                                        )
                                    }),
                            ),
                    );
                }
                column.into_any_element()
            },
        );
        div()
            .debug_selector({
                let start = self.start;
                move || format!("web-card-{start}-loading")
            })
            .w_full()
            .min_w_0()
            .rounded(px(11.))
            .border_1()
            .border_color(content(0.06))
            .bg(content(0.015))
            .px(px(11.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div().flex().items_center().gap(px(8.)).child(loader).child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(content(0.55))
                        .line_clamp(2)
                        .child(label),
                ),
            )
            .child(skeleton)
            .into_any_element()
    }

    fn search_body(&self, view: SearchView, cx: &mut Context<Self>) -> AnyElement {
        let start = self.start;
        let mut children: Vec<AnyElement> = Vec::new();
        if view.results.is_empty() {
            let query = view.query.trim();
            let provider = provider_label(WebStep::Search, &view.provider)
                .unwrap_or_else(|| "The provider".to_owned());
            let title = if query.is_empty() {
                "No results were returned".to_owned()
            } else {
                format!("No results for \u{201c}{query}\u{201d}")
            };
            let detail = format!(
                "{provider} returned no matches for this query. Try broader keywords or choose another provider."
            );
            children.push(self.status_panel("empty", "search-01", &title, &detail, true));
        } else {
            let total = view.results.len();
            let shown = if self.expanded {
                total
            } else {
                total.min(COLLAPSED_RESULTS)
            };
            children.push(
                div()
                    .w_full()
                    .min_w_0()
                    .rounded(px(11.))
                    .border_1()
                    .border_color(content(0.07))
                    .bg(content(0.018))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .children(
                        view.results
                            .iter()
                            .take(shown)
                            .enumerate()
                            .map(|(index, result)| self.result_row(index, result)),
                    )
                    .into_any_element(),
            );
            if total > COLLAPSED_RESULTS {
                let remaining = total - COLLAPSED_RESULTS;
                let label = if self.expanded {
                    "Show fewer results".to_owned()
                } else {
                    format!(
                        "Show {remaining} more result{}",
                        if remaining == 1 { "" } else { "s" }
                    )
                };
                let glyph = if self.expanded {
                    "chevron-up"
                } else {
                    "chevron-down"
                };
                children.push(
                    pill_button(
                        SharedString::from(format!("web-more-btn-{start}")),
                        format!("web-more-{start}"),
                        label,
                        glyph,
                        false,
                    )
                    .aria_expanded(self.expanded)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.expanded = !this.expanded;
                        cx.notify();
                    }))
                    .into_any_element(),
                );
            }
        }
        if let Some(next) = view.next_offset {
            children.push(
                div()
                    .debug_selector(selector_fn(format!("web-next-{start}")))
                    .text_size(px(10.5))
                    .line_height(px(15.))
                    .text_color(content(0.42))
                    .child(format!("More results available · next_offset {next}"))
                    .into_any_element(),
            );
        }
        div()
            .debug_selector({
                let start = self.start;
                move || format!("web-card-{start}-ok")
            })
            .flex()
            .flex_col()
            .gap(px(7.))
            .w_full()
            .min_w_0()
            .children(children)
            .into_any_element()
    }

    fn markdown_preview(&self, markdown: &str, expanded: bool) -> AnyElement {
        let max_chars = if expanded {
            EXPANDED_PREVIEW_CHARS
        } else {
            COLLAPSED_PREVIEW_CHARS
        };
        let max_rows = if expanded {
            EXPANDED_PREVIEW_ROWS
        } else {
            COLLAPSED_PREVIEW_ROWS
        };
        let (text, _) = take_chars(markdown, max_chars);
        let tree = crate::markdown_model::parse_full(&text);
        let mut rows_out: Vec<AnyElement> = Vec::new();
        let mut count = 0usize;
        'outer: for block in &tree.blocks {
            for row in markdown::rows(&block.block) {
                if count >= max_rows {
                    break 'outer;
                }
                let index = count;
                count += 1;
                let id = format!("web-md-{}-{}", self.start, index);
                let body: AnyElement = match &row.part {
                    Part::Code { fence, lines } => div()
                        .w_full()
                        .min_w_0()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(content(0.08))
                        .bg(content(0.04))
                        .overflow_hidden()
                        .child(markdown::code_lines(fence, lines.clone(), None, "", false))
                        .into_any_element(),
                    Part::Mermaid { fence } => div()
                        .w_full()
                        .min_w_0()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(content(0.08))
                        .bg(content(0.04))
                        .overflow_hidden()
                        .child(markdown::code_lines(
                            fence,
                            0..fence.lines.len(),
                            None,
                            "",
                            false,
                        ))
                        .into_any_element(),
                    Part::Visual { caption, .. } => div()
                        .text_size(px(10.5))
                        .line_height(px(15.))
                        .text_color(content(0.45))
                        .child(if caption.is_empty() {
                            "Visual".to_owned()
                        } else {
                            caption.clone()
                        })
                        .into_any_element(),
                    _ => markdown::body_scaled(
                        &row,
                        SharedString::from(id.clone()),
                        markdown::Tone::Normal,
                        None,
                        Instant::now(),
                        0.82,
                    ),
                };
                rows_out.push(
                    div()
                        .debug_selector(selector_fn(id))
                        .w_full()
                        .min_w_0()
                        .flex()
                        .when(index > 0, |d| d.pt(px(row.gap.min(14.) * 0.65)))
                        .pl(px(row.indent.saturating_sub(1) as f32 * 18.))
                        .when(row.quote > 0, |d| {
                            d.ml(px(2.))
                                .pl(px(8.))
                                .border_l_2()
                                .border_color(content(0.16))
                        })
                        .when(row.indent > 0, |d| {
                            d.child(
                                div()
                                    .w(px(18.))
                                    .flex_shrink_0()
                                    .text_size(px(11.5))
                                    .line_height(px(17.))
                                    .text_color(content(0.6))
                                    .child(row.marker.clone().unwrap_or_default()),
                            )
                        })
                        .child(div().min_w_0().flex_1().child(body))
                        .into_any_element(),
                );
            }
        }
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .children(rows_out)
            .into_any_element()
    }

    fn fetch_body(&self, view: FetchView, cx: &mut Context<Self>) -> AnyElement {
        let start = self.start;
        let final_url = if view.final_url.trim().is_empty() {
            view.url.trim().to_owned()
        } else {
            view.final_url.trim().to_owned()
        };
        let host = host_label(&final_url);
        let title = if view.title.trim().is_empty() {
            if host.is_empty() {
                "Read page".to_owned()
            } else {
                host.clone()
            }
        } else {
            view.title.trim().to_owned()
        };
        let open_url = http_url(&final_url);
        let glyph: AnyElement = site_initial(&host).map_or_else(
            || {
                icon("globe", 14.)
                    .text_color(content(0.55))
                    .into_any_element()
            },
            |initial| {
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.72))
                    .child(initial.to_string())
                    .into_any_element()
            },
        );
        let mut page_header = div()
            .id(SharedString::from(format!("web-open-row-{start}")))
            .debug_selector(selector_fn(format!("web-open-{start}")))
            .flex()
            .items_start()
            .gap(px(9.))
            .w_full()
            .min_w_0()
            .rounded(px(11.))
            .border_1()
            .border_color(content(0.07))
            .bg(content(0.02))
            .px(px(10.))
            .py(px(9.))
            .hover(|style| style.bg(content(0.045)).border_color(content(0.12)))
            .child(
                div()
                    .size(px(28.))
                    .mt(px(1.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.05))
                    .child(glyph),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.94))
                            .line_clamp(2)
                            .child(title),
                    )
                    .when(!final_url.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(15.))
                                .text_color(content(0.5))
                                .line_clamp(1)
                                .child(display_url(&final_url)),
                        )
                    })
                    .when_some(
                        view.description
                            .as_deref()
                            .map(clean_snippet)
                            .filter(|description| !description.is_empty()),
                        |d, description| {
                            d.child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(16.5))
                                    .text_color(content(0.55))
                                    .line_clamp(2)
                                    .child(description),
                            )
                        },
                    ),
            )
            .when(final_url.starts_with("http"), |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .h(px(24.))
                        .px(px(7.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.04))
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(0.75))
                        .child("Open page")
                        .child(icon("external-link", 11.).text_color(content(0.55))),
                )
            });
        if let Some(url) = open_url.clone() {
            page_header = page_header
                .role(Role::Button)
                .aria_label(format!("Open {final_url}"))
                .tab_index(0)
                .focusable()
                .focus(crate::primitives::focus_ring)
                .cursor_pointer()
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| cx.open_url(&url));
        } else {
            page_header = page_header.role(Role::Group);
        }
        let mut children: Vec<AnyElement> = vec![page_header.into_any_element()];
        if view.markdown.trim().is_empty() {
            let detail = view
                .note
                .as_deref()
                .map(clean_snippet)
                .filter(|note| !note.is_empty())
                .unwrap_or_else(|| {
                    "The page loaded but had no readable text to preview.".to_owned()
                });
            children.push(self.status_panel("empty", "file", "No readable text", &detail, false));
        } else {
            let chars = view.markdown.chars().count();
            let lines = view.markdown.lines().count();
            let collapsible = chars > COLLAPSED_PREVIEW_CHARS || lines > COLLAPSED_PREVIEW_ROWS;
            children.push(
                div()
                    .debug_selector(selector_fn(format!("web-card-{start}-content")))
                    .w_full()
                    .min_w_0()
                    .rounded(px(11.))
                    .border_1()
                    .border_color(content(0.06))
                    .bg(content(0.015))
                    .px(px(10.))
                    .py(px(8.))
                    .child(self.markdown_preview(&view.markdown, self.expanded))
                    .into_any_element(),
            );
            if collapsible {
                let label = if self.expanded {
                    "Show less"
                } else {
                    "Show more"
                };
                let glyph = if self.expanded {
                    "chevron-up"
                } else {
                    "chevron-down"
                };
                children.push(
                    pill_button(
                        SharedString::from(format!("web-fetch-toggle-btn-{start}")),
                        format!("web-fetch-toggle-{start}"),
                        label,
                        glyph,
                        false,
                    )
                    .aria_expanded(self.expanded)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.expanded = !this.expanded;
                        cx.notify();
                    }))
                    .into_any_element(),
                );
            }
        }
        let mut footer_parts: Vec<String> = Vec::new();
        let mut meta_parts = Vec::new();
        for part in [
            view.site_name.as_deref(),
            view.author.as_deref(),
            view.published.as_deref(),
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        {
            meta_parts.push(part.to_owned());
        }
        if !meta_parts.is_empty() {
            footer_parts.push(meta_parts.join(" · "));
        }
        let chars = view.markdown.chars().count();
        let total = view.total_chars.unwrap_or(chars);
        if total > 0 {
            let shown_end = view.offset.saturating_add(chars).min(total);
            let start_char = if view.offset < total {
                view.offset + 1
            } else {
                view.offset
            };
            footer_parts.push(format!(
                "Characters {}–{} of {}",
                format_int(start_char),
                format_int(shown_end),
                format_int(total)
            ));
        } else {
            footer_parts.push("No characters".to_owned());
        }
        if self.expanded && chars > EXPANDED_PREVIEW_CHARS {
            footer_parts.push(format!(
                "Preview limited to the first {}",
                format_int(EXPANDED_PREVIEW_CHARS)
            ));
        }
        if view.truncated
            && let Some(next) = view.next_offset
        {
            footer_parts.push(format!("next_offset {next}"));
        }
        if !footer_parts.is_empty() {
            children.push(
                div()
                    .debug_selector(selector_fn(format!("web-fetch-footer-{start}")))
                    .text_size(px(10.5))
                    .line_height(px(15.))
                    .text_color(content(0.42))
                    .child(footer_parts.join(" · "))
                    .into_any_element(),
            );
        }
        if let Some(note) = view
            .note
            .as_deref()
            .map(clean_snippet)
            .filter(|note| !note.is_empty())
        {
            children.push(
                div()
                    .debug_selector(selector_fn(format!("web-card-{start}-note")))
                    .flex()
                    .items_start()
                    .gap(px(5.))
                    .child(
                        icon("circle-dot", 11.)
                            .mt(px(2.))
                            .flex_shrink_0()
                            .text_color(content(0.42)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(content(0.55))
                            .child(note),
                    )
                    .into_any_element(),
            );
        }
        div()
            .debug_selector(selector_fn(format!("web-card-{start}-ok")))
            .flex()
            .flex_col()
            .gap(px(7.))
            .w_full()
            .min_w_0()
            .children(children)
            .into_any_element()
    }

    fn docs_body(&self, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let start = self.start;
        if text.trim().is_empty() {
            return div()
                .debug_selector(selector_fn(format!("web-card-{start}-ok")))
                .w_full()
                .child(self.status_panel(
                    "empty",
                    "note",
                    "The web guide came back empty",
                    "Call web_docs again or check Settings → Web.",
                    false,
                ))
                .into_any_element();
        }
        let mut children: Vec<AnyElement> = Vec::new();
        children.push(
            div()
                .w_full()
                .min_w_0()
                .rounded(px(11.))
                .border_1()
                .border_color(content(0.07))
                .bg(content(0.018))
                .px(px(10.))
                .py(px(9.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .child(
                            icon("note", 14.)
                                .mt(px(1.))
                                .flex_shrink_0()
                                .text_color(content(0.55)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(content(0.68))
                                .child(
                                    "Workflow, tools, argument limits and safety rules for web_search and web_fetch.",
                                ),
                        ),
                )
                .child(
                    pill_button(
                        SharedString::from(format!("web-docs-toggle-btn-{start}")),
                        format!("web-docs-toggle-{start}"),
                        if self.expanded { "Hide guide" } else { "Show guide" },
                        if self.expanded {
                            "chevron-up"
                        } else {
                            "chevron-down"
                        },
                        false,
                    )
                    .aria_expanded(self.expanded)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.expanded = !this.expanded;
                        cx.notify();
                    })),
                )
                .into_any_element(),
        );
        if self.expanded {
            children.push(
                div()
                    .debug_selector(selector_fn(format!("web-card-{start}-content")))
                    .w_full()
                    .min_w_0()
                    .rounded(px(11.))
                    .border_1()
                    .border_color(content(0.06))
                    .bg(content(0.015))
                    .px(px(10.))
                    .py(px(8.))
                    .child(self.markdown_preview(text, true))
                    .into_any_element(),
            );
        }
        div()
            .debug_selector(selector_fn(format!("web-card-{start}-ok")))
            .flex()
            .flex_col()
            .gap(px(7.))
            .w_full()
            .min_w_0()
            .children(children)
            .into_any_element()
    }

    fn fallback_body(&self, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let start = self.start;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return div()
                .debug_selector(selector_fn(format!("web-card-{start}-ok")))
                .w_full()
                .child(self.status_panel(
                    "empty",
                    "file",
                    "No response",
                    "The web tool finished without returning any content.",
                    false,
                ))
                .into_any_element();
        }
        let total = trimmed.chars().count();
        let limit = if self.expanded {
            EXPANDED_RAW_CHARS
        } else {
            COLLAPSED_RAW_CHARS
        };
        let (excerpt, truncated) = take_chars(trimmed, limit);
        let can_expand = total > COLLAPSED_RAW_CHARS;
        let panel = div()
            .w_full()
            .min_w_0()
            .rounded(px(11.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.02))
            .px(px(11.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon("file", 13.).text_color(content(0.5)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.62))
                            .child("Plain-text response"),
                    )
                    .when(can_expand, |d| {
                        d.child(
                            pill_button(
                                SharedString::from(format!("web-raw-toggle-btn-{start}")),
                                format!("web-raw-toggle-{start}"),
                                if self.expanded {
                                    "Show less"
                                } else {
                                    "Show more"
                                },
                                if self.expanded {
                                    "chevron-up"
                                } else {
                                    "chevron-down"
                                },
                                false,
                            )
                            .aria_expanded(self.expanded)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.expanded = !this.expanded;
                                cx.notify();
                            })),
                        )
                    }),
            )
            .child(
                div()
                    .debug_selector(selector_fn(format!("web-card-{start}-raw")))
                    .min_w_0()
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(content(0.68))
                    .child(excerpt),
            )
            .when(truncated, |d| {
                d.child(
                    div()
                        .text_size(px(10.5))
                        .line_height(px(15.))
                        .text_color(content(0.42))
                        .child(format!(
                            "Showing {} of {} characters",
                            format_int(limit),
                            format_int(total)
                        )),
                )
            });
        div()
            .debug_selector(selector_fn(format!("web-card-{start}-ok")))
            .flex()
            .flex_col()
            .gap(px(7.))
            .w_full()
            .min_w_0()
            .child(panel)
            .into_any_element()
    }

    fn failure_body(&self, step: WebStep, message: &str) -> AnyElement {
        let failure = failure_view(step, message);
        let start = self.start;
        div()
            .debug_selector(selector_fn(format!("web-card-{start}-error")))
            .flex()
            .items_start()
            .gap(px(9.))
            .w_full()
            .min_w_0()
            .rounded(px(11.))
            .border_1()
            .border_color(status_fail().opacity(0.24))
            .bg(status_fail().opacity(if is_light() { 0.045 } else { 0.08 }))
            .px(px(11.))
            .py(px(10.))
            .child(
                icon("alert-circle", 15.)
                    .mt(px(1.))
                    .flex_shrink_0()
                    .text_color(status_fail()),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(17.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(status_fail())
                            .child(failure.title),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(content(0.78))
                            .child(failure.detail),
                    )
                    .when(failure.settings_cta, |d| {
                        d.child(div().mt(px(5.)).child(self.settings_button()))
                    }),
            )
            .into_any_element()
    }

    fn cancelled_body(&self) -> AnyElement {
        let start = self.start;
        let detail = match self.step() {
            WebStep::Fetch => "The page request was cancelled before it finished.",
            WebStep::Docs => "The web guide request was cancelled before it finished.",
            WebStep::Search => "The search was cancelled before it finished.",
        };
        div()
            .debug_selector(selector_fn(format!("web-card-{start}-cancelled")))
            .w_full()
            .min_w_0()
            .rounded(px(11.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.02))
            .px(px(11.))
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(icon("minus", 14.).text_color(content(0.45)))
            .child(
                div()
                    .min_w_0()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(content(0.55))
                    .child(detail),
            )
            .into_any_element()
    }
}

impl Render for WebCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.step();
        let state = self.call.state.clone();
        let info = request_info(&self.call);
        let analysis =
            (state != ToolState::Running).then(|| analyze_output(&self.call.output, step, &info));
        let completed_error =
            state == ToolState::Completed && analysis.as_ref().is_some_and(|a| a.error.is_some());
        let failed = state == ToolState::Failed || completed_error;
        let shown_state = if failed {
            ToolState::Failed
        } else {
            state.clone()
        };
        let title = self.title(&shown_state);
        let header = self.header(title.clone(), &shown_state, &info, analysis.as_ref(), cx);
        let body: AnyElement = if state == ToolState::Running {
            self.running_body(&info, cx)
        } else if state == ToolState::Cancelled {
            self.cancelled_body()
        } else if failed {
            let message = analysis
                .as_ref()
                .and_then(|a| a.error.clone())
                .unwrap_or_else(|| error_text(&self.call.output));
            self.failure_body(step, &message)
        } else {
            match step {
                WebStep::Docs => self.docs_body(
                    analysis
                        .as_ref()
                        .and_then(|a| a.text.as_deref())
                        .unwrap_or(""),
                    cx,
                ),
                WebStep::Search => match analysis.as_ref().and_then(|a| a.search.clone()) {
                    Some(view) => self.search_body(view, cx),
                    None => self.fallback_body(
                        analysis
                            .as_ref()
                            .and_then(|a| a.text.as_deref())
                            .unwrap_or(""),
                        cx,
                    ),
                },
                WebStep::Fetch => match analysis.as_ref().and_then(|a| a.fetch.clone()) {
                    Some(view) => self.fetch_body(view, cx),
                    None => self.fallback_body(
                        analysis
                            .as_ref()
                            .and_then(|a| a.text.as_deref())
                            .unwrap_or(""),
                        cx,
                    ),
                },
            }
        };
        let start = self.start;
        let embedded = self.embedded;
        let mut card = div()
            .id(("web-card", start))
            .debug_selector(move || format!("web-card-{start}"))
            .role(Role::Group)
            .aria_label(title)
            .w_full()
            .min_w_0();
        if !embedded {
            card = card
                .rounded(px(14.))
                .border_1()
                .border_color(if failed {
                    status_fail().opacity(0.28)
                } else {
                    content(0.09)
                })
                .bg(if is_light() {
                    // Opaque over the drop shadow: a translucent light card would
                    // composite the shadow behind it and turn grey.
                    chat_surface()
                } else if failed {
                    status_fail().opacity(0.05)
                } else {
                    content(0.03)
                })
                .shadow(vec![
                    BoxShadow::new(px(0.), px(1.), black(0.16)).blur_radius(px(2.)),
                    BoxShadow::new(px(0.), px(6.), black(0.1))
                        .blur_radius(px(16.))
                        .spread_radius(px(-6.)),
                ])
                .overflow_hidden();
        }
        card.child(
            div()
                .when(!embedded, |d| d.px(px(12.)).py(px(11.)))
                .flex()
                .flex_col()
                .gap(px(9.))
                .child(header)
                .child(body),
        )
    }
}

fn group_status_icon(state: &ToolState, start: usize, cx: &Context<TranscriptView>) -> AnyElement {
    match state {
        ToolState::Running => {
            if cx.reduce_motion() {
                icon("search-01", 14.)
                    .text_color(content(0.5))
                    .into_any_element()
            } else {
                div()
                    .size(px(14.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::session_mark::spinner(
                        SharedString::from(format!("web-group-spinner-{start}")),
                        crate::pulse::Rate::Half,
                    ))
                    .into_any_element()
            }
        }
        ToolState::Completed => icon("check", 14.)
            .text_color(status_ok())
            .into_any_element(),
        ToolState::Failed => icon("alert-circle", 14.)
            .text_color(status_fail())
            .into_any_element(),
        ToolState::Cancelled => icon("minus", 14.)
            .text_color(content(0.45))
            .into_any_element(),
    }
}

fn group_chip(text: impl Into<SharedString>, selector: String) -> AnyElement {
    div()
        .debug_selector(selector_fn(selector))
        .flex_shrink_0()
        .h(px(22.))
        .flex()
        .items_center()
        .px(px(7.))
        .rounded(px(6.))
        .border_1()
        .border_color(content(0.08))
        .bg(content(0.05))
        .text_size(px(11.))
        .line_height(px(15.))
        .text_color(content(0.62))
        .child(text.into())
        .into_any_element()
}

impl TranscriptView {
    pub(super) fn web_tool_card(
        &mut self,
        tool: std::sync::Arc<ToolCall>,
        start: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = if let Some(card) = self.web_cards.get(&start) {
            card.update(cx, |card, cx| {
                card.set_call(tool, cx);
                card.set_mode(false, 1, cx);
            });
            card.clone()
        } else {
            let card = cx.new(|cx| WebCard::new(tool, start, cx));
            self.web_cards.insert(start, card.clone());
            card
        };
        div()
            .w_full()
            .min_w_0()
            .py_2()
            .child(card)
            .into_any_element()
    }

    pub(super) fn toggle_web_group(&mut self, start: usize, cx: &mut Context<Self>) {
        let key = format!("web-group:{start}");
        let open = self.agent_panels.part_open(&key, false);
        self.toggle_agent_part(key, !open, start, cx);
    }

    pub(crate) fn web_group_card(
        &mut self,
        summary: Arc<WebSearchSummary>,
        start: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = format!("web-group:{start}");
        let open = self.agent_panels.part_open(&key, false);
        let (_, _, rotation) = self.agent_panels.progress(&key, open);
        let state = summary.state();
        let failed_state = state == ToolState::Failed;
        let title = summary.title();
        let mut aria_parts = vec![title.clone()];
        if summary.running > 0 {
            aria_parts.push(format!("{} running", summary.running));
        }
        if summary.failed > 0 {
            aria_parts.push(format!("{} failed", summary.failed));
        }
        if summary.cancelled > 0 {
            aria_parts.push(format!("{} cancelled", summary.cancelled));
        }
        let action = if open {
            "Hide searches"
        } else {
            "Show searches"
        };
        let aria_label = format!("{}. {action}", aria_parts.join(", "));

        let body_visible = open || self.agent_panels.part_visible(&key, open);
        let body = if body_visible {
            let mut sections = Vec::with_capacity(summary.entries.len());
            for (index, entry) in summary.entries.iter().enumerate() {
                let existing = self.web_cards.get(&entry.at).cloned();
                let card = if let Some(card) = existing {
                    card.update(cx, |card, cx| {
                        card.set_call(entry.call.clone(), cx);
                        card.set_mode(true, entry.repeat, cx);
                    });
                    card
                } else {
                    let card = cx.new(|cx| {
                        WebCard::new_embedded(entry.call.clone(), entry.at, entry.repeat, cx)
                    });
                    self.web_cards.insert(entry.at, card.clone());
                    card
                };
                sections.push(
                    div()
                        .w_full()
                        .min_w_0()
                        .when(index > 0, |d| d.border_t_1().border_color(content(0.06)))
                        .px(px(12.))
                        .py(px(10.))
                        .child(card)
                        .into_any_element(),
                );
            }
            Some(
                div()
                    .debug_selector(selector_fn(format!("web-group-body-{start}")))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .border_t_1()
                    .border_color(content(0.065))
                    .children(sections)
                    .into_any_element(),
            )
        } else {
            None
        };

        let mut chips: Vec<AnyElement> = Vec::new();
        for (index, entry) in summary.entries.iter().enumerate().take(3) {
            let mut text = truncate_message(&entry.facts.query, 56);
            if entry.repeat > 1 {
                text.push_str(&format!(" \u{00d7}{}", entry.repeat));
            }
            chips.push(
                div()
                    .debug_selector(selector_fn(format!("web-group-query-{start}-{index}")))
                    .flex_shrink(1.)
                    .min_w_0()
                    .max_w(px(260.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .px(px(7.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.05))
                    .font_family(crate::fonts::mono())
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .text_color(content(0.66))
                    .child(div().min_w_0().truncate().child(text))
                    .into_any_element(),
            );
        }
        let hidden = summary.entries.len().saturating_sub(3);
        if hidden > 0 {
            chips.push(group_chip(
                format!("+{hidden}"),
                format!("web-group-query-more-{start}"),
            ));
        }
        if summary.running > 0 {
            chips.push(group_chip(
                format!("{} running", summary.running),
                format!("web-group-running-{start}"),
            ));
        }
        if summary.failed > 0 {
            chips.push(
                div()
                    .debug_selector(selector_fn(format!("web-group-failed-{start}")))
                    .flex_shrink_0()
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .px(px(7.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(status_fail().opacity(0.22))
                    .bg(status_fail().opacity(if is_light() { 0.05 } else { 0.09 }))
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .text_color(status_fail())
                    .child(format!("{} failed", summary.failed))
                    .into_any_element(),
            );
        }
        if summary.cancelled > 0 {
            chips.push(group_chip(
                format!("{} cancelled", summary.cancelled),
                format!("web-group-cancelled-{start}"),
            ));
        }

        let status = group_status_icon(&state, start, cx);
        let header = div()
            .id(("web-group-toggle", start))
            .debug_selector(selector_fn(format!("web-group-header-{start}")))
            .role(Role::Button)
            .aria_label(aria_label)
            .aria_expanded(open)
            .tab_index(0)
            .focusable()
            .focus(crate::primitives::focus_ring)
            .cursor_pointer()
            .w_full()
            .min_w_0()
            .px(px(12.))
            .py(px(10.))
            .flex()
            .items_start()
            .gap(px(10.))
            .hover(|style| style.bg(content(0.04)))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_web_group(start, cx)))
            .child(
                div()
                    .size(px(30.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(9.))
                    .border_1()
                    .border_color(if failed_state {
                        status_fail().opacity(0.3)
                    } else {
                        content(0.12)
                    })
                    .bg(if failed_state {
                        status_fail().opacity(if is_light() { 0.05 } else { 0.09 })
                    } else {
                        content(0.06)
                    })
                    .child(icon("search-01", 16.).text_color(if failed_state {
                        status_fail()
                    } else {
                        content(0.82)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w_0()
                            .child(
                                div()
                                    .debug_selector(selector_fn(format!("web-group-title-{start}")))
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if failed_state {
                                        content(0.85)
                                    } else {
                                        content(0.95)
                                    })
                                    .child(title.clone()),
                            )
                            .child(status),
                    )
                    .when(!chips.is_empty(), |d| {
                        d.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(5.))
                                .children(chips),
                        )
                    }),
            )
            .child(
                div()
                    .size(px(24.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        icon("chevron-right", 14.)
                            .text_color(content(0.45))
                            .with_transformation(Transformation::rotate(percentage(
                                rotation * 0.25,
                            ))),
                    ),
            );
        let mut card = div()
            .id(("web-group", start))
            .debug_selector(selector_fn(format!("web-group-{start}")))
            .role(Role::Group)
            .aria_label(title)
            .w_full()
            .min_w_0()
            .rounded(px(14.))
            .border_1()
            .border_color(if failed_state {
                status_fail().opacity(0.28)
            } else {
                content(0.09)
            })
            .bg(if is_light() {
                chat_surface()
            } else if failed_state {
                status_fail().opacity(0.05)
            } else {
                content(0.03)
            })
            .shadow(vec![
                BoxShadow::new(px(0.), px(1.), black(0.16)).blur_radius(px(2.)),
                BoxShadow::new(px(0.), px(6.), black(0.1))
                    .blur_radius(px(16.))
                    .spread_radius(px(-6.)),
            ])
            .overflow_hidden()
            .child(header);
        if let Some(body) = body {
            let width = crate::transcript::tasks::panel_width(self, start);
            card = card.child(crate::transcript::tasks::disclosure(
                self, &key, open, width, body,
            ));
        }
        card.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        Bounds, Entity, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, point, size,
    };
    use native_code_core::transcript::Row;

    fn row(role: &str, text: &str) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }

    fn search_call(state: ToolState, output: &str) -> ToolCall {
        ToolCall {
            id: "web-call-1".into(),
            name: "mcp__native_code_web__web_search".into(),
            input: serde_json::json!({"query": "rust programming language", "limit": 3})
                .to_string(),
            output: output.into(),
            state,
            panel: None,
            display: None,
        }
    }

    fn search_call_for(id: &str, query: &str, state: ToolState, output: &str) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: "mcp__native_code_web__web_search".into(),
            input: serde_json::json!({"query": query, "limit": 5}).to_string(),
            output: output.into(),
            state,
            panel: None,
            display: None,
        }
    }

    fn search_row(id: &str, query: &str, state: ToolState, output: &str) -> Row {
        row(
            "tool",
            &serde_json::to_string(&search_call_for(id, query, state, output)).unwrap(),
        )
    }

    fn press(visual: &mut VisualTestContext, key: &str) {
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        visual.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        visual.simulate_event(gpui::KeyUpEvent { keystroke });
        visual.run_until_parked();
    }

    fn fetch_call(state: ToolState, output: &str) -> ToolCall {
        ToolCall {
            id: "web-call-2".into(),
            name: "mcp__native_code_web__web_fetch".into(),
            input: serde_json::json!({"url": "https://example.com/"}).to_string(),
            output: output.into(),
            state,
            panel: None,
            display: None,
        }
    }

    fn docs_call(state: ToolState, output: &str) -> ToolCall {
        ToolCall {
            id: "web-call-3".into(),
            name: "mcp__native_code_web__web_docs".into(),
            input: "{}".into(),
            output: output.into(),
            state,
            panel: None,
            display: None,
        }
    }

    fn search_output(count: usize) -> String {
        let results: Vec<serde_json::Value> = (0..count)
            .map(|index| {
                serde_json::json!({
                    "title": format!("Result {index}"),
                    "url": format!("https://example{index}.com/page"),
                    "snippet": format!("Snippet for result {index} with <b>no</b> markup."),
                    "source": format!("example{index}.com"),
                    "date": "2026-01-02"
                })
            })
            .collect();
        serde_json::json!({
            "provider": "brave",
            "query": "rust programming language",
            "count": results.len(),
            "results": results
        })
        .to_string()
    }

    fn numbered_output() -> String {
        "[1] Rust language\n    https://www.rust-lang.org/\n    A language empowering everyone.\n[2] Rust docs\n    https://doc.rust-lang.org/\n    Official documentation.\n\nFull excerpts, no fetch needed:\n[1] local://1.log:2-3:raw\n"
            .to_owned()
    }

    fn fetch_output(markdown: &str) -> String {
        serde_json::json!({
            "url": "https://example.com/",
            "final_url": "https://example.com/final",
            "title": "Example Domain",
            "provider": "http",
            "content_type": "text/html",
            "description": "Documentation examples for the public domain.",
            "markdown": markdown,
            "offset": 0,
            "max_chars": 8000,
            "total_chars": markdown.chars().count(),
            "truncated": true,
            "next_offset": 300,
            "word_count": 42,
            "note": "Little readable text was found."
        })
        .to_string()
    }

    fn open_card(
        cx: &mut TestAppContext,
        rows: Vec<Row>,
    ) -> (gpui::WindowHandle<TranscriptView>, Entity<TranscriptView>) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let transcript = cx.update(|cx| {
            cx.new(|cx| {
                let mut view = TranscriptView::new();
                view.patch(0, rows, cx);
                view
            })
        });
        let root = transcript.clone();
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(1500.)),
                    ))),
                    ..Default::default()
                },
                |_, _| root.clone(),
            )
            .unwrap()
        });
        (window, transcript)
    }

    fn render_card(
        window: gpui::WindowHandle<TranscriptView>,
        cx: &mut TestAppContext,
    ) -> VisualTestContext {
        let visual = VisualTestContext::from_window(window.into(), cx);
        for _ in 0..8 {
            visual.run_until_parked();
        }
        visual
    }

    #[test]
    fn parsers_handle_envelopes_numbered_results_and_errors() {
        let output = search_output(2);
        assert_eq!(parse_json::<SearchView>(&output).unwrap().results.len(), 2);
        let prefixed = format!("CLI noise\n{output}\n");
        assert_eq!(
            parse_json::<SearchView>(&prefixed).unwrap().provider,
            "brave"
        );
        let double = serde_json::to_string(&output).unwrap();
        assert_eq!(
            parse_json::<SearchView>(&double).unwrap().results.len(),
            2,
            "double-encoded JSON string"
        );
        let wrapped = serde_json::json!({"tool": "web_search", "text": output}).to_string();
        assert_eq!(
            parse_json::<SearchView>(&unwrap_output(&wrapped))
                .unwrap()
                .results
                .len(),
            2
        );
        let mcp = serde_json::json!({
            "content": [{"type": "text", "text": output}],
            "isError": false
        })
        .to_string();
        assert_eq!(
            parse_json::<SearchView>(&unwrap_output(&mcp))
                .unwrap()
                .results
                .len(),
            2
        );
        let rpc = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {"content": [{"type": "text", "text": output}]}
        })
        .to_string();
        assert_eq!(
            parse_json::<SearchView>(&unwrap_output(&rpc))
                .unwrap()
                .results
                .len(),
            2
        );
        assert!(parse_json::<SearchView>("not json").is_none());
        assert!(parse_json::<SearchView>("").is_none());
        assert!(error_text(r#"{"error":"bad key"}"#).contains("bad key"));
        assert!(error_text(r#"{"error":{"message":"bad key"}}"#).contains("bad key"));
        let mcp_error = serde_json::json!({
            "content": [{"type": "text", "text": "Brave Search needs an API key."}],
            "isError": true
        })
        .to_string();
        assert!(error_text(&mcp_error).contains("API key"));
        let info = RequestInfo::default();
        let error = analyze_output(r#"{"error":"bad key"}"#, WebStep::Search, &info);
        assert_eq!(error.error.as_deref(), Some("bad key"));
        assert!(error.search.is_none());
    }

    #[test]
    fn parsers_read_numbered_results_and_camel_case_fetch_fields() {
        let info = RequestInfo {
            query: "rust".into(),
            url: "https://example.com/".into(),
            provider: String::new(),
            offset: 0,
        };
        let numbered = analyze_output(&numbered_output(), WebStep::Search, &info);
        let view = numbered.search.unwrap();
        assert_eq!(view.results.len(), 2);
        assert_eq!(view.results[0].title, "Rust language");
        assert_eq!(view.results[0].url, "https://www.rust-lang.org/");
        assert!(
            view.results[0]
                .snippet
                .as_deref()
                .unwrap()
                .contains("empowering")
        );
        assert_eq!(view.query, "rust");
        let camel = serde_json::json!({
            "provider": "http",
            "finalUrl": "https://example.com/final",
            "contentType": "text/html",
            "markdown": "# Hi\n\nBody",
            "wordCount": 3,
            "totalChars": 9,
            "nextOffset": 10
        })
        .to_string();
        let parsed = analyze_output(&camel, WebStep::Fetch, &info);
        let fetch = parsed.fetch.unwrap();
        assert_eq!(fetch.final_url, "https://example.com/final");
        assert_eq!(fetch.content_type, "text/html");
        assert_eq!(fetch.word_count, Some(3));
        assert_eq!(fetch.total_chars, Some(9));
        assert_eq!(fetch.next_offset, Some(10));
        let plain = analyze_output("Raw page text", WebStep::Fetch, &info);
        assert_eq!(plain.fetch.unwrap().markdown, "Raw page text");
        let plain_search = analyze_output("not a list", WebStep::Search, &info);
        assert!(plain_search.search.is_none());
        assert_eq!(plain_search.text.as_deref(), Some("not a list"));
    }

    #[test]
    fn request_info_reads_cli_commands_and_flags() {
        let mut call = ToolCall::new("cli", "Bash");
        call.input = serde_json::json!({
            "command": "'C:/Program Files/Native Code/native-code.exe' web search --json '{\"query\":\"rust news\",\"provider\":\"brave\",\"offset\":8}'"
        })
        .to_string();
        let info = request_info(&call);
        assert_eq!(info.query, "rust news");
        assert_eq!(info.provider, "brave");
        assert_eq!(info.offset, 8);
        call.input = serde_json::json!({
            "command": "native-code web search --query rust --provider duckduckgo --offset 4"
        })
        .to_string();
        let info = request_info(&call);
        assert_eq!(info.query, "rust");
        assert_eq!(info.provider, "duckduckgo");
        assert_eq!(info.offset, 4);
    }

    #[test]
    fn errors_are_human_and_offer_settings_for_key_problems() {
        let key = failure_view(
            WebStep::Search,
            "Brave Search needs an API key, but none is configured for it. Store the key in Settings -> Vault, add its vault:<entry> reference in Settings -> Web, or select a free provider such as DuckDuckGo.",
        );
        assert_eq!(key.title, "API key required");
        assert!(key.settings_cta);
        assert!(key.detail.contains("Settings → Web"));
        let blocked = failure_view(
            WebStep::Fetch,
            "Blocked URL: 127.0.0.1 is not a public internet address.",
        );
        assert_eq!(blocked.title, "Blocked URL");
        assert!(!blocked.settings_cta);
        let rate = failure_view(
            WebStep::Search,
            "Tavily Search request failed (HTTP 429): rate limit",
        );
        assert_eq!(rate.title, "Provider rate limit reached");
        assert!(content_type_label("text/html; charset=utf-8") == "HTML");
        assert_eq!(format_int(19704), "19,704");
        assert_eq!(
            display_url("https://www.example.com/a?b=1"),
            "example.com/a?b=1"
        );
    }

    #[gpui::test]
    fn search_card_shows_loading_results_error_and_cancelled(cx: &mut TestAppContext) {
        let ok_output = search_output(2);
        let failed_output = "Brave Search request failed (HTTP 401): invalid key [redacted]. Check Settings -> Web.";
        let (window, transcript) = open_card(
            cx,
            vec![
                row("user", "Search the web"),
                row(
                    "tool",
                    &serde_json::to_string(&search_call(ToolState::Completed, &ok_output)).unwrap(),
                ),
            ],
        );
        let visual = &mut render_card(window, cx);
        assert!(visual.debug_bounds("web-card-1").is_some());
        assert!(visual.debug_bounds("web-card-1-ok").is_some());
        let card = visual.debug_bounds("web-card-1").unwrap();
        let first = visual.debug_bounds("web-result-1-0").unwrap();
        let second = visual.debug_bounds("web-result-1-1").unwrap();
        assert!(first.top() >= card.top());
        assert!(second.top() >= first.bottom());
        assert!(visual.debug_bounds("web-result-title-1-0").is_some());
        assert!(visual.debug_bounds("web-result-snippet-1-0").is_some());
        assert!(visual.debug_bounds("web-result-1-2").is_none());
        visual.simulate_click(first.center(), Default::default());
        visual.run_until_parked();
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://example0.com/page")
        );
        transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Search the web"),
                    row(
                        "tool",
                        &serde_json::to_string(&search_call(ToolState::Failed, failed_output))
                            .unwrap(),
                    ),
                ],
                cx,
            );
        });
        for _ in 0..8 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-card-1-error").is_some());
        assert!(visual.debug_bounds("web-settings-1").is_some());
        assert!(visual.debug_bounds("web-card-1-ok").is_none());
        assert!(visual.debug_bounds("web-card-1-loading").is_none());
        transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Search the web"),
                    row(
                        "tool",
                        &serde_json::to_string(&search_call(ToolState::Cancelled, "")).unwrap(),
                    ),
                ],
                cx,
            );
        });
        for _ in 0..8 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-card-1-cancelled").is_some());
    }

    #[gpui::test]
    fn search_card_shows_query_and_skeleton_while_running(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, _transcript) = open_card(
            cx,
            vec![
                row("user", "Search the web"),
                row(
                    "tool",
                    &serde_json::to_string(&search_call(ToolState::Running, "")).unwrap(),
                ),
            ],
        );
        let visual = &mut render_card(window, cx);
        assert!(visual.debug_bounds("web-card-1-loading").is_some());
        assert!(visual.debug_bounds("web-card-title-1").is_some());
        assert!(visual.debug_bounds("web-card-1-ok").is_none());
    }

    #[gpui::test]
    fn search_card_expands_long_result_lists(cx: &mut TestAppContext) {
        let output = search_output(6);
        let (window, _transcript) = open_card(
            cx,
            vec![
                row("user", "Search the web"),
                row(
                    "tool",
                    &serde_json::to_string(&search_call(ToolState::Completed, &output)).unwrap(),
                ),
            ],
        );
        let visual = &mut render_card(window, cx);
        assert!(visual.debug_bounds("web-result-1-2").is_some());
        assert!(visual.debug_bounds("web-result-1-3").is_none());
        assert!(visual.debug_bounds("web-more-1").is_some());
        let collapsed = visual.debug_bounds("web-card-1").unwrap();
        let toggle = visual.debug_bounds("web-more-1").unwrap();
        visual.simulate_click(toggle.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("web-result-1-5").is_some());
        let expanded = visual.debug_bounds("web-card-1").unwrap();
        assert!(expanded.size.height > collapsed.size.height);
        let toggle = visual.debug_bounds("web-more-1").unwrap();
        visual.simulate_click(toggle.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("web-result-1-3").is_none());
    }

    #[gpui::test]
    fn search_card_renders_numbered_plain_text_results(cx: &mut TestAppContext) {
        let output = numbered_output();
        let (window, _transcript) = open_card(
            cx,
            vec![
                row("user", "Search the web"),
                row(
                    "tool",
                    &serde_json::to_string(&search_call(ToolState::Completed, &output)).unwrap(),
                ),
            ],
        );
        let visual = &mut render_card(window, cx);
        assert!(visual.debug_bounds("web-card-1-ok").is_some());
        assert!(visual.debug_bounds("web-result-1-0").is_some());
        assert!(visual.debug_bounds("web-result-1-1").is_some());
        assert!(visual.debug_bounds("web-card-1-raw").is_none());
    }

    #[gpui::test]
    fn search_card_empty_and_completed_error_states(cx: &mut TestAppContext) {
        let empty = r#"{"provider":"duckduckgo","query":"zzzz","count":0,"results":[]}"#;
        let (window, transcript) = open_card(
            cx,
            vec![
                row("user", "Search the web"),
                row(
                    "tool",
                    &serde_json::to_string(&search_call(ToolState::Completed, empty)).unwrap(),
                ),
            ],
        );
        let visual = &mut render_card(window, cx);
        assert!(visual.debug_bounds("web-card-1-ok").is_some());
        assert!(visual.debug_bounds("web-card-1-empty").is_some());
        assert!(visual.debug_bounds("web-result-1-0").is_none());
        assert!(visual.debug_bounds("web-settings-1").is_some());
        transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Search the web"),
                    row(
                        "tool",
                        &serde_json::to_string(&search_call(
                            ToolState::Completed,
                            r#"{"error":"Brave Search needs an API key. Check Settings -> Web."}"#,
                        ))
                        .unwrap(),
                    ),
                ],
                cx,
            );
        });
        for _ in 0..8 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-card-1-error").is_some());
        assert!(visual.debug_bounds("web-settings-1").is_some());
    }

    #[gpui::test]
    fn fetch_card_renders_markdown_preview_expansion_and_opens_final_url(cx: &mut TestAppContext) {
        let mut markdown = String::from(
            "# Example Domain\n\nThis domain is for **documentation** examples.\n\n- one\n- two\n- three\n\n## Details\n\n```html\n<script>alert(1)</script>\n```\n\n",
        );
        for index in 0..20 {
            markdown.push_str(&format!("{index}. A longer sentence that makes the page preview expand beyond the collapsed window for item {index}.\n"));
        }
        let fetch_output = fetch_output(&markdown);
        let (window, _transcript) = open_card(
            cx,
            vec![
                row("user", "Read a page"),
                row(
                    "tool",
                    &serde_json::to_string(&fetch_call(ToolState::Completed, &fetch_output))
                        .unwrap(),
                ),
            ],
        );
        let visual = &mut render_card(window, cx);
        assert!(visual.debug_bounds("web-card-1-ok").is_some());
        assert!(visual.debug_bounds("web-card-1-content").is_some());
        assert!(visual.debug_bounds("web-md-1-0").is_some());
        assert!(visual.debug_bounds("web-fetch-footer-1").is_some());
        assert!(visual.debug_bounds("web-card-1-note").is_some());
        assert!(visual.debug_bounds("web-fetch-toggle-1").is_some());
        let collapsed = visual.debug_bounds("web-card-1").unwrap();
        let toggle = visual.debug_bounds("web-fetch-toggle-1").unwrap();
        visual.simulate_click(toggle.center(), Default::default());
        visual.run_until_parked();
        let expanded = visual.debug_bounds("web-card-1").unwrap();
        assert!(expanded.size.height > collapsed.size.height);
        let open = visual.debug_bounds("web-open-1").unwrap();
        visual.simulate_click(open.center(), Default::default());
        visual.run_until_parked();
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://example.com/final")
        );
    }

    #[gpui::test]
    fn fetch_card_empty_and_plain_text_fallback(cx: &mut TestAppContext) {
        let empty = fetch_output("");
        let (window, transcript) = open_card(
            cx,
            vec![
                row("user", "Read a page"),
                row(
                    "tool",
                    &serde_json::to_string(&fetch_call(ToolState::Completed, &empty)).unwrap(),
                ),
            ],
        );
        let visual = &mut render_card(window, cx);
        assert!(visual.debug_bounds("web-card-1-ok").is_some());
        assert!(visual.debug_bounds("web-card-1-empty").is_some());
        transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Read a page"),
                    row(
                        "tool",
                        &serde_json::to_string(&fetch_call(
                            ToolState::Completed,
                            "# Raw title\n\nPlain **body** text.",
                        ))
                        .unwrap(),
                    ),
                ],
                cx,
            );
        });
        for _ in 0..8 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-card-1-ok").is_some());
        assert!(visual.debug_bounds("web-md-1-0").is_some());
    }

    #[gpui::test]
    fn docs_card_is_minimal_and_expands_the_guide(cx: &mut TestAppContext) {
        let output = "# Web guide\n\n- read web_docs\n- grep web_search\n";
        let (window, _transcript) = open_card(
            cx,
            vec![
                row("user", "Check web tools"),
                row(
                    "tool",
                    &serde_json::to_string(&docs_call(ToolState::Completed, output)).unwrap(),
                ),
            ],
        );
        let visual = &mut render_card(window, cx);
        assert!(visual.debug_bounds("web-card-1-ok").is_some());
        assert!(visual.debug_bounds("web-docs-toggle-1").is_some());
        let toggle = visual.debug_bounds("web-docs-toggle-1").unwrap();
        visual.simulate_click(toggle.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("web-card-1-content").is_some());
    }

    #[gpui::test]
    fn web_cards_fit_narrow_width(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let output = search_output(4);
        let transcript = cx.update(|cx| {
            cx.new(|cx| {
                let mut view = TranscriptView::new();
                view.patch(
                    0,
                    vec![
                        row("user", "Search and read"),
                        row(
                            "tool",
                            &serde_json::to_string(&search_call(ToolState::Completed, &output))
                                .unwrap(),
                        ),
                    ],
                    cx,
                );
                view
            })
        });
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(860.), px(1200.)),
                    ))),
                    ..Default::default()
                },
                |_, _| transcript.clone(),
            )
            .unwrap()
        });
        let visual = &mut render_card(window, cx);
        let card = visual.debug_bounds("web-card-1").unwrap();
        let result = visual.debug_bounds("web-result-1-0").unwrap();
        assert!(card.size.width <= px(860.));
        assert!(result.size.width <= card.size.width);
    }

    fn search_item(at: usize, call: ToolCall) -> WebSearchItem {
        WebSearchItem {
            at,
            facts: std::sync::Arc::new(WebSearchFacts::read(&call)),
            call: std::sync::Arc::new(call),
        }
    }

    #[test]
    fn summaries_dedupe_queries_and_count_unique_results() {
        let items = vec![
            search_item(
                1,
                search_call_for(
                    "q1",
                    " rust  async ",
                    ToolState::Completed,
                    &search_output(5),
                ),
            ),
            search_item(
                2,
                search_call_for("q2", "rust async", ToolState::Completed, &search_output(5)),
            ),
            search_item(
                3,
                search_call_for("q3", "rust gui", ToolState::Completed, &search_output(3)),
            ),
        ];
        let summary = WebSearchSummary::from_items(&items);
        assert_eq!(summary.total, 3);
        assert_eq!(summary.entries.len(), 2);
        assert_eq!(summary.entries[0].at, 1);
        assert_eq!(summary.entries[0].repeat, 2);
        assert_eq!(summary.entries[0].facts.query, "rust async");
        assert_eq!(summary.results, 8);
        assert_eq!(summary.title(), "3 web searches \u{00b7} 8 results");
        assert_eq!(summary.state(), ToolState::Completed);
    }

    #[gpui::test]
    fn consecutive_searches_group_into_a_collapsible_card(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, _transcript) = open_card(
            cx,
            vec![
                row("user", "Search the web"),
                search_row("q1", "rust async", ToolState::Completed, &search_output(10)),
                search_row("q2", "rust gui", ToolState::Completed, &search_output(10)),
                search_row("q3", "rust wasm", ToolState::Completed, &search_output(7)),
                row("assistant", "Done"),
            ],
        );
        let visual = &mut render_card(window, cx);
        assert!(visual.debug_bounds("web-group-1").is_some());
        assert!(visual.debug_bounds("web-card-1").is_none());
        assert!(visual.debug_bounds("web-group-title-1").is_some());
        assert!(visual.debug_bounds("web-group-query-1-0").is_some());
        assert!(visual.debug_bounds("web-group-query-1-1").is_some());
        assert!(visual.debug_bounds("web-group-query-1-2").is_some());
        assert!(visual.debug_bounds("web-group-query-1-3").is_none());
        let collapsed = visual.debug_bounds("web-group-1").unwrap();
        let header = visual.debug_bounds("web-group-header-1").unwrap();
        visual.simulate_click(header.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("web-group-body-1").is_some());
        assert!(visual.debug_bounds("web-result-1-0").is_some());
        assert!(visual.debug_bounds("web-result-2-0").is_some());
        assert!(visual.debug_bounds("web-result-3-0").is_some());
        assert!(visual.debug_bounds("web-more-1").is_some());
        assert!(visual.debug_bounds("web-more-3").is_some());
        let expanded = visual.debug_bounds("web-group-1").unwrap();
        assert!(expanded.size.height > collapsed.size.height);
        let more = visual.debug_bounds("web-more-3").unwrap();
        visual.simulate_click(more.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("web-result-3-5").is_some());
        let header = visual.debug_bounds("web-group-header-1").unwrap();
        visual.simulate_click(header.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("web-group-body-1").is_none());
        assert!(visual.debug_bounds("web-card-1").is_none());
        // The clicked header keeps focus and toggles from the keyboard.
        let header = visual.debug_bounds("web-group-header-1").unwrap();
        visual.simulate_click(header.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("web-group-body-1").is_some());
        press(visual, "enter");
        assert!(visual.debug_bounds("web-group-body-1").is_none());
        press(visual, "space");
        assert!(visual.debug_bounds("web-group-body-1").is_some());
    }

    #[gpui::test]
    fn grouped_search_card_reports_running_failed_and_cancelled(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, transcript) = open_card(
            cx,
            vec![
                row("user", "Search the web"),
                search_row("q1", "rust async", ToolState::Completed, &search_output(1)),
                search_row(
                    "q2",
                    "rust gui",
                    ToolState::Failed,
                    "Brave Search request failed (HTTP 401): invalid key",
                ),
                search_row("q3", "rust wasm", ToolState::Cancelled, ""),
                search_row("q4", "rust cli", ToolState::Running, ""),
            ],
        );
        let visual = &mut render_card(window, cx);
        assert!(visual.debug_bounds("web-group-1").is_some());
        assert!(visual.debug_bounds("web-group-running-1").is_some());
        assert!(visual.debug_bounds("web-group-failed-1").is_some());
        assert!(visual.debug_bounds("web-group-cancelled-1").is_some());
        let header = visual.debug_bounds("web-group-header-1").unwrap();
        visual.simulate_click(header.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("web-card-1").is_some());
        assert!(visual.debug_bounds("web-card-2").is_some());
        assert!(visual.debug_bounds("web-card-3").is_some());
        assert!(visual.debug_bounds("web-card-4").is_some());
        assert!(visual.debug_bounds("web-card-2-error").is_some());
        assert!(visual.debug_bounds("web-card-3-cancelled").is_some());
        assert!(visual.debug_bounds("web-card-4-loading").is_some());
        transcript.update(cx, |view, cx| {
            view.patch(
                4,
                vec![search_row(
                    "q4",
                    "rust cli",
                    ToolState::Completed,
                    &search_output(1),
                )],
                cx,
            );
        });
        for _ in 0..8 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-group-running-1").is_none());
        assert!(visual.debug_bounds("web-group-failed-1").is_some());
        assert!(visual.debug_bounds("web-group-cancelled-1").is_some());
        assert!(visual.debug_bounds("web-card-4-loading").is_none());
    }

    #[gpui::test]
    fn prose_and_page_reads_split_search_groups(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, transcript) = open_card(
            cx,
            vec![
                row("user", "Search the web"),
                search_row("q1", "rust async", ToolState::Completed, &search_output(1)),
                row("assistant", "One result."),
                search_row("q2", "rust gui", ToolState::Completed, &search_output(1)),
                row(
                    "tool",
                    &serde_json::to_string(&fetch_call(
                        ToolState::Completed,
                        &fetch_output("# Title\n\nBody"),
                    ))
                    .unwrap(),
                ),
                search_row("q3", "rust wasm", ToolState::Completed, &search_output(1)),
                row("assistant", "Done."),
            ],
        );
        {
            // The answer folds the prose away, but never the page read.
            let visual = &mut render_card(window, cx);
            assert!(visual.debug_bounds("web-group-1").is_some());
            assert!(visual.debug_bounds("web-card-5").is_some());
        }
        transcript.update(cx, |view, cx| {
            view.work_folds.insert(1, true);
            view.rebuild(0, cx);
        });
        let visual = &mut render_card(window, cx);
        assert!(visual.debug_bounds("web-group-1").is_none());
        assert!(visual.debug_bounds("web-group-3").is_none());
        assert!(visual.debug_bounds("web-group-5").is_none());
        assert!(visual.debug_bounds("web-card-1").is_some());
        assert!(visual.debug_bounds("web-card-3").is_some());
        assert!(visual.debug_bounds("web-card-5").is_some());
    }

    #[gpui::test]
    fn searches_interleaved_with_work_and_duplicates_group_and_dedupe(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let mut read = ToolCall::new("work-1", "Read");
        read.input = serde_json::json!({"file_path": "docs/SEARCH.md"}).to_string();
        read.state = ToolState::Completed;
        let (window, _transcript) = open_card(
            cx,
            vec![
                row("user", "Search"),
                search_row("q1", "rust async", ToolState::Completed, &search_output(2)),
                row("tool", &serde_json::to_string(&read).unwrap()),
                search_row(
                    "q2",
                    " rust  async ",
                    ToolState::Completed,
                    &search_output(2),
                ),
                row("reasoning", "Need one more query"),
                search_row("q3", "rust gui", ToolState::Completed, &search_output(2)),
                row("assistant", "Done"),
            ],
        );
        let visual = &mut render_card(window, cx);
        assert!(visual.debug_bounds("web-group-1").is_some());
        assert!(visual.debug_bounds("web-group-3").is_none());
        assert!(visual.debug_bounds("web-group-5").is_none());
        let header = visual.debug_bounds("web-group-header-1").unwrap();
        visual.simulate_click(header.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("web-card-1").is_some());
        assert!(visual.debug_bounds("web-card-3").is_none());
        assert!(visual.debug_bounds("web-card-5").is_some());
        assert!(visual.debug_bounds("web-repeat-1").is_some());
        assert!(visual.debug_bounds("web-result-1-0").is_some());
        assert!(visual.debug_bounds("web-result-5-0").is_some());
    }

    #[gpui::test]
    fn grouped_search_card_fits_narrow_width(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let transcript = cx.update(|cx| {
            cx.new(|cx| {
                let mut view = TranscriptView::new();
                view.patch(
                    0,
                    vec![
                        row("user", "Search the web"),
                        search_row("q1", "rust async", ToolState::Completed, &search_output(4)),
                        search_row("q2", "rust gui", ToolState::Completed, &search_output(4)),
                        search_row("q3", "rust wasm", ToolState::Completed, &search_output(4)),
                        search_row("q4", "rust cli", ToolState::Completed, &search_output(4)),
                        row("assistant", "Done."),
                    ],
                    cx,
                );
                view
            })
        });
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(320.), px(1200.)),
                    ))),
                    ..Default::default()
                },
                |_, _| transcript.clone(),
            )
            .unwrap()
        });
        let visual = &mut render_card(window, cx);
        let card = visual.debug_bounds("web-group-1").unwrap();
        assert!(card.size.width <= px(320.));
        assert!(visual.debug_bounds("web-group-query-1-0").is_some());
        assert!(visual.debug_bounds("web-group-query-1-3").is_none());
        assert!(visual.debug_bounds("web-group-query-more-1").is_some());
        let chip = visual.debug_bounds("web-group-query-1-0").unwrap();
        assert!(chip.right() <= card.right());
    }

    #[test]
    fn bounded_output_keeps_maximal_web_fetch_json_parseable() {
        let markdown = "line\n".repeat(12_000) + &"x".repeat(20_000);
        let output = fetch_output(&markdown);
        let mut call = fetch_call(ToolState::Completed, &output);
        call.bound_output();
        assert!(call.output.starts_with('{'));
        assert!(parse_json::<FetchView>(&call.output).is_some());
    }
}
