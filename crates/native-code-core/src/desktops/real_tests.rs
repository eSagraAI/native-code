//! The same feature against a real Docker engine. Ignored by default: it builds
//! the desktop image when missing and runs `native-code-test-*` containers,
//! which it removes even when it fails.
//!
//! `cargo test -p native-code-core --lib desktops::real -- --ignored --nocapture`
use super::{
    docker,
    place::{BotWorkplace, DesktopTarget, PolicyInput, Workplace},
    router::{TurnOwner, TurnRouter},
    service::DesktopService,
    ContainerState, DockerReadiness,
};
use crate::capabilities::{resolve, GlobalCapabilities};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    sync::Arc,
    time::{Duration, Instant},
};

struct Rig {
    service: Arc<DesktopService>,
    _root: tempfile::TempDir,
}

impl Drop for Rig {
    fn drop(&mut self) {
        for desktop in self.service.refresh().desktops {
            let gone = self.service.remove(&desktop.name);
            eprintln!("clean up {}: {gone:?}", desktop.name);
        }
        self.service.shutdown();
    }
}

fn turn(service: &Arc<DesktopService>, session: i64, bot: &str, place: Workplace) -> TurnRouter {
    TurnRouter::new(
        service.clone(),
        None,
        TurnOwner {
            session,
            bot: bot.into(),
            name: bot.to_uppercase(),
        },
        PolicyInput {
            bot: BotWorkplace {
                place: Some(place),
                ..Default::default()
            },
            default: Workplace::Automatic,
            capabilities: resolve(
                GlobalCapabilities {
                    computer: false,
                    ..Default::default()
                },
                Default::default(),
                None,
            ),
            unattended: true,
            docker: DockerReadiness::Unknown,
            sandbox_connected: false,
            private_full: false,
        },
    )
    .with_screen_wait(Duration::from_millis(300))
}

fn call(turn: &TurnRouter, tool: &str, args: Value) -> String {
    let started = Instant::now();
    let reply = turn
        .handle(tool, &args)
        .unwrap_or_else(|error| panic!("{tool} {args}: {error}"));
    eprintln!("{tool}: {:?}", started.elapsed());
    reply.text
}

/// Opens Firefox at a page of its own folder and waits until its window is there.
fn open_page(turn: &TurnRouter, title: &str) -> String {
    let html = format!("<title>{title}</title><body style=background:red>{title}");
    let folder = call(
        turn,
        "desktop_exec",
        json!({"command": format!("echo '{html}' > page.html; pwd")}),
    );
    let folder = folder.lines().find(|line| line.starts_with('/')).unwrap();
    call(
        turn,
        "computer_launch",
        json!({"name": "firefox", "urls": [format!("file://{folder}/page.html")]}),
    );
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        let windows = turn.handle("computer_windows", &json!({})).unwrap().text;
        if windows.contains(title) {
            return windows;
        }
        assert!(Instant::now() < deadline, "no window: {windows}");
        std::thread::sleep(Duration::from_millis(400));
    }
}

#[test]
#[ignore = "needs a running Docker engine; about a minute"]
fn a_real_engine_runs_private_and_shared_desktops() {
    let root = tempfile::tempdir().unwrap();
    let rig = Rig {
        service: DesktopService::start_with(
            root.path().to_path_buf(),
            "native-code-test",
            Arc::new(docker::CliRunner::default()),
            Duration::from_secs(60),
        )
        .unwrap(),
        _root: root,
    };
    let service = &rig.service;
    let overview = service.refresh();
    assert_eq!(overview.engine.problem(), None);
    if overview.image.is_none() {
        let started = Instant::now();
        service.build_image(&|_| {}).unwrap();
        eprintln!("image built in {:?}", started.elapsed());
    }

    // A private desktop: nothing exists until the first call.
    assert!(service.refresh().desktops.is_empty());
    let ada = turn(service, 1, "ada", Workplace::Private);
    let started = Instant::now();
    call(&ada, "computer_windows", json!({}));
    eprintln!("private desktop ready in {:?}", started.elapsed());
    let name = service.container_name(DesktopTarget::Private, "ada");
    assert_eq!(name, "native-code-test-bot-ada");
    assert_eq!(
        service.refresh().find(&name).unwrap().state,
        ContainerState::Running
    );
    open_page(&ada, "Private page");
    call(
        &ada,
        "desktop_exec",
        json!({"command": "echo from-the-desktop > note.txt; id -un; pwd"}),
    );
    let note = rig._root.path().join("private/ada/note.txt");
    assert_eq!(
        std::fs::read_to_string(&note).unwrap().trim(),
        "from-the-desktop",
        "its folder is on this computer"
    );
    let status = call(&ada, "desktop_status", json!({}));
    for needle in [
        "power: running",
        "last used:",
        "idle limit:",
        "private desktops: 1 of 3 running",
    ] {
        assert!(status.contains(needle), "missing {needle:?} in {status}");
    }
    std::thread::sleep(Duration::from_secs(1));
    let frame = service.thumbnail(&name).unwrap();
    let (w, h) = (frame.width as usize, frame.height as usize);
    let middle = (h * 3 / 5 * w + w / 2) * 4;
    eprintln!(
        "screen {w}x{h}, middle {:?}",
        &frame.rgba[middle..middle + 4]
    );
    if let Some(folder) = std::env::var_os("NATIVE_CODE_SMOKE_DIR") {
        image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba)
            .unwrap()
            .save(std::path::Path::new(&folder).join("private.png"))
            .unwrap();
    }

    // The viewer answers on this computer only.
    let url = service.viewer_url(&name).unwrap();
    let port = url["http://127.0.0.1:".len()..]
        .split('/')
        .next()
        .unwrap()
        .to_owned();
    let mut stream = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .write_all(b"GET /vnc.html HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n")
        .unwrap();
    let mut head = [0; 64];
    let read = stream.read(&mut head).unwrap();
    assert!(String::from_utf8_lossy(&head[..read]).contains("200"));

    // Agent power tools: stop keeps the volume and the folder, start resumes,
    // restart keeps the data across the restart.
    let stopped = call(&ada, "desktop_stop", json!({}));
    assert!(stopped.contains("Stopped the private desktop"), "{stopped}");
    assert_eq!(
        service.refresh().find(&name).unwrap().state,
        ContainerState::Stopped
    );
    assert_eq!(
        std::fs::read_to_string(&note).unwrap().trim(),
        "from-the-desktop",
        "desktop_stop keeps the Bot's folder"
    );
    let stopped_status = call(&ada, "desktop_status", json!({}));
    assert!(
        stopped_status.contains("power: stopped"),
        "{stopped_status}"
    );
    assert!(
        stopped_status.contains("stopped with desktop_stop"),
        "{stopped_status}"
    );
    let started = call(&ada, "desktop_start", json!({}));
    assert!(started.contains("running"), "{started}");
    let restarted = call(&ada, "desktop_restart", json!({}));
    assert!(
        restarted.contains("Restarted the private desktop"),
        "{restarted}"
    );
    let inside = call(&ada, "desktop_exec", json!({"command": "cat note.txt"}));
    assert_eq!(
        inside.trim(),
        "from-the-desktop",
        "desktop_stop and desktop_restart keep /workspace data"
    );
    let stopped_again = call(&ada, "desktop_stop", json!({}));
    assert!(
        stopped_again.contains("Stopped the private desktop"),
        "{stopped_again}"
    );
    let already = call(&ada, "desktop_stop", json!({}));
    assert!(already.contains("already stopped"), "{already}");
    ada.end();

    // The home survives a stop; the turn starts it again.
    service.stop(&name).unwrap();
    assert!(!service.refresh().find(&name).unwrap().state.is_up());
    let ada = turn(service, 1, "ada", Workplace::Private);
    call(&ada, "computer_windows", json!({}));
    ada.end();
    service.stop(&name).unwrap();

    // One shared desktop: one Bot at a time, and the next one finds it clean.
    let ada = turn(service, 2, "ada", Workplace::Shared);
    let bob = turn(service, 3, "bob", Workplace::Shared);
    open_page(&ada, "Ada secret");
    let busy = bob.handle("computer_windows", &json!({})).unwrap_err();
    assert!(busy.contains("in use by ADA"), "{busy}");
    let shell = call(&bob, "desktop_exec", json!({"command": "pwd"}));
    assert!(shell.contains("/workspace/bob"), "{shell}");
    // Shared power tools refuse while another Bot uses the screen, naming who.
    let busy_stop = bob.handle("desktop_stop", &json!({})).unwrap_err();
    assert!(
        busy_stop.contains("in use by") && busy_stop.contains("ADA"),
        "{busy_stop}"
    );
    let busy_restart = bob.handle("desktop_restart", &json!({})).unwrap_err();
    assert!(
        busy_restart.contains("in use by") && busy_restart.contains("ADA"),
        "{busy_restart}"
    );
    assert_eq!(
        service
            .refresh()
            .find(&service.container_name(DesktopTarget::Shared, ""))
            .unwrap()
            .state,
        ContainerState::Running
    );
    ada.end();
    let started = Instant::now();
    let windows = call(&bob, "computer_windows", json!({}));
    eprintln!("handed over in {:?}", started.elapsed());
    assert!(!windows.contains("Ada secret"), "{windows}");
    let page = open_page(&bob, "Bob page");
    assert!(!page.contains("Ada secret"), "{page}");
    // Restart/stop on the shared desktop work while this Bot is its only user.
    let stopped = call(&bob, "desktop_stop", json!({}));
    assert!(stopped.contains("Stopped the shared desktop"), "{stopped}");
    assert_eq!(
        service
            .refresh()
            .find(&service.container_name(DesktopTarget::Shared, ""))
            .unwrap()
            .state,
        ContainerState::Stopped
    );
    let started = call(&bob, "desktop_start", json!({}));
    assert!(started.contains("running"), "{started}");
    let restarted = call(&bob, "desktop_restart", json!({}));
    assert!(
        restarted.contains("Restarted the shared desktop"),
        "{restarted}"
    );
    bob.end();

    let shared = service.container_name(DesktopTarget::Shared, "");
    service.remove(&shared).unwrap();
    service.remove(&name).unwrap();
    assert!(service.refresh().desktops.is_empty());
    let log = service.audit.recent(50);
    assert!(log.iter().any(|entry| entry.target == "shared"));
}
