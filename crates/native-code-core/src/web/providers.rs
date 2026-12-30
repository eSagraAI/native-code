//! Search and page-reading adapters for every built-in provider.
//!
//! Endpoints are fixed official URLs (overridable only inside the crate for
//! deterministic mock-server tests). API keys arrive already resolved from the
//! Vault as borrowed strings and are redacted from every error message. A call
//! never fans out to a second provider: the configured/requested provider is
//! the only one contacted.
use super::config::{FetchProvider, SearchProvider};
use super::html;
use super::http::{self, HttpClient, HttpError, BROWSER_USER_AGENT};
use html5ever::tendril::TendrilSink;
use html5ever::{parse_document, ParseOpts};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use url::Url;

pub const MAX_API_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_FETCH_BYTES: u64 = 4 * 1024 * 1024;
/// Upper bound on cleaned page text kept in memory before the tool truncates
/// it to `max_chars`.
pub const MAX_RETURNED_CHARS: usize = 200_000;
pub const MAX_SNIPPET_CHARS: usize = 600;
pub const MAX_TITLE_CHARS: usize = 300;

#[derive(Clone, Debug)]
pub struct Endpoints {
    pub duckduckgo_html: String,
    pub duckduckgo_lite: String,
    pub brave: String,
    pub serper: String,
    pub tinyfish: String,
    pub tavily: String,
    pub exa: String,
    pub exa_mcp: String,
    pub firecrawl: String,
    pub jina: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            duckduckgo_html: "https://html.duckduckgo.com/html/".into(),
            duckduckgo_lite: "https://lite.duckduckgo.com/lite/".into(),
            brave: "https://api.search.brave.com".into(),
            serper: "https://google.serper.dev".into(),
            tinyfish: "https://api.search.tinyfish.ai".into(),
            tavily: "https://api.tavily.com".into(),
            exa: "https://api.exa.ai".into(),
            exa_mcp: "https://mcp.exa.ai/mcp".into(),
            firecrawl: "https://api.firecrawl.dev".into(),
            jina: "https://r.jina.ai/".into(),
        }
    }
}

impl Endpoints {
    /// Test helper: every provider points at one mock server base URL.
    #[allow(dead_code)]
    pub(crate) fn for_mock(base: &str) -> Self {
        let base = base.trim_end_matches('/');
        Self {
            duckduckgo_html: format!("{base}/html/"),
            duckduckgo_lite: format!("{base}/lite/"),
            brave: base.to_owned(),
            serper: base.to_owned(),
            tinyfish: base.to_owned(),
            tavily: base.to_owned(),
            exa: base.to_owned(),
            exa_mcp: format!("{base}/mcp"),
            firecrawl: base.to_owned(),
            jina: format!("{base}/jina/"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Freshness {
    Day,
    Week,
    Month,
    Year,
}

impl Freshness {
    pub const IDS: [&'static str; 4] = ["day", "week", "month", "year"];

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "day" | "d" | "24h" | "pd" => Some(Self::Day),
            "week" | "w" | "7d" | "pw" => Some(Self::Week),
            "month" | "m" | "30d" | "pm" => Some(Self::Month),
            "year" | "y" | "12m" | "py" => Some(Self::Year),
            _ => None,
        }
    }

    fn brave_code(self) -> &'static str {
        match self {
            Self::Day => "pd",
            Self::Week => "pw",
            Self::Month => "pm",
            Self::Year => "py",
        }
    }

    fn serper_tbs(self) -> &'static str {
        match self {
            Self::Day => "qdr:d",
            Self::Week => "qdr:w",
            Self::Month => "qdr:m",
            Self::Year => "qdr:y",
        }
    }

    fn tavily_range(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SearchRequest {
    pub query: String,
    pub limit: usize,
    pub offset: usize,
    pub freshness: Option<Freshness>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    pub title: String,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResponse {
    pub provider: String,
    pub query: String,
    pub count: usize,
    pub results: Vec<SearchResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fetched {
    pub provider: String,
    pub url: String,
    pub final_url: String,
    pub title: String,
    pub content_type: String,
    pub markdown: String,
    pub word_count: usize,
    pub description: Option<String>,
    pub published: Option<String>,
    pub author: Option<String>,
    pub site_name: Option<String>,
    pub note: Option<String>,
}

/// Entry point for `web_search`. `provider` is already resolved from config
/// or the explicit per-call override; `key` is the Vault secret (if any).
pub fn search(
    provider: SearchProvider,
    http: &HttpClient,
    endpoints: &Endpoints,
    request: &SearchRequest,
    key: Option<&str>,
) -> Result<SearchResponse, String> {
    let key = key.map(str::trim).filter(|value| !value.is_empty());
    if provider.requires_key() && key.is_none() {
        return Err(format!(
            "{} needs an API key, but none is configured for it. Store the key in Settings -> Vault, add its vault:<entry> reference in Settings -> Web, or select a free provider such as DuckDuckGo.",
            provider.label()
        ));
    }
    let request = SearchRequest {
        query: request.query.trim().to_string(),
        limit: request.limit.clamp(1, 20),
        offset: request.offset,
        freshness: request.freshness,
    };
    let (results, next_offset, max_total) = match provider {
        SearchProvider::DuckDuckGo => {
            let results = search_duckduckgo(http, endpoints, &request)?;
            (results, None, 10usize)
        }
        SearchProvider::Brave => {
            let (results, next) = search_brave(http, endpoints, &request, key)?;
            (results, next, 200usize)
        }
        SearchProvider::Serper => {
            let (results, next) = search_serper(http, endpoints, &request, key)?;
            (results, next, 100usize)
        }
        SearchProvider::Tavily => {
            let (results, next) = search_tavily(http, endpoints, &request, key)?;
            (results, next, 20usize)
        }
        SearchProvider::Exa => {
            let (results, next) = search_exa(http, endpoints, &request, key)?;
            (results, next, 100usize)
        }
        SearchProvider::ExaMcp => {
            let (results, next) = search_exa_mcp(http, endpoints, &request, key)?;
            (results, next, 100usize)
        }
        SearchProvider::TinyFish => {
            let (results, next) = search_tinyfish(http, endpoints, &request, key)?;
            (results, next, 110usize)
        }
        SearchProvider::Firecrawl => {
            let (results, next) = search_firecrawl(http, endpoints, &request, key)?;
            (results, next, 100usize)
        }
    };
    let count = results.len();
    let next_offset = next_offset
        .filter(|next| count == request.limit && *next > request.offset && *next < max_total);
    Ok(SearchResponse {
        provider: provider.id().to_string(),
        query: request.query,
        count,
        results,
        next_offset,
    })
}

/// Entry point for `web_fetch` / `web_scrape`.
pub fn fetch(
    provider: FetchProvider,
    http: &HttpClient,
    endpoints: &Endpoints,
    url: &str,
    key: Option<&str>,
) -> Result<Fetched, String> {
    let key = key.map(str::trim).filter(|value| !value.is_empty());
    if provider.requires_key() && key.is_none() {
        return Err(format!(
            "{} needs an API key, but none is configured for it. Store the key in Settings -> Vault, add its vault:<entry> reference in Settings -> Web, or select the built-in HTTP reader.",
            provider.label()
        ));
    }
    match provider {
        FetchProvider::Http => fetch_http(http, url),
        FetchProvider::Firecrawl => fetch_firecrawl(http, endpoints, url, key),
        FetchProvider::Tavily => fetch_tavily(http, endpoints, url, key),
        FetchProvider::Exa => fetch_exa(http, endpoints, url, key),
        FetchProvider::ExaMcp => fetch_exa_mcp(http, endpoints, url, key),
        FetchProvider::Jina => fetch_jina(http, endpoints, url, key),
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn get_str(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::String(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn truncate_text(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let collected: String = chars.by_ref().take(max_chars.saturating_sub(1)).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

fn cap_chars(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((index, _)) => text[..index].to_owned(),
        None => text.to_owned(),
    }
}

fn sanitize_title(raw: &str) -> String {
    let clean = html::strip_html(raw);
    truncate_text(&clean, MAX_TITLE_CHARS)
}

fn sanitize_snippet(raw: &str) -> String {
    let clean = html::strip_html(raw);
    truncate_text(&clean, MAX_SNIPPET_CHARS)
}

fn title_from_markdown(markdown: &str, fallback: &str) -> String {
    markdown
        .lines()
        .find_map(|line| {
            let trimmed = line.trim();
            let heading = trimmed.strip_prefix("# ")?;
            let title = sanitize_title(heading);
            (!title.is_empty()).then_some(title)
        })
        .unwrap_or_else(|| fallback.to_owned())
}

fn word_count(markdown: &str) -> usize {
    markdown
        .split_whitespace()
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .count()
}

fn api_error(label: &str, status: u16, body: &str, key: Option<&str>) -> String {
    let detail = extract_error_detail(body);
    let advice = match status {
        401 | 403 => format!(
            "Check that the API key stored in the Vault is valid for {label}, or select a free provider in Settings -> Web."
        ),
        402 => "The provider account has no remaining credits; add credits or pick another provider in Settings -> Web.".to_owned(),
        429 => "The provider rate-limited the request or the quota is exhausted; wait and retry, or pick another provider in Settings -> Web.".to_owned(),
        400 => "The provider rejected the request parameters.".to_owned(),
        status if status >= 500 => "The provider had a server error; retry shortly.".to_owned(),
        _ => "Try again or select another provider in Settings -> Web.".to_owned(),
    };
    let mut message = match detail {
        Some(detail) => format!("{label} request failed (HTTP {status}): {detail}. {advice}"),
        None => format!("{label} request failed (HTTP {status}). {advice}"),
    };
    if let Some(key) = key {
        message = crate::vault::redact_secret(&message, key);
    }
    message
}

fn transport_error(label: &str, error: HttpError, key: Option<&str>) -> String {
    let mut message = match error {
        HttpError::Blocked(message) | HttpError::InvalidUrl(message) => message,
        other => format!("{label} request failed: {}", other.message()),
    };
    if let Some(key) = key {
        message = crate::vault::redact_secret(&message, key);
    }
    message
}

fn extract_error_detail(body: &str) -> Option<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        for pointer in [
            "/error/message",
            "/error/detail",
            "/error",
            "/detail/error",
            "/detail",
            "/message",
            "/readableMessage",
            "/error/code",
        ] {
            if let Some(found) = value.pointer(pointer).and_then(Value::as_str) {
                let clean = html::strip_html(found);
                if !clean.is_empty() {
                    return Some(truncate_text(&clean, 280));
                }
            }
        }
        return None;
    }
    let clean = html::strip_html(trimmed);
    (!clean.is_empty()).then(|| truncate_text(&clean, 280))
}

fn error_from_value(label: &str, value: &Value, key: Option<&str>) -> String {
    let detail = value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| value.pointer("/error/detail").and_then(Value::as_str))
        .or_else(|| value.get("error").and_then(Value::as_str))
        .or_else(|| value.get("message").and_then(Value::as_str))
        .or_else(|| value.pointer("/detail/error").and_then(Value::as_str))
        .or_else(|| value.get("detail").and_then(Value::as_str))
        .map(|text| truncate_text(&html::strip_html(text), 280));
    let mut message = match detail {
        Some(detail) => format!("{label} returned an error: {detail}."),
        None => format!("{label} returned an error without a message."),
    };
    if let Some(key) = key {
        message = crate::vault::redact_secret(&message, key);
    }
    message
}

fn parse_json(label: &str, reply: &http::HttpReply, key: Option<&str>) -> Result<Value, String> {
    serde_json::from_str(&reply.text()).map_err(|_| {
        transport_error(
            label,
            HttpError::Transport(format!(
                "{label} returned invalid JSON (HTTP {}).",
                reply.status
            )),
            key,
        )
    })
}

fn host_or_url(url: &str) -> String {
    http::url_host(url).unwrap_or_else(|| url.to_owned())
}

fn push_unique(results: &mut Vec<SearchResult>, seen: &mut HashSet<String>, item: SearchResult) {
    if seen.insert(item.url.clone()) {
        results.push(item);
    }
}

// ---------------------------------------------------------------------------
// DuckDuckGo (no key)
// ---------------------------------------------------------------------------

fn is_ddg_anomaly(html_text: &str) -> bool {
    html_text.contains("anomaly.js")
        || html_text.contains("anomaly-modal")
        || html_text.contains("Unfortunately, bots use DuckDuckGo too")
        || html_text.contains("If this error persists")
}

fn looks_like_no_results(html_text: &str) -> bool {
    let lower = html_text.to_ascii_lowercase();
    lower.contains("no-results")
        || lower.contains("no results.")
        || lower.contains("no results found")
        || lower.contains("class=\"no-results\"")
}

fn ddg_unwrap_url(href: &str) -> Option<String> {
    let href = href.trim();
    if href.is_empty() {
        return None;
    }
    let normalized = if href.starts_with("//") {
        format!("https:{href}")
    } else {
        href.to_owned()
    };
    let parsed = Url::parse(&normalized).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str().unwrap_or("");
    let is_duckduckgo = host.eq_ignore_ascii_case("duckduckgo.com")
        || host.to_ascii_lowercase().ends_with(".duckduckgo.com");
    if is_duckduckgo {
        if parsed.path().starts_with("/l/") {
            for (key, value) in parsed.query_pairs() {
                if key == "uddg" {
                    let target = Url::parse(value.trim()).ok()?;
                    if matches!(target.scheme(), "http" | "https") {
                        return Some(target.to_string());
                    }
                    return None;
                }
            }
        }
        // Internal navigation, ads (`y.js`) and settings links.
        return None;
    }
    Some(parsed.to_string())
}

fn attr_value(
    attrs: &std::cell::RefCell<Vec<html5ever::Attribute>>,
    wanted: &str,
) -> Option<String> {
    attrs.borrow().iter().find_map(|attr| {
        let local: &str = attr.name.local.as_ref();
        if local.eq_ignore_ascii_case(wanted) {
            Some(attr.value.to_string())
        } else {
            None
        }
    })
}

fn element_classes(attrs: &std::cell::RefCell<Vec<html5ever::Attribute>>) -> Vec<String> {
    attr_value(attrs, "class")
        .map(|class| class.split_whitespace().map(str::to_owned).collect())
        .unwrap_or_default()
}

fn node_text(node: &Handle) -> String {
    match &node.data {
        NodeData::Text { contents } => contents.borrow().to_string(),
        NodeData::Element { name, .. } => {
            let tag = name.local.as_ref();
            if matches!(tag, "script" | "style" | "noscript" | "template") {
                return String::new();
            }
            let mut out = String::new();
            for child in node.children.borrow().iter() {
                out.push_str(&node_text(child));
            }
            out
        }
        _ => String::new(),
    }
}

#[derive(Default)]
struct DdgItem {
    title: String,
    url: String,
    snippet: Option<String>,
}

fn walk_ddg(node: &Handle, mut skip: bool, lite: bool, items: &mut Vec<DdgItem>) {
    if let NodeData::Element { attrs, .. } = &node.data {
        let classes = element_classes(attrs);
        let is_ad = classes
            .iter()
            .any(|class| class == "result--ad" || class == "result-sponsored" || class == "ad");
        if is_ad {
            skip = true;
        }
        if !skip {
            let link_class = if lite { "result-link" } else { "result__a" };
            let snippet_class = if lite {
                "result-snippet"
            } else {
                "result__snippet"
            };
            let is_link = classes.iter().any(|class| class == link_class);
            let is_snippet = classes.iter().any(|class| class == snippet_class);
            if is_link {
                if let Some(url) = attr_value(attrs, "href").and_then(|href| ddg_unwrap_url(&href))
                {
                    let title = sanitize_title(&node_text(node));
                    if !title.is_empty() {
                        items.push(DdgItem {
                            title,
                            url,
                            snippet: None,
                        });
                    }
                }
            } else if is_snippet {
                if let Some(last) = items.last_mut() {
                    if last.snippet.is_none() {
                        let snippet = sanitize_snippet(&node_text(node));
                        if !snippet.is_empty() {
                            last.snippet = Some(snippet);
                        }
                    }
                }
            }
        }
    }
    for child in node.children.borrow().iter() {
        walk_ddg(child, skip, lite, items);
    }
}

fn parse_ddg(html_text: &str, lite: bool) -> Vec<SearchResult> {
    let dom = parse_document(RcDom::default(), ParseOpts::default()).one(html_text);
    let mut items = Vec::new();
    walk_ddg(&dom.document, false, lite, &mut items);
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    for item in items {
        push_unique(
            &mut results,
            &mut seen,
            SearchResult {
                source: http::url_host(&item.url),
                title: item.title,
                url: item.url,
                snippet: item.snippet,
                date: None,
            },
        );
    }
    results
}

fn ddg_request_headers() -> Vec<(&'static str, String)> {
    vec![
        ("User-Agent", BROWSER_USER_AGENT.to_string()),
        (
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8".to_string(),
        ),
        ("Accept-Language", "en-US,en;q=0.9".to_string()),
        (
            "Content-Type",
            "application/x-www-form-urlencoded".to_string(),
        ),
        ("Referer", "https://duckduckgo.com/".to_string()),
    ]
}

fn search_duckduckgo(
    http: &HttpClient,
    endpoints: &Endpoints,
    request: &SearchRequest,
) -> Result<Vec<SearchResult>, String> {
    if request.offset > 0 {
        return Err(
            "DuckDuckGo's HTML endpoint does not support result offsets reliably. Use offset 0, or choose an API search provider in Settings -> Web for pagination."
                .to_string(),
        );
    }
    let form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", &request.query)
        .append_pair("kl", "wt-wt")
        .finish();
    let headers = ddg_request_headers();

    let html_reply = http
        .post(
            &endpoints.duckduckgo_html,
            &headers,
            form.as_bytes(),
            MAX_API_BYTES,
        )
        .map_err(|error| transport_error("DuckDuckGo", error, None))?;
    if html_reply.status == 429 {
        return Err(api_error("DuckDuckGo", 429, &html_reply.text(), None));
    }
    let html_text = String::from_utf8_lossy(&html_reply.body).into_owned();
    let html_challenged =
        html_reply.status == 202 || html_reply.status == 403 || is_ddg_anomaly(&html_text);
    if html_reply.is_success() && !html_challenged {
        let mut html_results = parse_ddg(&html_text, false);
        if !html_results.is_empty() {
            html_results.truncate(request.limit);
            return Ok(html_results);
        }
        if looks_like_no_results(&html_text) {
            return Ok(Vec::new());
        }
    } else if !matches!(html_reply.status, 200 | 202 | 403) {
        return Err(api_error("DuckDuckGo", html_reply.status, &html_text, None));
    }

    // Fallback: DuckDuckGo Lite. Same provider, same keyless endpoint
    // family; used when the HTML page is challenged or changes layout.
    let lite_reply = http
        .post(
            &endpoints.duckduckgo_lite,
            &headers,
            form.as_bytes(),
            MAX_API_BYTES,
        )
        .map_err(|error| transport_error("DuckDuckGo Lite", error, None))?;
    let lite_text = String::from_utf8_lossy(&lite_reply.body).into_owned();
    if lite_reply.status == 202
        || lite_reply.status == 403
        || is_ddg_anomaly(&lite_text)
        || lite_reply.status == 429
    {
        return Err(api_error(
            "DuckDuckGo",
            if lite_reply.status == 200 {
                202
            } else {
                lite_reply.status
            },
            &lite_text,
            None,
        ));
    }
    if !lite_reply.is_success() {
        return Err(api_error("DuckDuckGo", lite_reply.status, &lite_text, None));
    }
    let mut lite_results = parse_ddg(&lite_text, true);
    if lite_results.is_empty() && !looks_like_no_results(&lite_text) {
        return Err(
            "DuckDuckGo returned a page without parseable results (the layout may have changed, or DuckDuckGo rate-limited the request). Wait a moment and retry, or choose an API search provider in Settings -> Web."
                .to_string(),
        );
    }
    lite_results.truncate(request.limit);
    Ok(lite_results)
}

// ---------------------------------------------------------------------------
// API search providers
// ---------------------------------------------------------------------------

fn search_brave(
    http: &HttpClient,
    endpoints: &Endpoints,
    request: &SearchRequest,
    key: Option<&str>,
) -> Result<(Vec<SearchResult>, Option<usize>), String> {
    let limit = request.limit.clamp(1, 20);
    let page = request.offset / limit;
    let skip = request.offset % limit;
    if page > 9 {
        return Err(
            "Brave Search supports up to 10 pages (count x page index 0-9). Use a smaller offset."
                .to_string(),
        );
    }
    let count = (limit + skip).min(20);
    let mut params = url::form_urlencoded::Serializer::new(String::new());
    params.append_pair("q", &request.query);
    params.append_pair("count", &count.to_string());
    params.append_pair("offset", &page.to_string());
    if let Some(freshness) = request.freshness {
        params.append_pair("freshness", freshness.brave_code());
    }
    let url = format!(
        "{}/res/v1/web/search?{}",
        endpoints.brave.trim_end_matches('/'),
        params.finish()
    );
    let headers = vec![
        ("Accept", "application/json".to_string()),
        ("X-Subscription-Token", key.unwrap_or_default().to_string()),
    ];
    let reply = http
        .get(&url, &headers, MAX_API_BYTES)
        .map_err(|error| transport_error("Brave Search", error, key))?;
    if !reply.is_success() {
        return Err(api_error("Brave Search", reply.status, &reply.text(), key));
    }
    let value = parse_json("Brave Search", &reply, key)?;
    let mut results = Vec::new();
    if let Some(items) = value.pointer("/web/results").and_then(Value::as_array) {
        for item in items {
            let Some(url) = get_str(item, "url") else {
                continue;
            };
            let title = get_str(item, "title")
                .map(|title| sanitize_title(&title))
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| host_or_url(&url));
            let snippet = get_str(item, "description")
                .map(|text| sanitize_snippet(&text))
                .filter(|text| !text.is_empty());
            let date = get_str(item, "page_age").map(|date| truncate_text(&date, 40));
            results.push(SearchResult {
                source: http::url_host(&url),
                title,
                url,
                snippet,
                date,
            });
        }
    }
    let results: Vec<_> = results.into_iter().skip(skip).take(limit).collect();
    let next = (results.len() == limit).then_some(request.offset + results.len());
    Ok((results, next))
}

fn search_serper(
    http: &HttpClient,
    endpoints: &Endpoints,
    request: &SearchRequest,
    key: Option<&str>,
) -> Result<(Vec<SearchResult>, Option<usize>), String> {
    let limit = request.limit.clamp(1, 20);
    if request.offset >= 100 {
        return Err(
            "Serper returns at most 100 results per request; offset must be below 100.".to_string(),
        );
    }
    let skip = request.offset;
    let num = (limit + skip).min(100);
    let mut body = json!({
        "q": request.query,
        "num": num,
        "page": 1,
        "gl": "us",
        "hl": "en",
    });
    if let Some(freshness) = request.freshness {
        body["tbs"] = json!(freshness.serper_tbs());
    }
    let url = format!("{}/search", endpoints.serper.trim_end_matches('/'));
    let headers = vec![
        ("Content-Type", "application/json".to_string()),
        ("X-API-KEY", key.unwrap_or_default().to_string()),
    ];
    let reply = http
        .post(&url, &headers, body.to_string().as_bytes(), MAX_API_BYTES)
        .map_err(|error| transport_error("Serper", error, key))?;
    if !reply.is_success() {
        return Err(api_error("Serper", reply.status, &reply.text(), key));
    }
    let value = parse_json("Serper", &reply, key)?;
    let mut results = Vec::new();
    if let Some(items) = value.get("organic").and_then(Value::as_array) {
        for item in items {
            let Some(url) = get_str(item, "link") else {
                continue;
            };
            let title = get_str(item, "title")
                .map(|title| sanitize_title(&title))
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| host_or_url(&url));
            let snippet = get_str(item, "snippet")
                .map(|text| sanitize_snippet(&text))
                .filter(|text| !text.is_empty());
            let date = get_str(item, "date").map(|date| truncate_text(&date, 40));
            results.push(SearchResult {
                source: http::url_host(&url),
                title,
                url,
                snippet,
                date,
            });
        }
    }
    let results: Vec<_> = results.into_iter().skip(skip).take(limit).collect();
    let next = (results.len() == limit).then_some(request.offset + results.len());
    Ok((results, next))
}

fn search_tinyfish(
    http: &HttpClient,
    endpoints: &Endpoints,
    request: &SearchRequest,
    key: Option<&str>,
) -> Result<(Vec<SearchResult>, Option<usize>), String> {
    let limit = request.limit.clamp(1, 20);
    // TinyFish pages hold 10 results; the provider accepts page 0..=10.
    let page = request.offset / 10;
    let skip = request.offset % 10;
    if page > 10 {
        return Err(
            "TinyFish supports pages 0-10 (offsets up to 100). Use a smaller offset.".to_string(),
        );
    }
    let mut params = url::form_urlencoded::Serializer::new(String::new());
    params.append_pair("query", &request.query);
    params.append_pair("page", &page.to_string());
    let url = format!(
        "{}?{}",
        endpoints.tinyfish.trim_end_matches('/'),
        params.finish()
    );
    let headers = vec![
        ("Accept", "application/json".to_string()),
        ("X-API-Key", key.unwrap_or_default().to_string()),
    ];
    let reply = http
        .get(&url, &headers, MAX_API_BYTES)
        .map_err(|error| transport_error("TinyFish", error, key))?;
    if !reply.is_success() {
        return Err(api_error("TinyFish", reply.status, &reply.text(), key));
    }
    let value = parse_json("TinyFish", &reply, key)?;
    if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
        let mut message = format!(
            "TinyFish returned an error: {}.",
            error
                .get("message")
                .and_then(Value::as_str)
                .map(|text| truncate_text(text, 280))
                .unwrap_or_else(|| "unknown error".to_string())
        );
        if let Some(key) = key {
            message = crate::vault::redact_secret(&message, key);
        }
        return Err(message);
    }
    let mut results = Vec::new();
    if let Some(items) = value.get("results").and_then(Value::as_array) {
        for item in items {
            let Some(url) = get_str(item, "url") else {
                continue;
            };
            let title = get_str(item, "title")
                .map(|title| sanitize_title(&title))
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| host_or_url(&url));
            let snippet = get_str(item, "snippet")
                .map(|text| sanitize_snippet(&text))
                .filter(|text| !text.is_empty());
            let date = get_str(item, "date").map(|date| truncate_text(&date, 40));
            let source = get_str(item, "site_name").or_else(|| http::url_host(&url));
            results.push(SearchResult {
                source,
                title,
                url,
                snippet,
                date,
            });
        }
    }
    let results: Vec<_> = results.into_iter().skip(skip).take(limit).collect();
    let next = (results.len() == limit).then_some(request.offset + results.len());
    Ok((results, next))
}

fn search_tavily(
    http: &HttpClient,
    endpoints: &Endpoints,
    request: &SearchRequest,
    key: Option<&str>,
) -> Result<(Vec<SearchResult>, Option<usize>), String> {
    let limit = request.limit.clamp(1, 20);
    if request.offset >= 20 {
        return Err(
            "Tavily search returns at most 20 results; offset must be below 20.".to_string(),
        );
    }
    let want = (request.offset + limit).min(20);
    let mut body = json!({
        "query": request.query,
        "max_results": want,
        "search_depth": "basic",
        "topic": "general",
        "include_raw_content": false,
        "include_answer": false,
        "include_published_date": true,
    });
    if let Some(freshness) = request.freshness {
        body["time_range"] = json!(freshness.tavily_range());
    }
    let url = format!("{}/search", endpoints.tavily.trim_end_matches('/'));
    let headers = vec![
        ("Content-Type", "application/json".to_string()),
        (
            "Authorization",
            format!("Bearer {}", key.unwrap_or_default()),
        ),
    ];
    let reply = http
        .post(&url, &headers, body.to_string().as_bytes(), MAX_API_BYTES)
        .map_err(|error| transport_error("Tavily", error, key))?;
    if !reply.is_success() {
        return Err(api_error("Tavily", reply.status, &reply.text(), key));
    }
    let value = parse_json("Tavily", &reply, key)?;
    if value.get("error").is_some_and(|error| !error.is_null()) {
        return Err(error_from_value("Tavily", &value, key));
    }
    let mut results = Vec::new();
    if let Some(items) = value.get("results").and_then(Value::as_array) {
        for item in items {
            let Some(url) = get_str(item, "url") else {
                continue;
            };
            let title = get_str(item, "title")
                .map(|title| sanitize_title(&title))
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| host_or_url(&url));
            let snippet = get_str(item, "content")
                .map(|text| sanitize_snippet(&text))
                .filter(|text| !text.is_empty());
            let date = get_str(item, "published_date").map(|date| truncate_text(&date, 40));
            results.push(SearchResult {
                source: http::url_host(&url),
                title,
                url,
                snippet,
                date,
            });
        }
    }
    let results: Vec<_> = results
        .into_iter()
        .skip(request.offset)
        .take(limit)
        .collect();
    let next = (results.len() == limit && request.offset + limit < 20)
        .then_some(request.offset + results.len());
    Ok((results, next))
}

fn search_exa(
    http: &HttpClient,
    endpoints: &Endpoints,
    request: &SearchRequest,
    key: Option<&str>,
) -> Result<(Vec<SearchResult>, Option<usize>), String> {
    let limit = request.limit.clamp(1, 20);
    if request.offset >= 100 {
        return Err(
            "Exa returns at most 100 results per request; offset must be below 100.".to_string(),
        );
    }
    let want = (request.offset + limit).min(100);
    let body = json!({
        "query": request.query,
        "type": "auto",
        "numResults": want,
        "contents": { "highlights": true },
    });
    let url = format!("{}/search", endpoints.exa.trim_end_matches('/'));
    let headers = vec![
        ("Content-Type", "application/json".to_string()),
        ("x-api-key", key.unwrap_or_default().to_string()),
    ];
    let reply = http
        .post(&url, &headers, body.to_string().as_bytes(), MAX_API_BYTES)
        .map_err(|error| transport_error("Exa", error, key))?;
    if !reply.is_success() {
        return Err(api_error("Exa", reply.status, &reply.text(), key));
    }
    let value = parse_json("Exa", &reply, key)?;
    if value.get("results").and_then(Value::as_array).is_none() {
        return Err(error_from_value("Exa", &value, key));
    }
    let mut results = Vec::new();
    if let Some(items) = value.get("results").and_then(Value::as_array) {
        for item in items {
            let Some(url) = get_str(item, "url") else {
                continue;
            };
            let title = get_str(item, "title")
                .map(|title| sanitize_title(&title))
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| host_or_url(&url));
            let snippet = item
                .get("highlights")
                .and_then(Value::as_array)
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" … ")
                })
                .filter(|text| !text.trim().is_empty())
                .or_else(|| get_str(item, "summary"))
                .or_else(|| get_str(item, "text"))
                .map(|text| sanitize_snippet(&text))
                .filter(|text| !text.is_empty());
            let date = get_str(item, "publishedDate").map(|date| truncate_text(&date, 40));
            results.push(SearchResult {
                source: http::url_host(&url),
                title,
                url,
                snippet,
                date,
            });
        }
    }
    let results: Vec<_> = results
        .into_iter()
        .skip(request.offset)
        .take(limit)
        .collect();
    let next = (results.len() == limit && request.offset + limit < 100)
        .then_some(request.offset + results.len());
    Ok((results, next))
}

fn parse_jsonrpc_response(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            if value.get("result").is_some() || value.get("error").is_some() {
                return Some(value);
            }
        }
    }
    // Server-Sent Events: accumulate `data:` lines per event.
    let mut last = None;
    let mut buffer = String::new();
    for line in trimmed.lines().chain(std::iter::once("")) {
        let line = line.trim_end_matches('\r');
        if let Some(data) = line.strip_prefix("data:") {
            if !buffer.is_empty() {
                buffer.push('\n');
            }
            buffer.push_str(data.trim_start());
        } else if line.trim().is_empty() && !buffer.is_empty() {
            if let Ok(value) = serde_json::from_str::<Value>(&buffer) {
                let is_response = value.get("result").is_some() || value.get("error").is_some();
                if is_response {
                    last = Some(value);
                }
            }
            buffer.clear();
        }
    }
    last
}

fn mcp_result_text(result: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(content) = result.get("content").and_then(Value::as_array) {
        for item in content {
            if item.get("type").and_then(Value::as_str) == Some("text") {
                if let Some(text) = item.get("text").and_then(Value::as_str) {
                    parts.push(text.to_owned());
                }
            }
        }
    }
    parts.join("\n")
}

fn exa_mcp_call(
    http: &HttpClient,
    endpoints: &Endpoints,
    key: Option<&str>,
    tool: &str,
    arguments: Value,
) -> Result<String, String> {
    let mut headers = vec![
        ("Content-Type", "application/json".to_string()),
        ("Accept", "application/json, text/event-stream".to_string()),
    ];
    if let Some(key) = key {
        headers.push(("x-api-key", key.to_string()));
    }
    let initialize = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "native-code", "version": env!("CARGO_PKG_VERSION") },
        },
    });
    let reply = http
        .post(
            &endpoints.exa_mcp,
            &headers,
            initialize.to_string().as_bytes(),
            MAX_API_BYTES,
        )
        .map_err(|error| transport_error("Exa MCP", error, key))?;
    if !reply.is_success() {
        return Err(api_error("Exa MCP", reply.status, &reply.text(), key));
    }
    let mut call_headers = headers;
    if let Some(session) = reply.header("mcp-session-id").map(str::to_owned) {
        call_headers.push(("Mcp-Session-Id", session));
    }
    // Best-effort `notifications/initialized`: servers may answer 202/204.
    let notified = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let _ = http.post(
        &endpoints.exa_mcp,
        &call_headers,
        notified.to_string().as_bytes(),
        64 * 1024,
    );
    let call = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": { "name": tool, "arguments": arguments },
    });
    let reply = http
        .post(
            &endpoints.exa_mcp,
            &call_headers,
            call.to_string().as_bytes(),
            MAX_API_BYTES,
        )
        .map_err(|error| transport_error("Exa MCP", error, key))?;
    if !reply.is_success() {
        return Err(api_error("Exa MCP", reply.status, &reply.text(), key));
    }
    let message = parse_jsonrpc_response(&reply.text())
        .ok_or_else(|| "Exa MCP returned an unreadable response.".to_string())?;
    if let Some(error) = message.get("error").filter(|error| !error.is_null()) {
        let raw = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        let mut text = format!("Exa MCP returned an error: {}", truncate_text(raw, 280));
        if let Some(key) = key {
            text = crate::vault::redact_secret(&text, key);
        }
        return Err(text);
    }
    let Some(result) = message.get("result") else {
        return Err("Exa MCP response had no result.".to_string());
    };
    let content = mcp_result_text(result);
    let rate_limited = result
        .pointer("/_meta/ai.exa~1rateLimited")
        .and_then(Value::as_bool)
        == Some(true)
        || content.to_ascii_lowercase().contains("rate limit");
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        let detail = if content.trim().is_empty() {
            "tool call failed".to_string()
        } else {
            truncate_text(&html::collapse_inline(&content), 400)
        };
        let mut message = if rate_limited {
            format!(
                "Exa MCP free rate limit reached ({detail}). Add an Exa API key in Settings -> Vault and reference it in Settings -> Web, or choose another provider."
            )
        } else {
            format!("Exa MCP tool failed: {detail}")
        };
        if let Some(key) = key {
            message = crate::vault::redact_secret(&message, key);
        }
        return Err(message);
    }
    Ok(content)
}

fn parse_exa_mcp_search(text: &str) -> Vec<SearchResult> {
    let mut blocks: Vec<String> = Vec::new();
    let mut current = String::new();
    for line in text.lines() {
        if line.trim() == "---" {
            if !current.trim().is_empty() {
                blocks.push(std::mem::take(&mut current));
            }
        } else {
            current.push_str(line);
            current.push('\n');
        }
    }
    if !current.trim().is_empty() {
        blocks.push(current);
    }
    let mut results = Vec::new();
    for block in blocks {
        let mut title: Option<String> = None;
        let mut url: Option<String> = None;
        let mut published: Option<String> = None;
        let mut snippet_lines: Vec<&str> = Vec::new();
        let mut in_body = false;
        for line in block.lines() {
            if in_body {
                snippet_lines.push(line);
                continue;
            }
            let trimmed = line.trim_start();
            if let Some(value) = trimmed.strip_prefix("Title:") {
                title = Some(value.trim().to_owned());
            } else if let Some(value) = trimmed.strip_prefix("URL:") {
                url = Some(value.trim().to_owned());
            } else if let Some(value) = trimmed.strip_prefix("Published:") {
                let value = value.trim();
                if !value.is_empty() && !value.eq_ignore_ascii_case("n/a") {
                    published = Some(value.to_owned());
                }
            } else if trimmed.starts_with("Highlights:") || trimmed.starts_with("Text:") {
                in_body = true;
            }
        }
        let Some(url) = url.filter(|url| url.starts_with("http://") || url.starts_with("https://"))
        else {
            continue;
        };
        let title = title
            .map(|title| sanitize_title(&title))
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| host_or_url(&url));
        let snippet = sanitize_snippet(&snippet_lines.join(" "));
        results.push(SearchResult {
            source: http::url_host(&url),
            title,
            url,
            snippet: (!snippet.is_empty()).then_some(snippet),
            date: published.map(|date| truncate_text(&date, 40)),
        });
    }
    results
}

fn search_exa_mcp(
    http: &HttpClient,
    endpoints: &Endpoints,
    request: &SearchRequest,
    key: Option<&str>,
) -> Result<(Vec<SearchResult>, Option<usize>), String> {
    let limit = request.limit.clamp(1, 20);
    if request.offset >= 100 {
        return Err(
            "Exa returns at most 100 results per request; offset must be below 100.".to_string(),
        );
    }
    let want = (request.offset + limit).min(100);
    let arguments = json!({
        "query": request.query,
        "objective": format!("Find web pages that best answer: {}", request.query),
        "numResults": want,
    });
    let text = exa_mcp_call(http, endpoints, key, "web_search_exa", arguments)?;
    let mut results = parse_exa_mcp_search(&text);
    if results.is_empty() && text.to_ascii_lowercase().contains("rate limit") {
        return Err(
            "Exa MCP free rate limit reached. Add an Exa API key in Settings -> Vault and reference it in Settings -> Web, or choose another provider."
                .to_string(),
        );
    }
    if results.is_empty() && !text.trim().is_empty() {
        // Some responses may be a single block without "Highlights:".
        let fallback = parse_exa_mcp_search(&format!("Title: Exa result\n{text}"));
        results = fallback;
    }
    let results: Vec<_> = results
        .into_iter()
        .skip(request.offset)
        .take(limit)
        .collect();
    let next = (results.len() == limit && request.offset + limit < 100)
        .then_some(request.offset + results.len());
    Ok((results, next))
}

fn search_firecrawl(
    http: &HttpClient,
    endpoints: &Endpoints,
    request: &SearchRequest,
    key: Option<&str>,
) -> Result<(Vec<SearchResult>, Option<usize>), String> {
    let limit = request.limit.clamp(1, 20);
    if request.offset >= 100 {
        return Err(
            "Firecrawl returns at most 100 results per request; offset must be below 100."
                .to_string(),
        );
    }
    let want = (request.offset + limit).min(100);
    let body = json!({ "query": request.query, "limit": want });
    let url = format!("{}/v2/search", endpoints.firecrawl.trim_end_matches('/'));
    let mut headers = vec![("Content-Type", "application/json".to_string())];
    if let Some(key) = key {
        headers.push(("Authorization", format!("Bearer {key}")));
    }
    let reply = http
        .post(&url, &headers, body.to_string().as_bytes(), MAX_API_BYTES)
        .map_err(|error| transport_error("Firecrawl", error, key))?;
    if !reply.is_success() {
        return Err(api_error("Firecrawl", reply.status, &reply.text(), key));
    }
    let value = parse_json("Firecrawl", &reply, key)?;
    if value.get("success").and_then(Value::as_bool) == Some(false) {
        return Err(error_from_value("Firecrawl", &value, key));
    }
    let data = value.get("data");
    let items = data
        .and_then(|data| data.get("web"))
        .and_then(Value::as_array)
        .or_else(|| data.and_then(Value::as_array));
    let mut results = Vec::new();
    if let Some(items) = items {
        for item in items {
            let Some(url) = get_str(item, "url") else {
                continue;
            };
            let title = get_str(item, "title")
                .map(|title| sanitize_title(&title))
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| host_or_url(&url));
            let snippet = get_str(item, "description")
                .map(|text| sanitize_snippet(&text))
                .filter(|text| !text.is_empty());
            let date = get_str(item, "date")
                .or_else(|| get_str(item, "published_date"))
                .map(|date| truncate_text(&date, 40));
            results.push(SearchResult {
                source: http::url_host(&url),
                title,
                url,
                snippet,
                date,
            });
        }
    }
    let results: Vec<_> = results
        .into_iter()
        .skip(request.offset)
        .take(limit)
        .collect();
    let next = (results.len() == limit && request.offset + limit < 100)
        .then_some(request.offset + results.len());
    Ok((results, next))
}

// ---------------------------------------------------------------------------
// Page reading
// ---------------------------------------------------------------------------

fn content_type_base(content_type: &str) -> String {
    content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn charset_from_content_type(content_type: &str) -> Option<String> {
    content_type.split(';').skip(1).find_map(|part| {
        let (key, value) = part.split_once('=')?;
        if key.trim().eq_ignore_ascii_case("charset") {
            Some(value.trim().trim_matches('"').to_ascii_lowercase())
        } else {
            None
        }
    })
}

/// Windows-1252 mapping for 0x80..=0x9F; every other byte maps to the same
/// Unicode scalar as Latin-1.
const WINDOWS_1252_C1: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

fn decode_text(bytes: &[u8], content_type: &str) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let charset = charset_from_content_type(content_type);
    let legacy = charset.as_deref().is_some_and(|charset| {
        matches!(
            charset,
            "iso-8859-1" | "latin1" | "latin-1" | "windows-1252" | "cp1252"
        )
    });
    if legacy {
        return bytes
            .iter()
            .map(|byte| {
                if (0x80..=0x9F).contains(byte) {
                    WINDOWS_1252_C1[(byte - 0x80) as usize]
                } else {
                    *byte as char
                }
            })
            .collect();
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn fetch_http(http: &HttpClient, url: &str) -> Result<Fetched, String> {
    let parsed = http.validate_url(url).map_err(|error| error.message())?;
    let headers = vec![
        (
            "Accept",
            "text/html,application/xhtml+xml,text/plain;q=0.9,text/markdown;q=0.8,*/*;q=0.1"
                .to_string(),
        ),
        ("Accept-Language", "en-US,en;q=0.9".to_string()),
        ("User-Agent", BROWSER_USER_AGENT.to_string()),
    ];
    let reply = http
        .get(parsed.as_str(), &headers, MAX_FETCH_BYTES)
        .map_err(|error| match error {
            HttpError::Blocked(message) | HttpError::InvalidUrl(message) => message,
            other => format!(
                "Could not fetch {}: {}",
                http::host_of(&parsed),
                other.message()
            ),
        })?;
    if !reply.is_success() {
        return Err(match reply.status {
            401 | 403 => format!(
                "The site refused access (HTTP {}). Respect its access rules; use the integrated browser if you are signed in.",
                reply.status
            ),
            404 | 410 => format!("The page was not found (HTTP {}).", reply.status),
            429 => "The site rate-limited the request (HTTP 429). Wait and retry, or use the integrated browser.".to_string(),
            status => format!(
                "The site returned HTTP {status} for {}.",
                http::host_of(&parsed)
            ),
        });
    }
    let mime = content_type_base(&reply.content_type);
    let text = decode_text(&reply.body, &reply.content_type);
    let final_url = reply.url.to_string();
    let source_host = host_or_url(&final_url);
    let sniff_html = mime.is_empty() && {
        let start = text.trim_start();
        start.starts_with("<!doctype html") || start.starts_with("<html") || start.starts_with('<')
    };
    let mime = if mime.is_empty() {
        if sniff_html {
            "text/html".to_owned()
        } else {
            "text/plain".to_owned()
        }
    } else {
        mime
    };

    if matches!(mime.as_str(), "text/html" | "application/xhtml+xml") {
        let page = html::extract(&text, Some(&reply.url));
        if page.markdown.trim().is_empty() {
            return Err(format!(
                "The page at {final_url} has no readable text; it may require JavaScript or a login. Use the integrated browser/computer tools, or configure a rendering reader (Firecrawl, Exa or Jina Reader) in Settings -> Web."
            ));
        }
        let note = (page.word_count < 15).then(|| {
            "Little readable text was found; the page may render its content with JavaScript."
                .to_string()
        });
        return Ok(Fetched {
            provider: "http".into(),
            url: parsed.to_string(),
            final_url,
            title: page.title,
            content_type: "text/html".into(),
            markdown: cap_chars(&page.markdown, MAX_RETURNED_CHARS),
            word_count: page.word_count,
            description: (!page.description.is_empty()).then_some(page.description),
            published: (!page.published.is_empty()).then_some(page.published),
            author: (!page.author.is_empty()).then_some(page.author),
            site_name: (!page.site_name.is_empty()).then_some(page.site_name),
            note,
        });
    }
    if matches!(
        mime.as_str(),
        "text/plain" | "text/markdown" | "text/x-markdown"
    ) {
        let markdown = text.trim().to_owned();
        if markdown.is_empty() {
            return Err(format!("The page at {final_url} was empty."));
        }
        let title = title_from_markdown(&markdown, &source_host);
        return Ok(Fetched {
            provider: "http".into(),
            url: parsed.to_string(),
            final_url,
            title,
            content_type: "text/markdown".into(),
            markdown: cap_chars(&markdown, MAX_RETURNED_CHARS),
            word_count: word_count(&markdown),
            description: None,
            published: None,
            author: None,
            site_name: None,
            note: None,
        });
    }
    if mime == "application/json" || mime.ends_with("+json") {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(format!("The page at {final_url} was empty."));
        }
        let pretty = serde_json::from_str::<Value>(trimmed)
            .ok()
            .and_then(|value| serde_json::to_string_pretty(&value).ok())
            .unwrap_or_else(|| trimmed.to_owned());
        let markdown = format!("```json\n{pretty}\n```");
        return Ok(Fetched {
            provider: "http".into(),
            url: parsed.to_string(),
            final_url,
            title: source_host,
            content_type: "application/json".into(),
            markdown: cap_chars(&markdown, MAX_RETURNED_CHARS),
            word_count: word_count(trimmed),
            description: None,
            published: None,
            author: None,
            site_name: None,
            note: None,
        });
    }
    if mime == "application/xml" || mime == "text/xml" || mime.ends_with("+xml") {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(format!("The page at {final_url} was empty."));
        }
        return Ok(Fetched {
            provider: "http".into(),
            url: parsed.to_string(),
            final_url,
            title: source_host,
            content_type: "application/xml".into(),
            markdown: cap_chars(trimmed, MAX_RETURNED_CHARS),
            word_count: word_count(trimmed),
            description: None,
            published: None,
            author: None,
            site_name: None,
            note: None,
        });
    }
    Err(format!(
        "The page at {final_url} returned unsupported content type '{mime}'. The built-in reader only reads HTML and text pages; use the integrated browser or a provider such as Firecrawl, Tavily, Exa or Jina Reader in Settings -> Web for PDFs or other formats."
    ))
}

fn validate_target_for_provider(url: &str) -> Result<String, String> {
    let parsed =
        http::validate_url(url, http::NetworkPolicy::Public).map_err(|error| error.message())?;
    Ok(parsed.to_string())
}

fn trim_markdown_cap(markdown: &str) -> String {
    cap_chars(markdown.trim(), MAX_RETURNED_CHARS)
}

fn fetch_firecrawl(
    http: &HttpClient,
    endpoints: &Endpoints,
    url: &str,
    key: Option<&str>,
) -> Result<Fetched, String> {
    let url = validate_target_for_provider(url)?;
    let body = json!({
        "url": url,
        "formats": ["markdown"],
        "onlyMainContent": true,
    });
    let endpoint = format!("{}/v2/scrape", endpoints.firecrawl.trim_end_matches('/'));
    let mut headers = vec![("Content-Type", "application/json".to_string())];
    if let Some(key) = key {
        headers.push(("Authorization", format!("Bearer {key}")));
    }
    let reply = http
        .post(
            &endpoint,
            &headers,
            body.to_string().as_bytes(),
            MAX_FETCH_BYTES,
        )
        .map_err(|error| transport_error("Firecrawl", error, key))?;
    if !reply.is_success() {
        return Err(api_error("Firecrawl", reply.status, &reply.text(), key));
    }
    let value = parse_json("Firecrawl", &reply, key)?;
    if value.get("success").and_then(Value::as_bool) == Some(false) {
        return Err(error_from_value("Firecrawl", &value, key));
    }
    let data = value
        .get("data")
        .ok_or_else(|| error_from_value("Firecrawl", &value, key))?;
    let markdown = get_str(data, "markdown")
        .or_else(|| get_str(data, "text"))
        .filter(|markdown| !markdown.trim().is_empty())
        .ok_or_else(|| {
            let status = data
                .pointer("/metadata/statusCode")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if status >= 400 {
                format!("Firecrawl could not read {url} (site returned HTTP {status}).")
            } else {
                format!("Firecrawl returned no readable content for {url}.")
            }
        })?;
    let metadata = data.get("metadata").cloned().unwrap_or(Value::Null);
    let final_url = get_str(&metadata, "url")
        .or_else(|| get_str(&metadata, "sourceURL"))
        .unwrap_or_else(|| url.clone());
    let title = get_str(&metadata, "title")
        .map(|title| sanitize_title(&title))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| title_from_markdown(&markdown, &host_or_url(&final_url)));
    let markdown = trim_markdown_cap(&markdown);
    Ok(Fetched {
        provider: "firecrawl".into(),
        url: url.clone(),
        final_url,
        title,
        content_type: "text/markdown".into(),
        word_count: word_count(&markdown),
        markdown,
        description: get_str(&metadata, "description"),
        published: get_str(&metadata, "publishedTime")
            .or_else(|| get_str(&metadata, "published_date")),
        author: get_str(&metadata, "author"),
        site_name: get_str(&metadata, "siteName"),
        note: None,
    })
}

fn fetch_tavily(
    http: &HttpClient,
    endpoints: &Endpoints,
    url: &str,
    key: Option<&str>,
) -> Result<Fetched, String> {
    let url = validate_target_for_provider(url)?;
    let body = json!({
        "urls": [url],
        "extract_depth": "basic",
        "format": "markdown",
        "include_published_date": true,
    });
    let endpoint = format!("{}/extract", endpoints.tavily.trim_end_matches('/'));
    let headers = vec![
        ("Content-Type", "application/json".to_string()),
        (
            "Authorization",
            format!("Bearer {}", key.unwrap_or_default()),
        ),
    ];
    let reply = http
        .post(
            &endpoint,
            &headers,
            body.to_string().as_bytes(),
            MAX_FETCH_BYTES,
        )
        .map_err(|error| transport_error("Tavily", error, key))?;
    if !reply.is_success() {
        return Err(api_error("Tavily", reply.status, &reply.text(), key));
    }
    let value = parse_json("Tavily", &reply, key)?;
    if value.get("error").is_some_and(|error| !error.is_null()) {
        return Err(error_from_value("Tavily", &value, key));
    }
    let first = value
        .get("results")
        .and_then(Value::as_array)
        .and_then(|results| results.first());
    let Some(first) = first else {
        if let Some(failed) = value
            .get("failed_results")
            .and_then(Value::as_array)
            .and_then(|failed| failed.first())
        {
            let detail = get_str(failed, "error").unwrap_or_else(|| "extraction failed".into());
            return Err(format!("Tavily could not extract {url}: {detail}."));
        }
        return Err(format!("Tavily returned no content for {url}."));
    };
    let markdown = get_str(first, "raw_content")
        .filter(|markdown| !markdown.trim().is_empty())
        .ok_or_else(|| format!("Tavily returned no readable content for {url}."))?;
    let final_url = get_str(first, "url").unwrap_or_else(|| url.clone());
    let title = title_from_markdown(&markdown, &host_or_url(&final_url));
    let markdown = trim_markdown_cap(&markdown);
    Ok(Fetched {
        provider: "tavily".into(),
        url: url.clone(),
        final_url,
        title,
        content_type: "text/markdown".into(),
        word_count: word_count(&markdown),
        markdown,
        description: None,
        published: get_str(first, "published_date"),
        author: None,
        site_name: None,
        note: None,
    })
}

fn fetch_exa(
    http: &HttpClient,
    endpoints: &Endpoints,
    url: &str,
    key: Option<&str>,
) -> Result<Fetched, String> {
    let url = validate_target_for_provider(url)?;
    let body = json!({
        "urls": [url],
        "text": { "maxCharacters": 50_000 },
    });
    let endpoint = format!("{}/contents", endpoints.exa.trim_end_matches('/'));
    let headers = vec![
        ("Content-Type", "application/json".to_string()),
        ("x-api-key", key.unwrap_or_default().to_string()),
    ];
    let reply = http
        .post(
            &endpoint,
            &headers,
            body.to_string().as_bytes(),
            MAX_FETCH_BYTES,
        )
        .map_err(|error| transport_error("Exa", error, key))?;
    if !reply.is_success() {
        return Err(api_error("Exa", reply.status, &reply.text(), key));
    }
    let value = parse_json("Exa", &reply, key)?;
    if value.get("results").and_then(Value::as_array).is_none() {
        return Err(error_from_value("Exa", &value, key));
    }
    let first = value
        .get("results")
        .and_then(Value::as_array)
        .and_then(|results| results.first());
    let Some(first) = first else {
        let status = value
            .get("statuses")
            .and_then(Value::as_array)
            .and_then(|statuses| statuses.first())
            .map(|status| {
                get_str(status, "status")
                    .or_else(|| get_str(status, "error"))
                    .unwrap_or_else(|| "unavailable".to_string())
            })
            .unwrap_or_else(|| "no content returned".to_string());
        return Err(format!("Exa could not read {url}: {status}."));
    };
    let text = get_str(first, "text")
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| format!("Exa returned no readable content for {url}."))?;
    let final_url = get_str(first, "url").unwrap_or_else(|| url.clone());
    let title = get_str(first, "title")
        .map(|title| sanitize_title(&title))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| title_from_markdown(&text, &host_or_url(&final_url)));
    let markdown = trim_markdown_cap(&text);
    Ok(Fetched {
        provider: "exa".into(),
        url: url.clone(),
        final_url,
        title,
        content_type: "text/markdown".into(),
        word_count: word_count(&markdown),
        markdown,
        description: None,
        published: get_str(first, "publishedDate"),
        author: get_str(first, "author"),
        site_name: None,
        note: None,
    })
}

fn parse_exa_mcp_fetch(text: &str, requested: &str) -> Fetched {
    let mut title: Option<String> = None;
    let mut final_url: Option<String> = None;
    let mut content_lines: Vec<&str> = Vec::new();
    let mut skipped_header = 0usize;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if skipped_header == 0 {
            if title.is_none() && trimmed.starts_with("# ") {
                title = Some(sanitize_title(trimmed.trim_start_matches("# ")));
                skipped_header = 1;
                continue;
            }
            if skipped_header == 1 && trimmed.starts_with("URL:") {
                final_url = Some(trimmed.trim_start_matches("URL:").trim().to_owned());
                skipped_header = 2;
                continue;
            }
            if skipped_header == 2 && trimmed.is_empty() {
                skipped_header = 3;
                continue;
            }
            skipped_header = 3;
        }
        content_lines.push(line);
    }
    let markdown = trim_markdown_cap(&content_lines.join("\n"));
    let final_url = final_url
        .filter(|url| url.starts_with("http://") || url.starts_with("https://"))
        .unwrap_or_else(|| requested.to_owned());
    let title = title
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| title_from_markdown(&markdown, &host_or_url(&final_url)));
    Fetched {
        provider: "exa-mcp".into(),
        url: requested.to_owned(),
        final_url,
        title,
        content_type: "text/markdown".into(),
        word_count: word_count(&markdown),
        markdown,
        description: None,
        published: None,
        author: None,
        site_name: None,
        note: None,
    }
}

fn fetch_exa_mcp(
    http: &HttpClient,
    endpoints: &Endpoints,
    url: &str,
    key: Option<&str>,
) -> Result<Fetched, String> {
    let url = validate_target_for_provider(url)?;
    let arguments = json!({ "urls": [url], "maxCharacters": 50_000 });
    let text = exa_mcp_call(http, endpoints, key, "web_fetch_exa", arguments)?;
    let fetched = parse_exa_mcp_fetch(&text, &url);
    if fetched.markdown.trim().is_empty() {
        if text.to_ascii_lowercase().contains("rate limit") {
            return Err(
                "Exa MCP free rate limit reached. Add an Exa API key in Settings -> Vault and reference it in Settings -> Web, or choose another provider."
                    .to_string(),
            );
        }
        return Err(format!("Exa MCP returned no readable content for {url}."));
    }
    Ok(fetched)
}

fn fetch_jina(
    http: &HttpClient,
    endpoints: &Endpoints,
    url: &str,
    key: Option<&str>,
) -> Result<Fetched, String> {
    let url = validate_target_for_provider(url)?;
    let endpoint = format!("{}{}", endpoints.jina, url);
    let mut headers = vec![
        ("Accept", "text/plain".to_string()),
        ("X-Return-Format", "markdown".to_string()),
    ];
    if let Some(key) = key {
        headers.push(("Authorization", format!("Bearer {key}")));
    }
    let reply = http
        .get(&endpoint, &headers, MAX_FETCH_BYTES)
        .map_err(|error| transport_error("Jina Reader", error, key))?;
    if !reply.is_success() {
        return Err(api_error("Jina Reader", reply.status, &reply.text(), key));
    }
    let text = reply.text();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(format!("Jina Reader returned no content for {url}."));
    }
    let mut title = String::new();
    let mut source_url = String::new();
    let mut published = String::new();
    let mut markdown = trimmed.to_owned();
    if let Some(position) = text.find("Markdown Content:") {
        let header_block = &text[..position];
        for line in header_block.lines() {
            let line = line.trim();
            if let Some(value) = line.strip_prefix("Title:") {
                title = sanitize_title(value);
            } else if let Some(value) = line.strip_prefix("URL Source:") {
                source_url = value.trim().to_owned();
            } else if let Some(value) = line.strip_prefix("Published Time:") {
                published = value.trim().to_owned();
            }
        }
        markdown = text[position + "Markdown Content:".len()..]
            .trim_start_matches(['\r', '\n'])
            .trim()
            .to_owned();
    }
    if markdown.is_empty() {
        return Err(format!(
            "Jina Reader returned no readable content for {url}."
        ));
    }
    let final_url = if source_url.starts_with("http://") || source_url.starts_with("https://") {
        source_url
    } else {
        url.clone()
    };
    if title.is_empty() {
        title = title_from_markdown(&markdown, &host_or_url(&final_url));
    }
    let markdown = trim_markdown_cap(&markdown);
    Ok(Fetched {
        provider: "jina".into(),
        url: url.clone(),
        final_url,
        title,
        content_type: "text/markdown".into(),
        word_count: word_count(&markdown),
        markdown,
        description: None,
        published: (!published.is_empty()).then_some(published),
        author: None,
        site_name: None,
        note: None,
    })
}
