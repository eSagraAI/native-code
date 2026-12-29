//! The desktop's own client against a live host on loopback. Only the agents
//! are scripted.
use native_code_core::{
    agent::{Approval, Control, Decision, Question, QuestionItem, QuestionOption},
    catalog::Model,
    provider::{Event, Kind, Request},
    remote::{Connections, protocol::apply_session_sync},
    tool::{ToolCall, ToolState},
};
use native_code_host::{
    engine::{Agents, Emit, Engine},
    home::Home,
    http::Http,
    policy::Policy,
    rpc::Rpc,
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

#[derive(Default)]
struct Scripted {
    prompts: Mutex<Vec<String>>,
    resumed: Mutex<Vec<Option<String>>>,
    environments: Mutex<Vec<HashSet<String>>>,
}

fn wait(
    controls: &mpsc::Receiver<Control>,
    cancel: &AtomicBool,
    emit: Emit,
) -> Result<Control, String> {
    loop {
        emit(Vec::new())?;
        if cancel.load(Ordering::Acquire) {
            return Err("Stopped".into());
        }
        if let Ok(control) = controls.recv_timeout(Duration::from_millis(10)) {
            return Ok(control);
        }
    }
}

impl Agents for Scripted {
    fn resolve(&self, kind: Kind) -> Option<PathBuf> {
        matches!(kind, Kind::Claude | Kind::Codex).then(|| std::env::current_exe().unwrap())
    }

    fn run(
        &self,
        request: Request,
        cancel: Arc<AtomicBool>,
        controls: Option<mpsc::Receiver<Control>>,
        emit: Emit,
    ) -> Result<(), String> {
        let prompt = request.prompt.clone();
        self.prompts.lock().unwrap().push(prompt.clone());
        self.resumed
            .lock()
            .unwrap()
            .push(request.provider_id.clone());
        self.environments
            .lock()
            .unwrap()
            .push(request.settings.environment.keys().cloned().collect());
        let controls = controls.unwrap();
        emit(vec![
            Event::SessionId("native-1".into()),
            Event::BeginAssistant,
        ])?;
        if prompt.contains("ask me") {
            emit(vec![Event::Approval(Approval {
                id: "native-approval".into(),
                title: "Run a command".into(),
                detail: "rm build".into(),
                can_remember: false,
            })])?;
            let control = wait(&controls, &cancel, emit)?;
            assert_eq!(control.id, "native-approval");
            assert!(matches!(control.decision, Decision::Allow));
            emit(vec![Event::Question(Question {
                id: "native-question".into(),
                title: "Colour".into(),
                items: vec![QuestionItem {
                    id: "q".into(),
                    prompt: "Which?".into(),
                    multiple: false,
                    allow_custom: true,
                    options: vec![QuestionOption {
                        id: "o1".into(),
                        label: "Blue".into(),
                        description: String::new(),
                    }],
                }],
                auto_resolve_at: None,
            })])?;
            let control = wait(&controls, &cancel, emit)?;
            let Decision::Answer(answers) = control.decision else {
                panic!("expected an answer");
            };
            assert_eq!(answers, [["Blue", "or green"]]);
        }
        if prompt.contains("keep going") {
            emit(vec![Event::Tool(ToolCall::new("t1", "Bash"))])?;
            let control = wait(&controls, &cancel, emit)?;
            let Decision::Steer(message) = control.decision else {
                panic!("expected a steer");
            };
            emit(vec![Event::FollowUp(message), Event::BeginAssistant])?;
            wait(&controls, &cancel, emit)?;
        }
        if prompt.contains("use the app") {
            let environment = request.settings.environment.clone();
            let call = std::thread::spawn(move || app_call(&environment));
            while !call.is_finished() {
                emit(Vec::new())?;
                std::thread::sleep(Duration::from_millis(5));
            }
            emit(vec![Event::Text(call.join().unwrap())])?;
        }
        if prompt.contains("use my keys") {
            let settings = request.settings.clone();
            let cwd = request.cwd.clone();
            let work = std::thread::spawn(move || borrowed_tools(&settings, &cwd));
            while !work.is_finished() {
                emit(Vec::new())?;
                std::thread::sleep(Duration::from_millis(5));
            }
            let said = work.join().map_err(|_| "The tools failed")?;
            emit(vec![Event::Text(said.to_string())])?;
        }
        for word in ["Hello ", "from ", "the host"] {
            emit(vec![Event::Text(word.into())])?;
        }
        let mut tool = ToolCall::new("t2", "Bash");
        tool.input = json!({"command":"pwd"}).to_string();
        tool.output = request.cwd.to_string_lossy().into_owned();
        tool.state = ToolState::Completed;
        emit(vec![Event::Tool(tool), Event::Done])
    }

    fn compact(&self, _: Request, _: Arc<AtomicBool>, emit: Emit) -> Result<(), String> {
        emit(vec![Event::Done])
    }
    fn title(&self, _: Kind, _: &Path, _: &str) -> Option<String> {
        Some("Generated title".into())
    }
    fn models(&self, _: Kind) -> Result<Vec<Model>, String> {
        Err("No catalog in tests".into())
    }
}

/// What the agent's `app` tool does, through the bridge's own wire format.
fn app_call(environment: &std::collections::HashMap<String, String>) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_native-code-host"))
        .args(["app", "todos.list", "--json", "{\"limit\":3}"])
        .envs(environment)
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Uses the tools the way a harness does: its own processes, with the turn's
/// environment, in the project's folder.
fn borrowed_tools(settings: &native_code_core::agent::Settings, cwd: &Path) -> Value {
    let tool = |service: &str, tool: &str, arguments: Value| {
        let output = Command::new(env!("CARGO_BIN_EXE_native-code-host"))
            .args([service, tool, "--json", &arguments.to_string()])
            .envs(&settings.environment)
            .current_dir(cwd)
            .output()
            .unwrap();
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    };
    let print = if cfg!(windows) {
        "echo got %DEPLOY_KEY%"
    } else {
        "echo got $DEPLOY_KEY"
    };
    let server = settings
        .control
        .as_ref()
        .and_then(|control| control.mcp.last())
        .expect("the desktop's MCP servers");
    let native_code_core::mcp_registry::ResolvedTransport::Stdio {
        command, args, env, ..
    } = &server.transport
    else {
        panic!("a local bridge")
    };
    let mut bridge = Command::new(command)
        .args(args)
        .envs(env.iter().cloned())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    writeln!(
        bridge.stdin.take().unwrap(),
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"call_tool","arguments":{"server":"crm","tool":"find"}}})
    )
    .unwrap();
    let mcp = bridge.wait_with_output().unwrap();
    json!({
        "exec": tool("vault", "vault_exec", json!({"handle":"vault_h1","command":print,"mode":"env"})),
        "badExec": tool("vault", "vault_exec", json!({"handle":"vault_h1","command":print,"cwd":"missing"})),
        "status": tool("vault", "vault_status", json!({})),
        "upload": tool("sandbox", "sandbox_upload", json!({"provider":"instabox","id":"box","path":"/tmp/notas","localPath":"notas.txt"})),
        "download": tool("sandbox", "sandbox_download", json!({"provider":"instabox","id":"box","path":"/tmp/out","localPath":"out.bin"})),
        "image": tool("image", "generate_image", json!({"prompt":"a garden"})),
        "screen": tool("computer", "desktop_status", json!({})),
        "mcp": String::from_utf8_lossy(&mcp.stdout),
        "instructions": settings.control.as_ref().unwrap().instructions,
    })
}

struct Host {
    engine: Arc<Engine>,
    http: Arc<Http>,
    agents: Arc<Scripted>,
}

impl Host {
    fn start(root: &Path) -> Self {
        let home = Home {
            root: root.join("host"),
            bots: root.join("Native Code").join("Bots"),
            executable: PathBuf::from(env!("CARGO_BIN_EXE_native-code-host")),
        };
        std::fs::create_dir_all(&home.root).unwrap();
        let agents = Arc::new(Scripted::default());
        let engine = Engine::start(home, agents.clone()).unwrap();
        let http = Http::bind(Rpc::new(engine.clone()), 0).unwrap();
        let serving = http.clone();
        std::thread::spawn(move || serving.serve());
        Self {
            engine,
            http,
            agents,
        }
    }
    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.http.port())
    }
    fn code(&self) -> String {
        self.engine.store().issue_pairing("Test desktop").unwrap().0
    }
}

struct Desktop {
    client: Arc<Connections>,
    machine: String,
}

impl Desktop {
    fn pair(root: &Path, host: &Host) -> Self {
        let client = Arc::new(Connections::new(root.join("desktop")));
        let machine = client
            .connect(String::new(), host.url(), host.code())
            .unwrap()
            .id;
        Self { client, machine }
    }
    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.client.request(&self.machine, method, params)
    }
    fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params).unwrap()
    }
    fn dispatch(&self, command: Value) -> Result<Value, String> {
        self.call("commands.dispatch", command)
    }
    fn create(&self, project: &Value) -> String {
        self.dispatch(json!({
            "type":"create","commandId":uuid(),"projectId":project["id"],"harness":"claude",
            "model":"claude:sonnet","modelSettings":{"effort":"high"},"runtimeMode":"supervised",
        }))
        .unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_owned()
    }
    fn send(&self, session: &str, text: &str) -> Result<Value, String> {
        self.dispatch(json!({"type":"send","commandId":uuid(),"sessionId":session,"text":text}))
    }
    fn snapshot(&self, session: &str) -> Value {
        let sync = self.ok(
            "sessions.sync",
            json!({"sessionId":session,"revision":null}),
        );
        apply_session_sync(None, &sync).unwrap()
    }
    fn until(&self, session: &str, what: &str, ready: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let snapshot = self.snapshot(session);
            if ready(&snapshot) {
                return snapshot;
            }
            assert!(
                Instant::now() < deadline,
                "waiting for {what}: {snapshot:#}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn idle(&self, session: &str) -> Value {
        self.until(session, "the turn to end", |s| s["status"] != "running")
    }
}

fn uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn blocks<'a>(snapshot: &'a Value, role: &str) -> Vec<&'a Value> {
    snapshot["session"]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|block| block["role"] == role && block["internal"] != true)
        .collect()
}

fn git(cwd: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(cwd)
        // Throwaway repositories don't follow this computer's own Git setup.
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn project(root: &Path, desktop: &Desktop) -> (PathBuf, Value) {
    // Spaces and accents are ordinary on a Mac.
    let path = root.join("Mis proyectos").join("Aplicación");
    std::fs::create_dir_all(&path).unwrap();
    git(&path, &["init", "-q", "-b", "main"]);
    std::fs::write(path.join("notas.txt"), "uno\n").unwrap();
    git(&path, &["add", "."]);
    git(&path, &["commit", "-qm", "Primero"]);
    let opened = desktop.ok("projects.open", json!({"cwd":path}));
    (path, opened)
}

#[test]
fn pairing_codes_work_once_and_tokens_can_be_revoked() {
    let root = tempfile::tempdir().unwrap();
    let host = Host::start(root.path());
    let code = host.code();
    let client = Connections::new(root.path().join("one"));
    let machine = client
        .connect(String::new(), host.url(), code.to_lowercase())
        .unwrap();
    let other = Connections::new(root.path().join("two"));
    let error = other.connect(String::new(), host.url(), code).unwrap_err();
    assert!(error.contains("not valid"), "{error}");

    let database = std::fs::read(host.engine.home.database()).unwrap();
    let wal = std::fs::read(host.engine.home.root.join("host.db-wal")).unwrap_or_default();
    let saved: Value = serde_json::from_slice(
        &std::fs::read(root.path().join("one").join("remote-machines.json")).unwrap(),
    )
    .unwrap();
    let token = saved[0]["token"].as_str().unwrap().as_bytes();
    let holds = |bytes: &[u8]| bytes.windows(token.len()).any(|window| window == token);
    assert!(
        !holds(&database) && !holds(&wal),
        "the host keeps only a hash"
    );

    client
        .request(&machine.id, "devices.revokeSelf", json!({}))
        .unwrap();
    let error = client
        .request(&machine.id, "projects.list", json!({}))
        .unwrap_err();
    assert!(error.contains("invalid or revoked"), "{error}");

    for _ in 0..5 {
        let _ = other.connect(String::new(), host.url(), "22222-22222-22222".into());
    }
    let error = other
        .connect(String::new(), host.url(), host.code())
        .unwrap_err();
    assert!(error.contains("Too many"), "{error}");
}

#[test]
fn only_paired_desktops_reach_the_host_and_never_a_web_page() {
    let root = tempfile::tempdir().unwrap();
    let host = Host::start(root.path());
    let code = host.code();
    let (_, token) = host.engine.store().redeem_pairing(&code).unwrap();
    let post = |route: &str, token: &str, origin: Option<&str>, body: Value| {
        let mut request = ureq::post(&format!("{}{route}", host.url()))
            .set("Authorization", &format!("Bearer {token}"));
        if let Some(origin) = origin {
            request = request.set("Origin", origin);
        }
        match request.send_string(&body.to_string()) {
            Ok(response) => response.status(),
            Err(ureq::Error::Status(status, _)) => status,
            Err(error) => panic!("{error}"),
        }
    };
    let describe = json!({"version":1,"method":"environment.describe","params":{}});
    assert_eq!(post("/rpc", &token, None, describe.clone()), 200);
    assert_eq!(post("/rpc", "wrong", None, describe.clone()), 401);
    assert_eq!(
        post(
            "/rpc",
            &token,
            Some("https://example.com"),
            describe.clone()
        ),
        403
    );
    assert_eq!(
        post(
            "/pair",
            "",
            Some("https://example.com"),
            json!({"code":"x"})
        ),
        403
    );
    assert_eq!(post("/other", &token, None, describe), 403);
    let list = json!({"version":1,"environmentId":"another","method":"projects.list","params":{}});
    assert_eq!(post("/rpc", &token, None, list), 400);
}

#[test]
fn a_session_streams_asks_and_continues_with_deltas() {
    let root = tempfile::tempdir().unwrap();
    let host = Host::start(root.path());
    let desktop = Desktop::pair(root.path(), &host);
    let (path, project) = project(root.path(), &desktop);
    let session = desktop.create(&project);

    let command =
        json!({"type":"send","commandId":uuid(),"sessionId":session,"text":"ask me first"});
    let receipt = desktop.dispatch(command.clone()).unwrap();
    assert_eq!(
        desktop.dispatch(command.clone()).unwrap(),
        receipt,
        "a repeated command is one turn"
    );
    let mut changed = command;
    changed["text"] = "something else".into();
    assert!(
        desktop
            .dispatch(changed)
            .unwrap_err()
            .contains("different payload")
    );

    let waiting = desktop.until(&session, "the approval", |s| {
        s["session"]["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|block| block["approval"]["requestId"].is_i64())
    });
    let run = waiting["runId"].clone();
    let listed = desktop.ok("sessions.list", json!({"projectId":project["id"]}));
    assert_eq!(listed[0]["needsInput"], true);
    assert!(
        desktop
            .send(&session, "again")
            .unwrap_err()
            .contains("already running")
    );
    let approve = |run: &Value| {
        desktop.dispatch(json!({"type":"approve","commandId":uuid(),"sessionId":session,"runId":run,"requestId":1,"decision":"allow"}))
    };
    assert!(approve(&json!("another-run")).is_err());
    approve(&run).unwrap();
    assert!(approve(&run).unwrap_err().contains("already resolved"));

    let asked = desktop.until(&session, "the question", |s| {
        s["session"]["pendingQuestion"].is_object()
    });
    let question = &asked["session"]["pendingQuestion"];
    assert_eq!(question["questions"][0]["options"][0]["label"], "Blue");
    desktop
        .dispatch(
            json!({"type":"answer","commandId":uuid(),"sessionId":session,"runId":run,
            "requestId":question["requestId"],
            "reply":{"kind":"answered","answers":{"q":["o1"]},"custom":{"q":"or green"}}}),
        )
        .unwrap();

    let done = desktop.idle(&session);
    assert_eq!(done["status"], "idle");
    assert_eq!(done["session"]["busy"], false);
    assert_eq!(done["session"]["pendingQuestion"], Value::Null);
    assert_eq!(done["session"]["providerSessionId"], "native-1");
    assert_eq!(blocks(&done, "assistant")[0]["text"], "Hello from the host");
    let cwd = blocks(&done, "tool")[0]["tool"]["detail"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        std::fs::canonicalize(cwd).unwrap(),
        std::fs::canonicalize(&path).unwrap()
    );
    assert!(blocks(&done, "user")[0]["durationMs"].is_u64());

    // Only what changed since the snapshot travels.
    desktop.send(&session, "second").unwrap();
    let latest = desktop.idle(&session);
    let sync = desktop.ok(
        "sessions.sync",
        json!({"sessionId":session,"revision":done["revision"]}),
    );
    assert_eq!(sync["kind"], "delta");
    let old = done["session"]["blocks"][0]["id"].clone();
    assert!(
        sync["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|block| block["id"] != old)
    );
    let mut merged = apply_session_sync(Some(&done), &sync).unwrap();
    let mut expected = latest.clone();
    for value in [&mut merged, &mut expected] {
        // The generated title may land between the two reads.
        value["session"]["title"] = Value::Null;
        value["revision"] = Value::Null;
        value["updatedAt"] = Value::Null;
    }
    assert_eq!(merged, expected);
    assert_eq!(
        *host.agents.resumed.lock().unwrap(),
        [None, Some("native-1".to_owned())]
    );
    desktop.until(&session, "the title", |s| {
        s["session"]["title"] == "Generated title"
    });
}

#[test]
fn a_turn_takes_steers_and_stops_when_asked() {
    let root = tempfile::tempdir().unwrap();
    let host = Host::start(root.path());
    let desktop = Desktop::pair(root.path(), &host);
    let (_, project) = project(root.path(), &desktop);
    let session = desktop.create(&project);
    desktop.send(&session, "keep going").unwrap();
    let running = desktop.until(&session, "the tool", |s| !blocks(s, "tool").is_empty());
    let run = &running["runId"];
    let steer = uuid();
    desktop
        .dispatch(json!({"type":"steer","commandId":steer,"sessionId":session,"runId":run,"text":"also this"}))
        .unwrap();
    let steered = desktop.until(&session, "the steer", |s| blocks(s, "user").len() == 2);
    assert_eq!(blocks(&steered, "user")[1]["id"], steer.as_str());
    assert!(
        desktop
            .call(
                "sessions.delete",
                json!({"projectId":project["id"],"sessionId":session})
            )
            .is_err()
    );
    desktop
        .dispatch(json!({"type":"cancel","commandId":uuid(),"sessionId":session,"runId":run}))
        .unwrap();
    let stopped = desktop.idle(&session);
    assert_eq!(blocks(&stopped, "user")[0]["nativeStopped"], true);
    assert_eq!(blocks(&stopped, "tool")[0]["tool"]["status"], "cancelled");
    assert!(
        blocks(&stopped, "system").is_empty(),
        "stopping is not an error"
    );
    desktop.ok(
        "sessions.delete",
        json!({"projectId":project["id"],"sessionId":session}),
    );
    assert!(
        desktop
            .call("sessions.sync", json!({"sessionId":session}))
            .is_err()
    );
}

#[test]
fn work_survives_the_desktop_leaving_and_a_host_restart_is_reported() {
    let root = tempfile::tempdir().unwrap();
    let host = Host::start(root.path());
    let desktop = Desktop::pair(root.path(), &host);
    let (_, project) = project(root.path(), &desktop);
    let session = desktop.create(&project);
    desktop.send(&session, "keep going").unwrap();
    let running = desktop.until(&session, "the tool", |s| !blocks(s, "tool").is_empty());
    drop(desktop);

    let again = Desktop {
        client: Arc::new(Connections::new(root.path().join("desktop"))),
        machine: Connections::new(root.path().join("desktop"))
            .list()
            .unwrap()[0]
            .id
            .clone(),
    };
    assert_eq!(again.snapshot(&session)["runId"], running["runId"]);
    assert!(host.engine.busy());

    // A second host on the same data stands in for one that comes back up.
    let restarted = Host::start(root.path());
    let store = restarted.engine.store();
    let interrupted = store.session(&session).unwrap();
    assert_eq!(json!(interrupted.status), "interrupted");
    let blocks = store.blocks(&session).unwrap();
    assert!(
        blocks.last().unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("interrupted")
    );
    assert!(
        blocks
            .iter()
            .all(|block| block["tool"]["status"] != "in_progress")
    );
    drop(store);
    host.engine.close();
    assert!(!host.engine.busy());
}

#[test]
fn attachments_reach_the_agent_and_come_back() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let root = tempfile::tempdir().unwrap();
    let host = Host::start(root.path());
    let desktop = Desktop::pair(root.path(), &host);
    let (_, project) = project(root.path(), &desktop);
    let session = desktop.create(&project);
    let id = uuid();
    let text = "contenido adjunto";
    let size = text.len();
    let upload = |id: &str, offset: usize, data: &str| {
        desktop.call(
            "attachments.upload",
            json!({"id":id,"offset":offset,"size":size,"data":STANDARD.encode(data)}),
        )
    };
    assert!(upload("../escape", 0, text).is_err());
    assert_eq!(upload(&id, 0, &text[..5]).unwrap()["offset"], 5);
    let file =
        json!([{"id":id,"name":"foto.png","mimeType":"image/png","kind":"image","size":size}]);
    let send = json!({"type":"send","commandId":uuid(),"sessionId":session,"text":"read it","attachments":file});
    assert!(
        desktop.dispatch(send.clone()).is_err(),
        "an unfinished upload is not sent"
    );
    assert_eq!(upload(&id, 5, &text[5..]).unwrap()["offset"], size);
    desktop.dispatch(send).unwrap();
    let done = desktop.idle(&session);
    let stored = &blocks(&done, "user")[0]["attachments"][0];
    let path = stored["path"].as_str().unwrap();
    assert!(path.ends_with("foto.png"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), text);
    assert!(host.agents.prompts.lock().unwrap()[0].contains("foto.png"));
    let read = desktop.ok(
        "attachments.read",
        json!({"sessionId":session,"id":id,"offset":0}),
    );
    assert_eq!(
        STANDARD.decode(read["data"].as_str().unwrap()).unwrap(),
        text.as_bytes()
    );
    assert!(
        desktop
            .call(
                "attachments.read",
                json!({"sessionId":session,"id":uuid(),"offset":0})
            )
            .is_err()
    );
}

#[test]
fn files_and_git_stay_inside_registered_projects() {
    let root = tempfile::tempdir().unwrap();
    let host = Host::start(root.path());
    let desktop = Desktop::pair(root.path(), &host);
    let (path, project) = project(root.path(), &desktop);
    let run = |command: &str, args: Value| {
        desktop.call("workspace.run", json!({"command":command,"args":args}))
    };
    std::fs::write(root.path().join("secreto.txt"), "no").unwrap();

    let entries = run("list_dir", json!({"path":path})).unwrap();
    assert!(
        entries
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "notas.txt")
    );
    run(
        "write_text_file",
        json!({"path":path.join("notas.txt"),"content":"uno\ndos\n"}),
    )
    .unwrap();
    run(
        "create_path",
        json!({"parent":path,"name":"nuevo.txt","isDir":false}),
    )
    .unwrap();
    for (command, args) in [
        (
            "read_binary_file",
            json!({"path":root.path().join("secreto.txt")}),
        ),
        (
            "read_binary_file",
            json!({"path":path.join("..").join("..").join("secreto.txt")}),
        ),
        (
            "write_text_file",
            json!({"path":path.join(".git").join("hooks").join("pre-commit"),"content":"x"}),
        ),
        ("delete_path", json!({"path":path})),
        (
            "create_path",
            json!({"parent":path.join(".git"),"name":"x","isDir":false}),
        ),
        (
            "git_stage_file",
            json!({"cwd":path,"relative":"../../secreto.txt"}),
        ),
        ("git_commit_files", json!({"cwd":path,"sha":"--output=x"})),
        ("terminal_spawn", json!({"cwd":path})),
    ] {
        assert!(run(command, args.clone()).is_err(), "{command} {args}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.path(), path.join("salida")).unwrap();
        assert!(
            run(
                "read_binary_file",
                json!({"path":path.join("salida").join("secreto.txt")})
            )
            .is_err()
        );
        std::fs::remove_file(path.join("salida")).unwrap();
    }
    let index = run("git_diff_index", json!({"cwd":path})).unwrap();
    assert_eq!(index["files"].as_array().unwrap().len(), 2);

    let asks = |method: &str, extra: Value| {
        let mut params = json!({"projectId":project["id"]});
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        desktop.call(method, params)
    };
    let error = asks("git.switch", json!({"branch":"main"})).unwrap_err();
    assert!(error.contains("Commit or stash"), "{error}");
    run("git_stage_all", json!({"cwd":path})).unwrap();
    git(&path, &["commit", "-qm", "Segundo"]);
    let state = asks("git.createBranch", json!({"branch":"tarea"})).unwrap();
    assert_eq!(state["current"], "tarea");
    let tree = asks(
        "git.worktreeCreate",
        json!({"branch":"otra","base":"HEAD","existing":false}),
    )
    .unwrap();
    assert_eq!(tree["branch"], "otra");
    run("list_dir", json!({"path":tree["path"]})).unwrap();
    let listed = asks("git.worktrees", json!({"cwd":tree["path"]})).unwrap();
    assert_eq!(listed["worktrees"].as_array().unwrap().len(), 2);
    assert!(asks("git.worktrees", json!({"cwd":root.path()})).is_err());
}

fn bot_turn(session: &str, bot: &str, text: &str) -> Value {
    json!({
        "type":"send","commandId":uuid(),"sessionId":session,"text":text,
        "bridges":["app","interact"],
        "tools":{"browser":false,"computer":true},
        "bot":{"id":bot,"name":"Ada","projects":[],"context":"<soul>Be kind</soul>","notesPerTurn":2,"proactivity":"milestones"},
    })
}

#[test]
fn bots_need_permission_and_reach_the_app_only_through_their_desktop() {
    let root = tempfile::tempdir().unwrap();
    let host = Host::start(root.path());
    let desktop = Desktop::pair(root.path(), &host);
    let bot = "0123456789abcdef0123456789abcdef";
    let open = || desktop.call("bots.open", json!({"botId":bot,"name":"Ada"}));
    assert!(open().unwrap_err().contains("not allowed"));
    let policy = desktop.ok("policy.set", json!({"policy":{"bots":true}}));
    assert_eq!(policy, json!({"bots":true,"computer":false}));
    let project = open().unwrap();
    assert_eq!(
        open().unwrap(),
        project,
        "opening a Bot's folder again changes nothing"
    );
    assert!(
        Path::new(project["cwd"].as_str().unwrap()).ends_with(Path::new(bot).join("workspace"))
    );

    let receipt = desktop
        .dispatch(json!({
            "type":"create","commandId":uuid(),"projectId":project["id"],"harness":"claude","botId":bot,
            "model":"claude:sonnet","runtimeMode":"supervised",
        }))
        .unwrap();
    let session = receipt["sessionId"].as_str().unwrap();
    assert!(desktop.send(session, "not the Bot").is_err());
    assert!(
        desktop
            .dispatch(bot_turn(session, "another", "hi"))
            .is_err()
    );

    let served = {
        let (client, machine) = (desktop.client.clone(), desktop.machine.clone());
        std::thread::spawn(move || {
            loop {
                let work = client
                    .request(&machine, "bridge.poll", json!({"client":"p1","active":[]}))
                    .unwrap();
                if let Some(call) = work["calls"].as_array().unwrap().first() {
                    client
                        .request(
                            &machine,
                            "bridge.reply",
                            json!({"callId":call["id"],"ok":true,"result":{"todos":["Regar"]}}),
                        )
                        .unwrap();
                    return call.clone();
                }
            }
        })
    };
    desktop
        .dispatch(bot_turn(session, bot, "use the app"))
        .unwrap();
    let done = desktop.idle(session);
    let call = served.join().unwrap();
    assert_eq!(call["kind"], "app");
    assert_eq!(call["sessionId"], session);
    assert_eq!(call["payload"]["action"], "todos.list");
    assert_eq!(call["payload"]["input"]["limit"], 3);
    let answer = blocks(&done, "assistant")[0]["text"].as_str().unwrap();
    assert!(answer.contains("Regar"), "{answer}");

    let prompts = host.agents.prompts.lock().unwrap();
    assert!(prompts[0].contains("<soul>Be kind</soul>"));
    assert!(prompts[0].contains("no permission to control this machine's desktop"));
    drop(prompts);
    let environment = host.agents.environments.lock().unwrap()[0].clone();
    assert!(environment.contains("NATIVE_CODE_APP_TOKEN"));
    assert!(
        !environment
            .iter()
            .any(|name| name.contains("COMPUTER") || name.contains("VAULT")),
        "{environment:?}"
    );
    // The unchanged context is not repeated in a resumed conversation.
    desktop.dispatch(bot_turn(session, bot, "second")).unwrap();
    desktop.idle(session);
    assert!(!host.agents.prompts.lock().unwrap()[1].contains("<soul>"));

    // The app writes reports and cards into the Bot's chat, once each.
    let report = json!({"type":"post","commandId":uuid(),"sessionId":session,"rows":[
        {"role":"bot-system","text":"[Scheduled Bot report]","first":true},
        {"role":"assistant","text":"All good","first":true},
    ]});
    let first = desktop.dispatch(report.clone()).unwrap();
    assert_eq!(desktop.dispatch(report).unwrap(), first);
    for state in ["pending", "done"] {
        let card = json!({"id":"card-1","type":"session","status":state});
        desktop
            .dispatch(json!({"type":"card","commandId":uuid(),"sessionId":session,"card":card}))
            .unwrap();
    }
    let snapshot = desktop.snapshot(session);
    let (cards, reports): (Vec<_>, Vec<_>) = blocks(&snapshot, "assistant")
        .into_iter()
        .partition(|block| block["botCard"].is_object());
    assert_eq!(reports.last().unwrap()["text"], "All good");
    assert_eq!(
        reports
            .iter()
            .filter(|block| block["text"] == "All good")
            .count(),
        1
    );
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0]["botCard"]["status"], "done");
    let project = desktop.ok(
        "projects.open",
        json!({"cwd":root.path().to_string_lossy()}),
    );
    let plain = desktop.create(&project);
    assert!(
        desktop
            .dispatch(json!({"type":"card","commandId":uuid(),"sessionId":plain,"card":{"id":"x"}}))
            .is_err()
    );

    let audit = desktop.ok("audit.list", json!({}));
    let events: HashSet<&str> = audit
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["event"].as_str())
        .collect();
    assert!(events.is_superset(&["policy", "bot.open", "bot.session", "bot.turn", "pair"].into()));

    Policy::default()
        .save(&host.engine.store(), "test")
        .unwrap();
    assert!(
        desktop
            .dispatch(bot_turn(session, bot, "third"))
            .unwrap_err()
            .contains("not allowed")
    );
}

/// The desktop's part of a turn that borrows the user's keys, as `answer` tells.
fn serve(
    desktop: &Desktop,
    answer: impl Fn(&Value) -> Result<Value, String> + std::marker::Send + 'static,
) -> (Arc<AtomicBool>, std::thread::JoinHandle<Vec<Value>>) {
    let done = Arc::new(AtomicBool::new(false));
    let (client, machine, stop) = (
        desktop.client.clone(),
        desktop.machine.clone(),
        done.clone(),
    );
    let worker = std::thread::spawn(move || {
        let mut seen = Vec::new();
        while !stop.load(Ordering::Acquire) {
            let work = client
                .request(&machine, "bridge.poll", json!({"client":"p1","active":[]}))
                .unwrap();
            for call in work["calls"].as_array().unwrap() {
                let reply = match answer(call) {
                    Ok(result) => json!({"callId":call["id"],"ok":true,"result":result}),
                    Err(error) => json!({"callId":call["id"],"ok":false,"error":error}),
                };
                client.request(&machine, "bridge.reply", reply).unwrap();
                seen.push(call.clone());
                if call["kind"] == "desktop" {
                    return seen;
                }
            }
        }
        seen
    });
    (done, worker)
}

#[test]
fn what_needs_the_users_keys_is_done_on_the_desktop_and_used_here() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};
    const SECRET: &str = "s3cr3t-value-of-the-user";

    let root = tempfile::tempdir().unwrap();
    let host = Host::start(root.path());
    let desktop = Desktop::pair(root.path(), &host);
    let described = desktop.ok("environment.describe", json!({}));
    assert!(
        described["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("bridge.tools"))
    );
    let (path, project) = project(root.path(), &desktop);
    let session = desktop.create(&project);
    let picture: Vec<u8> = (0..5_000_000u32).map(|n| (n % 251) as u8).collect();
    let digest = Sha256::digest(&picture);
    let id = format!(
        "img-{}",
        digest[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    let (made, bytes) = (id.clone(), picture.clone());
    let (_, served) = serve(&desktop, move |call| {
        let payload = &call["payload"];
        match (call["kind"].as_str().unwrap(), payload["tool"].as_str()) {
            ("vault-secret", _) => Ok(json!({"value":SECRET,"envName":"DEPLOY_KEY"})),
            ("vault", Some("vault_status")) => Ok(json!("{\"unlocked\":true}")),
            ("sandbox", Some("sandbox_upload")) => Ok(json!("{\"bytes\":4}")),
            ("sandbox", Some("sandbox_download")) => Ok(json!(
                json!({"bytes":3,"truncated":false,"contentBase64":STANDARD.encode([0, 255, 7])})
                    .to_string()
            )),
            ("image", _) => Ok(json!(
                json!({"count":1,"images":[{
                    "id":made,"path":"C:\\Users\\me\\generated\\x.png","url":"file:///C:/x.png","mime":"image/png",
                    "width":1,"height":1,"provider":"fixture","model":"m","size":"1x1",
                }]})
                .to_string()
            )),
            ("image-file", _) => {
                let from = payload["offset"].as_u64().unwrap() as usize;
                let part = &bytes[from..bytes.len().min(from + 4 * 1024 * 1024)];
                Ok(json!({"size":bytes.len(),"data":STANDARD.encode(part)}))
            }
            ("mcp", Some("call_tool")) => {
                Ok(json!({"content":[{"type":"text","text":"Ada, from the CRM"}]}))
            }
            ("desktop", _) => Ok(json!({"text":"The desktop is off","images":[]})),
            other => Err(format!("unexpected {other:?}")),
        }
    });
    desktop
        .dispatch(json!({
            "type":"send","commandId":uuid(),"sessionId":session,"text":"use my keys",
            "bridges":["vault","sandbox","image","mcp","desktop"],"mcp":["crm"],
        }))
        .unwrap();
    let ended = desktop.idle(&session);
    let calls = served.join().unwrap();
    let said = blocks(&ended, "assistant")[0]["text"].as_str().unwrap();
    let answer: Value = serde_json::Deserializer::from_str(said)
        .into_iter()
        .next()
        .unwrap()
        .unwrap();
    let text = |key: &str| answer[key].as_str().unwrap_or_default().to_owned();

    // The command ran here with the secret, which nothing kept or repeated.
    assert!(text("exec").contains("got [redacted]"), "{}", text("exec"));
    assert!(text("badExec").contains("does not exist"));
    let asked: Vec<_> = calls
        .iter()
        .filter(|call| call["kind"] == "vault-secret")
        .collect();
    assert_eq!(asked.len(), 1, "a command that cannot run asks for nothing");
    assert_eq!(asked[0]["payload"]["handle"], "vault_h1");
    assert!(
        calls
            .iter()
            .all(|call| call["payload"]["tool"] != "vault_exec")
    );
    let kept = |name: &str| std::fs::read(host.engine.home.root.join(name)).unwrap_or_default();
    for bytes in [
        kept("host.db"),
        kept("host.db-wal"),
        ended.to_string().into(),
    ] {
        assert!(
            !bytes
                .windows(SECRET.len())
                .any(|window| window == SECRET.as_bytes())
        );
    }
    let audit = desktop.ok("audit.list", json!({}));
    let used = audit
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["event"] == "vault")
        .unwrap();
    assert_eq!(used["detail"]["envName"], "DEPLOY_KEY");

    // Files travel between this machine and the sandbox.
    let upload = calls
        .iter()
        .find(|call| call["payload"]["tool"] == "sandbox_upload")
        .unwrap();
    assert_eq!(
        upload["payload"]["arguments"]["contentBase64"],
        STANDARD.encode(std::fs::read(path.join("notas.txt")).unwrap())
    );
    assert!(upload["payload"]["arguments"]["localPath"].is_null());
    assert_eq!(std::fs::read(path.join("out.bin")).unwrap(), [0, 255, 7]);

    // The picture is copied whole, in parts, and named where it is now.
    let copy = host
        .engine
        .home
        .root
        .join("generated")
        .join(format!("{id}.png"));
    assert_eq!(std::fs::read(&copy).unwrap(), picture);
    assert!(!text("image").contains("Users\\\\me"), "{}", text("image"));
    assert!(text("image").contains(&id) && text("image").contains("generated"));

    assert!(text("mcp").contains("Ada, from the CRM"), "{}", text("mcp"));
    assert!(text("instructions").contains("crm") && text("instructions").contains("find_tools"));
    assert!(text("screen").contains("The desktop is off"));
    assert!(text("status").contains("unlocked"));
}
