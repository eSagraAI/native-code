//! Integration tests for every adapter against a local HTTP server that speaks
//! the documented shapes. No provider is contacted and no quota is spent.
use super::{ConnectInput, CreateOptions, ProviderId, SandboxService, SandboxState};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    path: String,
    query: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

#[derive(Clone)]
struct Route {
    method: &'static str,
    path: String,
    status: u16,
    content_type: &'static str,
    body: String,
}

struct Mock {
    address: SocketAddr,
    requests: Arc<Mutex<Vec<Recorded>>>,
    stop: Arc<AtomicBool>,
}

/// A route whose replies change on each call (a running operation that later
/// succeeds, or a paginated list).
struct Sequence {
    method: &'static str,
    path: String,
    status: u16,
    content_type: &'static str,
    bodies: Mutex<Vec<&'static str>>,
}

impl Sequence {
    fn new(method: &'static str, path: &str, bodies: &[&'static str]) -> Self {
        Self {
            method,
            path: path.into(),
            status: 200,
            content_type: "application/json",
            bodies: Mutex::new(bodies.to_vec()),
        }
    }

    fn next(&self) -> Option<(u16, &'static str, &'static str)> {
        let mut bodies = self.bodies.lock().unwrap();
        if bodies.is_empty() {
            return None;
        }
        let body = if bodies.len() > 1 {
            bodies.remove(0)
        } else {
            bodies[0]
        };
        Some((self.status, self.content_type, body))
    }
}

impl Mock {
    fn start(routes: Vec<Route>) -> Self {
        Self::start_with_sequences(routes, Vec::new())
    }

    fn start_with_sequences(routes: Vec<Route>, sequences: Vec<Sequence>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        Self::serve(listener, address, routes, sequences)
    }

    /// Binds a previously chosen address, for replies that must name the
    /// server's own URL.
    fn at(address: SocketAddr, routes: Vec<Route>) -> Self {
        let listener = TcpListener::bind(address).unwrap();
        Self::serve(listener, address, routes, Vec::new())
    }

    fn serve(
        listener: TcpListener,
        address: SocketAddr,
        routes: Vec<Route>,
        sequences: Vec<Sequence>,
    ) -> Self {
        listener.set_nonblocking(true).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let log = requests.clone();
        let owner = stop.clone();
        let routes = Arc::new(routes);
        let sequences = Arc::new(sequences);
        thread::spawn(move || {
            while !owner.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = serve(stream, &routes, &sequences, &log);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            address,
            requests,
            stop,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }

    fn request(&self, method: &str, path: &str) -> Recorded {
        self.requests()
            .into_iter()
            .find(|request| request.method == method && request.path == path)
            .unwrap_or_else(|| {
                panic!(
                    "no {method} {path} was sent; saw {:?}",
                    self.requests()
                        .into_iter()
                        .map(|request| format!("{} {}", request.method, request.path))
                        .collect::<Vec<_>>()
                )
            })
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.address);
    }
}

fn serve(
    stream: TcpStream,
    routes: &[Route],
    sequences: &[Sequence],
    log: &Arc<Mutex<Vec<Recorded>>>,
) -> Result<(), std::io::Error> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let target = parts.next().unwrap_or("/").to_owned();
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_owned(), query.to_owned()),
        None => (target, String::new()),
    };
    let mut headers = HashMap::new();
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header)?;
        if header == "\r\n" || header == "\n" || header.is_empty() {
            break;
        }
        if let Some((key, value)) = header.split_once(':') {
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim().to_owned();
            if key == "content-length" {
                length = value.parse().unwrap_or(0);
            }
            headers.insert(key, value);
        }
    }
    let mut body = vec![0u8; length];
    if length > 0 {
        reader.read_exact(&mut body)?;
    }
    log.lock().unwrap().push(Recorded {
        method: method.clone(),
        path: path.clone(),
        query: query.clone(),
        headers,
        body: body.clone(),
    });
    let sequenced = sequences
        .iter()
        .find(|sequence| sequence.method == method && sequence.path == path)
        .and_then(Sequence::next);
    let route = routes
        .iter()
        .find(|route| route.method == method && route.path == path);
    let mut stream = stream;
    let (status, content_type, body) = match (sequenced, route) {
        (Some(reply), _) => reply,
        (None, Some(route)) => (route.status, route.content_type, route.body.as_str()),
        (None, None) => (404, "application/json", r#"{"message":"no route"}"#),
    };
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

fn route(method: &'static str, path: impl Into<String>, body: impl Into<String>) -> Route {
    Route {
        method,
        path: path.into(),
        status: 200,
        content_type: "application/json",
        body: body.into(),
    }
}

fn status_route(
    method: &'static str,
    path: impl Into<String>,
    status: u16,
    body: impl Into<String>,
) -> Route {
    Route {
        method,
        path: path.into(),
        status,
        content_type: "application/json",
        body: body.into(),
    }
}

fn accepted(method: &'static str, path: impl Into<String>, body: impl Into<String>) -> Route {
    status_route(method, path, 202, body)
}

fn connect(service: &SandboxService, provider: ProviderId, base: &Mock, data: &Mock) {
    service
        .save(
            provider,
            &ConnectInput {
                api_key: "example_test_key_123456".into(),
                base_url: base.url(""),
                data_url: data.url(""),
                region: String::new(),
                template: "base".into(),
                enabled: true,
            },
        )
        .unwrap();
}

fn frame(payload: serde_json::Value) -> Vec<u8> {
    let text = payload.to_string();
    let mut body = vec![0u8];
    body.extend_from_slice(&(text.len() as u32).to_be_bytes());
    body.extend_from_slice(text.as_bytes());
    body
}

#[test]
fn boat_speaks_its_documented_api() {
    let mock = Mock::start(vec![
        route(
            "GET",
            "/api/v1/sandboxes",
            r#"{"ok":true,"type":"sandbox.list","sandboxes":[{"id":"bx_23456789","name":"Work","state":"idle","type":"small","url":"https://machine.on.boat.dev","createdAt":"2026-05-31T12:00:00Z"}]}"#,
        ),
        route(
            "POST",
            "/api/v1/sandboxes",
            r#"{"ok":true,"type":"sandbox.created","status":"provisioning","sandbox":{"id":"bx_23456789","name":"Work","state":"provisioning","type":"default"}}"#,
        ),
        route(
            "POST",
            "/api/v1/sandboxes/bx_23456789/commands",
            r#"{"ok":true,"exitCode":0,"stdout":"hello\n","stderr":"","timedOut":false,"stdoutTruncated":false,"stderrTruncated":false}"#,
        ),
        route(
            "GET",
            "/api/v1/sandboxes/bx_23456789/files",
            r#"{"success":true,"path":"/tmp/a.txt","encoding":"base64","size":6,"content":"aGVsbG8K"}"#,
        ),
        route(
            "PUT",
            "/api/v1/sandboxes/bx_23456789/files",
            r#"{"success":true,"path":"/tmp/a.txt","encoding":"base64","size":6}"#,
        ),
        route(
            "GET",
            "/api/v1/sandboxes/bx_23456789",
            r#"{"ok":true,"sandbox":{"id":"bx_23456789","name":"Work","state":"running","type":"small","url":"https://machine.on.boat.dev"}}"#,
        ),
        route(
            "POST",
            "/api/v1/sandboxes/bx_23456789/stop",
            r#"{"ok":true,"id":"bx_23456789","status":"archiving","sandbox":{"id":"bx_23456789","state":"archiving"}}"#,
        ),
        route("DELETE", "/api/v1/sandboxes/bx_23456789", r#"{"ok":true}"#),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let service = SandboxService::start(dir.path().to_path_buf()).unwrap();
    connect(&service, ProviderId::Boat, &mock, &mock);
    // The base URL is the mock, so paths start at /api/v1.
    service
        .save(
            ProviderId::Boat,
            &ConnectInput {
                api_key: "example_test_key_123456".into(),
                base_url: mock.url("/api/v1"),
                enabled: true,
                ..ConnectInput::default()
            },
        )
        .unwrap();

    let sandboxes = service.list(ProviderId::Boat).unwrap();
    assert_eq!(sandboxes.len(), 1);
    assert_eq!(sandboxes[0].state, SandboxState::Running);
    assert_eq!(
        sandboxes[0].url.as_deref(),
        Some("https://machine.on.boat.dev")
    );

    let created = service
        .create(
            ProviderId::Boat,
            &CreateOptions {
                template: None,
                name: None,
                timeout_seconds: Some(600),
                region: None,
            },
        )
        .unwrap();
    assert_eq!(created.id, "bx_23456789");
    assert_eq!(created.state, SandboxState::Creating);

    let output = service
        .exec(ProviderId::Boat, "bx_23456789", "echo hello", Some(30))
        .unwrap();
    assert_eq!(output.exit_code, Some(0));
    assert_eq!(output.stdout, "hello\n");

    assert_eq!(
        service
            .read_file(ProviderId::Boat, "bx_23456789", "/tmp/a.txt")
            .unwrap(),
        b"hello\n"
    );
    assert_eq!(
        service
            .write_file(ProviderId::Boat, "bx_23456789", "/tmp/a.txt", b"hello\n")
            .unwrap(),
        6
    );
    assert_eq!(
        service.url(ProviderId::Boat, "bx_23456789", None).unwrap(),
        "https://machine.on.boat.dev"
    );
    assert_eq!(
        service.stop(ProviderId::Boat, "bx_23456789").unwrap().state,
        SandboxState::Stopped
    );
    service.delete(ProviderId::Boat, "bx_23456789").unwrap();

    let commands = mock.request("POST", "/api/v1/sandboxes/bx_23456789/commands");
    let body: serde_json::Value = serde_json::from_slice(&commands.body).unwrap();
    assert_eq!(body["command"], "echo hello");
    assert_eq!(body["timeoutSeconds"], 30);
    assert_eq!(
        commands.headers.get("authorization").map(String::as_str),
        Some("Bearer example_test_key_123456")
    );
    let written = mock.request("PUT", "/api/v1/sandboxes/bx_23456789/files");
    let body: serde_json::Value = serde_json::from_slice(&written.body).unwrap();
    assert_eq!(body["path"], "/tmp/a.txt");
    assert_eq!(body["encoding"], "base64");
    assert_eq!(body["content"], "aGVsbG8K");
    let deleted = mock.request("DELETE", "/api/v1/sandboxes/bx_23456789");
    assert_eq!(
        deleted
            .headers
            .get("x-ascii-confirm-delete")
            .map(String::as_str),
        Some("bx_23456789")
    );
}

#[test]
fn instabox_speaks_its_documented_api() {
    const MACHINE_RUNNING: &str = r#"{"id":"mach_1","name":"Build","state":"running","createdAt":"2026-05-31T12:00:00Z","spec":{"vcpus":4,"memMiB":8192,"persistentDiskGiB":20},"template":{"id":"agent-browser","version":"1","digest":"sha256:x"}}"#;
    let mock = Mock::start_with_sequences(
        vec![
            route("GET", "/v1/machines/mach_1", MACHINE_RUNNING),
            accepted(
                "POST",
                "/v1/machines",
                r#"{"id":"op_create","machineId":"mach_1","type":"create","state":"queued","error":null}"#,
            ),
            route(
                "POST",
                "/v1/machines/mach_1/exec",
                r#"{"exitCode":0,"stdout":"ok\n","stderr":"","timedOut":false,"truncated":false}"#,
            ),
            route("GET", "/v1/machines/mach_1/files/content", "binary"),
            route(
                "PUT",
                "/v1/machines/mach_1/files",
                r#"{"path":"/tmp/a","size":5,"sha256":"abc","mode":"0644","created":true}"#,
            ),
            route(
                "GET",
                "/v1/machines/mach_1/ports",
                r#"{"enabled":true,"ports":[{"port":3000,"url":"https://mach-3000.instabox.sh","access":"public"}]}"#,
            ),
            accepted(
                "POST",
                "/v1/machines/mach_1/stop",
                r#"{"id":"op_stop","machineId":"mach_1","type":"stop","state":"queued","error":null}"#,
            ),
            accepted(
                "DELETE",
                "/v1/machines/mach_1",
                r#"{"id":"op_delete","machineId":"mach_1","type":"delete","state":"queued","error":null}"#,
            ),
        ],
        vec![
            Sequence::new(
                "GET",
                "/v1/machines",
                &[
                    r#"{"machines":[{"id":"mach_1","name":"Build","state":"running","createdAt":"2026-05-31T12:00:00Z","spec":{"vcpus":4,"memMiB":8192,"persistentDiskGiB":20},"template":{"id":"agent-browser","version":"1","digest":"sha256:x"}}],"nextCursor":"cursor-2"}"#,
                    r#"{"machines":[{"id":"mach_2","name":"Other","state":"stopped","spec":{"vcpus":2,"memMiB":4096,"persistentDiskGiB":20},"template":{"id":"ci","version":"1","digest":"sha256:y"}}],"nextCursor":null}"#,
                ],
            ),
            Sequence::new(
                "GET",
                "/v1/operations/op_create",
                &[
                    r#"{"id":"op_create","machineId":"mach_1","type":"create","state":"running","error":null}"#,
                    r#"{"id":"op_create","machineId":"mach_1","type":"create","state":"succeeded","error":null}"#,
                ],
            ),
            Sequence::new(
                "GET",
                "/v1/operations/op_stop",
                &[
                    r#"{"id":"op_stop","machineId":"mach_1","type":"stop","state":"running","error":null}"#,
                    r#"{"id":"op_stop","machineId":"mach_1","type":"stop","state":"succeeded","error":null,"machine":{"id":"mach_1","name":"Build","state":"stopped","createdAt":"2026-05-31T12:00:00Z","spec":{"vcpus":4,"memMiB":8192,"persistentDiskGiB":20},"template":{"id":"agent-browser","version":"1","digest":"sha256:x"}}}"#,
                ],
            ),
            Sequence::new(
                "GET",
                "/v1/operations/op_delete",
                &[
                    r#"{"id":"op_delete","machineId":"mach_1","type":"delete","state":"succeeded","error":null}"#,
                ],
            ),
        ],
    );
    let dir = tempfile::tempdir().unwrap();
    let service = SandboxService::start(dir.path().to_path_buf()).unwrap();
    service
        .save(
            ProviderId::Instabox,
            &ConnectInput {
                api_key: "ibk_example_123".into(),
                base_url: mock.url("/v1"),
                template: "agent-browser".into(),
                enabled: true,
                ..ConnectInput::default()
            },
        )
        .unwrap();

    let list = service.list(ProviderId::Instabox).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].size.as_deref(), Some("4 vCPU · 8 GiB"));
    assert_eq!(list[0].state, SandboxState::Running);
    assert_eq!(list[0].template.as_deref(), Some("agent-browser"));
    assert_eq!(list[1].id, "mach_2");
    assert_eq!(list[1].state, SandboxState::Stopped);
    assert_eq!(list[1].size.as_deref(), Some("2 vCPU · 4 GiB"));

    let created = service
        .create(
            ProviderId::Instabox,
            &CreateOptions {
                template: None,
                name: Some("Build".into()),
                timeout_seconds: None,
                region: None,
            },
        )
        .unwrap();
    assert_eq!(created.id, "mach_1");
    assert_eq!(created.state, SandboxState::Running);
    assert_eq!(created.name.as_deref(), Some("Build"));
    assert_eq!(created.template.as_deref(), Some("agent-browser"));
    assert_eq!(
        service.get(ProviderId::Instabox, "mach_1").unwrap().state,
        SandboxState::Running
    );
    let output = service
        .exec(ProviderId::Instabox, "mach_1", "ls", Some(30))
        .unwrap();
    assert_eq!(output.stdout, "ok\n");
    assert_eq!(output.exit_code, Some(0));
    assert_eq!(
        service
            .read_file(ProviderId::Instabox, "mach_1", "/tmp/a")
            .unwrap(),
        b"binary"
    );
    assert_eq!(
        service
            .write_file(ProviderId::Instabox, "mach_1", "/tmp/a", b"bytes")
            .unwrap(),
        5
    );
    assert_eq!(
        service
            .url(ProviderId::Instabox, "mach_1", Some(3000))
            .unwrap(),
        "https://mach-3000.instabox.sh"
    );
    assert_eq!(
        service.stop(ProviderId::Instabox, "mach_1").unwrap().state,
        SandboxState::Stopped
    );
    service.delete(ProviderId::Instabox, "mach_1").unwrap();

    let lists: Vec<_> = mock
        .requests()
        .into_iter()
        .filter(|request| request.method == "GET" && request.path == "/v1/machines")
        .collect();
    assert_eq!(lists.len(), 2);
    assert!(lists[0].query.contains("limit=100"));
    assert!(lists[1].query.contains("cursor=cursor-2"));

    let create = mock.request("POST", "/v1/machines");
    let create_body: serde_json::Value = serde_json::from_slice(&create.body).unwrap();
    assert_eq!(create_body["templateId"], "agent-browser");
    assert_eq!(create_body["name"], "Build");
    assert!(create_body.get("timeoutSeconds").is_none());
    let create_key = create
        .headers
        .get("idempotency-key")
        .cloned()
        .expect("create sends Idempotency-Key");
    assert!(!create_key.is_empty() && create_key.len() <= 200);
    assert!(create_key.bytes().all(|byte| (0x21..=0x7e).contains(&byte)));

    let exec = mock.request("POST", "/v1/machines/mach_1/exec");
    let exec_body: serde_json::Value = serde_json::from_slice(&exec.body).unwrap();
    assert_eq!(exec_body["cmd"], "ls");
    assert_eq!(exec_body["timeoutSeconds"], 30);
    assert_eq!(
        exec.headers.get("x-api-key").map(String::as_str),
        Some("ibk_example_123")
    );
    assert!(!exec.headers.contains_key("idempotency-key"));

    let write = mock.request("PUT", "/v1/machines/mach_1/files");
    assert!(write.query.contains("path=/tmp/a"));
    assert!(write.query.contains("parents=true"));
    assert_eq!(
        write.headers.get("content-type").map(String::as_str),
        Some("application/octet-stream")
    );
    assert_eq!(write.body, b"bytes");

    let stop = mock.request("POST", "/v1/machines/mach_1/stop");
    let stop_key = stop
        .headers
        .get("idempotency-key")
        .cloned()
        .expect("stop sends Idempotency-Key");
    let delete = mock.request("DELETE", "/v1/machines/mach_1");
    let delete_key = delete
        .headers
        .get("idempotency-key")
        .cloned()
        .expect("delete sends Idempotency-Key");
    assert_eq!(
        delete.headers.get("x-confirm-delete").map(String::as_str),
        Some("mach_1")
    );
    assert!(delete.query.contains("now=true"));
    assert_ne!(create_key, stop_key);
    assert_ne!(create_key, delete_key);
    assert_ne!(stop_key, delete_key);

    let polls: Vec<_> = mock
        .requests()
        .into_iter()
        .filter(|request| request.method == "GET" && request.path.starts_with("/v1/operations/"))
        .collect();
    let create_polls: Vec<_> = polls
        .iter()
        .filter(|request| request.path == "/v1/operations/op_create")
        .collect();
    assert_eq!(create_polls.len(), 2);
    assert!(create_polls
        .iter()
        .all(|request| request.query.contains("wait=25s")));
    assert_eq!(
        polls
            .iter()
            .filter(|request| request.path == "/v1/operations/op_stop")
            .count(),
        2
    );
    assert_eq!(
        polls
            .iter()
            .filter(|request| request.path == "/v1/operations/op_delete")
            .count(),
        1
    );
}

#[test]
fn instabox_invalid_template_lists_creatable_templates() {
    let mock = Mock::start(vec![
        route(
            "GET",
            "/v1/machines",
            r#"{"machines":[],"nextCursor":null}"#,
        ),
        route(
            "GET",
            "/v1/templates",
            r#"{"templates":[
                {"id":"agent-browser","version":"1","digest":"sha256:x","arch":"x86_64","defaultSpec":{"vcpus":4,"memMiB":8192,"persistentDiskGiB":20},"creatable":true},
                {"id":"android","version":"1","digest":"sha256:x","arch":"x86_64","defaultSpec":{"vcpus":4,"memMiB":8192,"persistentDiskGiB":20},"creatable":true},
                {"id":"ci","version":"1","digest":"sha256:x","arch":"x86_64","defaultSpec":{"vcpus":4,"memMiB":8192,"persistentDiskGiB":20},"creatable":true},
                {"id":"omarchy","version":"1","digest":"sha256:x","arch":"x86_64","defaultSpec":{"vcpus":4,"memMiB":8192,"persistentDiskGiB":20},"creatable":true},
                {"id":"hidden","version":"1","digest":"sha256:x","arch":"x86_64","defaultSpec":{"vcpus":4,"memMiB":8192,"persistentDiskGiB":20},"hidden":true,"creatable":false}
            ]}"#,
        ),
        status_route(
            "POST",
            "/v1/machines",
            400,
            r#"{"error":{"code":"bad_request","message":"unknown template \"unknown-template\"; templates your plan can create from: agent-browser, android, ci, omarchy","retryable":false,"requestId":"req_1"}}"#,
        ),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let service = SandboxService::start(dir.path().to_path_buf()).unwrap();
    service
        .save(
            ProviderId::Instabox,
            &ConnectInput {
                api_key: "ibk_example_123".into(),
                base_url: mock.url("/v1"),
                template: "unknown-template".into(),
                enabled: true,
                ..ConnectInput::default()
            },
        )
        .unwrap();

    let validation = service.validate(ProviderId::Instabox).unwrap_err();
    let text = validation.to_string();
    assert!(text.contains("unknown-template"));
    assert!(text.contains("agent-browser, android, ci, omarchy"));
    assert!(text.contains("Settings -> Sandbox Providers"));

    let rejected = service
        .create(ProviderId::Instabox, &CreateOptions::default())
        .unwrap_err();
    assert_eq!(rejected.code.as_deref(), Some("bad_request"));
    let text = rejected.to_string();
    assert!(text.contains("unknown template"));
    assert!(!text.contains("hidden"));
    assert!(text.contains("agent-browser, android, ci, omarchy"));
    assert!(text.contains("Settings -> Sandbox Providers"));
    let rejected_request = mock
        .requests()
        .into_iter()
        .find(|request| request.method == "POST" && request.path == "/v1/machines")
        .unwrap();
    assert!(rejected_request.headers.contains_key("idempotency-key"));
    let body: serde_json::Value = serde_json::from_slice(&rejected_request.body).unwrap();
    assert_eq!(body["templateId"], "unknown-template");
}

#[test]
fn instabox_snapshot_template_creates_from_snapshot() {
    let mock = Mock::start(vec![
        route(
            "GET",
            "/v1/machines",
            r#"{"machines":[],"nextCursor":null}"#,
        ),
        status_route(
            "POST",
            "/v1/machines",
            202,
            r#"{"id":"op_snap","machineId":"mach_snap","type":"create","state":"queued","error":null}"#,
        ),
        route(
            "GET",
            "/v1/machines/mach_snap",
            r#"{"id":"mach_snap","name":"native-code-smoke","state":"running","createdAt":"2026-12-17T10:00:00Z","spec":{"vcpus":4,"memMiB":8192,"persistentDiskGiB":20},"template":{"id":"agent-browser","version":"1","digest":"sha256:x"},"snapshot":{"id":"sn_ejemplo0000000000000000"}}"#,
        ),
        route(
            "GET",
            "/v1/operations/op_snap",
            r#"{"id":"op_snap","machineId":"mach_snap","type":"create","state":"succeeded","error":null}"#,
        ),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let service = SandboxService::start(dir.path().to_path_buf()).unwrap();
    service
        .save(
            ProviderId::Instabox,
            &ConnectInput {
                api_key: "ibk_example_123".into(),
                base_url: mock.url("/v1"),
                template: "sn_ejemplo0000000000000000".into(),
                enabled: true,
                ..ConnectInput::default()
            },
        )
        .unwrap();
    // A snapshot id is not checked against GET /v1/templates.
    assert!(service
        .validate(ProviderId::Instabox)
        .unwrap()
        .contains("key accepted"));
    let created = service
        .create(
            ProviderId::Instabox,
            &CreateOptions {
                name: Some("native-code-smoke".into()),
                ..CreateOptions::default()
            },
        )
        .unwrap();
    assert_eq!(created.id, "mach_snap");
    assert_eq!(created.state, SandboxState::Running);
    let request = mock.request("POST", "/v1/machines");
    let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(body["snapshotId"], "sn_ejemplo0000000000000000");
    assert!(body.get("templateId").is_none());
    assert!(request.headers.contains_key("idempotency-key"));
}

#[test]
fn instabox_failed_operation_is_actionable() {
    let mock = Mock::start_with_sequences(
        vec![
            route(
                "GET",
                "/v1/templates",
                r#"{"templates":[{"id":"ci","version":"1","digest":"sha256:x","arch":"x86_64","defaultSpec":{"vcpus":4,"memMiB":8192,"persistentDiskGiB":20},"creatable":true}]}"#,
            ),
            accepted(
                "POST",
                "/v1/machines",
                r#"{"id":"op_fail","machineId":"mach_fail","type":"create","state":"queued","error":null}"#,
            ),
        ],
        vec![Sequence::new(
            "GET",
            "/v1/operations/op_fail",
            &[
                r#"{"id":"op_fail","machineId":"mach_fail","type":"create","state":"running","error":null}"#,
                r#"{"id":"op_fail","machineId":"mach_fail","type":"create","state":"failed","error":{"code":"no_capacity","message":"no host has room","retryable":true,"hint":"try again in a minute"}}"#,
            ],
        )],
    );
    let dir = tempfile::tempdir().unwrap();
    let service = SandboxService::start(dir.path().to_path_buf()).unwrap();
    service
        .save(
            ProviderId::Instabox,
            &ConnectInput {
                api_key: "ibk_example_123".into(),
                base_url: mock.url("/v1"),
                template: "ci".into(),
                enabled: true,
                ..ConnectInput::default()
            },
        )
        .unwrap();
    let failed = service
        .create(ProviderId::Instabox, &CreateOptions::default())
        .unwrap_err();
    assert_eq!(failed.code.as_deref(), Some("no_capacity"));
    assert!(failed.message.contains("no host has room"));
    assert!(failed.message.contains("op_fail"));
    assert_eq!(failed.hint.as_deref(), Some("try again in a minute"));
    let polls: Vec<_> = mock
        .requests()
        .into_iter()
        .filter(|request| request.path == "/v1/operations/op_fail")
        .collect();
    assert_eq!(polls.len(), 2);
    assert!(polls
        .iter()
        .all(|request| request.query.contains("wait=25s")));
}

#[test]
fn agent37_speaks_both_planes() {
    let mock = Mock::start(vec![
        route(
            "GET",
            "/v1/instances",
            r#"{"data":[{"id":"ab12cd34ef","status":"running","template":"agent37-base","created_at":1767225600}]}"#,
        ),
        route(
            "POST",
            "/v1/instances",
            r#"{"id":"ab12cd34ef","status":"provisioning","template":"agent37-base"}"#,
        ),
        route(
            "POST",
            "/sandbox/v1/instances/ab12cd34ef/exec",
            r#"{"exit_code":0,"stdout":"hi\n","stderr":"","truncated":false}"#,
        ),
        route(
            "GET",
            "/sandbox/v1/instances/ab12cd34ef/files/content",
            "file-bytes",
        ),
        route(
            "PUT",
            "/sandbox/v1/instances/ab12cd34ef/files/content",
            r#"{}"#,
        ),
        route(
            "POST",
            "/v1/instances/ab12cd34ef/stop",
            r#"{"id":"ab12cd34ef","status":"stopping"}"#,
        ),
        route(
            "GET",
            "/v1/instances/ab12cd34ef",
            r#"{"id":"ab12cd34ef","status":"stopped","template":"agent37-base"}"#,
        ),
        route("DELETE", "/v1/instances/ab12cd34ef", r#"{}"#),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let service = SandboxService::start(dir.path().to_path_buf()).unwrap();
    service
        .save(
            ProviderId::Agent37,
            &ConnectInput {
                api_key: "sk_example_agent37".into(),
                base_url: mock.url("/v1"),
                data_url: mock.url("/sandbox/v1"),
                enabled: true,
                ..ConnectInput::default()
            },
        )
        .unwrap();

    let list = service.list(ProviderId::Agent37).unwrap();
    assert_eq!(list[0].state, SandboxState::Running);
    assert!(list[0]
        .created_at
        .as_deref()
        .unwrap()
        .starts_with("2026-01-01"));
    assert_eq!(
        service
            .create(ProviderId::Agent37, &CreateOptions::default())
            .unwrap()
            .state,
        SandboxState::Creating
    );
    assert_eq!(
        service
            .exec(ProviderId::Agent37, "ab12cd34ef", "echo hi", None)
            .unwrap()
            .stdout,
        "hi\n"
    );
    assert_eq!(
        service
            .read_file(ProviderId::Agent37, "ab12cd34ef", "/tmp/a")
            .unwrap(),
        b"file-bytes"
    );
    service
        .write_file(ProviderId::Agent37, "ab12cd34ef", "/tmp/a", b"payload")
        .unwrap();
    assert_eq!(
        service
            .url(ProviderId::Agent37, "ab12cd34ef", Some(3000))
            .unwrap(),
        "https://ab12cd34ef-3000.agent37.app"
    );
    assert_eq!(
        service
            .stop(ProviderId::Agent37, "ab12cd34ef")
            .unwrap()
            .state,
        SandboxState::Stopped
    );
    service.delete(ProviderId::Agent37, "ab12cd34ef").unwrap();

    let exec = mock.request("POST", "/sandbox/v1/instances/ab12cd34ef/exec");
    assert_eq!(
        exec.headers.get("x-agent37-key").map(String::as_str),
        Some("sk_example_agent37")
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&exec.body).unwrap()["command"],
        "echo hi"
    );
    let write = mock.request("PUT", "/sandbox/v1/instances/ab12cd34ef/files/content");
    assert_eq!(write.body, b"payload");
    assert!(write.query.contains("path=/tmp/a"));
    assert_eq!(
        mock.request("DELETE", "/v1/instances/ab12cd34ef")
            .headers
            .get("authorization")
            .map(String::as_str),
        Some("Bearer sk_example_agent37")
    );
}

#[test]
fn e2b_speaks_rest_and_connect_framed_envd() {
    let data = "from-file".to_owned();
    let exec_stream = [
        frame(serde_json::json!({"event": {"start": {"pid": 7}}})),
        frame(serde_json::json!({"event": {"data": {"stdout": super::adapters::util::b64(b"hello\n")}}})),
        {
            let mut end = vec![2u8];
            let text = serde_json::json!({"event": {"end": {"exitCode": 0}}}).to_string();
            end.extend_from_slice(&(text.len() as u32).to_be_bytes());
            end.extend_from_slice(text.as_bytes());
            end
        },
    ]
    .concat();
    let mock = Mock::start(vec![
        Route {
            method: "POST",
            path: "/api/v2/sandboxes".into(),
            status: 201,
            content_type: "application/json",
            body: r#"{"templateID":"base","sandboxID":"sbx_1","envdAccessToken":"envd_tok","domain":"e2b.app"}"#.into(),
        },
        route(
            "GET",
            "/api/v2/sandboxes",
            r#"[{"sandboxID":"sbx_1","templateID":"base","state":"running","startedAt":"2026-05-31T12:00:00Z","cpuCount":2,"memoryMB":512,"envdAccessToken":"envd_tok"}]"#,
        ),
        route(
            "GET",
            "/api/sandboxes/sbx_1",
            r#"{"sandboxID":"sbx_1","templateID":"base","state":"running","envdAccessToken":"envd_tok","domain":"e2b.app"}"#,
        ),
        Route {
            method: "POST",
            path: "/envd/process.Process/Start".into(),
            status: 200,
            content_type: "application/connect+json",
            body: String::from_utf8(exec_stream).unwrap(),
        },
        Route {
            method: "GET",
            path: "/envd/files".into(),
            status: 200,
            content_type: "application/octet-stream",
            body: data,
        },
        Route {
            method: "POST",
            path: "/envd/files".into(),
            status: 200,
            content_type: "application/json",
            body: "{}".into(),
        },
        route("POST", "/api/sandboxes/sbx_1/pause", r#"{}"#),
        route("DELETE", "/api/sandboxes/sbx_1", r#"{}"#),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let service = SandboxService::start(dir.path().to_path_buf()).unwrap();
    service
        .save(
            ProviderId::E2b,
            &ConnectInput {
                api_key: "e2b_example".into(),
                base_url: mock.url("/api"),
                data_url: mock.url("/envd"),
                template: "base".into(),
                enabled: true,
                ..ConnectInput::default()
            },
        )
        .unwrap();

    let created = service
        .create(ProviderId::E2b, &CreateOptions::default())
        .unwrap();
    assert_eq!(created.id, "sbx_1");
    let list = service.list(ProviderId::E2b).unwrap();
    assert_eq!(list[0].size.as_deref(), Some("2 vCPU · 512 MiB"));
    let output = service
        .exec(ProviderId::E2b, "sbx_1", "echo hello", None)
        .unwrap();
    assert_eq!(output.stdout, "hello\n");
    assert_eq!(output.exit_code, Some(0));
    assert_eq!(
        service
            .read_file(ProviderId::E2b, "sbx_1", "/tmp/a")
            .unwrap(),
        b"from-file"
    );
    service
        .write_file(ProviderId::E2b, "sbx_1", "/tmp/a", b"new")
        .unwrap();
    assert_eq!(
        service.url(ProviderId::E2b, "sbx_1", Some(3000)).unwrap(),
        "https://3000-sbx_1.e2b.app"
    );
    assert_eq!(
        service.stop(ProviderId::E2b, "sbx_1").unwrap().state,
        SandboxState::Paused
    );
    service.delete(ProviderId::E2b, "sbx_1").unwrap();

    let exec = mock.request("POST", "/envd/process.Process/Start");
    assert_eq!(
        exec.headers.get("e2b-sandbox-id").map(String::as_str),
        Some("sbx_1")
    );
    assert_eq!(
        exec.headers.get("x-access-token").map(String::as_str),
        Some("envd_tok")
    );
    assert_eq!(
        exec.headers
            .get("connect-protocol-version")
            .map(String::as_str),
        Some("1")
    );
    let length =
        u32::from_be_bytes([exec.body[1], exec.body[2], exec.body[3], exec.body[4]]) as usize;
    let payload: serde_json::Value = serde_json::from_slice(&exec.body[5..5 + length]).unwrap();
    assert_eq!(payload["process"]["cmd"], "/bin/bash");
    assert_eq!(payload["process"]["args"][1], "echo hello");
    let write = mock.request("POST", "/envd/files");
    assert!(String::from_utf8_lossy(&write.body).contains("name=\"file\""));
}

#[test]
fn daytona_toolbox_parses_commands_and_files() {
    // The toolbox URL is part of the sandbox payload, so the mock must know its
    // own address before serving it.
    let probe = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = probe.local_addr().unwrap();
    drop(probe);
    let toolbox = format!("http://{address}/toolbox");
    let mock = Mock::at(
        address,
        vec![
            route(
                "GET",
                "/api/sandbox/sb-1",
                format!(r#"{{"id":"sb-1","state":"started","toolboxProxyUrl":"{toolbox}"}}"#),
            ),
            Route {
                method: "POST",
                path: "/toolbox/process/execute".into(),
                status: 200,
                content_type: "application/json",
                body: r#"{"exitCode":0,"result":"done\n"}"#.into(),
            },
            Route {
                method: "GET",
                path: "/toolbox/files/download".into(),
                status: 200,
                content_type: "application/octet-stream",
                body: "downloaded".into(),
            },
            route("POST", "/toolbox/files/upload-v2", r#"{"path":"/tmp/a"}"#),
            route(
                "GET",
                "/api/sandbox/sb-1/ports/3000/preview-url",
                r#"{"sandboxId":"sb-1","url":"https://3000-sb-1.proxy.daytona.works"}"#,
            ),
            route(
                "POST",
                "/api/sandbox/sb-1/stop",
                r#"{"id":"sb-1","state":"stopped"}"#,
            ),
            route("DELETE", "/api/sandbox/sb-1", r#"{"id":"sb-1"}"#),
        ],
    );
    let dir = tempfile::tempdir().unwrap();
    let service = SandboxService::start(dir.path().to_path_buf()).unwrap();
    service
        .save(
            ProviderId::Daytona,
            &ConnectInput {
                api_key: "daytona_example".into(),
                base_url: mock.url("/api"),
                enabled: true,
                ..ConnectInput::default()
            },
        )
        .unwrap();
    let output = service
        .exec(ProviderId::Daytona, "sb-1", "make", Some(60))
        .unwrap();
    assert_eq!(output.stdout, "done\n");
    assert_eq!(
        service
            .read_file(ProviderId::Daytona, "sb-1", "/tmp/out")
            .unwrap(),
        b"downloaded"
    );
    service
        .write_file(ProviderId::Daytona, "sb-1", "/tmp/out", b"abc")
        .unwrap();
    assert_eq!(
        service
            .url(ProviderId::Daytona, "sb-1", Some(3000))
            .unwrap(),
        "https://3000-sb-1.proxy.daytona.works"
    );
    assert_eq!(
        service.stop(ProviderId::Daytona, "sb-1").unwrap().state,
        SandboxState::Stopped
    );
    service.delete(ProviderId::Daytona, "sb-1").unwrap();
    let exec = mock.request("POST", "/toolbox/process/execute");
    let body: serde_json::Value = serde_json::from_slice(&exec.body).unwrap();
    assert_eq!(body["command"], "make");
    assert_eq!(body["timeout"], 60);
    let upload = mock.request("POST", "/toolbox/files/upload-v2");
    assert_eq!(upload.body, b"abc");
    assert!(upload.query.contains("path=/tmp/out"));
}

#[test]
fn runloop_polls_executions_and_reads_text_files() {
    let mock = Mock::start(vec![
        route(
            "POST",
            "/v1/devboxes",
            r#"{"id":"dbx_1","status":"provisioning","blueprint_name":"base","create_time_ms":1767225600000}"#,
        ),
        route(
            "GET",
            "/v1/devboxes",
            r#"{"devboxes":[{"id":"dbx_1","status":"running","blueprint_name":"base","create_time_ms":1767225600000,"launch_parameters":{"resource_size_request":"SMALL"}}]}"#,
        ),
        route(
            "POST",
            "/v1/devboxes/dbx_1/execute",
            r#"{"devbox_id":"dbx_1","execution_id":"exec_1","status":"running","stdout":null,"stderr":null,"exit_status":null}"#,
        ),
        route(
            "GET",
            "/v1/devboxes/dbx_1/executions/exec_1",
            r#"{"devbox_id":"dbx_1","execution_id":"exec_1","status":"completed","stdout":"run\n","stderr":"","exit_status":0,"stdout_truncated":false,"stderr_truncated":false}"#,
        ),
        Route {
            method: "POST",
            path: "/v1/devboxes/dbx_1/read_file_contents".into(),
            status: 200,
            content_type: "text/plain",
            body: "text-file".into(),
        },
        route(
            "POST",
            "/v1/devboxes/dbx_1/write_file_contents",
            r#"{"devbox_id":"dbx_1","stdout":"","stderr":"","exit_status":0}"#,
        ),
        route(
            "POST",
            "/v1/devboxes/dbx_1/shutdown",
            r#"{"id":"dbx_1","status":"shutdown","launch_parameters":{}}"#,
        ),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let service = SandboxService::start(dir.path().to_path_buf()).unwrap();
    service
        .save(
            ProviderId::Runloop,
            &ConnectInput {
                api_key: "rl_example".into(),
                base_url: mock.url(""),
                enabled: true,
                ..ConnectInput::default()
            },
        )
        .unwrap();
    let list = service.list(ProviderId::Runloop).unwrap();
    assert_eq!(list[0].state, SandboxState::Running);
    assert_eq!(list[0].size.as_deref(), Some("SMALL"));
    let created = service
        .create(ProviderId::Runloop, &CreateOptions::default())
        .unwrap();
    assert_eq!(created.state, SandboxState::Creating);
    let output = service
        .exec(ProviderId::Runloop, "dbx_1", "run", Some(30))
        .unwrap();
    assert_eq!(output.stdout, "run\n");
    assert_eq!(
        service
            .read_file(ProviderId::Runloop, "dbx_1", "/tmp/a")
            .unwrap(),
        b"text-file"
    );
    service
        .write_file(ProviderId::Runloop, "dbx_1", "/tmp/a", b"text")
        .unwrap();
    assert_eq!(
        service.stop(ProviderId::Runloop, "dbx_1").unwrap().state,
        SandboxState::Stopped
    );
    assert!(service.url(ProviderId::Runloop, "dbx_1", None).is_err());
    let execute = mock.request("POST", "/v1/devboxes/dbx_1/execute");
    let body: serde_json::Value = serde_json::from_slice(&execute.body).unwrap();
    assert_eq!(body["command"], "run");
    assert!(uuid::Uuid::parse_str(body["command_id"].as_str().unwrap()).is_ok());
    let write = mock.request("POST", "/v1/devboxes/dbx_1/write_file_contents");
    let body: serde_json::Value = serde_json::from_slice(&write.body).unwrap();
    assert_eq!(body["file_path"], "/tmp/a");
    assert_eq!(body["contents"], "text");
}

#[test]
fn provider_errors_become_actionable_messages_without_the_key() {
    let mock = Mock::start(vec![status_route(
        "GET",
        "/v1/machines",
        401,
        r#"{"error":{"code":"invalid_key","message":"API key example_test_key_123456 is revoked"}}"#,
    )]);
    let dir = tempfile::tempdir().unwrap();
    let service = SandboxService::start(dir.path().to_path_buf()).unwrap();
    service
        .save(
            ProviderId::Instabox,
            &ConnectInput {
                api_key: "example_test_key_123456".into(),
                base_url: mock.url("/v1"),
                enabled: true,
                ..ConnectInput::default()
            },
        )
        .unwrap();
    let error = service.list(ProviderId::Instabox).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("invalid_key"));
    let text = error.to_string();
    assert!(text.contains("401"));
    assert!(text.contains("Settings -> Sandbox Providers"));
    assert!(!text.contains("example_test_key_123456"));
    assert!(text.contains("[redacted]"));
}
