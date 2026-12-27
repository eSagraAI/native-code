//! The whole feature against a scripted Docker: no engine, no containers. The
//! fake driver is this test binary itself, speaking MCP on stdio.
use super::{
    docker::{self, Environment, Output, Runner},
    place::{BotWorkplace, DesktopTarget, PolicyInput, Workplace},
    router::{TurnOwner, TurnRouter},
    service::{BuildState, DesktopConfig, DesktopService},
    ContainerState, DockerReadiness, EngineState,
};
use crate::capabilities::{resolve, GlobalCapabilities};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{BufRead, Write},
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
struct Box_ {
    status: &'static str,
    health: &'static str,
    /// Inspections left until a starting container is healthy.
    warmup: u32,
    labels: Value,
    viewer_word: String,
}

#[derive(Default)]
struct World {
    installed: bool,
    running: bool,
    image: bool,
    containers: BTreeMap<String, Box_>,
    calls: Vec<Vec<String>>,
    secrets: Vec<String>,
    never_healthy: bool,
    fail_run: Option<String>,
    fail_exec: bool,
    stuck: bool,
}

#[derive(Clone)]
struct Fake(Arc<Mutex<World>>);

impl Fake {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(World {
            installed: true,
            running: true,
            image: true,
            ..Default::default()
        })))
    }
    fn world<T>(&self, change: impl FnOnce(&mut World) -> T) -> T {
        change(&mut self.0.lock().unwrap())
    }
    fn count(&self, verb: &str) -> usize {
        self.world(|w| w.calls.iter().filter(|c| c[0] == verb).count())
    }
    fn ran(&self, needle: &str) -> usize {
        self.world(|w| {
            w.calls
                .iter()
                .filter(|c| c.iter().any(|a| a == needle))
                .count()
        })
    }
}

fn ok(text: impl Into<String>) -> Result<Output, String> {
    Ok(Output {
        success: true,
        code: Some(0),
        stdout: text.into(),
        ..Default::default()
    })
}
fn failed(text: &str) -> Result<Output, String> {
    Ok(Output {
        code: Some(1),
        stderr: format!("Error response from daemon: {text}\n"),
        ..Default::default()
    })
}

fn describe(name: &str, c: &Box_) -> Value {
    let running = c.status == "running";
    json!({
        "Name": format!("/{name}"), "Image": "sha256:img",
        "State": {"Status": c.status, "Health": {"Status": c.health}},
        "Config": {"Labels": c.labels, "Env": [format!("VNC_PW={}", c.viewer_word)]},
        "NetworkSettings": {"Ports": {docker::VIEWER_PORT: if running { json!([{"HostPort": "50555"}]) } else { Value::Null }}}
    })
}

impl Runner for Fake {
    fn program(&self) -> Option<PathBuf> {
        self.world(|w| w.installed).then(|| "docker".into())
    }
    fn interactive(&self, args: Vec<String>) -> Option<(PathBuf, Vec<String>)> {
        self.world(|w| w.calls.push(args.clone()));
        // Extra words are test filters that match nothing; the fake echoes them.
        let mut own: Vec<String> = [
            "--exact",
            "--ignored",
            "--nocapture",
            "desktops::tests::fake_driver",
        ]
        .map(str::to_owned)
        .into();
        own.extend(args.into_iter().filter(|a| !a.starts_with('-')));
        Some((std::env::current_exe().unwrap(), own))
    }
    fn run(
        &self,
        args: &[&str],
        environment: Environment<'_>,
        _: Duration,
    ) -> Result<Output, String> {
        self.world(|w| {
            w.calls.push(args.iter().map(|a| a.to_string()).collect());
            if !w.running {
                return failed("cannot connect to the Docker daemon");
            }
            let last = args.last().copied().unwrap_or_default();
            match args {
                ["version", ..] if w.stuck => Err("Docker did not answer".into()),
                ["version", ..] => ok("29.1|linux|amd64\n"),
                ["image", "inspect", ..] if w.image => ok("sha256:img|2000000000\n"),
                ["image", "inspect", ..] => failed("No such image"),
                ["container", "ls", ..] => {
                    ok(w.containers.keys().cloned().collect::<Vec<_>>().join("\n"))
                }
                ["container", "inspect", names @ ..] => {
                    let mut found = Vec::new();
                    for name in names {
                        let slow = w.never_healthy;
                        if let Some(c) = w.containers.get_mut(*name) {
                            if c.health == "starting" && !slow {
                                c.warmup = c.warmup.saturating_sub(1);
                                if c.warmup == 0 {
                                    c.health = "healthy";
                                }
                            }
                            found.push(describe(name, c));
                        }
                    }
                    if found.is_empty() {
                        failed("No such container")
                    } else {
                        ok(Value::Array(found).to_string())
                    }
                }
                ["run", ..] => {
                    if let Some(error) = w.fail_run.clone() {
                        return failed(&error);
                    }
                    let mut labels = serde_json::Map::new();
                    for pair in args.windows(2).filter(|pair| pair[0] == "--label") {
                        let (key, value) = pair[1].split_once('=').unwrap();
                        labels.insert(key.into(), value.into());
                    }
                    let name = args[args.iter().position(|a| *a == "--name").unwrap() + 1];
                    let viewer_word = environment.iter().find(|(k, _)| *k == "VNC_PW").unwrap().1;
                    w.secrets.push(viewer_word.to_owned());
                    w.containers.insert(
                        name.into(),
                        Box_ {
                            status: "running",
                            health: "starting",
                            warmup: 1,
                            labels: Value::Object(labels),
                            viewer_word: viewer_word.into(),
                        },
                    );
                    ok("id")
                }
                ["start" | "restart", ..] => {
                    let c = w.containers.get_mut(last).unwrap();
                    (c.status, c.health, c.warmup) = ("running", "starting", 1);
                    ok("")
                }
                ["stop", ..] => {
                    w.containers.get_mut(last).unwrap().status = "exited";
                    ok("")
                }
                ["rm", ..] => {
                    w.containers.remove(last);
                    ok("")
                }
                ["exec", ..] if w.fail_exec => failed("exec failed"),
                ["exec", ..] => ok("exec-output"),
                _ => ok(""),
            }
        })
    }
    fn stream(
        &self,
        args: &[&str],
        _: Duration,
        _: &AtomicBool,
        line: &(dyn Fn(&str) + Sync),
    ) -> Result<bool, String> {
        self.world(|w| w.calls.push(args.iter().map(|a| a.to_string()).collect()));
        line("#5 [1/4] FROM docker.io/trycua/xfce-cua");
        line("#6 1.25 layer downloaded");
        let works = self.world(|w| w.fail_run.is_none());
        self.world(|w| w.image = works);
        Ok(works)
    }
    fn detach(&self, args: &[&str]) {
        self.world(|w| w.calls.push(args.iter().map(|a| a.to_string()).collect()));
    }
}

/// Not a test: the process [`Fake::interactive`] starts in place of the driver.
#[test]
#[ignore = "helper process of the other tests"]
fn fake_driver() {
    // libtest leaves its own unfinished line on stdout.
    println!();
    let who = std::env::args().skip(5).collect::<Vec<_>>().join(" ");
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let request: Value = serde_json::from_str(&line).unwrap();
        let Some(id) = request.get("id") else {
            continue;
        };
        let result = match request["method"].as_str().unwrap() {
            "tools/call" => {
                json!({"content": [{"type": "text", "text": format!("{} by {who}", request["params"]["name"].as_str().unwrap())}], "isError": false})
            }
            _ => {
                json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "fake", "version": "1"}})
            }
        };
        println!("{}", json!({"jsonrpc": "2.0", "id": id, "result": result}));
        let _ = std::io::stdout().flush();
    }
}

struct Rig {
    docker: Fake,
    service: Arc<DesktopService>,
    root: tempfile::TempDir,
}

fn rig() -> Rig {
    let docker = Fake::new();
    let root = tempfile::tempdir().unwrap();
    let service = DesktopService::start_with(
        root.path().to_path_buf(),
        "native-code-test",
        Arc::new(docker.clone()),
        Duration::from_millis(900),
    )
    .unwrap();
    Rig {
        docker,
        service,
        root,
    }
}

fn input(place: Workplace) -> PolicyInput {
    PolicyInput {
        bot: BotWorkplace {
            place: Some(place),
            ..Default::default()
        },
        default: Workplace::Automatic,
        capabilities: resolve(
            GlobalCapabilities {
                computer: true,
                ..Default::default()
            },
            Default::default(),
            None,
        ),
        unattended: false,
        docker: DockerReadiness::Unknown,
        sandbox_connected: false,
        private_full: false,
    }
}

impl Rig {
    fn turn(&self, session: i64, bot: &str, input: PolicyInput) -> TurnRouter {
        TurnRouter::new(
            self.service.clone(),
            None,
            TurnOwner {
                session,
                bot: bot.into(),
                name: bot.to_uppercase(),
            },
            input,
        )
        .with_screen_wait(Duration::from_millis(40))
    }
}

fn windows(turn: &TurnRouter) -> Result<String, String> {
    turn.handle("computer_windows", &json!({}))
        .map(|output| output.text)
}

#[test]
fn a_private_desktop_is_created_once_locked_down_and_reused() {
    let rig = rig();
    let turn = rig.turn(1, "ada", input(Workplace::Private));
    // Looking around starts nothing.
    assert!(turn
        .handle("desktop_status", &json!({}))
        .unwrap()
        .text
        .contains("starts on the first"));
    assert_eq!(rig.docker.count("run"), 0);

    let text = windows(&turn).unwrap();
    assert!(
        text.contains("list_windows by exec cua native-code-test-bot-ada"),
        "{text}"
    );
    assert_eq!(turn.target(), Some(DesktopTarget::Private));
    windows(&turn).unwrap();
    assert_eq!(rig.docker.count("run"), 1);

    let run = rig
        .docker
        .world(|w| w.calls.iter().find(|c| c[0] == "run").cloned())
        .unwrap();
    let has = |a: &str, b: &str| run.windows(2).any(|p| p[0] == a && p[1] == b);
    for (flag, value) in [
        ("--name", "native-code-test-bot-ada"),
        ("--cap-drop", "ALL"),
        ("--security-opt", "no-new-privileges"),
        ("--memory", "3072m"),
        ("--memory-swap", "3072m"),
        ("--cpus", "2"),
        ("--pids-limit", "2048"),
        ("--restart", "on-failure:3"),
        ("-p", "127.0.0.1::6901"),
        ("-e", "VNC_PW"),
    ] {
        assert!(has(flag, value), "{flag} {value}: {run:?}");
    }
    assert!(!run
        .iter()
        .any(|a| a == "--privileged" || a.contains("docker.sock")));
    // The viewer viewer_word is never an argument, and only the URL shows it.
    let viewer_word = rig.docker.world(|w| w.secrets[0].clone());
    assert_eq!(viewer_word.len(), 8);
    assert!(rig
        .docker
        .world(|w| w.calls.iter().flatten().all(|a| !a.contains(&viewer_word))));
    let url = rig.service.viewer_url("native-code-test-bot-ada").unwrap();
    assert!(url.starts_with("http://127.0.0.1:50555/vnc.html?") && url.ends_with(&viewer_word));
    assert!(rig.root.path().join("private/ada").is_dir());

    turn.end();
    assert_eq!(rig.service.overview().desktops[0].sessions, 0);
    assert!(windows(&turn).unwrap_err().contains("already ended"));
}

#[test]
fn docker_problems_are_explained_and_fallbacks_are_told() {
    let rig = rig();
    rig.docker.world(|w| w.installed = false);
    assert_eq!(
        rig.service.refresh().engine.state,
        EngineState::NotInstalled
    );
    rig.docker.world(|w| (w.installed, w.stuck) = (true, true));
    let slow = rig.service.refresh().engine;
    assert_eq!(slow.state, EngineState::NotAnswering, "slow is not off");
    assert!(slow.problem().unwrap().contains("not answering"));
    rig.docker.world(|w| (w.stuck, w.running) = (false, false));
    let error = windows(&rig.turn(1, "ada", input(Workplace::Private))).unwrap_err();
    assert!(error.contains("not running"), "{error}");
    rig.docker.world(|w| (w.running, w.image) = (true, false));
    rig.service.refresh();
    let error = windows(&rig.turn(2, "ada", input(Workplace::Private))).unwrap_err();
    assert!(error.contains("image is not on this computer"), "{error}");
    let error = windows(&rig.turn(3, "ada", input(Workplace::Automatic))).unwrap_err();
    assert!(error.contains("image is not on this computer"), "{error}");
    assert_eq!(rig.docker.count("run"), 0);

    // A private desktop that cannot start sends Automatic to the shared one.
    rig.docker.world(|w| w.image = true);
    rig.service.refresh();
    let full = DesktopConfig {
        max_private: 1,
        ..rig.service.config()
    };
    rig.service.configure(full);
    windows(&rig.turn(4, "ada", input(Workplace::Automatic))).unwrap();
    let second = rig.turn(5, "bob", input(Workplace::Automatic));
    windows(&second).unwrap();
    assert_eq!(second.target(), Some(DesktopTarget::Shared));
    // Ada keeps the private one she already has.
    let ada = rig.turn(6, "ada", input(Workplace::Automatic));
    windows(&ada).unwrap();
    assert_eq!(ada.target(), Some(DesktopTarget::Private));
}

#[test]
fn a_failed_start_is_cleaned_up_and_reported_with_its_reason() {
    let rig = rig();
    rig.docker
        .world(|w| w.fail_run = Some("no space left on device".into()));
    let error = windows(&rig.turn(1, "ada", input(Workplace::Private))).unwrap_err();
    assert!(error.contains("no space left"), "{error}");
    rig.docker
        .world(|w| (w.fail_run, w.never_healthy) = (None, true));
    let error = windows(&rig.turn(2, "ada", input(Workplace::Private))).unwrap_err();
    assert!(error.contains("did not become ready"), "{error}");
    assert_eq!(rig.service.overview().desktops[0].sessions, 0);
}

#[test]
fn containers_that_are_not_ours_are_never_touched() {
    let rig = rig();
    let foreign = Box_ {
        status: "exited",
        health: "",
        warmup: 0,
        labels: json!({docker::LABEL_OWNER: "someone-else"}),
        viewer_word: "x".into(),
    };
    let name = "native-code-test-bot-ada";
    rig.docker
        .world(|w| w.containers.insert(name.into(), foreign.clone()));
    let error = windows(&rig.turn(1, "ada", input(Workplace::Private))).unwrap_err();
    assert!(error.contains("does not belong"), "{error}");
    for result in [
        rig.service.stop(name),
        rig.service.restart(name),
        rig.service.remove(name),
    ] {
        assert!(result.unwrap_err().contains("does not belong"));
    }
    assert!(rig.service.viewer_url(name).is_err());
    assert!(rig.service.refresh().desktops.is_empty());
    for verb in ["stop", "rm", "start", "restart", "run", "volume"] {
        assert_eq!(rig.docker.count(verb), 0, "{verb}");
    }
}

#[test]
fn new_limits_recreate_a_desktop_only_when_nobody_uses_it() {
    let rig = rig();
    let first = rig.turn(1, "ada", input(Workplace::Private));
    windows(&first).unwrap();
    rig.service.configure(DesktopConfig {
        memory_mb: 4096,
        ..rig.service.config()
    });
    assert!(rig.service.overview().desktops[0].outdated);
    let second = rig.turn(2, "ada", input(Workplace::Private));
    second
        .handle("desktop_exec", &json!({"command": "ls"}))
        .unwrap();
    assert_eq!(rig.docker.count("run"), 1);
    first.end();
    second.end();
    let third = rig.turn(3, "ada", input(Workplace::Private));
    windows(&third).unwrap();
    assert_eq!((rig.docker.count("run"), rig.docker.count("rm")), (2, 1));
    assert_eq!(rig.docker.count("volume"), 0, "its home is kept");
    assert!(!rig.service.overview().desktops[0].outdated);
}

#[test]
fn one_bot_at_a_time_drives_the_shared_screen() {
    let rig = rig();
    let ada = rig.turn(1, "ada", input(Workplace::Shared));
    let bob = rig.turn(2, "bob", input(Workplace::Shared));
    let text = windows(&ada).unwrap();
    assert!(text.contains("/home/cua/bots/ada /workspace/ada"), "{text}");
    assert_eq!(
        rig.docker.ran(docker::HANDOFF_ENTRY),
        0,
        "a new desktop is clean"
    );
    let busy = windows(&bob).unwrap_err();
    assert!(
        busy.contains("in use by ADA") && busy.contains("number 1"),
        "{busy}"
    );
    // Work that needs no screen goes on meanwhile.
    let shell = bob
        .handle("desktop_exec", &json!({"command": "ls"}))
        .unwrap();
    assert_eq!(shell.text, "exec-output");
    let view = rig.service.overview().desktops[0].queue.clone();
    assert_eq!(
        (view.holder.as_deref(), view.waiting.len()),
        (Some("ADA"), 1)
    );

    assert!(ada
        .handle("desktop_release", &json!({}))
        .unwrap()
        .text
        .contains("released"));
    let text = windows(&bob).unwrap();
    assert!(text.contains("/home/cua/bots/bob"), "{text}");
    assert_eq!(rig.docker.ran(docker::HANDOFF_ENTRY), 1);
    assert_eq!(rig.docker.count("run"), 1);

    // If the screen cannot be cleared, the next Bot does not see it.
    bob.end();
    rig.docker.world(|w| w.fail_exec = true);
    let error = windows(&ada).unwrap_err();
    assert!(error.contains("could not be cleared"), "{error}");
    rig.docker.world(|w| w.fail_exec = false);
    windows(&ada).unwrap();
    assert_eq!(rig.docker.ran(docker::HANDOFF_ENTRY), 3);
}

#[test]
fn unattended_turns_cannot_reach_this_pc_and_everything_is_logged() {
    let rig = rig();
    let mut case = input(Workplace::Host);
    case.unattended = true;
    let refused = windows(&rig.turn(1, "ada", case.clone())).unwrap_err();
    assert!(refused.contains("may not use this PC"), "{refused}");
    case.bot.host_unattended = true;
    // Allowed, but this process has no Computer Use service.
    let allowed = windows(&rig.turn(1, "ada", case)).unwrap_err();
    assert!(
        allowed.contains("not available in this process"),
        "{allowed}"
    );
    assert!(rig.service.audit.recent(10).is_empty());

    let turn = rig.turn(
        9,
        "ada",
        PolicyInput {
            unattended: true,
            ..input(Workplace::Private)
        },
    );
    turn.handle("desktop_exec", &json!({"command": "echo hunter2"}))
        .unwrap();
    let error = turn
        .handle(
            "computer_press_key",
            &json!({"pid": 1, "windowId": 1, "key": "return", "deliveryMode": "foreground"}),
        )
        .unwrap_err();
    assert!(error.contains("Settings → Bot desktops"), "{error}");
    let log = rig.service.audit.recent(10);
    assert_eq!(log.len(), 2);
    assert!(log
        .iter()
        .all(|e| e.bot == "ada" && e.session == 9 && e.unattended && e.target == "private"));
    assert_eq!((log[0].ok, log[1].ok), (false, true));
    assert!(!std::fs::read_to_string(rig.service.audit.path())
        .unwrap()
        .contains("hunter2"));
}

#[test]
fn idle_desktops_stop_and_quitting_stops_the_rest() {
    let rig = rig();
    let turn = rig.turn(1, "ada", input(Workplace::Private));
    windows(&turn).unwrap();
    assert!(
        rig.service.stop_unused_for(Duration::ZERO).is_empty(),
        "in use"
    );
    turn.end();
    assert!(rig.service.stop_idle().is_empty(), "used just now");
    assert_eq!(
        rig.service.stop_unused_for(Duration::ZERO),
        ["native-code-test-bot-ada"]
    );
    assert_eq!(
        rig.service.overview().desktops[0].state,
        ContainerState::Stopped
    );

    let again = rig.turn(2, "ada", input(Workplace::Private));
    windows(&again).unwrap();
    assert_eq!((rig.docker.count("run"), rig.docker.count("start")), (1, 1));
    let started = Instant::now();
    rig.service.shutdown();
    assert!(started.elapsed() < Duration::from_secs(5));
    let last = rig.docker.world(|w| w.calls.last().cloned()).unwrap();
    assert_eq!(last, ["stop", "-t", "5", "native-code-test-bot-ada"]);
}

#[test]
fn removing_deletes_the_home_but_keeps_the_folder() {
    let rig = rig();
    let turn = rig.turn(1, "ada", input(Workplace::Private));
    windows(&turn).unwrap();
    turn.end();
    let file = rig.root.path().join("private/ada/report.txt");
    std::fs::write(&file, "work").unwrap();
    rig.service.remove("native-code-test-bot-ada").unwrap();
    assert!(rig.service.overview().desktops.is_empty());
    assert_eq!(rig.docker.ran("native-code-test-bot-ada-home"), 1);
    assert!(file.exists());
}

#[test]
fn the_image_build_reports_progress_and_failure() {
    let rig = rig();
    rig.docker
        .world(|w| (w.image, w.fail_run) = (false, Some("x".into())));
    let error = rig.service.build_image(&|_| {}).unwrap_err();
    assert!(error.contains("layer downloaded"), "{error}");
    assert!(matches!(
        rig.service.overview().build,
        BuildState::Failed(_)
    ));
    rig.docker.world(|w| w.fail_run = None);
    let lines = Mutex::new(0);
    rig.service
        .build_image(&|_| *lines.lock().unwrap() += 1)
        .unwrap();
    assert_eq!(*lines.lock().unwrap(), 2);
    let overview = rig.service.overview();
    assert_eq!(overview.build, BuildState::Idle);
    assert!(overview.image.is_some());
    assert_eq!(rig.service.readiness(), DockerReadiness::Ready);
}

#[test]
fn settings_persist_and_stay_in_range() {
    let rig = rig();
    rig.service.configure(DesktopConfig {
        default_place: Workplace::Host,
        cpus: f32::NAN,
        memory_mb: 1,
        max_private: 0,
        idle_minutes: u32::MAX,
        ..Default::default()
    });
    let saved = rig.service.config();
    assert_eq!(saved.default_place, Workplace::Automatic);
    assert_eq!(
        (saved.cpus, saved.memory_mb, saved.max_private),
        (2.0, 1024, 1)
    );
    let reopened = DesktopService::start_with(
        rig.root.path().to_path_buf(),
        "native-code-test",
        Arc::new(rig.docker.clone()),
        Duration::ZERO,
    )
    .unwrap();
    assert_eq!(reopened.config(), saved);
    let odd = reopened.container_name(DesktopTarget::Private, "../é");
    assert!(
        odd.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "{odd}"
    );
}

#[test]
fn the_terminal_shows_and_manages_only_our_desktops() {
    let rig = rig();
    let run = |command: &str, args: &[&str]| {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        super::cli::run(command, &args, &rig.service)
            .map(|value| value["text"].as_str().unwrap().to_owned())
    };
    assert!(run("status", &[]).unwrap().contains("No desktops yet"));
    let started = run("start", &["ada"]).unwrap();
    let name = rig.service.container_name(DesktopTarget::Private, "ada");
    assert_eq!(started, format!("{name} is running."));
    let status: Value = serde_json::from_str(&run("status", &["--json"]).unwrap()).unwrap();
    assert_eq!(status["desktops"][0]["name"], json!(name));
    assert_eq!(status["docker"]["ready"], true);

    let refused = run("remove", &["somebody-elses-container", "--yes"]).unwrap_err();
    assert!(refused.contains("not a desktop made by Native Code"));
    let unconfirmed = run("remove", &[&name]).unwrap_err();
    assert!(unconfirmed.contains("--yes"), "{unconfirmed}");
    assert_eq!(rig.docker.world(|w| w.containers.len()), 1);
    run("remove", &[&name, "--yes"]).unwrap();
    assert_eq!(rig.docker.world(|w| w.containers.len()), 0);
    assert!(run("stop", &[]).unwrap_err().contains("needs a name"));
}

#[test]
fn power_tools_start_stop_and_restart_keep_data() {
    let rig = rig();
    let turn = rig.turn(1, "ada", input(Workplace::Private));
    // Start without touching the screen: same destination as a computer_* call.
    let started = turn.handle("desktop_start", &json!({})).unwrap().text;
    assert!(started.contains("running"), "{started}");
    assert_eq!(rig.docker.count("run"), 1);
    assert_eq!(turn.target(), Some(DesktopTarget::Private));
    let again = turn.handle("desktop_start", &json!({})).unwrap().text;
    assert!(again.contains("running"), "{again}");
    assert_eq!(rig.docker.count("run"), 1, "idempotent start");
    assert_eq!(rig.docker.count("start"), 0, "idempotent start");
    assert!(rig.root.path().join("private/ada").is_dir());

    // Status reports power, last use, limits, queue and input without starting.
    let status = turn.handle("desktop_status", &json!({})).unwrap().text;
    for needle in [
        "power: running",
        "last used:",
        "idle limit: stops after 15 min",
        "private desktops: 1 of 3 running",
        "screen: free",
        "input: background only",
    ] {
        assert!(status.contains(needle), "missing {needle:?} in {status}");
    }

    // Stop keeps data (no remove, no volume delete) and forgets the driver.
    let stopped = turn.handle("desktop_stop", &json!({})).unwrap().text;
    assert!(stopped.contains("Stopped the private desktop"), "{stopped}");
    assert_eq!(rig.docker.count("rm"), 0);
    assert_eq!(rig.docker.count("volume"), 0);
    assert!(rig.root.path().join("private/ada").is_dir());
    assert_eq!(turn.target(), None);
    let status = turn.handle("desktop_status", &json!({})).unwrap().text;
    assert!(status.contains("power: stopped"), "{status}");
    assert!(status.contains("stopped with desktop_stop"), "{status}");
    assert!(
        status.contains("desktop_start or the next computer_* call"),
        "{status}"
    );

    // Idempotent stop.
    let again = turn.handle("desktop_stop", &json!({})).unwrap().text;
    assert!(again.contains("already stopped"), "{again}");

    // Restart starts it again, keeps data and reconnects this turn.
    assert_eq!(rig.docker.count("restart"), 0);
    let restarted = turn.handle("desktop_restart", &json!({})).unwrap().text;
    assert!(
        restarted.contains("Restarted the private desktop"),
        "{restarted}"
    );
    assert_eq!(rig.docker.count("restart"), 1);
    assert_eq!(rig.docker.count("rm"), 0);
    assert_eq!(turn.target(), Some(DesktopTarget::Private));
    let listed = windows(&turn).unwrap();
    assert!(listed.contains("list_windows by exec"), "{listed}");

    // Stopping then calling computer_* starts the same desktop on demand.
    turn.handle("desktop_stop", &json!({})).unwrap();
    assert_eq!(turn.target(), None);
    windows(&turn).unwrap();
    assert_eq!(turn.target(), Some(DesktopTarget::Private));
    assert_eq!(rig.docker.count("start"), 1);
    turn.end();

    // Every power call is in the audit log without arguments.
    let log = rig.service.audit.recent(20);
    for tool in ["desktop_start", "desktop_stop", "desktop_restart"] {
        assert!(
            log.iter()
                .any(|entry| entry.tool == tool && entry.target == "private" && entry.ok),
            "missing audit entry for {tool}: {log:?}"
        );
    }
}

#[test]
fn shared_power_tools_refuse_while_another_session_uses_it() {
    let rig = rig();
    let ada = rig.turn(1, "ada", input(Workplace::Shared));
    let bob = rig.turn(2, "bob", input(Workplace::Shared));
    windows(&ada).unwrap();

    let busy = bob.handle("desktop_stop", &json!({})).unwrap_err();
    assert!(busy.contains("in use by") && busy.contains("ADA"), "{busy}");
    assert_eq!(
        rig.docker.count("stop"),
        0,
        "busy shared desktop is not stopped"
    );
    let busy = bob.handle("desktop_restart", &json!({})).unwrap_err();
    assert!(busy.contains("in use by") && busy.contains("ADA"), "{busy}");
    assert_eq!(rig.docker.count("restart"), 0);

    // Starting is additive: Bob may join the shared desktop, then Ada cannot
    // stop it either while Bob is attached.
    let started = bob.handle("desktop_start", &json!({})).unwrap().text;
    assert!(started.contains("running"), "{started}");
    let busy = ada.handle("desktop_stop", &json!({})).unwrap_err();
    assert!(busy.contains("BOB"), "{busy}");
    bob.end();

    // Once nobody else uses it, stop succeeds; data is kept; start works again.
    let stopped = ada.handle("desktop_stop", &json!({})).unwrap().text;
    assert!(stopped.contains("Stopped the shared desktop"), "{stopped}");
    assert_eq!(rig.docker.count("rm"), 0);
    assert_eq!(rig.docker.count("volume"), 0);
    assert!(rig.root.path().join("shared").is_dir());
    let started = ada.handle("desktop_start", &json!({})).unwrap().text;
    assert!(started.contains("running"), "{started}");
    ada.end();
}

#[test]
fn power_tools_never_touch_this_pc() {
    let rig = rig();
    rig.docker.world(|w| w.running = false);
    rig.service.refresh();
    let mut automatic = input(Workplace::Automatic);
    automatic.bot.allow_host = true;
    automatic.bot.host_unattended = true;
    for (session, bot, case) in [(7, "ada", automatic), (8, "bob", input(Workplace::Host))] {
        let turn = rig.turn(session, bot, case);
        let started = turn.handle("desktop_start", &json!({})).unwrap().text;
        assert!(
            started.contains("this PC") && started.contains("nothing to start"),
            "{started}"
        );
        assert_eq!(turn.target(), None, "start does not open a host session");
        let stopped = turn.handle("desktop_stop", &json!({})).unwrap_err();
        assert!(stopped.contains("never stops"), "{stopped}");
        let restarted = turn.handle("desktop_restart", &json!({})).unwrap_err();
        assert!(restarted.contains("never stops"), "{restarted}");
    }
    for verb in ["run", "start", "stop", "restart", "rm", "volume"] {
        assert_eq!(rig.docker.count(verb), 0, "{verb}");
    }
    let log = rig.service.audit.recent(10);
    assert_eq!(log.len(), 6);
    assert!(log
        .iter()
        .any(|entry| entry.tool == "desktop_stop" && entry.target == "host" && !entry.ok));

    // Automatic without host permission names what is missing instead of
    // silently falling back or touching the PC.
    let turn = rig.turn(9, "cy", input(Workplace::Automatic));
    let error = turn.handle("desktop_start", &json!({})).unwrap_err();
    assert!(error.contains("may not use this PC"), "{error}");
    assert!(
        error.contains("Docker is installed but not running"),
        "{error}"
    );
    assert_eq!(turn.target(), None);
}

#[test]
fn automatic_fallback_matrix_and_private_limit() {
    let rig = rig();
    // 1) Automatic, Docker down, host allowed, attended: reaches this PC.
    rig.docker.world(|w| w.running = false);
    rig.service.refresh();
    let mut hosted = input(Workplace::Automatic);
    hosted.bot.allow_host = true;
    let turn = rig.turn(1, "ada", hosted.clone());
    let error = windows(&turn).unwrap_err();
    assert!(
        error.contains("Docker is installed but not running")
            && error.contains("not available in this process"),
        "{error}"
    );

    // 2) Unattended turns need the second permission.
    hosted.unattended = true;
    let turn = rig.turn(2, "ada", hosted.clone());
    let refused = windows(&turn).unwrap_err();
    assert!(refused.contains("may not use this PC"), "{refused}");
    hosted.bot.host_unattended = true;
    let turn = rig.turn(3, "ada", hosted);
    let allowed = windows(&turn).unwrap_err();
    assert!(
        allowed.contains("not available in this process"),
        "{allowed}"
    );

    // 3) Explicit choices never wander: Private/Shared stay Docker, Host stays
    // Host even when Docker is ready.
    for place in [Workplace::Private, Workplace::Shared] {
        let mut case = input(place);
        case.bot.allow_host = true;
        case.bot.host_unattended = true;
        let error = windows(&rig.turn(4, "ada", case)).unwrap_err();
        assert!(!error.contains("not available in this process"), "{error}");
        assert!(error.contains("not running"), "{error}");
    }
    let host = windows(&rig.turn(5, "ada", input(Workplace::Host))).unwrap_err();
    assert!(host.contains("not available in this process"), "{host}");

    // 4) Automatic with private limit reached goes to Shared, and a refreshed
    // snapshot is used even on a brand-new service instance.
    rig.docker.world(|w| w.running = true);
    rig.service.refresh();
    rig.service.configure(DesktopConfig {
        max_private: 1,
        ..rig.service.config()
    });
    windows(&rig.turn(6, "ada", input(Workplace::Automatic))).unwrap();
    // Same root (same owner id) and Docker world, brand-new empty snapshot.
    let fresh = DesktopService::start_with(
        rig.root.path().to_path_buf(),
        "native-code-test",
        Arc::new(rig.docker.clone()),
        Duration::from_millis(900),
    )
    .unwrap();
    fresh.configure(DesktopConfig {
        max_private: 1,
        ..fresh.config()
    });
    let bob = TurnRouter::new(
        fresh.clone(),
        None,
        TurnOwner {
            session: 7,
            bot: "bob".into(),
            name: "BOB".into(),
        },
        input(Workplace::Automatic),
    )
    .with_screen_wait(Duration::from_millis(40));
    windows(&bob).unwrap();
    assert_eq!(bob.target(), Some(DesktopTarget::Shared));
    assert_eq!(
        rig.docker.world(|w| w
            .containers
            .values()
            .filter(|c| c.labels[docker::LABEL_KIND] == "private")
            .count()),
        1,
        "private limit respected on a cold cache"
    );
    assert!(!windows(&bob).unwrap().is_empty());
    bob.end();
}
