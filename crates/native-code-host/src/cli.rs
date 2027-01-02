//! `native-code-host`, for people and for the SSH installer.
use crate::{
    engine::{Engine, Installed},
    home::{DEFAULT_PORT, Home},
    http::Http,
    machine,
    policy::Policy,
    rpc::{PROTOCOL, Rpc},
    service,
    store::Store,
};
use serde_json::{Value, json};
use std::sync::Arc;

const HELP: &str = "native-code-host: lets Native Code on another computer work on this one.

  pair [--name NAME] [--json]        print a pairing code that works once, for 10 minutes
  service install [--port PORT]      start the host now and at every login
  service status|restart|uninstall   look after that service
  connection-info                    print how to reach the host, as JSON
  devices [revoke ID]                list or remove paired computers
  allow bots|computer                let Bots work here, or agents use this desktop
  deny bots|computer                 take that permission back
  audit [LIMIT]                      print what paired computers and Bots did
  serve [--port PORT] [--relay|--no-relay]
                                     run the host in this terminal; enrolled hosts also connect to the relay
  relay key [--rotate] [--json]      print the host's relay public key (generates it once)
  relay enroll --id ID --token TOKEN [--url URL] [--json]
                                     store the relay machine id, token and key
  relay status [--json]              show relay enrollment and whether it is running
  relay unlink [--json]              forget the relay enrollment and key
  --version

The host listens on 127.0.0.1 for SSH/Tailscale and can also connect to the
Native Code relay (wss://relay.nativecode.zeryn.pro) with an enrolled machine.";

fn option(args: &[String], name: &str) -> Result<Option<String>, String> {
    let Some(at) = args.iter().position(|arg| arg == name) else {
        return Ok(None);
    };
    args.get(at + 1)
        .filter(|value| !value.starts_with("--"))
        .cloned()
        .map(Some)
        .ok_or_else(|| format!("{name} needs a value"))
}

fn port(args: &[String]) -> Result<u16, String> {
    match option(args, "--port")? {
        None => Ok(DEFAULT_PORT),
        Some(port) => port
            .parse()
            .ok()
            .filter(|port| *port >= 1024)
            .ok_or_else(|| "Choose a port between 1024 and 65535".into()),
    }
}

fn print(value: &Value) {
    println!("{value:#}");
}

/// Runs one command. `None` when the arguments name none of the host's own.
pub fn run(args: &[String]) -> Option<Result<(), String>> {
    let command = args.first().map_or("--help", String::as_str);
    let rest = args.get(1..).unwrap_or_default();
    let result = match command {
        "--version" | "-V" => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "--help" | "-h" | "help" => {
            println!("{HELP}");
            Ok(())
        }
        "serve" => serve_command(rest),
        "relay" => relay_command(rest),
        "pair" => pair(rest),
        "connection-info" => connection_info(),
        "service" => manage(rest),
        "devices" => devices(rest),
        "allow" | "deny" => allow(command == "allow", rest),
        "audit" => audit(rest),
        _ => return None,
    };
    Some(result)
}

fn open() -> Result<(Home, Store), String> {
    let home = Home::open(None)?;
    let store = Store::open(&home.database())?;
    Ok((home, store))
}

fn pair(args: &[String]) -> Result<(), String> {
    let (home, store) = open()?;
    let name = option(args, "--name")?.unwrap_or_else(|| "Native Code".into());
    let (code, expires) = store.issue_pairing(&name)?;
    if args.iter().any(|arg| arg == "--json") {
        println!("{}", json!({"code":code,"expiresAt":expires}));
        return Ok(());
    }
    println!("Pairing code for {name}: {code}\nIt works once and expires in 10 minutes.");
    if service::running(&home).is_none() {
        println!("The host is not running yet. Start it with: native-code-host service install");
    }
    Ok(())
}

fn connection_info() -> Result<(), String> {
    let (home, store) = open()?;
    let running = service::running(&home).ok_or("The host is not running")?;
    println!(
        "{}",
        json!({
            "protocolVersion": PROTOCOL,
            "environmentId": store.environment_id,
            "name": machine::name(),
            "platform": std::env::consts::OS,
            "osVersion": machine::os_version(),
            "hostVersion": running.version,
            "port": running.port,
        })
    );
    Ok(())
}

fn manage(args: &[String]) -> Result<(), String> {
    let home = Home::open(None)?;
    let status = match args.first().map_or("status", String::as_str) {
        "install" => service::install(&home, port(args)?)?,
        "restart" => service::restart(&home)?,
        "uninstall" => service::uninstall(&home)?,
        "status" => service::status(&home)?,
        _ => return Err("Use service install, status, restart or uninstall".into()),
    };
    print(&status);
    Ok(())
}

fn devices(args: &[String]) -> Result<(), String> {
    let (_, store) = open()?;
    match args {
        [] => print(&json!(store.devices()?)),
        [action, id] if action == "revoke" => {
            if !store.revoke_device(id)? {
                return Err("No paired computer has that ID".into());
            }
            store.audit("revoke", &json!({"device":id,"by":"cli"}))?;
            println!("Removed. That computer has to pair again.");
        }
        _ => return Err("Use devices, or devices revoke ID".into()),
    }
    Ok(())
}

fn allow(allowed: bool, args: &[String]) -> Result<(), String> {
    let (_, store) = open()?;
    let mut policy = Policy::load(&store)?;
    match args.first().map(String::as_str) {
        Some("bots") => policy.bots = allowed,
        Some("computer") => policy.computer = allowed,
        _ => return Err("Choose bots or computer".into()),
    }
    policy.save(&store, "cli")?;
    print(&json!(policy));
    Ok(())
}

fn audit(args: &[String]) -> Result<(), String> {
    let (_, store) = open()?;
    let limit = args.first().and_then(|limit| limit.parse().ok());
    for row in store.audited(limit.unwrap_or(100))? {
        println!("{row}");
    }
    Ok(())
}

/// Shared services agents' tools expect, kept inside the host's own folder.
fn prepare(home: &Home) -> Result<(), String> {
    use native_code_core::{browser, computer, control, skills, web};
    skills::library::init_global(home.root.join("skills"));
    control::init_global(&home.root);
    browser::init_global(home.root.join("browser"))?;
    web::init_global(home.root.clone())?;
    computer::init_global(home.root.join("computer"))?;
    Ok(())
}

fn serve_command(args: &[String]) -> Result<(), String> {
    let port = port(args)?;
    let home = Home::open(None)?;
    let relay = if args.iter().any(|arg| arg == "--no-relay") {
        false
    } else {
        args.iter().any(|arg| arg == "--relay") || crate::relay::enrolled(&home)
    };
    serve(port, relay)
}

fn relay_command(args: &[String]) -> Result<(), String> {
    let home = Home::open(None)?;
    let action = args.first().map_or("status", String::as_str);
    let rest = args.get(1..).unwrap_or_default();
    let json = rest.iter().any(|arg| arg == "--json");
    let value = match action {
        "key" => crate::relay::key_command(&home, rest.iter().any(|arg| arg == "--rotate"))?,
        "enroll" => {
            let id = option(rest, "--id")?.ok_or("relay enroll needs --id <machine uuid>")?;
            let token =
                option(rest, "--token")?.ok_or("relay enroll needs --token <machine token>")?;
            let url = option(rest, "--url")?;
            crate::relay::enroll_command(&home, &id, &token, url.as_deref())?
        }
        "status" => crate::relay::status_command(&home)?,
        "unlink" => crate::relay::unlink_command(&home)?,
        _ => return Err("Use relay key, enroll, status or unlink".into()),
    };
    if json {
        println!("{value}");
    } else {
        print(&value);
    }
    Ok(())
}

fn serve(port: u16, relay: bool) -> Result<(), String> {
    let home = Home::open(None)?;
    let _owner = home.own()?;
    let _ = std::fs::remove_file(home.running());
    let path = native_code_core::scm::terminal_search_path();
    // SAFETY: nothing else has started a thread yet.
    unsafe { std::env::set_var("PATH", path) };
    prepare(&home)?;
    let engine = Engine::start(home.clone(), Arc::new(Installed))?;
    let rpc = Rpc::new(engine.clone());
    let relay_rpc = rpc.clone();
    let http = Http::bind(rpc, port)?;
    service::announce(&home, http.port())?;
    crate::log::write(&format!(
        "Native Code Host {} listens on 127.0.0.1:{}",
        env!("CARGO_PKG_VERSION"),
        http.port()
    ));
    stop_on_signal(&http)?;
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let relay_thread = if relay {
        let home = home.clone();
        let stop = stop.clone();
        Some(
            std::thread::Builder::new()
                .name("nc-host-relay".into())
                .spawn(move || {
                    if let Err(error) = crate::relay::serve(&home, relay_rpc, stop) {
                        crate::log::write(&format!("Relay stopped: {error}"));
                    }
                })
                .map_err(|error| error.to_string())?,
        )
    } else {
        None
    };
    http.serve();
    stop.store(true, std::sync::atomic::Ordering::Release);
    if let Some(thread) = relay_thread {
        let _ = thread.join();
    }
    crate::log::write("Stopping");
    engine.close();
    let _ = std::fs::remove_file(home.running());
    Ok(())
}

#[cfg(unix)]
fn stop_on_signal(http: &Arc<Http>) -> Result<(), String> {
    use signal_hook::consts::{SIGINT, SIGTERM};
    let mut signals = signal_hook::iterator::Signals::new([SIGINT, SIGTERM])
        .map_err(|error| error.to_string())?;
    let http = http.clone();
    std::thread::spawn(move || {
        if signals.forever().next().is_some() {
            http.stop();
        }
    });
    Ok(())
}

#[cfg(windows)]
fn stop_on_signal(http: &Arc<Http>) -> Result<(), String> {
    let http = http.clone();
    crate::windows::on_console_stop(move || http.stop())
}

#[cfg(not(any(unix, windows)))]
fn stop_on_signal(_: &Arc<Http>) -> Result<(), String> {
    Ok(())
}
