//! Local TCP mock servers for integration tests: a line-based IMAP4rev1
//! server (LOGIN, LIST, SELECT, UID FETCH/STORE/COPY/EXPUNGE, APPEND,
//! NOOP, LOGOUT) and an SMTP server (EHLO, AUTH PLAIN/LOGIN, MAIL, RCPT,
//! DATA, NOOP, QUIT). Both run on 127.0.0.1 with an ephemeral port and
//! keep their state inspectable from the test.
#![cfg(test)]

use base64::Engine;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How the mock server answers RFC 2177 IDLE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdleMode {
    /// Advertise IDLE and wait for `DONE`, pushing untagged EXISTS updates.
    Supported,
    /// Do not advertise IDLE; the command is rejected.
    Unsupported,
    /// Advertise IDLE but reject the command (tests polling fallback).
    Rejected,
}

fn is_read_timeout(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

#[derive(Clone, Debug)]
pub struct MockMessage {
    pub uid: u32,
    pub flags: Vec<String>,
    pub raw: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct MockFolder {
    pub name: String,
    pub attributes: Vec<String>,
    pub uid_validity: u32,
    /// Monotonic next UID (RFC 3501: UIDs are never reused, even after
    /// expunging the newest message).
    pub next_uid: u32,
    pub messages: Vec<MockMessage>,
}

impl MockFolder {
    pub fn new(name: &str, attributes: &[&str], uid_validity: u32) -> Self {
        Self {
            name: name.into(),
            attributes: attributes.iter().map(|a| a.to_string()).collect(),
            uid_validity,
            next_uid: 1,
            messages: Vec::new(),
        }
    }

    pub fn with_message(mut self, message: MockMessage) -> Self {
        self.next_uid = self.next_uid.max(message.uid.saturating_add(1));
        self.messages.push(message);
        self
    }
}

/// Builds a simple plain-text RFC 822 message for fixtures.
pub fn fixture_message(
    uid: u32,
    from: &str,
    subject: &str,
    body: &str,
    flags: &[&str],
) -> MockMessage {
    let raw = format!(
        "From: {from}\r\nTo: user@example.com\r\nSubject: {subject}\r\nDate: Tue, 1 Jul 2025 10:00:00 +0000\r\nMessage-ID: <m{uid}@example.com>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n"
    );
    MockMessage {
        uid,
        flags: flags.iter().map(|f| f.to_string()).collect(),
        raw: raw.into_bytes(),
    }
}

fn split_header(raw: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let marker = b"\r\n\r\n";
    match raw
        .windows(marker.len())
        .position(|window| window == marker)
    {
        Some(position) => (
            raw[..position + marker.len()].to_vec(),
            raw[position + marker.len()..].to_vec(),
        ),
        None => (raw.to_vec(), Vec::new()),
    }
}

fn unquote(token: &str) -> String {
    token
        .trim()
        .trim_start_matches('"')
        .trim_end_matches('"')
        .to_owned()
}

/// True when `uid` belongs to an IMAP sequence set like `1:*`, `3:7`,
/// `1,2,3` or `5`.
fn uid_in_set(uid: u32, set: &str) -> bool {
    for part in set.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once(':') {
            let parse = |token: &str| -> u32 {
                if token.trim() == "*" {
                    u32::MAX
                } else {
                    token.trim().parse().unwrap_or(0)
                }
            };
            let a = parse(a);
            let b = parse(b);
            let (low, high) = if a <= b { (a, b) } else { (b, a) };
            if uid >= low && uid <= high {
                return true;
            }
        } else if part == "*" || part.parse::<u32>().ok() == Some(uid) {
            return true;
        }
    }
    false
}

struct ImapState {
    folders: Vec<MockFolder>,
    username: String,
    secret: String,
    commands: Vec<String>,
    idle_mode: IdleMode,
    /// Advertise RFC 6851 MOVE and implement UID MOVE for the happy path.
    move_supported: bool,
    /// Reject new connections and drop existing ones while true.
    outage: bool,
    /// An `add_message`/`set_flags` change waiting to be pushed to IDLE.
    idle_pending: bool,
    /// Connections currently parked in IDLE.
    idle_active: usize,
    /// Duplicate handles used to unblock connections on shutdown/outage.
    sockets: Vec<TcpStream>,
}

pub struct MockImapServer {
    addr: SocketAddr,
    state: Arc<Mutex<ImapState>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockImapServer {
    pub fn start(folders: Vec<MockFolder>, username: &str, password: &str) -> Self {
        Self::start_with_mode(folders, username, password, IdleMode::Supported)
    }

    pub fn start_with_mode(
        folders: Vec<MockFolder>,
        username: &str,
        password: &str,
        idle_mode: IdleMode,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock imap");
        let addr = listener.local_addr().expect("addr");
        let state = Arc::new(Mutex::new(ImapState {
            folders,
            username: username.into(),
            secret: password.into(),
            commands: Vec::new(),
            idle_mode,
            move_supported: false,
            outage: false,
            idle_pending: false,
            idle_active: 0,
            sockets: Vec::new(),
        }));
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_state = state.clone();
        let thread_shutdown = shutdown.clone();
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if thread_shutdown.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { break };
                // One thread per connection so a long-lived IDLE session
                // never blocks the pooled operations or another account.
                if let Ok(clone) = stream.try_clone() {
                    if let Ok(mut state) = thread_state.lock() {
                        state.sockets.push(clone);
                    }
                }
                let state = thread_state.clone();
                let shutdown = thread_shutdown.clone();
                std::thread::spawn(move || handle_imap_connection(stream, &state, &shutdown));
            }
        });
        Self {
            addr,
            state,
            shutdown,
            handle: Some(handle),
        }
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn commands(&self) -> Vec<String> {
        self.state.lock().expect("state").commands.clone()
    }

    /// Advertises the MOVE extension so the atomic-move client path is used.
    pub fn with_move(self) -> Self {
        self.state.lock().expect("state").move_supported = true;
        self
    }

    /// Removes a message from a folder on the server, simulating another
    /// client deleting or moving it (no IDLE notification is sent).
    pub fn remove_message(&self, folder: &str, uid: u32) {
        let mut state = self.state.lock().expect("state");
        if let Some(target) = state
            .folders
            .iter_mut()
            .find(|f| f.name.eq_ignore_ascii_case(folder))
        {
            target.messages.retain(|m| m.uid != uid);
        }
    }

    /// Waits until a client has parked in IDLE (used to make push tests
    /// deterministic instead of sleeping).
    pub fn wait_for_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if self.state.lock().expect("state").idle_active > 0 {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Simulates a server/network outage: existing sockets are dropped and
    /// new connections receive a BYE until `set_outage(false)`.
    pub fn set_outage(&self, outage: bool) {
        let sockets = {
            let mut state = self.state.lock().expect("state");
            state.outage = outage;
            if outage {
                std::mem::take(&mut state.sockets)
            } else {
                Vec::new()
            }
        };
        for socket in sockets {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }

    pub fn folder_messages(&self, name: &str) -> Vec<MockMessage> {
        self.state
            .lock()
            .expect("state")
            .folders
            .iter()
            .find(|folder| folder.name.eq_ignore_ascii_case(name))
            .map(|folder| folder.messages.clone())
            .unwrap_or_default()
    }

    pub fn set_flags(&self, folder: &str, uid: u32, flags: &[&str]) {
        let mut state = self.state.lock().expect("state");
        if let Some(target) = state
            .folders
            .iter_mut()
            .find(|f| f.name.eq_ignore_ascii_case(folder))
        {
            if let Some(message) = target.messages.iter_mut().find(|m| m.uid == uid) {
                message.flags = flags.iter().map(|f| f.to_string()).collect();
                state.idle_pending = true;
            }
        }
    }

    pub fn add_message(&self, folder: &str, message: MockMessage) {
        let mut state = self.state.lock().expect("state");
        if let Some(target) = state
            .folders
            .iter_mut()
            .find(|f| f.name.eq_ignore_ascii_case(folder))
        {
            target.messages.push(message);
            state.idle_pending = true;
        }
    }
}

impl Drop for MockImapServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        // Wake the accept loop so it can observe the shutdown flag.
        let _ = TcpStream::connect(self.addr);
        let sockets = {
            let mut state = self.state.lock().expect("state");
            std::mem::take(&mut state.sockets)
        };
        for socket in sockets {
            let _ = socket.shutdown(Shutdown::Both);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_imap_connection(
    stream: TcpStream,
    state: &Arc<Mutex<ImapState>>,
    shutdown: &Arc<AtomicBool>,
) {
    // Short read timeout so the handler notices shutdown and outage even
    // when no command is in flight, while partial lines stay buffered.
    let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let mut writer = match stream.try_clone() {
        Ok(writer) => writer,
        Err(_) => return,
    };
    if state.lock().expect("state").outage {
        let _ = writer.write_all(b"* BYE Mock IMAP unavailable\r\n");
        let _ = writer.flush();
        return;
    }
    let mut reader = BufReader::new(stream);
    if writer.write_all(b"* OK Mock IMAP4rev1 ready\r\n").is_err() {
        return;
    }
    let _ = writer.flush();
    let mut selected: Option<String> = None;
    let mut pending = String::new();
    loop {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        match reader.read_line(&mut pending) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) if is_read_timeout(&error) => continue,
            Err(_) => break,
        }
        let line = pending.trim_end_matches(['\r', '\n']).to_owned();
        pending.clear();
        if line.is_empty() {
            continue;
        }
        if state.lock().expect("state").outage {
            let _ = writer.write_all(b"* BYE Mock IMAP unavailable\r\n");
            let _ = writer.flush();
            break;
        }
        state.lock().expect("state").commands.push(line.clone());
        let mut parts = line.splitn(2, ' ');
        let tag = parts.next().unwrap_or("").to_owned();
        let rest = parts.next().unwrap_or("").to_owned();
        let mut command_parts = rest.splitn(2, ' ');
        let command = command_parts.next().unwrap_or("").to_ascii_uppercase();
        let args = command_parts.next().unwrap_or("").to_owned();

        // APPEND carries a literal: read the bytes after the continuation.
        if command == "APPEND" {
            let Some(open) = args.rfind('{') else {
                let _ = writer.write_all(format!("{tag} BAD Missing literal\r\n").as_bytes());
                continue;
            };
            let len: usize = args[open + 1..].trim_end_matches('}').parse().unwrap_or(0);
            let folder = unquote(args.split_whitespace().next().unwrap_or(""));
            let flags = parse_flag_list(&args);
            if writer.write_all(b"+ OK send message\r\n").is_err() {
                break;
            }
            let _ = writer.flush();
            let mut content = vec![0u8; len];
            if reader.read_exact(&mut content).is_err() {
                break;
            }
            // Trailing CRLF after the literal.
            let mut crlf = [0u8; 2];
            let _ = reader.read_exact(&mut crlf);
            let uid = {
                let mut state = state.lock().expect("state");
                let uid = if let Some(target) = state
                    .folders
                    .iter_mut()
                    .find(|f| f.name.eq_ignore_ascii_case(&folder))
                {
                    let uid = target.next_uid;
                    target.next_uid = target.next_uid.saturating_add(1);
                    target.messages.push(MockMessage {
                        uid,
                        flags,
                        raw: content,
                    });
                    uid
                } else {
                    1
                };
                uid
            };
            let _ = writer
                .write_all(format!("{tag} OK [APPENDUID 1 {uid}] Append completed\r\n").as_bytes());
            let _ = writer.flush();
            continue;
        }

        match command.as_str() {
            "CAPABILITY" => {
                let capabilities: String = {
                    let guard = state.lock().expect("state");
                    let base = "IMAP4rev1 UIDPLUS AUTH=PLAIN";
                    let idle = match guard.idle_mode {
                        IdleMode::Supported | IdleMode::Rejected => " IDLE",
                        IdleMode::Unsupported => "",
                    };
                    let moving = if guard.move_supported { " MOVE" } else { "" };
                    format!("{base}{idle}{moving}")
                };
                let _ = writer.write_all(
                    format!("* CAPABILITY {capabilities}\r\n{tag} OK Capability completed\r\n")
                        .as_bytes(),
                );
            }
            "NOOP" => {
                let _ = writer.write_all(format!("{tag} OK NOOP completed\r\n").as_bytes());
            }
            "IDLE" => {
                let idle_mode = state.lock().expect("state").idle_mode;
                if idle_mode != IdleMode::Supported {
                    let _ = writer.write_all(format!("{tag} BAD IDLE not allowed\r\n").as_bytes());
                } else {
                    state.lock().expect("state").idle_active += 1;
                    let _ = writer.write_all(b"+ idling\r\n");
                    let _ = writer.flush();
                    handle_idle(
                        &mut reader,
                        &mut writer,
                        state,
                        shutdown,
                        &tag,
                        selected.as_deref(),
                        &mut pending,
                    );
                    state.lock().expect("state").idle_active -= 1;
                    continue;
                }
            }
            "LOGIN" => {
                let credentials: Vec<String> = args.split_whitespace().map(unquote).collect();
                let ok = {
                    let state = state.lock().expect("state");
                    credentials.len() >= 2
                        && credentials[0] == state.username
                        && credentials[1] == state.secret
                };
                if ok {
                    let _ = writer.write_all(
                        format!("{tag} OK [CAPABILITY IMAP4rev1 UIDPLUS] Login completed\r\n")
                            .as_bytes(),
                    );
                } else {
                    let _ = writer.write_all(
                        format!("{tag} NO [AUTHENTICATIONFAILED] Invalid credentials\r\n")
                            .as_bytes(),
                    );
                }
            }
            "LIST" | "LSUB" => {
                let folders: Vec<(String, Vec<String>)> = {
                    let state = state.lock().expect("state");
                    state
                        .folders
                        .iter()
                        .map(|folder| (folder.name.clone(), folder.attributes.clone()))
                        .collect()
                };
                for (name, attributes) in folders {
                    let mut all = attributes.clone();
                    all.push("\\HasNoChildren".into());
                    let _ = writer.write_all(
                        format!("* {} ({}) \"/\" \"{}\"\r\n", command, all.join(" "), name)
                            .as_bytes(),
                    );
                }
                let _ = writer.write_all(format!("{tag} OK {} completed\r\n", command).as_bytes());
            }
            "SELECT" | "EXAMINE" => {
                let name = unquote(args.split_whitespace().next().unwrap_or(""));
                let folder = {
                    let state = state.lock().expect("state");
                    state
                        .folders
                        .iter()
                        .find(|folder| folder.name.eq_ignore_ascii_case(&name))
                        .cloned()
                };
                match folder {
                    Some(folder) => {
                        selected = Some(folder.name.clone());
                        let exists = folder.messages.len();
                        let uid_next = folder
                            .next_uid
                            .max(folder.messages.iter().map(|m| m.uid).max().unwrap_or(0) + 1);
                        let _ = writer.write_all(
                            format!(
                                "* FLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft)\r\n\
                                 * {exists} EXISTS\r\n\
                                 * 0 RECENT\r\n\
                                 * OK [UIDVALIDITY {}] Uid validity\r\n\
                                 * OK [UIDNEXT {uid_next}] Predicted next UID\r\n\
                                 {tag} OK [READ-WRITE] Select completed\r\n",
                                folder.uid_validity
                            )
                            .as_bytes(),
                        );
                    }
                    None => {
                        let _ =
                            writer.write_all(format!("{tag} NO No such mailbox\r\n").as_bytes());
                    }
                }
            }
            "UID" => {
                let mut sub_parts = args.splitn(2, ' ');
                let sub = sub_parts.next().unwrap_or("").to_ascii_uppercase();
                let sub_args = sub_parts.next().unwrap_or("").to_owned();
                match sub.as_str() {
                    "FETCH" => {
                        handle_uid_fetch(&mut writer, state, selected.as_deref(), &tag, &sub_args)
                    }
                    "SEARCH" => {
                        handle_uid_search(&mut writer, state, selected.as_deref(), &tag, &sub_args)
                    }
                    "MOVE" => {
                        handle_uid_move(&mut writer, state, selected.as_deref(), &tag, &sub_args)
                    }
                    "STORE" => {
                        handle_uid_store(&mut writer, state, selected.as_deref(), &tag, &sub_args)
                    }
                    "COPY" => {
                        handle_uid_copy(&mut writer, state, selected.as_deref(), &tag, &sub_args)
                    }
                    "EXPUNGE" => handle_expunge(
                        &mut writer,
                        state,
                        selected.as_deref(),
                        &tag,
                        Some(&sub_args),
                    ),
                    _ => {
                        let _ = writer
                            .write_all(format!("{tag} BAD Unknown UID command\r\n").as_bytes());
                    }
                }
            }
            "EXPUNGE" => handle_expunge(&mut writer, state, selected.as_deref(), &tag, None),
            "LOGOUT" => {
                let _ = writer.write_all(
                    format!("* BYE Logging out\r\n{tag} OK Logout completed\r\n").as_bytes(),
                );
                let _ = writer.flush();
                break;
            }
            _ => {
                let _ = writer.write_all(format!("{tag} BAD Unknown command\r\n").as_bytes());
            }
        }
        let _ = writer.flush();
    }
}

/// Parks a connection in IDLE until the client sends DONE or the socket
/// closes. Server-side changes (`add_message`/`set_flags`) push an untagged
/// EXISTS line while the client waits.
fn handle_idle(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    state: &Arc<Mutex<ImapState>>,
    shutdown: &Arc<AtomicBool>,
    tag: &str,
    selected: Option<&str>,
    pending: &mut String,
) {
    loop {
        if shutdown.load(Ordering::SeqCst) {
            return;
        }
        let notification = {
            let mut guard = state.lock().expect("state");
            if guard.outage {
                None
            } else if guard.idle_pending {
                guard.idle_pending = false;
                let exists = selected
                    .and_then(|name| {
                        guard
                            .folders
                            .iter()
                            .find(|folder| folder.name.eq_ignore_ascii_case(name))
                    })
                    .map(|folder| folder.messages.len())
                    .unwrap_or(0);
                Some(Some(exists))
            } else {
                None
            }
        };
        match notification {
            Some(Some(exists)) => {
                let _ = writer.write_all(format!("* {exists} EXISTS\r\n").as_bytes());
                let _ = writer.flush();
                continue;
            }
            Some(None) => {
                let _ = writer.write_all(b"* BYE Mock IMAP unavailable\r\n");
                let _ = writer.flush();
                return;
            }
            None => {}
        }
        match reader.read_line(pending) {
            Ok(0) => return,
            Ok(_) => {
                let line = pending.trim_end_matches(['\r', '\n']).trim().to_owned();
                pending.clear();
                if line.eq_ignore_ascii_case("DONE") {
                    let _ = writer.write_all(format!("{tag} OK IDLE terminated\r\n").as_bytes());
                    let _ = writer.flush();
                    return;
                }
            }
            Err(error) if is_read_timeout(&error) => continue,
            Err(_) => return,
        }
    }
}

fn parse_flag_list(args: &str) -> Vec<String> {
    match (args.find('('), args.rfind(')')) {
        (Some(open), Some(close)) if close > open => args[open + 1..close]
            .split_whitespace()
            .map(|flag| flag.to_owned())
            .collect(),
        _ => Vec::new(),
    }
}

fn selected_folder(state: &ImapState, name: Option<&str>) -> Option<MockFolder> {
    let name = name?;
    state
        .folders
        .iter()
        .find(|folder| folder.name.eq_ignore_ascii_case(name))
        .cloned()
}

fn handle_uid_fetch(
    writer: &mut TcpStream,
    state: &Arc<Mutex<ImapState>>,
    selected: Option<&str>,
    tag: &str,
    args: &str,
) {
    let mut parts = args.splitn(2, ' ');
    let set = parts.next().unwrap_or("").to_owned();
    let query = parts.next().unwrap_or("").to_owned();
    let Some(folder) = selected_folder(&state.lock().expect("state"), selected) else {
        let _ = writer.write_all(format!("{tag} BAD No folder selected\r\n").as_bytes());
        return;
    };
    let wants_flags = query.contains("FLAGS");
    let wants_size = query.contains("RFC822.SIZE");
    let wants_header = query.contains("BODY.PEEK[HEADER]")
        || query.contains("BODY[HEADER]")
        || query.contains("RFC822.HEADER");
    let wants_full = query.contains("BODY.PEEK[]") || query.contains("BODY[]");
    let text_limit = ["BODY.PEEK[TEXT]<0.", "BODY[TEXT]<0."]
        .iter()
        .find_map(|marker| {
            query.find(marker).and_then(|start| {
                let rest = &query[start + marker.len()..];
                let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
                digits.parse::<usize>().ok()
            })
        });
    for (index, message) in folder.messages.iter().enumerate() {
        if !uid_in_set(message.uid, &set) {
            continue;
        }
        let seq = index + 1;
        let mut response = format!("* {seq} FETCH (UID {}", message.uid);
        if wants_flags {
            response.push_str(&format!(" FLAGS ({})", message.flags.join(" ")));
        }
        if wants_size {
            response.push_str(&format!(" RFC822.SIZE {}", message.raw.len()));
        }
        let _ = writer.write_all(response.as_bytes());
        if wants_header {
            let (header, _) = split_header(&message.raw);
            let _ = writer.write_all(format!(" BODY[HEADER] {{{}}}\r\n", header.len()).as_bytes());
            let _ = writer.write_all(&header);
        }
        if let Some(limit) = text_limit {
            let (_, body) = split_header(&message.raw);
            let slice = &body[..body.len().min(limit)];
            let _ = writer.write_all(format!(" BODY[TEXT]<0> {{{}}}\r\n", slice.len()).as_bytes());
            let _ = writer.write_all(slice);
        }
        if wants_full {
            let _ = writer.write_all(format!(" BODY[] {{{}}}\r\n", message.raw.len()).as_bytes());
            let _ = writer.write_all(&message.raw);
        }
        let _ = writer.write_all(b")\r\n");
    }
    let _ = writer.write_all(format!("{tag} OK Fetch completed\r\n").as_bytes());
}

fn handle_uid_store(
    writer: &mut TcpStream,
    state: &Arc<Mutex<ImapState>>,
    selected: Option<&str>,
    tag: &str,
    args: &str,
) {
    let mut parts = args.splitn(2, ' ');
    let set = parts.next().unwrap_or("").to_owned();
    let operation = parts.next().unwrap_or("").to_owned();
    let adding = operation.trim_start().starts_with("+FLAGS");
    let removing = operation.trim_start().starts_with("-FLAGS");
    let flags = parse_flag_list(&operation);
    let mut responses = String::new();
    {
        let mut state = state.lock().expect("state");
        if let Some(name) = selected {
            if let Some(folder) = state
                .folders
                .iter_mut()
                .find(|folder| folder.name.eq_ignore_ascii_case(name))
            {
                for (index, message) in folder.messages.iter_mut().enumerate() {
                    if !uid_in_set(message.uid, &set) {
                        continue;
                    }
                    for flag in &flags {
                        if adding && !message.flags.contains(flag) {
                            message.flags.push(flag.clone());
                        } else if removing {
                            message.flags.retain(|existing| existing != flag);
                        } else if !adding && !removing {
                            message.flags = flags.clone();
                        }
                    }
                    responses.push_str(&format!(
                        "* {} FETCH (UID {} FLAGS ({}))\r\n",
                        index + 1,
                        message.uid,
                        message.flags.join(" ")
                    ));
                }
            }
        }
    }
    let _ = writer.write_all(responses.as_bytes());
    let _ = writer.write_all(format!("{tag} OK Store completed\r\n").as_bytes());
}

fn handle_uid_copy(
    writer: &mut TcpStream,
    state: &Arc<Mutex<ImapState>>,
    selected: Option<&str>,
    tag: &str,
    args: &str,
) {
    let mut parts = args.splitn(2, ' ');
    let set = parts.next().unwrap_or("").to_owned();
    let destination = unquote(parts.next().unwrap_or(""));
    let mut copied = 0usize;
    {
        let mut state = state.lock().expect("state");
        let source_messages: Vec<MockMessage> = selected
            .and_then(|name| {
                state
                    .folders
                    .iter()
                    .find(|folder| folder.name.eq_ignore_ascii_case(name))
            })
            .map(|folder| {
                folder
                    .messages
                    .iter()
                    .filter(|message| uid_in_set(message.uid, &set))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if let Some(target) = state
            .folders
            .iter_mut()
            .find(|folder| folder.name.eq_ignore_ascii_case(&destination))
        {
            let first_uid = target
                .next_uid
                .max(target.messages.iter().map(|m| m.uid).max().unwrap_or(0) + 1);
            for (offset, message) in source_messages.into_iter().enumerate() {
                target.messages.push(MockMessage {
                    uid: first_uid + offset as u32,
                    flags: message.flags.clone(),
                    raw: message.raw.clone(),
                });
                copied += 1;
            }
            target.next_uid = first_uid.saturating_add(copied as u32);
        }
    }
    if copied == 0 {
        let _ = writer.write_all(format!("{tag} NO Copy failed\r\n").as_bytes());
    } else {
        let _ = writer.write_all(format!("{tag} OK Copy completed\r\n").as_bytes());
    }
}

fn handle_uid_search(
    writer: &mut TcpStream,
    state: &Arc<Mutex<ImapState>>,
    selected: Option<&str>,
    tag: &str,
    args: &str,
) {
    let folder = selected_folder(&state.lock().expect("state"), selected);
    let Some(folder) = folder else {
        let _ = writer.write_all(format!("{tag} BAD No folder selected\r\n").as_bytes());
        return;
    };
    let query = args.trim().to_ascii_uppercase();
    let uids: Vec<String> = if query == "ALL" {
        folder.messages.iter().map(|m| m.uid.to_string()).collect()
    } else {
        Vec::new()
    };
    let line = if uids.is_empty() {
        "* SEARCH\r\n".to_owned()
    } else {
        format!("* SEARCH {}\r\n", uids.join(" "))
    };
    let _ = writer.write_all(line.as_bytes());
    let _ = writer.write_all(format!("{tag} OK Search completed\r\n").as_bytes());
}

fn handle_uid_move(
    writer: &mut TcpStream,
    state: &Arc<Mutex<ImapState>>,
    selected: Option<&str>,
    tag: &str,
    args: &str,
) {
    let mut parts = args.splitn(2, ' ');
    let set = parts.next().unwrap_or("").to_owned();
    let destination = unquote(parts.next().unwrap_or(""));
    let mut moved = 0usize;
    {
        let mut state = state.lock().expect("state");
        let source = state
            .folders
            .iter()
            .find(|folder| folder.name.eq_ignore_ascii_case(selected.unwrap_or("")))
            .map(|folder| folder.name.clone());
        if let Some(source_name) = source {
            let extracted: Vec<MockMessage> = {
                let folder = state
                    .folders
                    .iter_mut()
                    .find(|folder| folder.name.eq_ignore_ascii_case(&source_name))
                    .expect("source folder");
                let (moving, rest): (Vec<_>, Vec<_>) = folder
                    .messages
                    .drain(..)
                    .partition(|message| uid_in_set(message.uid, &set));
                folder.messages = rest;
                moving
            };
            if let Some(target) = state
                .folders
                .iter_mut()
                .find(|folder| folder.name.eq_ignore_ascii_case(&destination))
            {
                let first_uid = target
                    .next_uid
                    .max(target.messages.iter().map(|m| m.uid).max().unwrap_or(0) + 1);
                for (offset, message) in extracted.into_iter().enumerate() {
                    target.messages.push(MockMessage {
                        uid: first_uid + offset as u32,
                        flags: message.flags,
                        raw: message.raw,
                    });
                    moved += 1;
                }
                target.next_uid = first_uid.saturating_add(moved as u32);
            }
        }
    }
    if moved == 0 {
        let _ = writer.write_all(format!("{tag} NO Move failed\r\n").as_bytes());
    } else {
        let _ = writer.write_all(format!("{tag} OK Move completed\r\n").as_bytes());
    }
}

fn handle_expunge(
    writer: &mut TcpStream,
    state: &Arc<Mutex<ImapState>>,
    selected: Option<&str>,
    tag: &str,
    uid_set: Option<&str>,
) {
    let mut removed = 0usize;
    {
        let mut state = state.lock().expect("state");
        if let Some(name) = selected {
            if let Some(folder) = state
                .folders
                .iter_mut()
                .find(|folder| folder.name.eq_ignore_ascii_case(name))
            {
                let before = folder.messages.len();
                folder.messages.retain(|message| {
                    let deleted = message
                        .flags
                        .iter()
                        .any(|flag| flag.eq_ignore_ascii_case("\\deleted"));
                    let in_set = uid_set.is_none_or(|set| uid_in_set(message.uid, set));
                    !(deleted && in_set)
                });
                removed = before - folder.messages.len();
            }
        }
    }
    for index in 0..removed {
        let _ = writer.write_all(format!("* {} EXPUNGE\r\n", index + 1).as_bytes());
    }
    let _ = writer.write_all(format!("{tag} OK Expunge completed\r\n").as_bytes());
}

// ---- SMTP ----

struct SmtpState {
    username: String,
    secret: String,
    messages: Vec<Vec<u8>>,
    commands: Vec<String>,
}

pub struct MockSmtpServer {
    addr: SocketAddr,
    state: Arc<Mutex<SmtpState>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockSmtpServer {
    pub fn start(username: &str, password: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock smtp");
        let addr = listener.local_addr().expect("addr");
        let state = Arc::new(Mutex::new(SmtpState {
            username: username.into(),
            secret: password.into(),
            messages: Vec::new(),
            commands: Vec::new(),
        }));
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_state = state.clone();
        let thread_shutdown = shutdown.clone();
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if thread_shutdown.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { break };
                handle_smtp_connection(stream, &thread_state);
            }
        });
        Self {
            addr,
            state,
            shutdown,
            handle: Some(handle),
        }
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn messages(&self) -> Vec<Vec<u8>> {
        self.state.lock().expect("state").messages.clone()
    }

    pub fn commands(&self) -> Vec<String> {
        self.state.lock().expect("state").commands.clone()
    }
}

impl Drop for MockSmtpServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn check_smtp_auth(state: &Mutex<SmtpState>, username: &str, password: &str) -> bool {
    let state = state.lock().expect("state");
    username == state.username && password == state.secret
}

fn handle_smtp_connection(stream: TcpStream, state: &Arc<Mutex<SmtpState>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut writer = match stream.try_clone() {
        Ok(writer) => writer,
        Err(_) => return,
    };
    let mut reader = BufReader::new(stream);
    if writer
        .write_all(b"220 mock.example.com ESMTP ready\r\n")
        .is_err()
    {
        return;
    }
    let _ = writer.flush();
    let mut authenticated = false;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let line = line.trim_end_matches(['\r', '\n']).to_owned();
        if line.is_empty() {
            continue;
        }
        state.lock().expect("state").commands.push(line.clone());
        let upper = line.to_ascii_uppercase();
        if upper.starts_with("EHLO") || upper.starts_with("HELO") {
            let _ = writer.write_all(
                b"250-mock.example.com\r\n250-AUTH PLAIN LOGIN\r\n250-8BITMIME\r\n250 SMTPUTF8\r\n",
            );
        } else if upper.starts_with("AUTH PLAIN") {
            let token = line.split_whitespace().nth(2);
            let credentials = match token {
                Some(token) => Some(token.to_owned()),
                None => {
                    let _ = writer.write_all(b"334 \r\n");
                    let _ = writer.flush();
                    let mut challenge = String::new();
                    if reader.read_line(&mut challenge).is_err() {
                        break;
                    }
                    Some(challenge.trim().to_owned())
                }
            };
            let ok = credentials
                .and_then(|token| base64::engine::general_purpose::STANDARD.decode(token).ok())
                .map(|bytes| {
                    let decoded = String::from_utf8_lossy(&bytes);
                    let parts: Vec<&str> = decoded.split('\0').collect();
                    parts.len() >= 3
                        && check_smtp_auth(state, parts[parts.len() - 2], parts[parts.len() - 1])
                })
                .unwrap_or(false);
            if ok {
                authenticated = true;
                let _ = writer.write_all(b"235 2.7.0 Accepted\r\n");
            } else {
                let _ = writer.write_all(b"535 5.7.8 Authentication failed\r\n");
            }
        } else if upper.starts_with("AUTH LOGIN") {
            let _ = writer.write_all(b"334 VXNlcm5hbWU6\r\n");
            let _ = writer.flush();
            let mut user = String::new();
            if reader.read_line(&mut user).is_err() {
                break;
            }
            let _ = writer.write_all(b"334 UGFzc3dvcmQ6\r\n");
            let _ = writer.flush();
            let mut pass_reply = String::new();
            if reader.read_line(&mut pass_reply).is_err() {
                break;
            }
            let decode = |value: &str| {
                base64::engine::general_purpose::STANDARD
                    .decode(value.trim())
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                    .unwrap_or_default()
            };
            if check_smtp_auth(state, &decode(&user), &decode(&pass_reply)) {
                authenticated = true;
                let _ = writer.write_all(b"235 2.7.0 Accepted\r\n");
            } else {
                let _ = writer.write_all(b"535 5.7.8 Authentication failed\r\n");
            }
        } else if upper.starts_with("MAIL FROM:") {
            if authenticated {
                let _ = writer.write_all(b"250 2.1.0 Ok\r\n");
            } else {
                let _ = writer.write_all(b"530 5.7.0 Authentication required\r\n");
            }
        } else if upper.starts_with("RCPT TO:") {
            let _ = writer.write_all(b"250 2.1.5 Ok\r\n");
        } else if upper == "DATA" {
            let _ = writer.write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n");
            let _ = writer.flush();
            let mut data = Vec::new();
            loop {
                let mut data_line = String::new();
                match reader.read_line(&mut data_line) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(_) => break,
                }
                let trimmed = data_line.trim_end_matches(['\r', '\n']);
                if trimmed == "." {
                    break;
                }
                data.extend_from_slice(trimmed.as_bytes());
                data.extend_from_slice(b"\r\n");
            }
            state.lock().expect("state").messages.push(data);
            let _ = writer.write_all(b"250 2.0.0 Ok: queued\r\n");
        } else if upper == "RSET" || upper == "NOOP" {
            let _ = writer.write_all(b"250 2.0.0 Ok\r\n");
        } else if upper == "QUIT" {
            let _ = writer.write_all(b"221 2.0.0 Bye\r\n");
            let _ = writer.flush();
            break;
        } else if upper.starts_with("STARTTLS") {
            let _ = writer.write_all(b"454 4.7.0 TLS not available\r\n");
        } else {
            let _ = writer.write_all(b"502 5.5.2 Command not recognized\r\n");
        }
        let _ = writer.flush();
    }
}
