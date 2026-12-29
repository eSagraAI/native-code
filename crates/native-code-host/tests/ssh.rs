//! Adds a machine exactly as Settings → Connections does, over real SSH, with
//! a package from `scripts/package-host.sh`. `scripts/test-host-ssh.sh` runs
//! it in containers; it also takes a real machine:
//!
//! NATIVE_CODE_TEST_SSH_TARGET=me@mac NATIVE_CODE_HOST_PACKAGE_DIR=dist/host \
//!   cargo test -p native-code-host --test ssh
use native_code_core::remote::{Connections, Machine};
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

fn setting(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// Follows a setup the way the settings page does.
fn follow(connections: &Arc<Connections>, job: &str) -> Machine {
    let deadline = Instant::now() + Duration::from_secs(600);
    let mut shown = String::new();
    loop {
        let view = connections.ssh_poll(job).unwrap();
        if view.message != shown {
            println!("{}", view.message);
            shown = view.message.clone();
        }
        if let Some(prompt) = view.prompt {
            let answer = if prompt.confirm {
                println!("trusting: {}", prompt.message.trim());
                "yes".to_owned()
            } else {
                setting("NATIVE_CODE_TEST_SSH_ANSWER").expect("SSH asked for a password")
            };
            connections.ssh_answer(job, &prompt.id, answer).unwrap();
        }
        if view.done {
            assert_eq!(view.error, None);
            return view.machine.unwrap();
        }
        assert!(Instant::now() < deadline, "setup took too long");
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn describe(connections: &Connections, machine: &Machine) -> Value {
    connections
        .request(&machine.id, "environment.describe", json!({}))
        .unwrap()
}

fn main() {
    // SSH runs this program again to ask for host keys and passwords.
    if let Some(code) = native_code_core::remote::ssh_askpass::maybe_run() {
        std::process::exit(code);
    }
    let Some(target) = setting("NATIVE_CODE_TEST_SSH_TARGET") else {
        println!("skipped: NATIVE_CODE_TEST_SSH_TARGET names no machine to add");
        return;
    };
    let port = setting("NATIVE_CODE_TEST_SSH_PORT").map(|port| port.parse().unwrap());
    let identity = setting("NATIVE_CODE_TEST_SSH_KEY").unwrap_or_default();
    let desktop = tempfile::tempdir().unwrap();
    let connections = Arc::new(Connections::new(desktop.path()));

    let started = Instant::now();
    let job = connections
        .ssh_begin(target.clone(), String::new(), port, &identity)
        .unwrap();
    let machine = follow(&connections, &job);
    println!("added in {:.1?}", started.elapsed());
    let first = describe(&connections, &machine);
    println!("{first:#}");
    assert_eq!(first["hostVersion"], env!("CARGO_PKG_VERSION"));
    assert_eq!(first["policy"], json!({"bots":false,"computer":false}));

    let home = connections
        .request(&machine.id, "projects.browse", json!({}))
        .unwrap();
    println!("{home:#}");

    // Closing the app takes its tunnel along, never the host.
    connections.shutdown();
    drop(connections);
    let connections = Arc::new(Connections::new(desktop.path()));
    let job = connections.ssh_reconnect(&machine.id, false).unwrap();
    assert_eq!(follow(&connections, &job).id, machine.id);
    assert_eq!(
        describe(&connections, &machine)["environmentId"],
        first["environmentId"]
    );

    // Adding it again is the same machine, not a second one.
    let job = connections
        .ssh_begin(target, String::new(), port, &identity)
        .unwrap();
    assert_eq!(follow(&connections, &job).id, machine.id);
    assert_eq!(connections.list().unwrap().len(), 1);

    let job = connections.ssh_reconnect(&machine.id, true).unwrap();
    follow(&connections, &job);
    let updated = describe(&connections, &machine);
    assert_eq!(updated["environmentId"], first["environmentId"]);

    connections
        .request(&machine.id, "devices.revokeSelf", json!({}))
        .unwrap();
    let refused = connections
        .request(&machine.id, "environment.describe", json!({}))
        .unwrap_err();
    println!("after revoking: {refused}");
    connections.shutdown();
    println!("ok");
}
