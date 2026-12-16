//! URL, ref and redaction helpers shared by the browser surface and model tools.
use regex::Regex;
use std::sync::LazyLock;
use url::Url;

pub const SEARCH_TEMPLATE: &str = "https://duckduckgo.com/?q=";

/// Turns what a person types in the address bar into a URL. Bare hosts become
/// https (http for loopback), local paths become `file://`, and everything
/// else becomes a DuckDuckGo search.
pub fn normalize_address(input: &str) -> Result<String, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Enter a web address or a search.".into());
    }
    if input.len() > 8192 {
        return Err("The address is too long.".into());
    }
    if input == "about:blank" {
        return Ok("about:blank".into());
    }
    // A Windows drive path (C:\...) is a local file.
    if input.as_bytes().get(1) == Some(&b':')
        && input.len() > 2
        && matches!(input.as_bytes()[2], b'\\' | b'/')
    {
        return file_url_from_path(input);
    }
    if let Some((scheme, _)) = input.split_once("://") {
        let lower = scheme.to_ascii_lowercase();
        if matches!(lower.as_str(), "http" | "https" | "file") {
            let url = Url::parse(input).map_err(|e| format!("Invalid address: {e}"))?;
            if lower == "file" {
                return Ok(file_url_from_input(input).unwrap_or_else(|| url.to_string()));
            }
            return Ok(url.to_string());
        }
        return Err(format!(
            "The {lower}: scheme is not allowed in the integrated browser."
        ));
    }
    let lower = input.to_ascii_lowercase();
    if ["javascript:", "data:", "blob:", "vbscript:"]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return Err("That scheme is not allowed in the integrated browser.".into());
    }
    if lower.starts_with("about:") {
        return Err("Only about:blank is supported.".into());
    }
    if looks_like_host(input) {
        let scheme = if is_loopback_input(input) {
            "http"
        } else {
            "https"
        };
        return Url::parse(&format!("{scheme}://{input}"))
            .map(|url| url.to_string())
            .map_err(|e| format!("Invalid address: {e}"));
    }
    if std::path::Path::new(input).is_file() {
        return file_url_from_path(input);
    }
    search_url(input)
}

/// Tool navigation is stricter than the address bar: the model cannot open
/// local files, javascript: URLs or inline documents. It may open web pages and
/// `about:blank`, plus loopback/LAN hosts so local fixtures are testable.
pub fn normalize_tool_url(input: &str) -> Result<String, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("url is required".into());
    }
    if input.len() > 8192 {
        return Err("url exceeds 8192 characters".into());
    }
    if input == "about:blank" {
        return Ok(input.into());
    }
    let candidate = if input.contains("://") {
        input.to_owned()
    } else if looks_like_host(input) {
        let scheme = if is_loopback_input(input) {
            "http"
        } else {
            "https"
        };
        format!("{scheme}://{input}")
    } else {
        return Err(
            "url must be an http(s) address (for example https://example.com) or localhost:port/path"
                .into(),
        );
    };
    let url = Url::parse(&candidate).map_err(|e| format!("Invalid url: {e}"))?;
    match url.scheme() {
        "http" | "https" => Ok(url.to_string()),
        "file" | "javascript" | "data" | "blob" | "chrome" | "edge" | "devtools" => Err(format!(
            "The browser tools cannot open {}: URLs. Use an http(s) page (or about:blank).",
            url.scheme()
        )),
        other => Err(format!("Unsupported URL scheme: {other}")),
    }
}

fn looks_like_host(input: &str) -> bool {
    if input.contains(char::is_whitespace) {
        return false;
    }
    let host_part = input.split('/').next().unwrap_or(input);
    if host_part.is_empty() || host_part.starts_with('.') || host_part.ends_with('.') {
        return false;
    }
    if host_part.starts_with("localhost") {
        return true;
    }
    // IPv4 (optionally with a port) or bracketed IPv6.
    if host_part.starts_with('[') && host_part.contains(']') {
        return true;
    }
    let without_port = host_part
        .rsplit_once(':')
        .filter(|(_, port)| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()))
        .map(|(host, _)| host)
        .unwrap_or(host_part);
    if without_port.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    let Some((_, tld)) = without_port.rsplit_once('.') else {
        return false;
    };
    let tld: String = tld.chars().take_while(|c| *c != ':').collect();
    tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()) && !without_port.contains("..")
}

fn is_loopback_input(input: &str) -> bool {
    let host = input.split('/').next().unwrap_or(input);
    let host = host
        .rsplit_once(':')
        .filter(|(_, port)| port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty())
        .map(|(host, _)| host)
        .unwrap_or(host);
    host.eq_ignore_ascii_case("localhost")
        || host == "127.0.0.1"
        || host == "::1"
        || host == "[::1]"
        || host.starts_with("192.168.")
        || host.starts_with("10.")
}

fn search_url(query: &str) -> Result<String, String> {
    let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    Ok(format!("{SEARCH_TEMPLATE}{encoded}"))
}

fn file_url_from_path(path: &str) -> Result<String, String> {
    let url = Url::from_file_path(path)
        .map_err(|_| "Could not convert the local path into a URL.".to_owned())?;
    Ok(url.to_string())
}

fn file_url_from_input(input: &str) -> Option<String> {
    let url = Url::parse(input).ok()?;
    let path = url.to_file_path().ok()?;
    let url = Url::from_file_path(path).ok()?;
    Some(url.to_string())
}

/// Validates a snapshot ref such as `e12`.
pub fn valid_ref(reference: &str) -> bool {
    let mut chars = reference.chars();
    match chars.next() {
        Some('e') => {
            let rest: String = chars.collect();
            !rest.is_empty() && rest.len() <= 9 && rest.chars().all(|c| c.is_ascii_digit())
        }
        _ => false,
    }
}

pub fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub fn one_line(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&collapsed, max)
}

/// Masks bearer tokens and obvious credential assignments before text from an
/// evaluated page reaches a model. It complements, not replaces, the eval
/// guard that refuses cookie/storage reads.
pub fn redact_sensitive(text: &str) -> String {
    static BEARER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(bearer\s+)[A-Za-z0-9._~+/=-]{12,}").unwrap());
    static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)((?:password|passwd|secret|api[_-]?key|access[_-]?token|refresh[_-]?token)\s*[=:]\s*["']?)([^"'\s,&;<>]{4,})"#).unwrap()
    });
    let bearer = &*BEARER;
    let assignment = &*ASSIGNMENT;
    let once = bearer.replace_all(text, "${1}[redacted]");
    assignment.replace_all(&once, "${1}[redacted]").into_owned()
}

/// Returns a model-facing error when an eval expression tries to read
/// credential stores. This is an accidental-leak guard for agent-authored
/// JavaScript, not a sandbox against a hostile page.
pub fn eval_guard(expression: &str) -> Result<(), String> {
    static BLOCKED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(document\s*\.\s*cookie|localstorage|sessionstorage|indexeddb|navigator\s*\.\s*credentials|passwordmanager|caches\s*\.\s*open|cachestorage|document\s*\.\s*forms\s*\[[^\]]*\]\s*\.\s*(?:password|passwd))").unwrap()
    });
    let blocked = &*BLOCKED;
    if let Some(found) = blocked.find(expression) {
        return Err(format!(
            "browser_eval refused to access credential material ({}). Use page-visible text or ask the user instead.",
            found.as_str()
        ));
    }
    if expression.len() > 64 * 1024 {
        return Err("expression exceeds 64 KiB".into());
    }
    Ok(())
}

pub fn parse_key_modifiers(modifiers: &[String]) -> Result<(u8, bool), String> {
    let mut bits = 0u8;
    let mut any = false;
    for modifier in modifiers {
        match modifier.to_ascii_lowercase().as_str() {
            "alt" => bits |= 1,
            "ctrl" | "control" => bits |= 2,
            "meta" | "cmd" | "command" => bits |= 4,
            "shift" => bits |= 8,
            other => return Err(format!("Unknown modifier: {other}")),
        }
        any = true;
    }
    Ok((bits, any))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_bar_searches_bare_words_and_normalizes_hosts() {
        assert_eq!(
            normalize_address("example.com/docs").unwrap(),
            "https://example.com/docs"
        );
        assert_eq!(
            normalize_address("localhost:8080/x").unwrap(),
            "http://localhost:8080/x"
        );
        assert_eq!(
            normalize_address("rust browser").unwrap(),
            "https://duckduckgo.com/?q=rust+browser"
        );
        assert!(normalize_address("javascript:alert(1)").is_err());
        assert!(normalize_address("").is_err());
        assert_eq!(normalize_address("about:blank").unwrap(), "about:blank");
    }

    #[test]
    fn tool_urls_reject_local_files_and_inline_documents() {
        assert_eq!(
            normalize_tool_url("example.com").unwrap(),
            "https://example.com/"
        );
        assert_eq!(
            normalize_tool_url("http://127.0.0.1:8000/test").unwrap(),
            "http://127.0.0.1:8000/test"
        );
        assert_eq!(normalize_tool_url("about:blank").unwrap(), "about:blank");
        assert!(normalize_tool_url("file:///etc/passwd").is_err());
        assert!(normalize_tool_url("javascript:alert(1)").is_err());
        assert!(normalize_tool_url("data:text/html,<h1>x</h1>").is_err());
        assert!(normalize_tool_url("just words").is_err());
    }

    #[test]
    fn refs_modifiers_and_redaction_are_strict() {
        assert!(valid_ref("e1"));
        assert!(valid_ref("e120"));
        assert!(!valid_ref("e"));
        assert!(!valid_ref("x1"));
        assert!(!valid_ref("e1;alert(1)"));
        let (bits, any) = parse_key_modifiers(&["ctrl".into(), "Shift".into()]).unwrap();
        assert_eq!(bits, 2 | 8);
        assert!(any);
        assert!(parse_key_modifiers(&["hyper".into()]).is_err());
        let masked =
            redact_sensitive("Authorization: Bearer abcdefghijklmnop and password=hunter2");
        assert!(!masked.contains("abcdefghijklmnop"));
        assert!(!masked.contains("hunter2"));
        assert!(eval_guard("document.title").is_ok());
        assert!(eval_guard("document.cookie").is_err());
        assert!(eval_guard("window.localStorage.getItem('x')").is_err());
    }
}
