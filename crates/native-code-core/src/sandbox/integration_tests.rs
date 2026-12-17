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

impl Mock {
    fn start(routes: Vec<Route>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        Self::serve(listener, address, routes)
    }

    /// Binds a previously chosen address, for replies that must name the
    /// server's own URL.
    fn at(address: SocketAddr, routes: Vec<Route>) -> Self {
        let listener = TcpListener::bind(address).unwrap();
        Self::serve(listener, address, routes)
    }

    fn serve(listener: TcpListener, address: SocketAddr, routes: Vec<Route>) -> Self {
        listener.set_nonblocking(true).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let log = requests.clone();
        let owner = stop.clone();
        let routes = Arc::new(routes);
        thread::spawn(move || {
            while !owner.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = serve(stream, &routes, &log);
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
    let route = routes
        .iter()
        .find(|route| route.method == method && route.path == path);
    let mut stream = stream;
    let (status, content_type, body) = match route {
        Some(route) => (route.status, route.content_type, route.body.clone()),
        None => (
            404,
            "application/json",
            r#"{"message":"no route"}"#.to_owned(),
        ),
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

fn connect(service: &SandboxService, provider: ProviderId, base: &Mock, data: &Mock) {
    service
        .save(
            provider,
            &ConnectInput {
                api_key: "test_key_123456".into(),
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
                api_key: "test_key_123456".into(),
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
        Some("Bearer test_key_123456")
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
    let mock = Mock::start(vec![
        route(
            "GET",
            "/v1/machines",
            r#"{"machines":[{"id":"mach_1","name":"Build","state":"running","createdAt":"2026-05-31T12:00:00Z","spec":{"vcpus":4,"memMiB":8192,"persistentDiskGiB":20},"template":{"id":"base","version":"1","digest":"sha256:x"}}]}"#,
        ),
        route(
            "POST",
            "/v1/machines",
            r#"{"id":"mach_1","name":"Build","state":"starting","spec":{"vcpus":4,"memMiB":8192,"persistentDiskGiB":20}}"#,
        ),
        route(
            "POST",
            "/v1/machines/mach_1/exec",
            r#"{"exitCode":0,"stdout":"ok\n","stderr":"","timedOut":false,"truncated":false}"#,
        ),
        route("GET", "/v1/machines/mach_1/files/content", "binary"),
        route("PUT", "/v1/machines/mach_1/files", r#"{"path":"/tmp/a"}"#),
        route(
            "GET",
            "/v1/machines/mach_1/ports",
            r#"{"enabled":true,"ports":[{"port":3000,"url":"https://mach-3000.instabox.sh","access":"public"}]}"#,
        ),
        route(
            "POST",
            "/v1/machines/mach_1/stop",
            r#"{"id":"mach_1","state":"stopping"}"#,
        ),
        route(
            "DELETE",
            "/v1/machines/mach_1",
            r#"{"id":"mach_1","state":"deleted"}"#,
        ),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let service = SandboxService::start(dir.path().to_path_buf()).unwrap();
    service
        .save(
            ProviderId::Instabox,
            &ConnectInput {
                api_key: "ibk_test_123".into(),
                base_url: mock.url("/v1"),
                enabled: true,
                ..ConnectInput::default()
            },
        )
        .unwrap();

    let list = service.list(ProviderId::Instabox).unwrap();
    assert_eq!(list[0].size.as_deref(), Some("4 vCPU · 8 GiB"));
    assert_eq!(list[0].state, SandboxState::Running);
    let created = service
        .create(ProviderId::Instabox, &CreateOptions::default())
        .unwrap();
    assert_eq!(created.state, SandboxState::Creating);
    let output = service
        .exec(ProviderId::Instabox, "mach_1", "ls", None)
        .unwrap();
    assert_eq!(output.stdout, "ok\n");
    assert_eq!(
        service
            .read_file(ProviderId::Instabox, "mach_1", "/tmp/a")
            .unwrap(),
        b"binary"
    );
    service
        .write_file(ProviderId::Instabox, "mach_1", "/tmp/a", b"bytes")
        .unwrap();
    assert_eq!(
        service
            .url(ProviderId::Instabox, "mach_1", Some(3000))
            .unwrap(),
        "https://mach-3000.instabox.sh"
    );
    service.stop(ProviderId::Instabox, "mach_1").unwrap();
    service.delete(ProviderId::Instabox, "mach_1").unwrap();

    let exec = mock.request("POST", "/v1/machines/mach_1/exec");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&exec.body).unwrap()["cmd"],
        "ls"
    );
    assert_eq!(
        exec.headers.get("x-api-key").map(String::as_str),
        Some("ibk_test_123")
    );
    let write = mock.request("PUT", "/v1/machines/mach_1/files");
    assert!(write.query.contains("path=/tmp/a"));
    assert!(write.query.contains("parents=true"));
    assert_eq!(write.body, b"bytes");
    assert!(mock
        .request("DELETE", "/v1/machines/mach_1")
        .query
        .contains("now=true"));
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
                api_key: "sk_live_test".into(),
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
        Some("sk_live_test")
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
        Some("Bearer sk_live_test")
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
                api_key: "e2b_test".into(),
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
                api_key: "daytona_key".into(),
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
                api_key: "rl_test".into(),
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
        r#"{"error":{"code":"invalid_key","message":"API key test_key_123456 is revoked"}}"#,
    )]);
    let dir = tempfile::tempdir().unwrap();
    let service = SandboxService::start(dir.path().to_path_buf()).unwrap();
    service
        .save(
            ProviderId::Instabox,
            &ConnectInput {
                api_key: "test_key_123456".into(),
                base_url: mock.url("/v1"),
                enabled: true,
                ..ConnectInput::default()
            },
        )
        .unwrap();
    let error = service.list(ProviderId::Instabox).unwrap_err();
    let text = error.to_string();
    assert!(text.contains("401"));
    assert!(text.contains("Settings -> Sandbox Providers"));
    assert!(!text.contains("test_key_123456"));
    assert!(text.contains("[redacted]"));
}
