//! Deterministic web tests: every HTTP call goes to a loopback mock server
//! (allowed by an exact-address test policy only). No real provider is
//! contacted and no key is real. One `#[ignore]` test exercises the real
//! DuckDuckGo and example.com endpoints when run explicitly.
use super::config::{Config, FetchProvider, ProviderAccess, SearchProvider};
use super::html;
use super::http::{self, HttpClient, NetworkPolicy};
use super::providers::{self, Endpoints, Freshness, SearchRequest};
use super::service::WebService;
use super::tool_spec;
use super::tools::execute_tool;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use tempfile::TempDir;
use zeroize::Zeroizing;

const SECRET: &str = "test-secret-web-key-9f3a";

// ---------------------------------------------------------------------------
// Mock HTTP server
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct MockResponse {
    status: u16,
    content_type: String,
    body: Vec<u8>,
    headers: Vec<(String, String)>,
}

impl MockResponse {
    fn json(status: u16, value: Value) -> Self {
        Self {
            status,
            content_type: "application/json".into(),
            body: serde_json::to_vec(&value).unwrap(),
            headers: Vec::new(),
        }
    }

    fn text(status: u16, content_type: &str, body: impl Into<String>) -> Self {
        Self {
            status,
            content_type: content_type.into(),
            body: body.into().into_bytes(),
            headers: Vec::new(),
        }
    }

    fn html(body: &str) -> Self {
        Self::text(200, "text/html; charset=utf-8", body)
    }

    fn sse(body: &str) -> Self {
        Self::text(200, "text/event-stream", body)
    }

    fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl Recorded {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

struct MockServer {
    address: SocketAddr,
    requests: Arc<Mutex<Vec<Recorded>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    fn start(responses: Vec<MockResponse>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let logged = requests.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let owner = stop.clone();
        let responses = Arc::new(Mutex::new(responses));
        let handle = thread::Builder::new()
            .name("nc-web-tests".into())
            .spawn(move || {
                while !owner.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            // Accepted sockets inherit the listener's non-blocking
                            // flag on Windows; I/O must block for the full request
                            // and response to be exchanged deterministically.
                            let _ = stream.set_nonblocking(false);
                            let response = {
                                let mut queue = responses.lock().unwrap();
                                if queue.is_empty() {
                                    MockResponse::json(
                                        500,
                                        json!({"error": "unexpected request in test"}),
                                    )
                                } else {
                                    queue.remove(0)
                                }
                            };
                            if let Some(recorded) = read_request(&mut stream) {
                                logged.lock().unwrap().push(recorded);
                            }
                            write_response(&mut stream, &response);
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            })
            .unwrap();
        Self {
            address,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.address);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Recorded> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut data = Vec::new();
    let mut buffer = [0u8; 8192];
    let header_end = loop {
        if let Some(at) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            break at;
        }
        if data.len() > 1024 * 1024 {
            return None;
        }
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            return None;
        }
        data.extend_from_slice(&buffer[..read]);
    };
    let head = String::from_utf8_lossy(&data[..header_end]).into_owned();
    let mut lines = head.lines();
    let request_line = lines.next()?;
    let mut words = request_line.split_whitespace();
    let method = words.next()?.to_owned();
    let path = words.next()?.to_owned();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = data[header_end + 4..].to_vec();
    while body.len() < length {
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&buffer[..read]);
    }
    body.truncate(length);
    Some(Recorded {
        method,
        path,
        headers,
        body,
    })
}

fn write_response(stream: &mut TcpStream, response: &MockResponse) {
    let reason = match response.status {
        200 => "OK",
        202 => "Accepted",
        301 | 302 | 303 | 307 | 308 => "Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        _ => "Status",
    };
    let custom_length = response
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("content-length"));
    let mut head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nConnection: close\r\n",
        response.status, response.content_type
    );
    if !custom_length {
        head.push_str(&format!("Content-Length: {}\r\n", response.body.len()));
    }
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&response.body);
    let _ = stream.flush();
}

fn http_for(server: &MockServer) -> HttpClient {
    HttpClient::new(NetworkPolicy::AllowExactForTests(server.address))
}

fn endpoints_for(server: &MockServer) -> Endpoints {
    Endpoints::for_mock(&server.url())
}

fn test_resolver(reference: &str) -> Result<Zeroizing<String>, String> {
    match reference {
        "vault:test-key" => Ok(Zeroizing::new(SECRET.to_string())),
        other => Err(format!(
            "Vault entry not found: {}. Add the API key in Settings -> Vault and reference it as vault:<entry> in Settings -> Web.",
            other.trim_start_matches("vault:")
        )),
    }
}

fn service_for(
    server: &MockServer,
    config: &Config,
    resolver: impl Fn(&str) -> Result<Zeroizing<String>, String> + Send + Sync + 'static,
) -> (TempDir, WebService) {
    let dir = tempfile::tempdir().unwrap();
    let service = WebService::with_options(
        dir.path().to_path_buf(),
        Arc::new(resolver),
        endpoints_for(server),
        NetworkPolicy::AllowExactForTests(server.address),
    )
    .unwrap();
    service.save_config(config).unwrap();
    (dir, service)
}

fn mock_service(server: &MockServer, config: &Config) -> (TempDir, WebService) {
    service_for(server, config, test_resolver)
}

fn search_request(query: &str, limit: usize) -> SearchRequest {
    SearchRequest {
        query: query.into(),
        limit,
        offset: 0,
        freshness: None,
    }
}

// ---------------------------------------------------------------------------
// Config
// ---------------------------------------------------------------------------

#[test]
fn config_defaults_round_trip_and_validation() {
    let default = Config::default();
    assert_eq!(default.search_provider, SearchProvider::DuckDuckGo);
    assert_eq!(default.fetch_provider, FetchProvider::Http);
    assert_eq!(default.search_provider.id(), "duckduckgo");
    assert_eq!(default.fetch_provider.id(), "http");
    assert!(default.validate().is_ok());
    assert!(default.available());
    assert!(default.search_configured());
    assert!(default.fetch_configured());
    assert_eq!(SearchProvider::DuckDuckGo.access(), ProviderAccess::Free);
    assert_eq!(SearchProvider::ExaMcp.access(), ProviderAccess::Optional);
    assert_eq!(SearchProvider::Brave.access(), ProviderAccess::Required);
    assert_eq!(SearchProvider::Firecrawl.access(), ProviderAccess::Optional);
    assert_eq!(FetchProvider::Http.access(), ProviderAccess::Free);
    assert_eq!(FetchProvider::Jina.access(), ProviderAccess::Optional);
    assert_eq!(FetchProvider::Tavily.access(), ProviderAccess::Required);
    assert_eq!(FetchProvider::Exa.access(), ProviderAccess::Required);

    for provider in SearchProvider::ALL {
        assert_eq!(SearchProvider::from_id(provider.id()), Some(provider));
        assert!(!provider.label().is_empty());
    }
    for provider in FetchProvider::ALL {
        assert_eq!(FetchProvider::from_id(provider.id()), Some(provider));
        assert!(!provider.label().is_empty());
    }
    assert_eq!(SearchProvider::from_id("nope"), None);

    let dir = tempfile::tempdir().unwrap();
    assert_eq!(super::load_at(dir.path()).unwrap(), Config::default());
    assert!(!dir.path().join(super::FILE_NAME).exists());
    assert!(Path::new(&super::config_path(dir.path())).ends_with(super::FILE_NAME));

    let mut config = Config {
        search_provider: SearchProvider::Brave,
        fetch_provider: FetchProvider::Firecrawl,
        ..Config::default()
    };
    config.keys.brave = "  vault:brave-key  ".into();
    config.keys.firecrawl = "vault:fc-key".into();
    assert!(!config.search_ready(SearchProvider::Brave) || !config.keys.brave.is_empty());
    super::save_at(dir.path(), &config).unwrap();
    let raw = std::fs::read_to_string(dir.path().join(super::FILE_NAME)).unwrap();
    assert!(raw.contains("\"version\": 1"));
    assert!(raw.contains("\"search_provider\": \"brave\""));
    let default_raw = serde_json::to_string(&Config::default()).unwrap();
    assert!(default_raw.contains("\"search_provider\":\"duckduckgo\""));
    assert!(default_raw.contains("\"fetch_provider\":\"http\""));
    assert!(raw.contains("vault:brave-key"));
    assert!(!raw.contains(SECRET));
    let loaded = super::load_at(dir.path()).unwrap();
    assert_eq!(loaded.search_provider, SearchProvider::Brave);
    assert_eq!(loaded.fetch_provider, FetchProvider::Firecrawl);
    assert_eq!(loaded.keys.brave, "vault:brave-key");
    assert_eq!(loaded.keys.firecrawl, "vault:fc-key");
    assert!(loaded.search_ready(SearchProvider::Brave));
    assert!(loaded.fetch_ready(FetchProvider::Firecrawl));
    assert!(!loaded.fetch_ready(FetchProvider::Tavily));
    assert!(loaded.fetch_ready(FetchProvider::Http));
    assert!(!loaded.search_ready(SearchProvider::Serper));

    // Literal secrets are rejected before reaching disk.
    let literal_dir = tempfile::tempdir().unwrap();
    let mut literal = Config::default();
    literal.keys.brave = "sk-live-secret-value".into();
    let error = literal.validate().unwrap_err();
    assert!(error.contains("Vault reference"));
    let error = super::save_at(literal_dir.path(), &literal).unwrap_err();
    assert!(error.contains("Vault reference"));
    assert!(!literal_dir.path().join(super::FILE_NAME).exists());

    // Unknown JSON fields and unsupported versions are rejected.
    let bad_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        bad_dir.path().join(super::FILE_NAME),
        r#"{"version":1,"config":{"search_provider":"duckduckgo","fetch_provider":"http","keys":{},"surprise":true}}"#,
    )
    .unwrap();
    assert!(super::load_at(bad_dir.path())
        .unwrap_err()
        .contains("Invalid"));
    std::fs::write(
        bad_dir.path().join(super::FILE_NAME),
        r#"{"version":2,"config":{"search_provider":"duckduckgo","fetch_provider":"http","keys":{}}}"#,
    )
    .unwrap();
    assert!(super::load_at(bad_dir.path())
        .unwrap_err()
        .contains("unsupported version"));
    // A literal secret already on disk is refused on load.
    std::fs::write(
        bad_dir.path().join(super::FILE_NAME),
        r#"{"version":1,"config":{"search_provider":"brave","fetch_provider":"http","keys":{"brave":"literal-secret"}}}"#,
    )
    .unwrap();
    let error = super::load_at(bad_dir.path()).unwrap_err();
    assert!(error.contains("Vault reference"));
    assert!(!error.contains("literal-secret"));
}

// ---------------------------------------------------------------------------
// HTML extraction
// ---------------------------------------------------------------------------

#[test]
fn html_extraction_strips_scripts_and_formats_markdown() {
    let html = r#"<!doctype html>
<html lang="en"><head>
<title>  Test &amp; Page  </title>
<meta name="description" content="A page about tests">
<meta name="author" content="Ada Lovelace">
<meta property="article:published_time" content="2026-01-02T03:04:05Z">
<meta property="og:site_name" content="Example Site">
<style>.x { color: red; }</style>
<script>window.evil = "alert(1)";</script>
</head><body>
<nav>Site navigation menu</nav>
<main><article>
<h1>Hello World</h1>
<p>First <strong>bold</strong> and <em>italic</em> with <a href="/docs?x=1">a link</a> and <code>code()</code>.</p>
<p>Second paragraph with an entity &amp; and an image <img src="/img.png" alt="Diagram">.</p>
<ul><li>One</li><li>Two<ul><li>Nested</li></ul></li></ul>
<ol><li>First item</li><li>Second item</li></ol>
<blockquote><p>A quoted line</p></blockquote>
<pre><code class="language-rust">fn main() {
    println!("hi");
}</code></pre>
<table><tr><th>Col A</th><th>Col B</th></tr><tr><td>1</td><td>2</td></tr></table>
<a href="javascript:alert(2)">bad link</a>
<a href="data:text/html,evil">data link</a>
</article></main>
<footer>Footer boilerplate</footer>
</body></html>"#;
    let base = url::Url::parse("https://example.com/blog/post").unwrap();
    let page = html::extract(html, Some(&base));
    assert_eq!(page.title, "Test & Page");
    assert_eq!(page.description, "A page about tests");
    assert_eq!(page.author, "Ada Lovelace");
    assert_eq!(page.published, "2026-01-02T03:04:05Z");
    assert_eq!(page.site_name, "Example Site");
    let markdown = &page.markdown;
    assert!(markdown.contains("# Hello World"), "{markdown}");
    assert!(markdown.contains("**bold**"), "{markdown}");
    assert!(markdown.contains("*italic*"), "{markdown}");
    assert!(
        markdown.contains("[a link](https://example.com/docs?x=1)"),
        "{markdown}"
    );
    assert!(markdown.contains("`code()`"), "{markdown}");
    assert!(
        markdown.contains("![Diagram](https://example.com/img.png)"),
        "{markdown}"
    );
    assert!(markdown.contains("- One"), "{markdown}");
    assert!(markdown.contains("  - Nested"), "{markdown}");
    assert!(markdown.contains("1. First item"), "{markdown}");
    assert!(markdown.contains("2. Second item"), "{markdown}");
    assert!(markdown.contains("> A quoted line"), "{markdown}");
    assert!(markdown.contains("```rust\nfn main() {"), "{markdown}");
    assert!(markdown.contains("| Col A | Col B |"), "{markdown}");
    assert!(markdown.contains("| 1 | 2 |"), "{markdown}");
    assert!(markdown.contains("bad link"), "{markdown}");
    assert!(!markdown.contains("javascript:"), "{markdown}");
    assert!(!markdown.contains("data:text"), "{markdown}");
    assert!(!markdown.contains("alert(1)"), "{markdown}");
    assert!(!markdown.contains("window.evil"), "{markdown}");
    assert!(!markdown.contains("color: red"), "{markdown}");
    assert!(!markdown.contains("Site navigation menu"), "{markdown}");
    assert!(!markdown.contains("Footer boilerplate"), "{markdown}");
    assert!(!markdown.contains("<script"), "{markdown}");
    assert!(!markdown.contains("<h1"), "{markdown}");
    assert!(!markdown.contains("<p>"), "{markdown}");
    assert!(page.word_count > 20);

    // strip_html for search snippets and titles.
    assert_eq!(
        html::strip_html("Search <b>bold</b> &amp; <em>fast</em>"),
        "Search bold & fast"
    );
    // Fallback title from the first heading when there is no <title>.
    let thin = html::extract("<body><h1>Only heading</h1><p>Short text.</p></body>", None);
    assert_eq!(thin.title, "Only heading");
    assert!(thin.markdown.contains("# Only heading"));
    // No HTML survives even for weird markup.
    let weird = html::extract(
        "<div>Before<script>bad()</script><iframe src=x>frame</iframe>After</div>",
        None,
    );
    assert!(weird.markdown.contains("Before"));
    assert!(weird.markdown.contains("After"));
    assert!(!weird.markdown.contains("bad()"));
    assert!(!weird.markdown.contains("frame"));
    assert!(!weird.markdown.contains("<div"));

    // Truncation respects char boundaries and offsets.
    let text = "αβγδεζηθ";
    assert_eq!(html::truncate(text, 0, 4), ("αβγδ".to_string(), true));
    let (piece, truncated) = html::truncate(text, 2, 100);
    assert!(truncated);
    assert_eq!(piece, "γδεζηθ");
    assert_eq!(html::truncate("short", 0, 10), ("short".to_string(), false));
    assert_eq!(
        html::markdown_to_text("# Title\n\n- Item **bold**"),
        "Title Item **bold**"
    );
}

// ---------------------------------------------------------------------------
// SSRF policy and redirects
// ---------------------------------------------------------------------------

#[test]
fn ssrf_policy_blocks_private_hosts_and_redirect_revalidation() {
    for blocked in [
        "127.0.0.1",
        "127.1.2.3",
        "0.0.0.0",
        "10.0.0.1",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.0.1",
        "169.254.169.254",
        "100.64.0.1",
        "100.127.255.255",
        "192.0.2.1",
        "198.18.0.1",
        "203.0.113.5",
        "224.0.0.1",
        "240.0.0.1",
        "255.255.255.255",
        "::1",
        "::",
        "fc00::1",
        "fd12:3456::1",
        "fe80::1",
        "ff02::1",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "2001:db8::1",
    ] {
        let ip: std::net::IpAddr = blocked.parse().unwrap();
        assert!(!http::is_public_ip(ip), "{blocked} should be blocked");
    }
    for public in [
        "93.184.216.34",
        "1.1.1.1",
        "8.8.8.8",
        "172.15.255.255",
        "172.32.0.1",
        "100.63.255.255",
        "100.128.0.1",
        "2606:2800:220:1:248:1893:25c8:1946",
        "::ffff:93.184.216.34",
    ] {
        let ip: std::net::IpAddr = public.parse().unwrap();
        assert!(http::is_public_ip(ip), "{public} should be public");
    }
    for rejected in [
        "http://127.0.0.1/",
        "http://localhost:8080/",
        "http://foo.localhost/",
        "http://[::1]/",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.0.0.5/",
        "http://192.168.1.1/",
        "http://172.16.0.1/",
        "http://100.64.0.1/",
        "file:///etc/passwd",
        "ftp://example.com/",
        "javascript:alert(1)",
        "https://user:pass@example.com/",
        "http://",
        "",
    ] {
        assert!(
            http::validate_url(rejected, NetworkPolicy::Public).is_err(),
            "{rejected} should be rejected"
        );
    }
    for allowed in [
        "https://example.com/path?q=1#fragment",
        "http://93.184.216.34/page",
        "https://[2606:2800:220:1:248:1893:25c8:1946]/",
    ] {
        assert!(
            http::validate_url(allowed, NetworkPolicy::Public).is_ok(),
            "{allowed} should be allowed"
        );
    }

    // A production client never connects to a loopback URL.
    let server = MockServer::start(vec![MockResponse::text(200, "text/plain", "nope")]);
    let strict = HttpClient::new(NetworkPolicy::Public);
    let error = strict
        .get(&format!("{}/x", server.url()), &[], 1024)
        .unwrap_err();
    assert!(error.message().contains("Blocked URL"));
    assert!(server.requests().is_empty());

    // Every redirect hop is revalidated: localhost, metadata and another
    // loopback port are all refused without contacting the target.
    let other = MockServer::start(vec![MockResponse::text(200, "text/plain", "secret")]);
    for location in [
        "http://localhost/secret".to_string(),
        "http://169.254.169.254/latest/meta-data/".to_string(),
        format!("{}/secret", other.url()),
    ] {
        let server = MockServer::start(vec![
            MockResponse::text(302, "text/plain", "").header("Location", &location),
            MockResponse::text(200, "text/plain", "should not be reached"),
        ]);
        let client = http_for(&server);
        let error = client
            .get(&format!("{}/start", server.url()), &[], 1024)
            .unwrap_err();
        assert!(
            error.message().contains("Blocked URL"),
            "expected blocked redirect for {location}, got {}",
            error.message()
        );
        assert_eq!(
            server.requests().len(),
            1,
            "redirect target must not be contacted"
        );
    }
    assert!(other.requests().is_empty());

    // Same-host redirects work and expose the final URL.
    let server = MockServer::start(vec![
        MockResponse::text(302, "text/plain", "").header("Location", "/final"),
        MockResponse::text(200, "text/plain", "done"),
    ]);
    let client = http_for(&server);
    let reply = client
        .get(&format!("{}/start", server.url()), &[], 1024)
        .unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(reply.url.path(), "/final");
    assert_eq!(reply.text(), "done");
    assert_eq!(server.requests().len(), 2);
}

// ---------------------------------------------------------------------------
// Built-in HTTP page reader
// ---------------------------------------------------------------------------

#[test]
fn builtin_http_fetch_extracts_markdown_respects_limits_and_redirects() {
    let body = r#"<html><head><title>Reader Test</title></head><body><nav>Nav</nav><main><article><h1>Main heading</h1><p>Paragraph with <b>bold</b> words and a <a href="/more">relative link</a>.</p><script>alert('x')</script></article></main></body></html>"#;
    let server = MockServer::start(vec![
        MockResponse::text(302, "text/plain", "").header("Location", "/final"),
        MockResponse::html(body),
    ]);
    let (dir, service) = mock_service(&server, &Config::default());
    let _ = dir;
    let url = format!("{}/start", server.url());
    let output = execute_tool(
        "web_fetch",
        &json!({"url": url, "max_chars": 5000}),
        &service,
    )
    .unwrap();
    let value: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(value["provider"], "http");
    assert!(value["final_url"].as_str().unwrap().ends_with("/final"));
    assert_eq!(value["title"], "Reader Test");
    assert_eq!(value["content_type"], "text/html");
    assert_eq!(value["truncated"], false);
    let markdown = value["markdown"].as_str().unwrap();
    assert!(markdown.contains("# Main heading"), "{markdown}");
    assert!(markdown.contains("**bold**"), "{markdown}");
    assert!(markdown.contains("[relative link](http://"), "{markdown}");
    assert!(!markdown.contains("alert("), "{markdown}");
    assert!(!markdown.contains("<script"), "{markdown}");
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests[0]
        .header("user-agent")
        .unwrap()
        .contains("Chrome/"));

    // Pagination: a long page is sliced by character offset.
    let long_text = "word ".repeat(400);
    let long_html = format!(
        "<html><head><title>Long</title></head><body><main><p>{long_text}</p></main></body></html>"
    );
    let server = MockServer::start(vec![MockResponse::html(&long_html)]);
    let (_dir, service) = mock_service(&server, &Config::default());
    let url = format!("{}/long", server.url());
    let first = execute_tool(
        "web_fetch",
        &json!({"url": url, "max_chars": 500}),
        &service,
    )
    .unwrap();
    let first: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(first["truncated"], true);
    assert_eq!(first["offset"], 0);
    assert_eq!(first["next_offset"], 500);
    assert_eq!(first["markdown"].as_str().unwrap().chars().count(), 500);
    let total = first["total_chars"].as_u64().unwrap();
    assert!(total > 1000);

    let server = MockServer::start(vec![
        MockResponse::html(&long_html),
        MockResponse::html(&long_html),
    ]);
    let (_dir, service) = mock_service(&server, &Config::default());
    let url = format!("{}/long", server.url());
    let second = execute_tool(
        "web_fetch",
        &json!({"url": url, "max_chars": 500, "offset": 500}),
        &service,
    )
    .unwrap();
    let second: Value = serde_json::from_str(&second).unwrap();
    assert_eq!(second["offset"], 500);
    assert_eq!(second["next_offset"], 1000);
    assert_eq!(second["markdown"].as_str().unwrap().chars().count(), 500);
    let past = execute_tool(
        "web_fetch",
        &json!({"url": url, "max_chars": 500, "offset": total}),
        &service,
    )
    .unwrap();
    let past: Value = serde_json::from_str(&past).unwrap();
    assert_eq!(past["markdown"], "");
    assert_eq!(past["truncated"], false);
    assert!(past["note"].as_str().unwrap().contains("past the end"));

    // text/plain is returned as Markdown, JSON is pretty-printed.
    let server = MockServer::start(vec![
        MockResponse::text(
            200,
            "text/plain; charset=utf-8",
            "# Heading\n\nPlain body text.",
        ),
        MockResponse::text(200, "application/json", r#"{"b":1,"a":[true,null]}"#),
    ]);
    let (_dir, service) = mock_service(&server, &Config::default());
    let plain = execute_tool(
        "web_fetch",
        &json!({"url": format!("{}/plain", server.url())}),
        &service,
    )
    .unwrap();
    let plain: Value = serde_json::from_str(&plain).unwrap();
    assert_eq!(plain["title"], "Heading");
    assert_eq!(plain["content_type"], "text/markdown");
    assert!(plain["markdown"]
        .as_str()
        .unwrap()
        .contains("Plain body text."));
    let json_page = execute_tool(
        "web_fetch",
        &json!({"url": format!("{}/json", server.url())}),
        &service,
    )
    .unwrap();
    let json_page: Value = serde_json::from_str(&json_page).unwrap();
    assert_eq!(json_page["content_type"], "application/json");
    assert!(json_page["markdown"]
        .as_str()
        .unwrap()
        .starts_with("```json"));
    assert!(json_page["markdown"].as_str().unwrap().contains("\"b\": 1"));

    // Windows-1252 decoding honours the charset in Content-Type.
    let mut latin_body = b"<html><head><title>Price</title></head><body><p>Cost: ".to_vec();
    latin_body.push(0x80);
    latin_body.extend_from_slice(b" 5</p></body></html>");
    let server = MockServer::start(vec![MockResponse {
        status: 200,
        content_type: "text/html; charset=windows-1252".into(),
        body: latin_body,
        headers: Vec::new(),
    }]);
    let (_dir, service) = mock_service(&server, &Config::default());
    let decoded = execute_tool(
        "web_fetch",
        &json!({"url": format!("{}/latin", server.url())}),
        &service,
    )
    .unwrap();
    let decoded: Value = serde_json::from_str(&decoded).unwrap();
    assert!(decoded["markdown"].as_str().unwrap().contains("Cost: € 5"));

    // Unsupported content type, site errors and oversized replies are clear.
    let server = MockServer::start(vec![
        MockResponse::text(200, "application/pdf", "%PDF-1.7"),
        MockResponse::text(404, "text/html", "<h1>Not found</h1>"),
        MockResponse::text(403, "text/html", "<h1>Forbidden</h1>"),
        MockResponse::text(200, "text/html", "<html><body></body></html>")
            .header("Content-Length", "99999999"),
    ]);
    let (_dir, service) = mock_service(&server, &Config::default());
    let pdf = execute_tool(
        "web_fetch",
        &json!({"url": format!("{}/file.pdf", server.url())}),
        &service,
    )
    .unwrap_err();
    assert!(pdf.contains("unsupported content type"), "{pdf}");
    let missing = execute_tool(
        "web_fetch",
        &json!({"url": format!("{}/missing", server.url())}),
        &service,
    )
    .unwrap_err();
    assert!(missing.contains("not found"), "{missing}");
    let forbidden = execute_tool(
        "web_fetch",
        &json!({"url": format!("{}/private", server.url())}),
        &service,
    )
    .unwrap_err();
    assert!(forbidden.contains("refused access"), "{forbidden}");
    let too_big = execute_tool(
        "web_fetch",
        &json!({"url": format!("{}/big", server.url())}),
        &service,
    )
    .unwrap_err();
    assert!(too_big.contains("exceeded"), "{too_big}");

    // Empty shell pages ask for a browser/rendering provider.
    let server = MockServer::start(vec![MockResponse::html(
        "<html><head><title>App</title></head><body><div id=\"root\"></div></body></html>",
    )]);
    let (_dir, service) = mock_service(&server, &Config::default());
    let shell = execute_tool(
        "web_fetch",
        &json!({"url": format!("{}/app", server.url())}),
        &service,
    )
    .unwrap_err();
    assert!(shell.contains("no readable text"), "{shell}");

    // Redirect loops are bounded.
    let mut responses = Vec::new();
    for _ in 0..=http::MAX_REDIRECTS {
        responses.push(MockResponse::text(302, "text/plain", "").header("Location", "/loop"));
    }
    let server = MockServer::start(responses);
    let (_dir, service) = mock_service(&server, &Config::default());
    let looped = execute_tool(
        "web_fetch",
        &json!({"url": format!("{}/loop", server.url())}),
        &service,
    )
    .unwrap_err();
    assert!(looped.contains("redirect limit"), "{looped}");
}

// ---------------------------------------------------------------------------
// DuckDuckGo
// ---------------------------------------------------------------------------

const DDG_HTML_FIXTURE: &str = r##"<html><body>
<div class="result results_links result--ad"><div class="result__body">
  <a class="result__a" href="https://duckduckgo.com/y.js?ad=1">Ad Result</a>
  <a class="result__snippet" href="#">Buy things</a>
</div></div>
<div class="result results_links results_links_deep web-result">
  <div class="result__body">
    <h2><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fdoc.rust-lang.org%2Fbook%2F&amp;rut=abc">The <b>Rust</b> Book</a></h2>
    <a class="result__snippet" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fdoc.rust-lang.org%2Fbook%2F">The official <b>Rust</b> book &amp; guide.</a>
  </div>
</div>
<div class="result results_links">
  <div class="result__body">
    <a rel="nofollow" class="result__a" href="https://www.rust-lang.org/">Rust Programming Language</a>
    <a class="result__snippet" href="https://www.rust-lang.org/">A language empowering everyone.</a>
  </div>
</div>
<div class="result"><div class="result__body">
  <a class="result__a" href="javascript:alert(1)">Bad scheme</a>
</div></div>
</body></html>"##;

fn ddg_lite_fixture() -> String {
    r#"<html><body><table>
<tr><td><a rel="nofollow" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.org%2F" class='result-link'>Lite Result</a></td></tr>
<tr><td class='result-snippet'>Lite <b>snippet</b> text.</td></tr>
</table></body></html>"#
        .to_string()
}

#[test]
fn duckduckgo_parses_html_and_lite_and_reports_challenges() {
    let server = MockServer::start(vec![MockResponse::html(DDG_HTML_FIXTURE)]);
    let http = http_for(&server);
    let endpoints = endpoints_for(&server);
    let response = providers::search(
        SearchProvider::DuckDuckGo,
        &http,
        &endpoints,
        &search_request("rust book", 5),
        None,
    )
    .unwrap();
    assert_eq!(response.provider, "duckduckgo");
    assert_eq!(response.query, "rust book");
    assert_eq!(response.count, 2);
    assert_eq!(response.results.len(), 2);
    assert_eq!(response.results[0].title, "The Rust Book");
    assert_eq!(response.results[0].url, "https://doc.rust-lang.org/book/");
    assert_eq!(
        response.results[0].snippet.as_deref(),
        Some("The official Rust book & guide.")
    );
    assert_eq!(
        response.results[0].source.as_deref(),
        Some("doc.rust-lang.org")
    );
    assert_eq!(response.results[1].url, "https://www.rust-lang.org/");
    assert!(response.next_offset.is_none());
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/html/");
    let body = requests[0].text();
    assert!(body.contains("q=rust+book"), "{body}");
    assert!(body.contains("kl=wt-wt"), "{body}");
    let ua = requests[0].header("user-agent").unwrap();
    assert!(ua.contains("Chrome/") && !ua.contains("NativeCode"), "{ua}");
    assert_eq!(
        requests[0].header("accept-language"),
        Some("en-US,en;q=0.9")
    );

    // Offset is refused for DuckDuckGo without making a request.
    let server = MockServer::start(vec![]);
    let http = http_for(&server);
    let error = providers::search(
        SearchProvider::DuckDuckGo,
        &http,
        &endpoints_for(&server),
        &SearchRequest {
            query: "rust".into(),
            limit: 5,
            offset: 10,
            freshness: None,
        },
        None,
    )
    .unwrap_err();
    assert!(error.contains("offset"), "{error}");
    assert!(server.requests().is_empty());

    // Limit trims the list.
    let server = MockServer::start(vec![MockResponse::html(DDG_HTML_FIXTURE)]);
    let http = http_for(&server);
    let response = providers::search(
        SearchProvider::DuckDuckGo,
        &http,
        &endpoints_for(&server),
        &search_request("rust", 1),
        None,
    )
    .unwrap();
    assert_eq!(response.count, 1);

    // HTML challenge falls back to the lite endpoint (same provider).
    let challenge = "<html><body><script src=\"anomaly.js\"></script><p>Unfortunately, bots use DuckDuckGo too.</p></body></html>";
    let server = MockServer::start(vec![
        MockResponse::text(202, "text/html", challenge),
        MockResponse::html(&ddg_lite_fixture()),
    ]);
    let http = http_for(&server);
    let response = providers::search(
        SearchProvider::DuckDuckGo,
        &http,
        &endpoints_for(&server),
        &search_request("example", 5),
        None,
    )
    .unwrap();
    assert_eq!(response.count, 1);
    assert_eq!(response.results[0].title, "Lite Result");
    assert_eq!(response.results[0].url, "https://example.org/");
    assert_eq!(
        response.results[0].snippet.as_deref(),
        Some("Lite snippet text.")
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].path, "/html/");
    assert_eq!(requests[1].path, "/lite/");
    assert_eq!(requests[1].method, "POST");

    // Both challenged: clear bot-challenge error and no key leak.
    let server = MockServer::start(vec![
        MockResponse::text(202, "text/html", challenge),
        MockResponse::text(202, "text/html", challenge),
    ]);
    let http = http_for(&server);
    let error = providers::search(
        SearchProvider::DuckDuckGo,
        &http,
        &endpoints_for(&server),
        &search_request("example", 5),
        None,
    )
    .unwrap_err();
    assert!(error.contains("DuckDuckGo"), "{error}");
    assert!(error.contains("HTTP 202"), "{error}");
    assert!(error.contains("another provider"), "{error}");

    // 429 rate limit maps to a readable message.
    let server = MockServer::start(vec![MockResponse::text(
        429,
        "text/html",
        "Too Many Requests",
    )]);
    let http = http_for(&server);
    let error = providers::search(
        SearchProvider::DuckDuckGo,
        &http,
        &endpoints_for(&server),
        &search_request("example", 5),
        None,
    )
    .unwrap_err();
    assert!(error.contains("rate-limited"), "{error}");

    // A normal "no results" page is an empty success, not an error.
    let server = MockServer::start(vec![MockResponse::html(
        "<html><body><div class=\"no-results\">No results.</div></body></html>",
    )]);
    let http = http_for(&server);
    let response = providers::search(
        SearchProvider::DuckDuckGo,
        &http,
        &endpoints_for(&server),
        &search_request("zzzzzz", 5),
        None,
    )
    .unwrap();
    assert_eq!(response.count, 0);
    assert!(response.results.is_empty());
    assert_eq!(server.requests().len(), 1);
}

// ---------------------------------------------------------------------------
// Brave, Serper, TinyFish
// ---------------------------------------------------------------------------

#[test]
fn brave_serper_and_tinyfish_adapters_hit_mock_http() {
    // Brave Search
    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({
            "web": { "results": [
                {
                    "title": "Rust <b>Language</b>",
                    "url": "https://www.rust-lang.org/",
                    "description": "A language empowering everyone.",
                    "page_age": "2026-01-02T00:00:00"
                },
                {
                    "title": "Cargo Book",
                    "url": "https://doc.rust-lang.org/cargo/",
                    "description": "The Cargo package manager."
                }
            ]}
        }),
    )]);
    let http = http_for(&server);
    let mut request = search_request("rust language", 2);
    request.freshness = Some(Freshness::Week);
    let response = providers::search(
        SearchProvider::Brave,
        &http,
        &endpoints_for(&server),
        &request,
        Some(SECRET),
    )
    .unwrap();
    assert_eq!(response.provider, "brave");
    assert_eq!(response.count, 2);
    assert_eq!(response.results[0].title, "Rust Language");
    assert_eq!(
        response.results[0].snippet.as_deref(),
        Some("A language empowering everyone.")
    );
    assert_eq!(
        response.results[0].date.as_deref(),
        Some("2026-01-02T00:00:00")
    );
    assert_eq!(response.results[0].source.as_deref(), Some("rust-lang.org"));
    let recorded = &server.requests()[0];
    assert_eq!(recorded.method, "GET");
    assert!(recorded.path.starts_with("/res/v1/web/search?"));
    assert!(
        recorded.path.contains("q=rust+language"),
        "{}",
        recorded.path
    );
    assert!(recorded.path.contains("count=2"));
    assert!(recorded.path.contains("offset=0"));
    assert!(recorded.path.contains("freshness=pw"));
    assert_eq!(recorded.header("x-subscription-token"), Some(SECRET));
    assert_eq!(recorded.header("accept"), Some("application/json"));

    // Brave error echoes the secret; it must be redacted.
    let server = MockServer::start(vec![MockResponse::json(
        401,
        json!({"error": {"detail": format!("invalid key {SECRET}")}}),
    )]);
    let http = http_for(&server);
    let error = providers::search(
        SearchProvider::Brave,
        &http,
        &endpoints_for(&server),
        &search_request("rust", 2),
        Some(SECRET),
    )
    .unwrap_err();
    assert!(
        error.contains("Brave Search request failed (HTTP 401)"),
        "{error}"
    );
    assert!(error.contains("Check that the API key"), "{error}");
    assert!(!error.contains(SECRET), "{error}");
    assert!(error.contains("[redacted]"), "{error}");

    // Missing key never reaches the network.
    let server = MockServer::start(vec![]);
    let http = http_for(&server);
    let error = providers::search(
        SearchProvider::Brave,
        &http,
        &endpoints_for(&server),
        &search_request("rust", 2),
        None,
    )
    .unwrap_err();
    assert!(error.contains("needs an API key"), "{error}");
    assert!(server.requests().is_empty());

    // Serper
    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({
            "organic": [
                {
                    "title": "Rust",
                    "link": "https://www.rust-lang.org/",
                    "snippet": "Fast and safe.",
                    "date": "Jan 2, 2026"
                }
            ]
        }),
    )]);
    let http = http_for(&server);
    let mut request = search_request("rust", 3);
    request.freshness = Some(Freshness::Month);
    let response = providers::search(
        SearchProvider::Serper,
        &http,
        &endpoints_for(&server),
        &request,
        Some(SECRET),
    )
    .unwrap();
    assert_eq!(response.provider, "serper");
    assert_eq!(response.count, 1);
    assert_eq!(response.results[0].url, "https://www.rust-lang.org/");
    assert_eq!(response.results[0].date.as_deref(), Some("Jan 2, 2026"));
    let recorded = &server.requests()[0];
    assert_eq!(recorded.method, "POST");
    assert_eq!(recorded.path, "/search");
    assert_eq!(recorded.header("x-api-key"), Some(SECRET));
    let body = recorded.json();
    assert_eq!(body["q"], "rust");
    assert_eq!(body["num"], 3);
    assert_eq!(body["page"], 1);
    assert_eq!(body["gl"], "us");
    assert_eq!(body["hl"], "en");
    assert_eq!(body["tbs"], "qdr:m");

    let server = MockServer::start(vec![MockResponse::json(
        403,
        json!({"message": "Unauthorized", "statusCode": 403}),
    )]);
    let http = http_for(&server);
    let error = providers::search(
        SearchProvider::Serper,
        &http,
        &endpoints_for(&server),
        &search_request("rust", 3),
        Some(SECRET),
    )
    .unwrap_err();
    assert!(
        error.contains("Serper request failed (HTTP 403)"),
        "{error}"
    );
    assert!(error.contains("Unauthorized"), "{error}");

    // Offset skips the leading results within a single request.
    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({"organic": [
            {"title": "A", "link": "https://a.example/", "snippet": "a"},
            {"title": "B", "link": "https://b.example/", "snippet": "b"},
            {"title": "C", "link": "https://c.example/", "snippet": "c"},
            {"title": "D", "link": "https://d.example/", "snippet": "d"},
            {"title": "E", "link": "https://e.example/", "snippet": "e"}
        ]}),
    )]);
    let http = http_for(&server);
    let response = providers::search(
        SearchProvider::Serper,
        &http,
        &endpoints_for(&server),
        &SearchRequest {
            query: "rust".into(),
            limit: 2,
            offset: 3,
            freshness: None,
        },
        Some(SECRET),
    )
    .unwrap();
    let body = server.requests()[0].json();
    assert_eq!(body["page"], 1);
    assert_eq!(body["num"], 5);
    assert_eq!(response.results.len(), 2);
    assert_eq!(response.results[0].title, "D");
    assert_eq!(response.results[1].title, "E");
    assert_eq!(response.next_offset, Some(5));

    // TinyFish
    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({
            "query": "rust",
            "page": 0,
            "results": [
                {
                    "title": "Rust",
                    "url": "https://www.rust-lang.org/",
                    "snippet": "Empowering everyone.",
                    "site_name": "rust-lang.org",
                    "date": "2026-01-01"
                }
            ]
        }),
    )]);
    let http = http_for(&server);
    let response = providers::search(
        SearchProvider::TinyFish,
        &http,
        &endpoints_for(&server),
        &search_request("rust", 4),
        Some(SECRET),
    )
    .unwrap();
    assert_eq!(response.provider, "tinyfish");
    assert_eq!(response.count, 1);
    assert_eq!(response.results[0].source.as_deref(), Some("rust-lang.org"));
    let recorded = &server.requests()[0];
    assert_eq!(recorded.method, "GET");
    assert!(
        recorded.path.starts_with("/?query=rust&page=0"),
        "{}",
        recorded.path
    );
    assert_eq!(recorded.header("x-api-key"), Some(SECRET));

    let server = MockServer::start(vec![MockResponse::json(
        401,
        json!({"error": {"code": "MISSING_API_KEY", "message": "X-API-Key header is required"}}),
    )]);
    let http = http_for(&server);
    let error = providers::search(
        SearchProvider::TinyFish,
        &http,
        &endpoints_for(&server),
        &search_request("rust", 4),
        Some(SECRET),
    )
    .unwrap_err();
    assert!(
        error.contains("TinyFish request failed (HTTP 401)"),
        "{error}"
    );
    assert!(error.contains("X-API-Key header is required"), "{error}");
}

// ---------------------------------------------------------------------------
// Tavily, Exa API
// ---------------------------------------------------------------------------

#[test]
fn tavily_and_exa_api_adapters_hit_mock_http() {
    // Tavily search
    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({
            "query": "rust",
            "results": [
                {
                    "title": "Result A",
                    "url": "https://a.example/",
                    "content": "Content A",
                    "published_date": "2026-01-01"
                },
                {
                    "title": "Result B",
                    "url": "https://b.example/",
                    "content": "Content B"
                }
            ]
        }),
    )]);
    let http = http_for(&server);
    let mut request = search_request("rust", 1);
    request.offset = 1;
    request.freshness = Some(Freshness::Day);
    let response = providers::search(
        SearchProvider::Tavily,
        &http,
        &endpoints_for(&server),
        &request,
        Some(SECRET),
    )
    .unwrap();
    assert_eq!(response.provider, "tavily");
    assert_eq!(response.results.len(), 1);
    assert_eq!(response.results[0].title, "Result B");
    assert_eq!(response.next_offset, Some(2));
    let recorded = &server.requests()[0];
    assert_eq!(recorded.method, "POST");
    assert_eq!(recorded.path, "/search");
    assert_eq!(
        recorded.header("authorization"),
        Some(format!("Bearer {SECRET}").as_str())
    );
    let body = recorded.json();
    assert_eq!(body["query"], "rust");
    assert_eq!(body["max_results"], 2);
    assert_eq!(body["search_depth"], "basic");
    assert_eq!(body["time_range"], "day");
    assert_eq!(body["include_published_date"], true);

    let server = MockServer::start(vec![MockResponse::json(
        401,
        json!({"detail": {"error": "Unauthorized: missing or invalid API key."}}),
    )]);
    let http = http_for(&server);
    let error = providers::search(
        SearchProvider::Tavily,
        &http,
        &endpoints_for(&server),
        &search_request("rust", 1),
        Some(SECRET),
    )
    .unwrap_err();
    assert!(
        error.contains("Tavily request failed (HTTP 401)"),
        "{error}"
    );
    assert!(error.contains("missing or invalid API key"), "{error}");

    // Exa REST search
    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({
            "results": [
                {
                    "title": "Exa Result",
                    "url": "https://exa.example/page",
                    "publishedDate": "2026-01-03",
                    "highlights": ["First highlight.", "Second highlight."]
                }
            ]
        }),
    )]);
    let http = http_for(&server);
    let response = providers::search(
        SearchProvider::Exa,
        &http,
        &endpoints_for(&server),
        &search_request("exa query", 5),
        Some(SECRET),
    )
    .unwrap();
    assert_eq!(response.provider, "exa");
    assert_eq!(response.count, 1);
    assert_eq!(response.results[0].title, "Exa Result");
    assert_eq!(
        response.results[0].snippet.as_deref(),
        Some("First highlight. … Second highlight.")
    );
    assert_eq!(response.results[0].date.as_deref(), Some("2026-01-03"));
    let recorded = &server.requests()[0];
    assert_eq!(recorded.method, "POST");
    assert_eq!(recorded.path, "/search");
    assert_eq!(recorded.header("x-api-key"), Some(SECRET));
    let body = recorded.json();
    assert_eq!(body["query"], "exa query");
    assert_eq!(body["numResults"], 5);
    assert_eq!(body["type"], "auto");
    assert_eq!(body["contents"]["highlights"], true);

    let server = MockServer::start(vec![MockResponse::json(
        402,
        json!({"error": "Insufficient credits"}),
    )]);
    let http = http_for(&server);
    let error = providers::search(
        SearchProvider::Exa,
        &http,
        &endpoints_for(&server),
        &search_request("exa query", 5),
        Some(SECRET),
    )
    .unwrap_err();
    assert!(error.contains("Exa request failed (HTTP 402)"), "{error}");
    assert!(error.contains("no remaining credits"), "{error}");
}

// ---------------------------------------------------------------------------
// Exa hosted MCP (keyless free tier + optional key)
// ---------------------------------------------------------------------------

fn exa_mcp_sse(id: u64, result: Value) -> MockResponse {
    MockResponse::sse(&format!(
        "event: message\ndata: {}\n\n",
        json!({"jsonrpc":"2.0","id":id,"result":result})
    ))
}

fn exa_mcp_init() -> MockResponse {
    exa_mcp_sse(
        1,
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "exa-search-server", "version": "3.7.0"}
        }),
    )
    .header("Mcp-Session-Id", "test-session-1")
}

fn exa_mcp_notified() -> MockResponse {
    MockResponse::text(202, "text/plain", "")
}

const EXA_MCP_SEARCH_TEXT: &str = "Title: Rust Programming Language\nURL: https://rust-lang.org/\nPublished: N/A\nAuthor: N/A\nHighlights:\nRust is fast and safe.\n\n---\n\nTitle: Cargo\nURL: https://doc.rust-lang.org/cargo/\nPublished: 2025-01-02\nAuthor: N/A\nHighlights:\nCargo builds packages.";

#[test]
fn exa_mcp_keyless_search_and_fetch_protocol() {
    let server = MockServer::start(vec![
        exa_mcp_init(),
        exa_mcp_notified(),
        exa_mcp_sse(
            2,
            json!({"content": [{"type": "text", "text": EXA_MCP_SEARCH_TEXT}], "isError": false}),
        ),
    ]);
    let http = http_for(&server);
    let response = providers::search(
        SearchProvider::ExaMcp,
        &http,
        &endpoints_for(&server),
        &search_request("rust language", 2),
        None,
    )
    .unwrap();
    assert_eq!(response.provider, "exa-mcp");
    assert_eq!(response.count, 2);
    assert_eq!(response.results[0].title, "Rust Programming Language");
    assert_eq!(response.results[0].url, "https://rust-lang.org/");
    assert_eq!(
        response.results[0].snippet.as_deref(),
        Some("Rust is fast and safe.")
    );
    assert_eq!(response.results[0].date, None);
    assert_eq!(response.results[1].date.as_deref(), Some("2025-01-02"));
    assert_eq!(
        response.results[1].snippet.as_deref(),
        Some("Cargo builds packages.")
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].path, "/mcp");
    assert!(requests[0].text().contains("\"initialize\""));
    assert_eq!(
        requests[0].header("accept"),
        Some("application/json, text/event-stream")
    );
    assert_eq!(requests[0].header("x-api-key"), None);
    assert!(requests[1].text().contains("\"notifications/initialized\""));
    assert_eq!(requests[2].header("mcp-session-id"), Some("test-session-1"));
    let call = requests[2].json();
    assert_eq!(call["method"], "tools/call");
    assert_eq!(call["params"]["name"], "web_search_exa");
    assert_eq!(call["params"]["arguments"]["query"], "rust language");
    assert_eq!(call["params"]["arguments"]["numResults"], 2);
    assert!(call["params"]["arguments"]["objective"]
        .as_str()
        .unwrap()
        .contains("rust language"));

    // With an Exa API key the same MCP endpoint receives x-api-key.
    let server = MockServer::start(vec![
        exa_mcp_init(),
        exa_mcp_notified(),
        exa_mcp_sse(
            2,
            json!({"content": [{"type": "text", "text": EXA_MCP_SEARCH_TEXT}], "isError": false}),
        ),
    ]);
    let http = http_for(&server);
    let response = providers::search(
        SearchProvider::ExaMcp,
        &http,
        &endpoints_for(&server),
        &search_request("rust language", 2),
        Some(SECRET),
    )
    .unwrap();
    assert_eq!(response.count, 2);
    for recorded in server.requests() {
        assert_eq!(recorded.header("x-api-key"), Some(SECRET));
    }

    // JSON responses (instead of SSE) are accepted too.
    let server = MockServer::start(vec![
        MockResponse::json(
            200,
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18"}}),
        ),
        exa_mcp_notified(),
        MockResponse::json(
            200,
            json!({"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":EXA_MCP_SEARCH_TEXT}]}}),
        ),
    ]);
    let http = http_for(&server);
    let response = providers::search(
        SearchProvider::ExaMcp,
        &http,
        &endpoints_for(&server),
        &search_request("rust", 2),
        None,
    )
    .unwrap();
    assert_eq!(response.count, 2);

    // Rate-limit error keeps the actionable message and never leaks a key.
    let server = MockServer::start(vec![
        exa_mcp_init(),
        exa_mcp_notified(),
        exa_mcp_sse(
            2,
            json!({
                "content": [{"type": "text", "text": "You've hit Exa's free MCP rate limit. Sign in or add an API key."}],
                "isError": true,
                "_meta": {"ai.exa/rateLimited": true}
            }),
        ),
    ]);
    let http = http_for(&server);
    let error = providers::search(
        SearchProvider::ExaMcp,
        &http,
        &endpoints_for(&server),
        &search_request("rust", 2),
        Some(SECRET),
    )
    .unwrap_err();
    assert!(error.contains("Exa MCP free rate limit reached"), "{error}");
    assert!(error.contains("Settings -> Web"), "{error}");
    assert!(!error.contains(SECRET), "{error}");

    // Fetch through Exa MCP (keyless).
    let fetched_text = "# Example Domain\nURL: https://example.com/\n\nExample Domain\n\nThis domain is for use in documentation examples.";
    let server = MockServer::start(vec![
        exa_mcp_init(),
        exa_mcp_notified(),
        exa_mcp_sse(
            2,
            json!({"content": [{"type": "text", "text": fetched_text}], "isError": false}),
        ),
    ]);
    let http = http_for(&server);
    let fetched = providers::fetch(
        FetchProvider::ExaMcp,
        &http,
        &endpoints_for(&server),
        "https://example.com/",
        None,
    )
    .unwrap();
    assert_eq!(fetched.provider, "exa-mcp");
    assert_eq!(fetched.title, "Example Domain");
    assert_eq!(fetched.final_url, "https://example.com/");
    assert!(
        fetched.markdown.contains("This domain is for use"),
        "{}",
        fetched.markdown
    );
    assert!(!fetched.markdown.starts_with("# Example Domain"));
    let call = server.requests()[2].json();
    assert_eq!(call["params"]["name"], "web_fetch_exa");
    assert_eq!(
        call["params"]["arguments"]["urls"][0],
        "https://example.com/"
    );
    assert!(
        call["params"]["arguments"]["maxCharacters"]
            .as_u64()
            .unwrap()
            > 0
    );
}

// ---------------------------------------------------------------------------
// Firecrawl, Jina, Tavily extract, Exa contents
// ---------------------------------------------------------------------------

#[test]
fn firecrawl_and_jina_adapters_work_with_and_without_keys() {
    // Firecrawl search (keyless / with key)
    let firecrawl_search = || {
        MockResponse::json(
            200,
            json!({
                "success": true,
                "data": {"web": [
                    {
                        "url": "https://firecrawl.example/page",
                        "title": "Firecrawl Result",
                        "description": "Scraped cleanly."
                    }
                ]}
            }),
        )
    };
    let server = MockServer::start(vec![firecrawl_search()]);
    let http = http_for(&server);
    let response = providers::search(
        SearchProvider::Firecrawl,
        &http,
        &endpoints_for(&server),
        &search_request("firecrawl", 5),
        None,
    )
    .unwrap();
    assert_eq!(response.provider, "firecrawl");
    assert_eq!(response.count, 1);
    assert_eq!(response.results[0].title, "Firecrawl Result");
    let recorded = &server.requests()[0];
    assert_eq!(recorded.method, "POST");
    assert_eq!(recorded.path, "/v2/search");
    assert_eq!(recorded.header("authorization"), None);
    assert_eq!(recorded.json()["query"], "firecrawl");
    assert_eq!(recorded.json()["limit"], 5);

    let server = MockServer::start(vec![firecrawl_search()]);
    let http = http_for(&server);
    providers::search(
        SearchProvider::Firecrawl,
        &http,
        &endpoints_for(&server),
        &search_request("firecrawl", 5),
        Some(SECRET),
    )
    .unwrap();
    assert_eq!(
        server.requests()[0].header("authorization"),
        Some(format!("Bearer {SECRET}").as_str())
    );

    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({"success": false, "error": format!("blocked key {SECRET}")}),
    )]);
    let http = http_for(&server);
    let error = providers::search(
        SearchProvider::Firecrawl,
        &http,
        &endpoints_for(&server),
        &search_request("firecrawl", 5),
        Some(SECRET),
    )
    .unwrap_err();
    assert!(error.contains("Firecrawl returned an error"), "{error}");
    assert!(!error.contains(SECRET), "{error}");

    // Firecrawl scrape (keyless)
    let scrape = MockResponse::json(
        200,
        json!({
            "success": true,
            "data": {
                "markdown": "# Scraped Title\n\nClean body.",
                "metadata": {
                    "title": "Scraped Page",
                    "url": "https://example.com/final",
                    "statusCode": 200,
                    "author": "Ada",
                    "publishedTime": "2026-01-01",
                    "siteName": "Example"
                }
            }
        }),
    );
    let server = MockServer::start(vec![scrape]);
    let http = http_for(&server);
    let fetched = providers::fetch(
        FetchProvider::Firecrawl,
        &http,
        &endpoints_for(&server),
        "https://example.com/page",
        None,
    )
    .unwrap();
    assert_eq!(fetched.provider, "firecrawl");
    assert_eq!(fetched.title, "Scraped Page");
    assert_eq!(fetched.final_url, "https://example.com/final");
    assert_eq!(fetched.author.as_deref(), Some("Ada"));
    assert_eq!(fetched.published.as_deref(), Some("2026-01-01"));
    assert!(fetched.markdown.contains("Clean body."));
    let recorded = &server.requests()[0];
    assert_eq!(recorded.method, "POST");
    assert_eq!(recorded.path, "/v2/scrape");
    assert_eq!(recorded.header("authorization"), None);
    assert_eq!(recorded.json()["url"], "https://example.com/page");
    assert_eq!(recorded.json()["formats"][0], "markdown");
    assert_eq!(recorded.json()["onlyMainContent"], true);

    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({"success": true, "data": {"markdown": "", "metadata": {"statusCode": 403}}}),
    )]);
    let http = http_for(&server);
    let error = providers::fetch(
        FetchProvider::Firecrawl,
        &http,
        &endpoints_for(&server),
        "https://example.com/private",
        None,
    )
    .unwrap_err();
    assert!(error.contains("HTTP 403"), "{error}");

    // Jina Reader (keyless then with key)
    let jina_body = "Title: Jina Page\nURL Source: https://example.com/jina\nPublished Time: 2026-02-03\n\nMarkdown Content:\n# Heading\n\nHello Jina.";
    let server = MockServer::start(vec![MockResponse::text(200, "text/plain", jina_body)]);
    let http = http_for(&server);
    let fetched = providers::fetch(
        FetchProvider::Jina,
        &http,
        &endpoints_for(&server),
        "https://example.com/page",
        None,
    )
    .unwrap();
    assert_eq!(fetched.provider, "jina");
    assert_eq!(fetched.title, "Jina Page");
    assert_eq!(fetched.final_url, "https://example.com/jina");
    assert_eq!(fetched.published.as_deref(), Some("2026-02-03"));
    assert_eq!(fetched.markdown, "# Heading\n\nHello Jina.");
    let recorded = &server.requests()[0];
    assert_eq!(recorded.method, "GET");
    assert_eq!(recorded.path, "/jina/https://example.com/page");
    assert_eq!(recorded.header("authorization"), None);

    let server = MockServer::start(vec![MockResponse::text(200, "text/plain", jina_body)]);
    let http = http_for(&server);
    providers::fetch(
        FetchProvider::Jina,
        &http,
        &endpoints_for(&server),
        "https://example.com/page",
        Some(SECRET),
    )
    .unwrap();
    assert_eq!(
        server.requests()[0].header("authorization"),
        Some(format!("Bearer {SECRET}").as_str())
    );

    let server = MockServer::start(vec![MockResponse::json(
        401,
        json!({"message": format!("bad token {SECRET}")}),
    )]);
    let http = http_for(&server);
    let error = providers::fetch(
        FetchProvider::Jina,
        &http,
        &endpoints_for(&server),
        "https://example.com/page",
        Some(SECRET),
    )
    .unwrap_err();
    assert!(
        error.contains("Jina Reader request failed (HTTP 401)"),
        "{error}"
    );
    assert!(!error.contains(SECRET), "{error}");
}

#[test]
fn tavily_extract_and_exa_contents_fetch_adapters_hit_mock_http() {
    // Tavily extract
    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({
            "results": [
                {
                    "url": "https://example.com/final",
                    "raw_content": "# Tavily Title\n\nExtract body.",
                    "published_date": "2026-01-01"
                }
            ],
            "failed_results": []
        }),
    )]);
    let http = http_for(&server);
    let fetched = providers::fetch(
        FetchProvider::Tavily,
        &http,
        &endpoints_for(&server),
        "https://example.com/page",
        Some(SECRET),
    )
    .unwrap();
    assert_eq!(fetched.provider, "tavily");
    assert_eq!(fetched.title, "Tavily Title");
    assert_eq!(fetched.final_url, "https://example.com/final");
    assert_eq!(fetched.published.as_deref(), Some("2026-01-01"));
    assert!(fetched.markdown.contains("Extract body."));
    let recorded = &server.requests()[0];
    assert_eq!(recorded.method, "POST");
    assert_eq!(recorded.path, "/extract");
    assert_eq!(
        recorded.header("authorization"),
        Some(format!("Bearer {SECRET}").as_str())
    );
    assert_eq!(recorded.json()["urls"][0], "https://example.com/page");
    assert_eq!(recorded.json()["format"], "markdown");

    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({"results": [], "failed_results": [{"url": "https://example.com/x", "error": "404 Not Found"}]}),
    )]);
    let http = http_for(&server);
    let error = providers::fetch(
        FetchProvider::Tavily,
        &http,
        &endpoints_for(&server),
        "https://example.com/x",
        Some(SECRET),
    )
    .unwrap_err();
    assert!(error.contains("Tavily could not extract"), "{error}");
    assert!(error.contains("404 Not Found"), "{error}");

    // Missing key for Tavily extract fails before any request.
    let server = MockServer::start(vec![]);
    let http = http_for(&server);
    let error = providers::fetch(
        FetchProvider::Tavily,
        &http,
        &endpoints_for(&server),
        "https://example.com/x",
        None,
    )
    .unwrap_err();
    assert!(error.contains("needs an API key"), "{error}");
    assert!(server.requests().is_empty());

    // Exa contents
    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({
            "results": [
                {
                    "title": "Exa Title",
                    "url": "https://example.com/exa",
                    "text": "Exa extracted body text.",
                    "publishedDate": "2026-01-02",
                    "author": "Grace"
                }
            ]
        }),
    )]);
    let http = http_for(&server);
    let fetched = providers::fetch(
        FetchProvider::Exa,
        &http,
        &endpoints_for(&server),
        "https://example.com/page",
        Some(SECRET),
    )
    .unwrap();
    assert_eq!(fetched.provider, "exa");
    assert_eq!(fetched.title, "Exa Title");
    assert_eq!(fetched.final_url, "https://example.com/exa");
    assert_eq!(fetched.author.as_deref(), Some("Grace"));
    assert_eq!(fetched.published.as_deref(), Some("2026-01-02"));
    assert!(fetched.markdown.contains("Exa extracted body text."));
    let recorded = &server.requests()[0];
    assert_eq!(recorded.method, "POST");
    assert_eq!(recorded.path, "/contents");
    assert_eq!(recorded.header("x-api-key"), Some(SECRET));
    assert_eq!(recorded.json()["urls"][0], "https://example.com/page");
    assert_eq!(recorded.json()["text"]["maxCharacters"], 50_000);

    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({"results": [], "statuses": [{"status": "error", "error": "unreachable"}]}),
    )]);
    let http = http_for(&server);
    let error = providers::fetch(
        FetchProvider::Exa,
        &http,
        &endpoints_for(&server),
        "https://example.com/page",
        Some(SECRET),
    )
    .unwrap_err();
    assert!(error.contains("Exa could not read"), "{error}");
    assert!(error.contains("error"), "{error}");
}

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------

#[test]
fn search_cache_reuses_identical_queries_and_clears_on_config_change() {
    let brave_json = json!({
        "web": { "results": [
            {"title": "One", "url": "https://one.example/", "description": "First"}
        ]}
    });
    let server = MockServer::start(vec![
        MockResponse::json(200, brave_json.clone()),
        MockResponse::json(200, brave_json.clone()),
        MockResponse::json(200, brave_json.clone()),
        MockResponse::json(200, brave_json.clone()),
        MockResponse::json(200, brave_json.clone()),
    ]);
    let mut config = Config {
        search_provider: SearchProvider::Brave,
        ..Config::default()
    };
    config.keys.brave = "vault:test-key".into();
    let (_dir, service) = mock_service(&server, &config);

    let first = execute_tool(
        "web_search",
        &json!({"query": " rust ", "limit": 2}),
        &service,
    )
    .unwrap();
    let repeated = execute_tool(
        "web_search",
        &json!({"query": "rust", "limit": 2}),
        &service,
    )
    .unwrap();
    assert_eq!(first, repeated);
    assert_eq!(server.requests().len(), 1, "identical query hits the cache");

    // Different limit, freshness or query are distinct cache keys.
    execute_tool(
        "web_search",
        &json!({"query": "rust", "limit": 3}),
        &service,
    )
    .unwrap();
    execute_tool(
        "web_search",
        &json!({"query": "rust", "limit": 3, "freshness": "day"}),
        &service,
    )
    .unwrap();
    execute_tool(
        "web_search",
        &json!({"query": "other", "limit": 3}),
        &service,
    )
    .unwrap();
    assert_eq!(server.requests().len(), 4);

    // Saving settings invalidates cached responses.
    service.save_config(&config).unwrap();
    execute_tool(
        "web_search",
        &json!({"query": "other", "limit": 3}),
        &service,
    )
    .unwrap();
    assert_eq!(server.requests().len(), 5);
}

#[test]
fn search_cache_does_not_store_errors() {
    let server = MockServer::start(vec![
        MockResponse::json(500, json!({"error": "temporary outage"})),
        MockResponse::json(
            200,
            json!({
                "web": { "results": [
                    {"title": "One", "url": "https://one.example/", "description": "First"}
                ]}
            }),
        ),
    ]);
    let mut config = Config {
        search_provider: SearchProvider::Brave,
        ..Config::default()
    };
    config.keys.brave = "vault:test-key".into();
    let (_dir, service) = mock_service(&server, &config);
    let error = execute_tool("web_search", &json!({"query": "rust"}), &service).unwrap_err();
    assert!(
        error.contains("HTTP 500") || error.contains("500"),
        "{error}"
    );
    execute_tool("web_search", &json!({"query": "rust"}), &service).unwrap();
    assert_eq!(server.requests().len(), 2, "failed searches are retried");
}

#[test]
fn tools_validate_arguments_select_providers_and_paginate() {
    // Configured provider (Brave with a Vault reference) is used by default.
    let brave_json = json!({
        "web": { "results": [
            {"title": "One", "url": "https://one.example/", "description": "First"},
            {"title": "Two", "url": "https://two.example/", "description": "Second"}
        ]}
    });
    let server = MockServer::start(vec![MockResponse::json(200, brave_json)]);
    let mut config = Config {
        search_provider: SearchProvider::Brave,
        ..Config::default()
    };
    config.keys.brave = "vault:test-key".into();
    let (_dir, service) = mock_service(&server, &config);
    let output = execute_tool(
        "web_search",
        &json!({"query": " rust ", "limit": 2}),
        &service,
    )
    .unwrap();
    let value: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(value["provider"], "brave");
    assert_eq!(value["query"], "rust");
    assert_eq!(value["count"], 2);
    assert_eq!(value["results"][0]["title"], "One");
    assert_eq!(value["results"][0]["source"], "one.example");
    assert_eq!(value["results"][1]["url"], "https://two.example/");
    assert_eq!(value["next_offset"], 2);
    assert_eq!(server.requests().len(), 1);
    assert_eq!(
        server.requests()[0].header("x-subscription-token"),
        Some(SECRET)
    );

    // Config on disk keeps only the Vault reference.
    let raw = std::fs::read_to_string(service.root().join(super::FILE_NAME)).unwrap();
    assert!(raw.contains("vault:test-key"));
    assert!(!raw.contains(SECRET));

    // Per-call override to a keyless provider works and touches only it.
    let server = MockServer::start(vec![MockResponse::html(DDG_HTML_FIXTURE)]);
    let (_dir, service) = mock_service(&server, &Config::default());
    let output = execute_tool(
        "web_search",
        &json!({"query": "rust", "limit": 1, "provider": "duckduckgo"}),
        &service,
    )
    .unwrap();
    let value: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(value["provider"], "duckduckgo");
    assert_eq!(value["count"], 1);
    assert_eq!(server.requests().len(), 1);
    assert_eq!(server.requests()[0].path, "/html/");

    // Explicit override to a provider without a key fails with guidance and
    // never contacts the network.
    let error = execute_tool(
        "web_search",
        &json!({"query": "rust", "provider": "brave"}),
        &service,
    )
    .unwrap_err();
    assert!(error.contains("Brave Search needs an API key"), "{error}");
    assert!(error.contains("Settings -> Vault"), "{error}");
    assert_eq!(server.requests().len(), 1);

    // Argument validation.
    for (arguments, needle) in [
        (json!({"query": ""}), "cannot be empty"),
        (json!({"query": "x".repeat(2001)}), "too long"),
        (json!({"query": "rust", "limit": 0}), "between 1 and 20"),
        (json!({"query": "rust", "limit": 21}), "between 1 and 20"),
        (json!({"query": "rust", "limit": 1.5}), "between 1 and 20"),
        (json!({"query": "rust", "offset": 201}), "between 0 and 200"),
        (json!({"query": "rust", "offset": -1}), "between 0 and 200"),
        (
            json!({"query": "rust", "freshness": "century"}),
            "freshness",
        ),
        (
            json!({"query": "rust", "provider": "bing"}),
            "Unknown search provider",
        ),
        (
            json!({"query": "rust", "provider": "http"}),
            "Unknown search provider",
        ),
        (json!({"query": "rust", "extra": true}), "does not accept"),
        (json!({"limit": 2}), "requires \"query\""),
        (json!([1]), "JSON object"),
    ] {
        let error = execute_tool("web_search", &arguments, &service).unwrap_err();
        assert!(error.contains(needle), "{arguments} -> {error}");
    }
    assert_eq!(server.requests().len(), 1);

    // Provider error echoes the secret; the tool result must redact it.
    let server = MockServer::start(vec![MockResponse::json(
        401,
        json!({"error": {"detail": format!("bad key {SECRET}")}}),
    )]);
    let mut config = Config {
        search_provider: SearchProvider::Brave,
        ..Config::default()
    };
    config.keys.brave = "vault:test-key".into();
    let (_dir, service) = mock_service(&server, &config);
    let error = execute_tool("web_search", &json!({"query": "rust"}), &service).unwrap_err();
    assert!(
        error.contains("Brave Search request failed (HTTP 401)"),
        "{error}"
    );
    assert!(!error.contains(SECRET), "{error}");
    assert!(error.contains("[redacted]"), "{error}");

    // Missing Vault entry is reported before any network call.
    let server = MockServer::start(vec![]);
    let mut config = Config {
        search_provider: SearchProvider::Serper,
        ..Config::default()
    };
    config.keys.serper = "vault:missing-entry".into();
    let (_dir, service) = mock_service(&server, &config);
    let error = execute_tool("web_search", &json!({"query": "rust"}), &service).unwrap_err();
    assert!(error.contains("Serper API key is unavailable"), "{error}");
    assert!(error.contains("Vault entry not found"), "{error}");
    assert!(error.contains("Settings -> Web / Vault"), "{error}");
    assert!(server.requests().is_empty());

    // web_fetch validation and pagination.
    let server = MockServer::start(vec![
        MockResponse::html(
            "<html><head><title>Page</title></head><body><main><p>abcdefghij klmnopqrst uvwxyz</p></main></body></html>",
        ),
        MockResponse::html(
            "<html><head><title>Page</title></head><body><main><p>abcdefghij klmnopqrst uvwxyz</p></main></body></html>",
        ),
        MockResponse::html(
            "<html><head><title>Page</title></head><body><main><p>abcdefghij klmnopqrst uvwxyz</p></main></body></html>",
        ),
    ]);
    let (_dir, service) = mock_service(&server, &Config::default());
    for (arguments, needle) in [
        (
            json!({"url": "ftp://example.com/"}),
            "Only http:// and https://",
        ),
        (json!({"url": "http://127.0.0.1/"}), "Blocked URL"),
        (
            json!({"url": "http://169.254.169.254/latest/meta-data/"}),
            "Blocked URL",
        ),
        (
            json!({"url": "https://user:pass@example.com/"}),
            "credentials",
        ),
        (json!({"url": "not a url"}), "valid absolute"),
        (
            json!({"url": "https://example.com/", "max_chars": 10}),
            "between 500 and 50000",
        ),
        (
            json!({"url": "https://example.com/", "max_chars": 50001}),
            "between 500 and 50000",
        ),
        (
            json!({"url": "https://example.com/", "offset": -1}),
            "between 0 and 1000000",
        ),
        (
            json!({"url": "https://example.com/", "provider": "bing"}),
            "Unknown fetch provider",
        ),
        (
            json!({"url": "https://example.com/", "provider": "duckduckgo"}),
            "Unknown fetch provider",
        ),
        (
            json!({"url": "https://example.com/", "extra": 1}),
            "does not accept",
        ),
        (json!({}), "requires \"url\""),
    ] {
        let error = execute_tool("web_fetch", &arguments, &service).unwrap_err();
        assert!(error.contains(needle), "{arguments} -> {error}");
    }
    assert!(server.requests().is_empty());
    let url = format!("{}/page", server.url());
    let first = execute_tool(
        "web_fetch",
        &json!({"url": url, "max_chars": 500}),
        &service,
    )
    .unwrap();
    let first: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(first["provider"], "http");
    assert_eq!(first["title"], "Page");
    assert!(first["total_chars"].as_u64().unwrap() < 500);
    assert_eq!(first["truncated"], false);
    assert_eq!(first["offset"], 0);
    assert_eq!(first["max_chars"], 500);

    // Default fetch provider from config (Firecrawl, keyless) is used when
    // the call omits `provider`; the override can still pick http.
    let server = MockServer::start(vec![
        MockResponse::json(
            200,
            json!({
                "success": true,
                "data": {"markdown": "# FC\n\nFirecrawl body.", "metadata": {"title": "FC", "url": "https://example.com/fc", "statusCode": 200}}
            }),
        ),
        MockResponse::html(
            "<html><head><title>HTTP Page</title></head><body><p>HTTP body text.</p></body></html>",
        ),
    ]);
    let config = Config {
        fetch_provider: FetchProvider::Firecrawl,
        ..Config::default()
    };
    let (_dir, service) = mock_service(&server, &config);
    let firecrawl = execute_tool(
        "web_fetch",
        &json!({"url": "https://example.com/fc"}),
        &service,
    )
    .unwrap();
    let firecrawl: Value = serde_json::from_str(&firecrawl).unwrap();
    assert_eq!(firecrawl["provider"], "firecrawl");
    assert_eq!(firecrawl["markdown"], "# FC\n\nFirecrawl body.");
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v2/scrape");
    assert_eq!(requests[0].header("authorization"), None);
    let http_page = execute_tool(
        "web_fetch",
        &json!({"url": format!("{}/direct", server.url()), "provider": "http"}),
        &service,
    )
    .unwrap();
    let http_page: Value = serde_json::from_str(&http_page).unwrap();
    assert_eq!(http_page["provider"], "http");
    assert_eq!(http_page["title"], "HTTP Page");
    assert_eq!(server.requests().len(), 2);
    assert_eq!(server.requests()[1].path, "/direct");

    // web_docs and unknown tools.
    let docs = execute_tool("web_docs", &json!({}), &service).unwrap();
    assert!(docs.contains("web_search"));
    assert!(docs.contains("web_fetch"));
    assert!(docs.contains("Settings -> Web"));
    assert!(execute_tool("web_docs", &json!({"x": 1}), &service)
        .unwrap_err()
        .contains("does not accept"));
    assert!(execute_tool("web_scrape", &json!({}), &service)
        .unwrap_err()
        .contains("Unknown web tool"));
}

#[test]
fn service_test_probes_vault_resolution_and_corrupt_config() {
    // Test search probe uses the configured key and provider endpoints.
    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({"web": {"results": [{"title": "Native Code", "url": "https://example.com/", "description": "ok"}]}}),
    )]);
    let mut config = Config::default();
    config.keys.brave = "vault:test-key".into();
    let (_dir, service) = mock_service(&server, &config);
    let report = service.test_search(SearchProvider::Brave);
    assert!(report.ok, "{}", report.message);
    assert!(
        report.message.contains("Brave Search responded"),
        "{}",
        report.message
    );
    assert!(report.message.contains("1 result"), "{}", report.message);
    assert_eq!(
        server.requests()[0].header("x-subscription-token"),
        Some(SECRET)
    );

    // Failing probe reports the provider error without secrets.
    let server = MockServer::start(vec![MockResponse::json(
        401,
        json!({"error": {"detail": format!("invalid {SECRET}")}}),
    )]);
    let mut config = Config::default();
    config.keys.brave = "vault:test-key".into();
    let (_dir, service) = mock_service(&server, &config);
    let report = service.test_search(SearchProvider::Brave);
    assert!(!report.ok);
    assert!(!report.message.contains(SECRET), "{}", report.message);
    assert!(report.message.contains("[redacted]"), "{}", report.message);

    // Fetch probe through a provider endpoint (Firecrawl keyless).
    let server = MockServer::start(vec![MockResponse::json(
        200,
        json!({
            "success": true,
            "data": {"markdown": "# Example Domain\n\nTesting.", "metadata": {"title": "Example Domain", "url": "https://example.org/", "statusCode": 200}}
        }),
    )]);
    let (_dir, service) = mock_service(&server, &Config::default());
    let report = service.test_fetch(FetchProvider::Firecrawl);
    assert!(report.ok, "{}", report.message);
    assert!(
        report
            .message
            .contains("Firecrawl read https://example.org/"),
        "{}",
        report.message
    );
    assert!(
        report.message.contains("Example Domain"),
        "{}",
        report.message
    );

    // Vault reference validation errors.
    assert!(super::resolve_vault_key("literal-secret")
        .unwrap_err()
        .contains("Vault references"));
    assert!(super::resolve_vault_key("vault:").is_err());

    // Corrupt settings disable the service and surface a settings error.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(super::FILE_NAME), "{not json").unwrap();
    let service = WebService::start(dir.path().to_path_buf()).unwrap();
    assert!(service.config().is_err());
    assert!(!service.available());
    let error = execute_tool("web_search", &json!({"query": "rust"}), &service).unwrap_err();
    assert!(error.contains("Web settings error"), "{error}");
}

#[test]
fn tool_specs_match_provider_ids_and_are_compact() {
    let definitions = super::tool_definitions();
    assert_eq!(definitions.len(), super::TOOL_NAMES.len());
    let by_name: HashMap<&str, &Value> = definitions
        .iter()
        .map(|definition| (definition["name"].as_str().unwrap(), definition))
        .collect();
    for name in super::TOOL_NAMES {
        let definition = by_name.get(name).expect("tool definition");
        assert_eq!(definition["inputSchema"]["type"], "object");
        assert_eq!(definition["inputSchema"]["additionalProperties"], false);
        assert_eq!(definition["annotations"]["readOnlyHint"], true);
        assert_eq!(definition["annotations"]["destructiveHint"], false);
        assert!(!definition["description"].as_str().unwrap().is_empty());
    }
    assert_eq!(by_name["web_docs"]["annotations"]["openWorldHint"], false);
    assert_eq!(by_name["web_search"]["annotations"]["openWorldHint"], true);
    assert_eq!(by_name["web_fetch"]["annotations"]["openWorldHint"], true);
    let search_enum: Vec<&str> = by_name["web_search"]["inputSchema"]["properties"]["provider"]
        ["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    let mut expected: Vec<&str> = SearchProvider::ALL.iter().map(|p| p.id()).collect();
    assert_eq!(search_enum, expected);
    expected = FetchProvider::ALL.iter().map(|p| p.id()).collect();
    let fetch_enum: Vec<&str> = by_name["web_fetch"]["inputSchema"]["properties"]["provider"]
        ["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert_eq!(fetch_enum, expected);
    assert_eq!(
        by_name["web_search"]["inputSchema"]["required"],
        json!(["query"])
    );
    assert_eq!(
        by_name["web_fetch"]["inputSchema"]["required"],
        json!(["url"])
    );
    assert_eq!(
        by_name["web_search"]["inputSchema"]["properties"]["limit"]["maximum"],
        20
    );
    assert_eq!(
        by_name["web_fetch"]["inputSchema"]["properties"]["max_chars"]["minimum"],
        500
    );
    assert_eq!(
        by_name["web_fetch"]["inputSchema"]["properties"]["max_chars"]["maximum"],
        50000
    );
    let guide = tool_spec::documentation_text();
    for needle in [
        "web_search",
        "web_fetch",
        "DuckDuckGo",
        "Settings -> Web",
        "untrusted",
        "browser",
    ] {
        assert!(guide.contains(needle), "missing {needle}");
    }
}

#[test]
fn bridge_and_cli_route_web_tools_through_execute_tool() {
    let server = MockServer::start(vec![
        MockResponse::html(DDG_HTML_FIXTURE),
        MockResponse::html(DDG_HTML_FIXTURE),
    ]);
    let (_dir, service) = mock_service(&server, &Config::default());
    let service = Arc::new(service);
    let bridge = crate::web_bridge::Server::start_with(
        42,
        Arc::new(move |tool, arguments| execute_tool(tool, arguments, &service)),
    )
    .unwrap();
    let environment = bridge.environment(Path::new("/test/native-code"));
    assert_eq!(environment.len(), 4);
    assert!(!environment.keys().any(|key| key.contains("API_KEY")));

    // Capability/MCP-style call reaches the real tool executor and provider.
    let text = crate::web_bridge::call_with_environment(
        "web_search",
        json!({"query": "rust book", "limit": 2}),
        &environment,
    )
    .unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["provider"], "duckduckgo");
    assert_eq!(value["count"], 2);
    assert_eq!(server.requests()[0].path, "/html/");

    // CLI flags route through the same capability.
    let cli = crate::web_bridge::client_with_environment(
        &[
            "search".into(),
            "--query".into(),
            "rust book".into(),
            "--limit".into(),
            "2".into(),
        ],
        &environment,
    )
    .unwrap();
    assert_eq!(cli["tool"], "web_search");
    let value: Value = serde_json::from_str(cli["text"].as_str().unwrap()).unwrap();
    assert_eq!(value["count"], 2);
    assert_eq!(
        server.requests().len(),
        1,
        "the identical CLI query reuses the MCP call's cached response"
    );

    // Tool errors come back through the capability without leaking keys.
    let error = crate::web_bridge::call_with_environment(
        "web_fetch",
        json!({"url": "http://127.0.0.1/"}),
        &environment,
    )
    .unwrap_err();
    assert!(error.contains("Blocked URL"), "{error}");
    let error =
        crate::web_bridge::call_with_environment("web_bogus", json!({}), &environment).unwrap_err();
    assert!(error.contains("Unknown web tool"), "{error}");
    // Docs work without any capability environment.
    let docs =
        crate::web_bridge::call_with_environment("web_docs", json!({}), &HashMap::new()).unwrap();
    assert!(docs.contains("web_search"));
}

/// Real network check, ignored by default: runs the production service
/// (strict SSRF policy, official endpoints) from an isolated temp data dir,
/// with DuckDuckGo + the built-in HTTP reader and no keys.
#[test]
#[ignore = "hits DuckDuckGo and example.org over the real network"]
fn real_duckduckgo_search_and_public_fetch() {
    let dir = tempfile::tempdir().unwrap();
    let service = WebService::start(dir.path().to_path_buf()).unwrap();
    assert!(service.available());
    let output = execute_tool(
        "web_search",
        &json!({"query": "rust programming language", "limit": 3}),
        &service,
    )
    .unwrap();
    let value: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(value["provider"], "duckduckgo");
    assert!(value["count"].as_u64().unwrap() >= 1, "{value}");
    let fetch = execute_tool(
        "web_fetch",
        &json!({"url": "https://example.org/", "max_chars": 2000}),
        &service,
    )
    .unwrap();
    let page: Value = serde_json::from_str(&fetch).unwrap();
    assert_eq!(page["provider"], "http");
    assert_eq!(page["title"], "Example Domain");
    assert!(page["markdown"]
        .as_str()
        .unwrap()
        .contains("documentation examples"));
    // SSRF policy is active on the real client too.
    let blocked =
        execute_tool("web_fetch", &json!({"url": "http://127.0.0.1/"}), &service).unwrap_err();
    assert!(blocked.contains("Blocked URL"));
}
