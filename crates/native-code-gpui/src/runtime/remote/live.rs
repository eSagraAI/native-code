//! The app's own remote worker against a live host on loopback. Only the
//! agent on the machine is scripted.
use super::*;
use native_code_core::{
    catalog::Model,
    provider::{Event, Kind, Request},
    remote::{Connections, Machine},
};
use native_code_host::{
    engine::{Agents, Emit, Engine as HostEngine},
    home::Home,
    http::Http,
    policy::Policy,
    rpc::Rpc,
};
use std::{
    net::{Shutdown, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Instant,
};

/// Says back what it is told. "take your time" waits for one more message and
/// "use the app" lists the to-dos through the app's own bridge.
#[derive(Default)]
pub(crate) struct Echo {
    pub(crate) prompts: Mutex<Vec<String>>,
}

impl Agents for Echo {
    fn resolve(&self, kind: Kind) -> Option<PathBuf> {
        (kind == Kind::Codex).then(|| std::env::current_exe().unwrap())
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
        let controls = controls.ok_or("No controls")?;
        emit(vec![
            Event::SessionId("native-1".into()),
            Event::BeginAssistant,
        ])?;
        if prompt.contains("take your time") {
            loop {
                emit(Vec::new())?;
                if cancel.load(Ordering::Acquire) {
                    return Err("Stopped".into());
                }
                if let Ok(Control {
                    decision: Decision::Steer(message),
                    ..
                }) = controls.recv_timeout(Duration::from_millis(10))
                {
                    let heard = format!("Heard: {}", message.text);
                    emit(vec![
                        Event::FollowUp(message),
                        Event::BeginAssistant,
                        Event::Text(heard),
                    ])?;
                    break;
                }
            }
        } else if prompt.contains("use the app") {
            let environment = request.settings.environment.clone();
            let call = std::thread::spawn(move || {
                native_code_core::bot::bridge::call_with(
                    |key| environment.get(key).cloned(),
                    "todos.list".into(),
                    json!({}),
                    native_code_core::bot::new_id(),
                )
            });
            while !call.is_finished() {
                emit(Vec::new())?;
                std::thread::sleep(Duration::from_millis(5));
            }
            let answer = call.join().unwrap()?;
            emit(vec![Event::Text(format!("The app says {answer}"))])?;
        } else {
            emit(vec![Event::Text("Done on the machine".into())])?;
        }
        emit(vec![Event::Done])
    }

    fn compact(&self, _: Request, _: Arc<AtomicBool>, emit: Emit) -> Result<(), String> {
        emit(vec![Event::Done])
    }
    fn title(&self, _: Kind, _: &Path, _: &str) -> Option<String> {
        None
    }
    fn models(&self, _: Kind) -> Result<Vec<Model>, String> {
        Ok(vec![Model {
            id: "fixture-model".into(),
            name: "Fixture".into(),
            alias_target: None,
            efforts: Vec::new(),
            default_effort: None,
            fast: false,
            thinking: false,
            default: true,
            tiers: Vec::new(),
            controls: Vec::new(),
        }])
    }
}

/// The wire between both computers, which a test can pull out.
struct Cable {
    plugged: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    sockets: Arc<Mutex<Vec<TcpStream>>>,
    port: u16,
}

impl Cable {
    fn to(host: u16) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let plugged = Arc::new(AtomicBool::new(true));
        let done = Arc::new(AtomicBool::new(false));
        let sockets = Arc::new(Mutex::new(Vec::<TcpStream>::new()));
        let (on, over, open) = (plugged.clone(), done.clone(), sockets.clone());
        std::thread::spawn(move || {
            for near in listener.incoming().map_while(Result::ok) {
                if over.load(Ordering::Acquire) {
                    return;
                }
                if !on.load(Ordering::Acquire) {
                    continue;
                }
                let far = TcpStream::connect(("127.0.0.1", host)).unwrap();
                let ends =
                    |a: &TcpStream, b: &TcpStream| (a.try_clone().unwrap(), b.try_clone().unwrap());
                for (mut from, mut to) in [ends(&near, &far), ends(&far, &near)] {
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut from, &mut to);
                        let _ = to.shutdown(Shutdown::Both);
                    });
                }
                open.lock().unwrap().extend([near, far]);
            }
        });
        Self {
            plugged,
            done,
            sockets,
            port,
        }
    }

    fn cut(&self) {
        self.plugged.store(false, Ordering::Release);
        for socket in self.sockets.lock().unwrap().drain(..) {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

pub(crate) struct Live {
    pub(crate) client: Arc<Connections>,
    pub(crate) machine: Machine,
    pub(crate) agent: Arc<Echo>,
    pub(crate) engine: Arc<HostEngine>,
    pub(crate) root: PathBuf,
    cable: Cable,
    http: Arc<Http>,
}

impl Live {
    pub(crate) fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "native-code-live-host-{}",
            native_code_core::bot::new_id()
        ));
        let home = Home {
            root: root.join("host"),
            bots: root.join("Native Code").join("Bots"),
            executable: std::env::current_exe().unwrap(),
        };
        std::fs::create_dir_all(&home.root).unwrap();
        let agent = Arc::new(Echo::default());
        let engine = HostEngine::start(home, agent.clone()).unwrap();
        Policy {
            bots: true,
            computer: false,
        }
        .save(&engine.store(), "test")
        .unwrap();
        let http = Http::bind(Rpc::new(engine.clone()), 0).unwrap();
        let serving = http.clone();
        std::thread::spawn(move || serving.serve());
        let cable = Cable::to(http.port());
        let client = Arc::new(Connections::new(root.join("desktop")));
        let (code, _) = engine.store().issue_pairing("Test desktop").unwrap();
        let machine = client
            .connect(
                "Mac".into(),
                format!("http://127.0.0.1:{}", cable.port),
                code,
            )
            .unwrap();
        Self {
            client,
            machine,
            agent,
            engine,
            root,
            cable,
            http,
        }
    }

    /// The connection drops; what runs on the machine goes on.
    pub(crate) fn unplug(&self) {
        self.cable.cut();
    }

    pub(crate) fn plug_in(&self) {
        self.cable.plugged.store(true, Ordering::Release);
    }

    pub(crate) fn blocks(&self, session: &str) -> Vec<Value> {
        self.engine.store().blocks(session).unwrap()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.engine.close();
        self.http.stop();
        self.client.shutdown();
        self.cable.done.store(true, Ordering::Release);
        self.cable.cut();
        let _ = TcpStream::connect(("127.0.0.1", self.cable.port));
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Turn {
    updates: async_channel::Receiver<Update>,
    controls: mpsc::Sender<Control>,
    worker: std::thread::JoinHandle<()>,
}

struct Chat {
    live: Live,
    store: Database,
    summary: Session,
}

impl Chat {
    fn new() -> Self {
        let live = Live::new();
        let store = Arc::new(Mutex::new(
            native_code_core::store::Store::open(&live.root.join("native.db")).unwrap(),
        ));
        let folder = live.root.join("Mi aplicación");
        std::fs::create_dir_all(&folder).unwrap();
        let opened = live
            .client
            .request(&live.machine.id, "projects.open", json!({"cwd":folder}))
            .unwrap();
        let project = locked(&store)
            .unwrap()
            .remember_remote_project(&live.machine.environment_id, &opened)
            .unwrap();
        let summary = locked(&store)
            .unwrap()
            .create("codex", &project.key)
            .unwrap();
        locked(&store)
            .unwrap()
            .title(summary.id, "Riego del huerto")
            .unwrap();
        Self {
            live,
            store,
            summary,
        }
    }

    fn start(&self, text: &str, mut settings: Settings) -> Turn {
        settings.model = Some("codex:fixture-model".into());
        let (tx, updates) = async_channel::unbounded();
        let (controls, receiver) = mpsc::channel();
        let (client, store) = (self.live.client.clone(), self.store.clone());
        let (summary, text) = (self.summary.clone(), text.to_owned());
        let worker = std::thread::spawn(move || {
            run_with_client(
                client,
                summary,
                text,
                settings,
                receiver,
                store,
                Arc::new(AtomicBool::new(false)),
                tx,
            )
        });
        Turn {
            updates,
            controls,
            worker,
        }
    }

    fn binding(&self) -> RemoteSession {
        locked(&self.store)
            .unwrap()
            .remote_session(self.summary.id)
            .unwrap()
            .unwrap()
    }

    fn blocks(&self) -> Vec<Value> {
        self.live
            .blocks(self.binding().session_id.as_deref().unwrap())
    }
}

impl Turn {
    fn until(&self, what: &str, ready: impl Fn(&Update) -> bool) -> Vec<Update> {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = Vec::new();
        loop {
            if let Ok(update) = self.updates.try_recv() {
                let done = ready(&update);
                assert!(done || !update.finished, "{what}: {}", update.status);
                seen.push(update);
                if done {
                    return seen;
                }
                continue;
            }
            assert!(Instant::now() < deadline, "waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn finish(self) -> Vec<Update> {
        let seen = self.until("the turn to end", |update| update.finished);
        self.worker.join().unwrap();
        seen
    }
}

fn texts(blocks: &[Value], role: &str) -> Vec<String> {
    blocks
        .iter()
        .filter(|block| block["role"] == role && block["draft"] != true)
        .filter_map(|block| block["text"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn a_session_keeps_its_name_settings_files_and_drafts_on_the_machine() {
    let chat = Chat::new();
    let file = chat.live.root.join("vacío.txt");
    std::fs::write(&file, []).unwrap();
    let message = native_code_core::bot::new_id();
    let ended = chat
        .start(
            "Hello",
            Settings {
                effort: Some("high".into()),
                attachments: vec![file],
                bot_message_id: Some(message.clone()),
                ..Default::default()
            },
        )
        .finish();
    assert_eq!(ended.last().unwrap().status, "Ready");
    assert!(
        ended
            .iter()
            .any(|update| update.delivered.as_ref() == Some(&message))
    );
    let binding = chat.binding();
    assert!(binding.outbox.is_empty() && binding.uploads.is_empty());
    let session = binding.session_id.unwrap();
    let snapshot = chat
        .live
        .client
        .load_session(&chat.live.machine.id, &session, None)
        .unwrap();
    assert_eq!(snapshot["session"]["title"], "Riego del huerto");
    assert_eq!(
        snapshot["session"]["modelSettings"]["reasoningEffort"],
        "high"
    );
    let blocks = chat.blocks();
    assert_eq!(blocks[0]["id"], message.as_str());
    assert_eq!(blocks[0]["attachments"][0]["size"], 0);
    assert_eq!(texts(&blocks, "assistant"), ["Done on the machine"]);

    chat.start(
        "Keep this draft",
        Settings {
            remote_action: Some(json!({"type":"draft"})),
            ..Default::default()
        },
    )
    .finish();
    let draft = chat
        .blocks()
        .into_iter()
        .find(|block| block["draft"] == true)
        .unwrap();
    chat.start(
        "",
        Settings {
            remote_action: Some(json!({"type":"removeDraft","draftBlockId":draft["id"]})),
            ..Default::default()
        },
    )
    .finish();
    assert!(!chat.blocks().iter().any(|block| block["draft"] == true));
}

#[test]
fn a_turn_outlives_its_connection_and_takes_a_message_when_it_returns() {
    let chat = Chat::new();
    let turn = chat.start("take your time", Settings::default());
    turn.until("the turn to take messages", |update| update.turn_ready);
    chat.live.unplug();
    turn.until("the connection to drop", |update| {
        update.status.starts_with("Reconnecting to Mac")
    });
    assert!(chat.live.engine.busy(), "the machine keeps working");
    turn.controls
        .send(Control {
            id: String::new(),
            decision: Decision::Steer(native_code_core::follow_up::Message {
                id: "m1".into(),
                text: "Water the tomatoes".into(),
                steer: true,
                ..Default::default()
            }),
        })
        .unwrap();
    chat.live.plug_in();
    let seen = turn.finish();
    let delivered: Vec<_> = seen
        .iter()
        .flat_map(|update| &update.follow_up_delivered)
        .collect();
    assert_eq!(delivered, ["m1"]);
    assert!(seen.iter().all(|update| update.follow_up_errors.is_empty()));
    let blocks = chat.blocks();
    assert_eq!(
        texts(&blocks, "user"),
        ["take your time", "Water the tomatoes"]
    );
    assert_eq!(
        texts(&blocks, "assistant").last().unwrap(),
        "Heard: Water the tomatoes"
    );
    assert!(chat.binding().outbox.is_empty());
}

#[test]
fn a_message_too_late_to_join_a_turn_is_given_back() {
    let chat = Chat::new();
    chat.start("Hello", Settings::default()).finish();
    let (client, machine) = (&chat.live.client, &chat.live.machine.id);
    let session = chat.binding().session_id.unwrap();
    let late = json!({"type":"steer","commandId":"late:gone","sessionId":session,"runId":"gone","text":"Too late"});
    let mut binding = chat.binding();
    commit(&chat.store, &mut binding, |saved| {
        saved.outbox.push(late.clone());
        saved.outbox.push(json!({"type":"cancel","commandId":native_code_core::bot::new_id(),"sessionId":session,"runId":"gone"}));
    })
    .unwrap();
    let refused = dispatch_outbox(client, machine, &chat.store, &mut binding).unwrap();
    assert!(
        refused
            .iter()
            .any(|(command, _)| command["commandId"] == late["commandId"]),
        "{refused:?}"
    );
    assert!(
        binding.outbox.is_empty(),
        "nothing holds up the next message"
    );
    assert_eq!(texts(&chat.blocks(), "user"), ["Hello"]);
    chat.start("Again", Settings::default()).finish();
    assert_eq!(texts(&chat.blocks(), "user"), ["Hello", "Again"]);
}
