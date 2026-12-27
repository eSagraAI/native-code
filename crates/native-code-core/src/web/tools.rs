//! Tool execution for `web_docs`, `web_search` and `web_fetch`: strict
//! argument validation, provider selection, compact JSON serialization and
//! pagination of fetched text.
use super::config::{FetchProvider, SearchProvider};
use super::http;
use super::providers::{Freshness, SearchRequest};
use super::service::WebService;
use super::tool_spec::{documentation_text, TOOL_NAMES};
use serde::Serialize;
use serde_json::{Map, Value};

pub const DEFAULT_LIMIT: usize = 8;
pub const MAX_LIMIT: usize = 20;
pub const MAX_OFFSET: usize = 200;
pub const DEFAULT_MAX_CHARS: usize = 8_000;
pub const MIN_MAX_CHARS: usize = 500;
pub const MAX_MAX_CHARS: usize = 50_000;
pub const MAX_FETCH_OFFSET: usize = 1_000_000;
pub const MAX_QUERY_CHARS: usize = 2000;

pub fn execute_tool(tool: &str, arguments: &Value, service: &WebService) -> Result<String, String> {
    match tool {
        "web_docs" => {
            let map = object(tool, arguments)?;
            reject_unknown(tool, &map, &[])?;
            Ok(documentation_text())
        }
        "web_search" => execute_search(arguments, service),
        "web_fetch" => execute_fetch(arguments, service),
        other => Err(format!(
            "Unknown web tool \"{other}\". Available tools: {}.",
            TOOL_NAMES.join(", ")
        )),
    }
}

fn object(tool: &str, arguments: &Value) -> Result<Map<String, Value>, String> {
    match arguments {
        Value::Null => Ok(Map::new()),
        Value::Object(map) => Ok(map.clone()),
        _ => Err(format!("{tool} expects a JSON object of arguments.")),
    }
}

fn reject_unknown(tool: &str, map: &Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    if let Some(unknown) = map.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!(
            "{tool} does not accept the argument \"{unknown}\". Allowed: {}.",
            if allowed.is_empty() {
                "(none)".to_string()
            } else {
                allowed.join(", ")
            }
        ));
    }
    Ok(())
}

fn parse_string(
    tool: &str,
    map: &Map<String, Value>,
    key: &str,
    min_chars: usize,
    max_chars: usize,
) -> Result<String, String> {
    let Some(value) = map.get(key) else {
        return Err(format!("{tool} requires \"{key}\"."));
    };
    let Some(raw) = value.as_str() else {
        return Err(format!("{tool} argument \"{key}\" must be a string."));
    };
    let trimmed = raw.trim();
    if trimmed.chars().count() < min_chars {
        return Err(format!("{tool} argument \"{key}\" cannot be empty."));
    }
    if trimmed.chars().count() > max_chars {
        return Err(format!(
            "{tool} argument \"{key}\" is too long (max {max_chars} characters)."
        ));
    }
    if trimmed
        .chars()
        .any(|ch| ch == '\0' || (ch.is_control() && !ch.is_whitespace()))
    {
        return Err(format!(
            "{tool} argument \"{key}\" contains control characters."
        ));
    }
    Ok(trimmed.to_owned())
}

fn parse_usize(
    tool: &str,
    map: &Map<String, Value>,
    key: &str,
    default: usize,
    min: usize,
    max: usize,
) -> Result<usize, String> {
    let Some(value) = map.get(key) else {
        return Ok(default);
    };
    let Some(number) = value.as_u64() else {
        return Err(format!(
            "{tool} argument \"{key}\" must be an integer between {min} and {max}."
        ));
    };
    let number = usize::try_from(number).map_err(|_| {
        format!("{tool} argument \"{key}\" must be an integer between {min} and {max}.")
    })?;
    if !(min..=max).contains(&number) {
        return Err(format!(
            "{tool} argument \"{key}\" must be between {min} and {max}."
        ));
    }
    Ok(number)
}

fn parse_optional_string(
    tool: &str,
    map: &Map<String, Value>,
    key: &str,
) -> Result<Option<String>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => {
            let trimmed = value.trim();
            Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
        }
        Some(_) => Err(format!("{tool} argument \"{key}\" must be a string.")),
    }
}

fn search_provider_override(raw: Option<String>) -> Result<Option<SearchProvider>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.eq_ignore_ascii_case("auto") {
        return Ok(None);
    }
    SearchProvider::from_id(&raw).map(Some).ok_or_else(|| {
        format!(
            "Unknown search provider \"{raw}\". Available: {}.",
            SearchProvider::ALL
                .into_iter()
                .map(|provider| provider.id())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

fn fetch_provider_override(raw: Option<String>) -> Result<Option<FetchProvider>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.eq_ignore_ascii_case("auto") {
        return Ok(None);
    }
    FetchProvider::from_id(&raw).map(Some).ok_or_else(|| {
        format!(
            "Unknown fetch provider \"{raw}\". Available: {}.",
            FetchProvider::ALL
                .into_iter()
                .map(|provider| provider.id())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

fn execute_search(arguments: &Value, service: &WebService) -> Result<String, String> {
    let map = object("web_search", arguments)?;
    reject_unknown(
        "web_search",
        &map,
        &["query", "limit", "offset", "freshness", "provider"],
    )?;
    let query = parse_string("web_search", &map, "query", 1, MAX_QUERY_CHARS)?;
    let limit = parse_usize("web_search", &map, "limit", DEFAULT_LIMIT, 1, MAX_LIMIT)?;
    let offset = parse_usize("web_search", &map, "offset", 0, 0, MAX_OFFSET)?;
    let freshness = match parse_optional_string("web_search", &map, "freshness")? {
        None => None,
        Some(raw) => Some(Freshness::parse(&raw).ok_or_else(|| {
            "web_search argument \"freshness\" must be one of day, week, month or year.".to_string()
        })?),
    };
    let provider =
        search_provider_override(parse_optional_string("web_search", &map, "provider")?)?;
    let request = SearchRequest {
        query,
        limit,
        offset,
        freshness,
    };
    let response = service.search(&request, provider)?;
    serde_json::to_string(&response).map_err(|error| format!("Cannot encode web results: {error}"))
}

#[derive(Serialize)]
struct FetchOutput {
    url: String,
    final_url: String,
    title: String,
    provider: String,
    content_type: String,
    markdown: String,
    offset: usize,
    max_chars: usize,
    total_chars: usize,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_offset: Option<usize>,
    word_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    published: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    site_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

fn execute_fetch(arguments: &Value, service: &WebService) -> Result<String, String> {
    let map = object("web_fetch", arguments)?;
    reject_unknown(
        "web_fetch",
        &map,
        &["url", "max_chars", "offset", "provider"],
    )?;
    let raw_url = parse_string("web_fetch", &map, "url", 1, 2048)?;
    let parsed = http::validate_url_syntax(&raw_url)
        .map_err(|error| format!("web_fetch argument \"url\": {}", error.message()))?;
    let url = parsed.to_string();
    let max_chars = parse_usize(
        "web_fetch",
        &map,
        "max_chars",
        DEFAULT_MAX_CHARS,
        MIN_MAX_CHARS,
        MAX_MAX_CHARS,
    )?;
    let offset = parse_usize("web_fetch", &map, "offset", 0, 0, MAX_FETCH_OFFSET)?;
    let provider = fetch_provider_override(parse_optional_string("web_fetch", &map, "provider")?)?;
    let fetched = service.fetch(&url, provider)?;
    let total_chars = fetched.markdown.chars().count();
    let (markdown, taken, truncated) = slice_chars(&fetched.markdown, offset, max_chars);
    let mut notes: Vec<String> = Vec::new();
    if let Some(note) = fetched.note.clone() {
        notes.push(note);
    }
    if total_chars == 0 {
        notes.push("The page had no readable text.".to_string());
    } else if offset >= total_chars {
        notes.push(format!(
            "offset {offset} is past the end of the page ({total_chars} characters)."
        ));
    }
    let next_offset = if truncated {
        Some(offset + taken)
    } else {
        None
    };
    let output = FetchOutput {
        url: fetched.url,
        final_url: fetched.final_url,
        title: fetched.title,
        provider: fetched.provider,
        content_type: fetched.content_type,
        markdown,
        offset,
        max_chars,
        total_chars,
        truncated,
        next_offset,
        word_count: fetched.word_count,
        published: fetched.published,
        author: fetched.author,
        site_name: fetched.site_name,
        description: fetched.description,
        note: (!notes.is_empty()).then(|| notes.join(" ")),
    };
    serde_json::to_string(&output).map_err(|error| format!("Cannot encode page: {error}"))
}

/// Returns `(slice, characters_taken, truncated_after_slice)`.
fn slice_chars(text: &str, offset: usize, max_chars: usize) -> (String, usize, bool) {
    let total = text.chars().count();
    if offset >= total {
        return (String::new(), 0, false);
    }
    let start_byte = text
        .char_indices()
        .nth(offset)
        .map(|(index, _)| index)
        .unwrap_or(text.len());
    let end_byte = text
        .char_indices()
        .nth(offset + max_chars)
        .map(|(index, _)| index)
        .unwrap_or(text.len());
    let piece = &text[start_byte..end_byte];
    let taken = piece.chars().count();
    (piece.to_owned(), taken, offset + taken < total)
}
