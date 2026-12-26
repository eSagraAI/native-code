//! IMAP client built on the `imap` crate with native-tls. Supports implicit
//! TLS (993), STARTTLS (143) and plain TCP (local test servers only), with
//! connect/read/write timeouts so a broken server can never hang the sync
//! thread forever. No secret is ever logged or included in errors.
use super::types::{
    ServerConfig, TlsMode, FLAG_ANSWERED, FLAG_DELETED, FLAG_DRAFT, FLAG_FLAGGED, FLAG_SEEN,
};
use native_tls::TlsConnector;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const IO_TIMEOUT: Duration = Duration::from_secs(60);

/// The stream type the session runs over, so one session type covers every
/// transport mode.
pub enum ImapStream {
    Plain(TcpStream),
    Tls(Box<native_tls::TlsStream<TcpStream>>),
}

impl Read for ImapStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.read(buf),
            Self::Tls(stream) => stream.read(buf),
        }
    }
}

impl Write for ImapStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.write(buf),
            Self::Tls(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Plain(stream) => stream.flush(),
            Self::Tls(stream) => stream.flush(),
        }
    }
}

/// Lets the `imap` crate's IDLE handle bound each wait with a socket timeout.
impl imap::extensions::idle::SetReadTimeout for ImapStream {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> imap::Result<()> {
        match self {
            Self::Plain(stream) => {
                TcpStream::set_read_timeout(stream, timeout).map_err(imap::Error::Io)
            }
            Self::Tls(stream) => {
                TcpStream::set_read_timeout(stream.get_ref(), timeout).map_err(imap::Error::Io)
            }
        }
    }
}

/// Why an IDLE wait ended without a mailbox update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdleError {
    /// The connection dropped, timed out or was interrupted (for example a
    /// wake/resume forced a fresh connection). The caller should reconnect.
    Connection(String),
    /// The server rejected or broke the IDLE command itself. The caller
    /// should fall back to periodic polling.
    Rejected(String),
}

impl IdleError {
    pub fn message(&self) -> &str {
        match self {
            Self::Connection(message) | Self::Rejected(message) => message,
        }
    }
}

fn classify_idle_error(error: imap::Error) -> IdleError {
    let message = format!("IDLE: {error}");
    match error {
        imap::Error::Io(_)
        | imap::Error::ConnectionLost
        | imap::Error::TlsHandshake(_)
        | imap::Error::Tls(_) => IdleError::Connection(message),
        _ => IdleError::Rejected(message),
    }
}

/// A folder as LIST reports it.
#[derive(Clone, Debug)]
pub struct RawFolder {
    pub name: String,
    pub delimiter: Option<String>,
    /// Raw attribute atoms, e.g. `\Sent`, `\Noselect`.
    pub attributes: Vec<String>,
}

impl RawFolder {
    pub fn no_select(&self) -> bool {
        self.attributes
            .iter()
            .any(|attribute| attribute.eq_ignore_ascii_case("\\noselect"))
    }

    /// The special-use role detected from the name and the attributes.
    pub fn special(&self) -> super::types::SpecialFolder {
        use super::types::SpecialFolder;
        let attr = |wanted: &str| {
            self.attributes
                .iter()
                .any(|attribute| attribute.eq_ignore_ascii_case(wanted))
        };
        if self.name.eq_ignore_ascii_case("INBOX") || attr("\\inbox") {
            return SpecialFolder::Inbox;
        }
        if attr("\\sent")
            || is_named(
                &self.name,
                &["sent", "sent messages", "sent items", "enviados"],
            )
        {
            return SpecialFolder::Sent;
        }
        if attr("\\drafts") || is_named(&self.name, &["drafts", "draft", "borradores"]) {
            return SpecialFolder::Drafts;
        }
        if attr("\\archive") || is_named(&self.name, &["archive", "archivo", "all mail"]) {
            return SpecialFolder::Archive;
        }
        if attr("\\trash")
            || is_named(
                &self.name,
                &["trash", "deleted", "deleted messages", "papelera"],
            )
        {
            return SpecialFolder::Trash;
        }
        if attr("\\junk")
            || is_named(
                &self.name,
                &["spam", "junk", "junk e-mail", "correo no deseado"],
            )
        {
            return SpecialFolder::Spam;
        }
        SpecialFolder::Custom
    }

    /// The display name: the last path segment.
    pub fn display_name(&self) -> String {
        let delimiter = self.delimiter.as_deref().unwrap_or("/");
        self.name
            .rsplit(delimiter)
            .next()
            .unwrap_or(&self.name)
            .to_owned()
    }
}

fn is_named(name: &str, candidates: &[&str]) -> bool {
    let leaf = name
        .rsplit(['/', '.'])
        .next()
        .unwrap_or(name)
        .trim()
        .to_ascii_lowercase();
    candidates.iter().any(|candidate| leaf == *candidate)
}

/// SELECT/EXAMINE result.
#[derive(Clone, Copy, Debug)]
pub struct MailboxInfo {
    pub exists: u32,
    pub uid_validity: u32,
    pub uid_next: u32,
}

/// One FETCH row of the header sync.
#[derive(Clone, Debug)]
pub struct RawFetch {
    pub uid: u32,
    pub flags: u32,
    pub size: i64,
    /// Raw header bytes (`BODY.PEEK[HEADER]`).
    pub headers: Vec<u8>,
    /// First bytes of the body (`BODY.PEEK[TEXT]<0.1024>`), for previews.
    pub text_preview: Vec<u8>,
}

/// An authenticated IMAP session. `control` is a duplicate handle of the
/// same TCP socket so another thread can wake a blocked IDLE wait by
/// shutting it down without touching the `imap` session.
pub struct ImapSession {
    session: imap::Session<ImapStream>,
    control: TcpStream,
}

fn tcp_connect(config: &ServerConfig) -> Result<TcpStream, String> {
    let addr = (config.host.as_str(), config.port)
        .to_socket_addrs()
        .map_err(|error| format!("Cannot resolve {}: {error}", config.host))?
        .next()
        .ok_or_else(|| format!("Cannot resolve {}", config.host))?;
    let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
        .map_err(|error| format!("Cannot connect to {}:{}: {error}", config.host, config.port))?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

fn tls_connector() -> Result<TlsConnector, String> {
    TlsConnector::builder()
        .build()
        .map_err(|error| format!("TLS init: {error}"))
}

/// Reads one CRLF-terminated line byte by byte (never over-reads, so the
/// stream can be handed to the imap crate afterwards).
fn read_line(stream: &mut TcpStream) -> Result<String, String> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => return Err("Connection closed by the server".into()),
            Ok(_) => {
                line.push(byte[0]);
                if byte[0] == b'\n' {
                    break;
                }
                if line.len() > 16 * 1024 {
                    return Err("Server greeting is too long".into());
                }
            }
            Err(error) => return Err(format!("Read: {error}")),
        }
    }
    Ok(String::from_utf8_lossy(&line).trim_end().to_owned())
}

/// Connects and reads the greeting, also returning a duplicate socket handle
/// used to interrupt a blocked IDLE wait later. For STARTTLS the upgrade
/// happens here, before the imap crate takes over the stream.
fn connect_with_control(
    config: &ServerConfig,
) -> Result<(imap::Client<ImapStream>, TcpStream), String> {
    let mut stream = tcp_connect(config)?;
    let control = stream
        .try_clone()
        .map_err(|error| format!("Cannot duplicate the IMAP socket: {error}"))?;
    match config.tls {
        TlsMode::None => {
            let mut client = imap::Client::new(ImapStream::Plain(stream));
            client
                .read_greeting()
                .map_err(|error| format!("IMAP greeting: {error}"))?;
            Ok((client, control))
        }
        TlsMode::Tls => {
            let connector = tls_connector()?;
            let tls = connector
                .connect(&config.host, stream)
                .map_err(|error| format!("TLS handshake with {}: {error}", config.host))?;
            let mut client = imap::Client::new(ImapStream::Tls(Box::new(tls)));
            client
                .read_greeting()
                .map_err(|error| format!("IMAP greeting: {error}"))?;
            Ok((client, control))
        }
        TlsMode::StartTls => {
            // Greeting, STARTTLS command, then wrap. The tag is deliberate
            // unusual so it can never collide with the crate's own tags.
            let greeting = read_line(&mut stream)?;
            if !greeting.starts_with("*") {
                return Err(format!("Unexpected IMAP greeting: {greeting}"));
            }
            stream
                .write_all(b"XNC1 STARTTLS\r\n")
                .map_err(|error| format!("STARTTLS: {error}"))?;
            loop {
                let line = read_line(&mut stream)?;
                if line.starts_with("XNC1") {
                    if !line.to_ascii_uppercase().contains(" OK") {
                        return Err(format!("STARTTLS refused: {line}"));
                    }
                    break;
                }
                if !line.starts_with('*') {
                    return Err(format!("Unexpected STARTTLS response: {line}"));
                }
            }
            let connector = tls_connector()?;
            let tls = connector
                .connect(&config.host, stream)
                .map_err(|error| format!("TLS handshake with {}: {error}", config.host))?;
            // No new greeting after STARTTLS; hand the stream over directly.
            Ok((imap::Client::new(ImapStream::Tls(Box::new(tls))), control))
        }
    }
}

/// Connects and logs in. The password only travels inside the LOGIN command.
pub fn login(config: &ServerConfig, username: &str, password: &str) -> Result<ImapSession, String> {
    let (client, control) = connect_with_control(config)?;
    let session = client
        .login(username, password)
        .map_err(|(error, _client)| format!("IMAP login failed: {error}"))?;
    Ok(ImapSession { session, control })
}

/// Connection test: connect, login, logout.
pub fn test_login(config: &ServerConfig, username: &str, password: &str) -> Result<(), String> {
    let mut session = login(config, username, password)?;
    let _ = session.logout();
    Ok(())
}

/// Maps imap flags to the local bitmask.
pub fn flags_bitmask(flags: &[imap::types::Flag]) -> u32 {
    let mut bits = 0;
    for flag in flags {
        bits |= match flag {
            imap::types::Flag::Seen => FLAG_SEEN,
            imap::types::Flag::Answered => FLAG_ANSWERED,
            imap::types::Flag::Flagged => FLAG_FLAGGED,
            imap::types::Flag::Deleted => FLAG_DELETED,
            imap::types::Flag::Draft => FLAG_DRAFT,
            _ => 0,
        };
    }
    bits
}

/// The IMAP flag atoms for a bitmask (used in STORE queries).
pub fn bitmask_atoms(bits: u32) -> String {
    let mut atoms = Vec::new();
    if bits & FLAG_SEEN != 0 {
        atoms.push("\\Seen");
    }
    if bits & FLAG_ANSWERED != 0 {
        atoms.push("\\Answered");
    }
    if bits & FLAG_FLAGGED != 0 {
        atoms.push("\\Flagged");
    }
    if bits & FLAG_DELETED != 0 {
        atoms.push("\\Deleted");
    }
    if bits & FLAG_DRAFT != 0 {
        atoms.push("\\Draft");
    }
    atoms.join(" ")
}

impl ImapSession {
    pub fn list_folders(&mut self) -> Result<Vec<RawFolder>, String> {
        let names = self
            .session
            .list(Some(""), Some("*"))
            .map_err(|error| format!("LIST: {error}"))?;
        Ok(names
            .iter()
            .map(|name| RawFolder {
                name: name.name().to_owned(),
                delimiter: name.delimiter().map(str::to_owned),
                attributes: name
                    .attributes()
                    .iter()
                    .map(|attribute| match attribute {
                        imap::types::NameAttribute::NoInferiors => "\\NoInferiors".to_owned(),
                        imap::types::NameAttribute::NoSelect => "\\Noselect".to_owned(),
                        imap::types::NameAttribute::Marked => "\\Marked".to_owned(),
                        imap::types::NameAttribute::Unmarked => "\\Unmarked".to_owned(),
                        imap::types::NameAttribute::Custom(atom) => atom.to_string(),
                    })
                    .collect(),
            })
            .collect())
    }

    pub fn select(&mut self, path: &str) -> Result<MailboxInfo, String> {
        let mailbox = self
            .session
            .select(path)
            .map_err(|error| format!("SELECT {path}: {error}"))?;
        Ok(MailboxInfo {
            exists: mailbox.exists,
            uid_validity: mailbox.uid_validity.unwrap_or(0),
            uid_next: mailbox.uid_next.unwrap_or(0),
        })
    }

    /// Fetches headers, flags, size and a body preview for a UID set
    /// (e.g. `"1:*"` or `"45:149"`).
    pub fn fetch_headers(&mut self, uid_set: &str) -> Result<Vec<RawFetch>, String> {
        let fetches = self
            .session
            .uid_fetch(
                uid_set,
                "(UID FLAGS RFC822.SIZE BODY.PEEK[HEADER] BODY.PEEK[TEXT]<0.1024>)",
            )
            .map_err(|error| format!("UID FETCH: {error}"))?;
        Ok(fetches
            .iter()
            .filter_map(|fetch| {
                let uid = fetch.uid?;
                Some(RawFetch {
                    uid,
                    flags: flags_bitmask(fetch.flags()),
                    size: i64::from(fetch.size.unwrap_or(0)),
                    headers: fetch.header().map(<[u8]>::to_vec).unwrap_or_default(),
                    text_preview: fetch.text().map(<[u8]>::to_vec).unwrap_or_default(),
                })
            })
            .collect())
    }

    /// Fetches only flags for a UID set (cheap flag refresh).
    pub fn fetch_flags(&mut self, uid_set: &str) -> Result<Vec<(u32, u32)>, String> {
        let fetches = self
            .session
            .uid_fetch(uid_set, "(UID FLAGS)")
            .map_err(|error| format!("UID FETCH FLAGS: {error}"))?;
        Ok(fetches
            .iter()
            .filter_map(|fetch| Some((fetch.uid?, flags_bitmask(fetch.flags()))))
            .collect())
    }

    /// Downloads a full raw message.
    pub fn fetch_full(&mut self, uid: u32) -> Result<Vec<u8>, String> {
        let fetches = self
            .session
            .uid_fetch(uid.to_string(), "(UID BODY.PEEK[])")
            .map_err(|error| format!("UID FETCH BODY: {error}"))?;
        fetches
            .iter()
            .find_map(|fetch| fetch.body().map(<[u8]>::to_vec))
            .ok_or_else(|| format!("Message {uid} returned no body"))
    }

    /// Adds and/or removes flags. `add`/`remove` are IMAP flag atoms.
    pub fn store_flags(&mut self, uid: u32, add: &str, remove: &str) -> Result<(), String> {
        if !add.is_empty() {
            self.session
                .uid_store(uid.to_string(), format!("+FLAGS ({add})"))
                .map_err(|error| format!("UID STORE +FLAGS: {error}"))?;
        }
        if !remove.is_empty() {
            self.session
                .uid_store(uid.to_string(), format!("-FLAGS ({remove})"))
                .map_err(|error| format!("UID STORE -FLAGS: {error}"))?;
        }
        Ok(())
    }

    /// Copies a message to another folder. Returns the new UID when the
    /// server reports COPYUID (UIDPLUS).
    pub fn copy(&mut self, uid: u32, destination: &str) -> Result<(), String> {
        self.session
            .uid_copy(uid.to_string(), destination)
            .map_err(|error| format!("UID COPY to {destination}: {error}"))
    }

    /// Marks a message deleted and expunges just it when the server supports
    /// UIDPLUS; otherwise falls back to EXPUNGE (which also removes any other
    /// messages already marked \\Deleted in this folder).
    pub fn delete(&mut self, uid: u32) -> Result<(), String> {
        self.store_flags(uid, "\\Deleted", "")?;
        let uidplus = self
            .session
            .capabilities()
            .map(|caps| caps.has_str("UIDPLUS"))
            .unwrap_or(false);
        if uidplus {
            self.session
                .uid_expunge(uid.to_string())
                .map_err(|error| format!("UID EXPUNGE: {error}"))?;
        } else {
            self.session
                .expunge()
                .map_err(|error| format!("EXPUNGE: {error}"))?;
        }
        Ok(())
    }

    /// Appends a raw message (drafts, sent copies) with flags.
    pub fn append(
        &mut self,
        folder: &str,
        raw: &[u8],
        seen: bool,
        draft: bool,
    ) -> Result<(), String> {
        let mut flags: Vec<imap::types::Flag> = Vec::new();
        if seen {
            flags.push(imap::types::Flag::Seen);
        }
        if draft {
            flags.push(imap::types::Flag::Draft);
        }
        self.session
            .append_with_flags(folder, raw, &flags)
            .map_err(|error| format!("APPEND to {folder}: {error}"))
    }

    pub fn logout(&mut self) -> Result<(), String> {
        self.session
            .logout()
            .map_err(|error| format!("LOGOUT: {error}"))
    }

    /// Cheap liveness probe used by the connection pool before reusing a
    /// cached session.
    pub fn noop(&mut self) -> Result<(), String> {
        self.session
            .noop()
            .map_err(|error| format!("NOOP: {error}"))
    }

    /// Whether the server advertises RFC 2177 IDLE.
    pub fn supports_idle(&mut self) -> Result<bool, String> {
        let capabilities = self
            .session
            .capabilities()
            .map_err(|error| format!("CAPABILITY: {error}"))?;
        Ok(capabilities.has_str("IDLE"))
    }

    /// A duplicate handle of the underlying socket. Shutting it down from
    /// another thread interrupts a blocking [`ImapSession::wait_idle`].
    pub fn control_handle(&self) -> Result<TcpStream, String> {
        self.control
            .try_clone()
            .map_err(|error| format!("Cannot duplicate the IMAP socket: {error}"))
    }

    /// Waits for an untagged mailbox change while IDLE is active. The IMAP
    /// crate re-issues IDLE every `keepalive` (RFC 2177 advises <= 29 min).
    /// Returns `Ok(())` when the server reported a change; connection errors
    /// and IDLE protocol failures are separated so the caller can either
    /// reconnect or fall back to polling without killing mail delivery.
    pub fn wait_idle(&mut self, keepalive: Duration) -> Result<(), IdleError> {
        // `imap`'s IDLE handle panics in `init` if a server advertises IDLE
        // but rejects the command (`unreachable!()` in the crate). Catch it
        // so a misbehaving server becomes a clean polling fallback instead
        // of killing the background worker thread.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut handle = self.session.idle().map_err(classify_idle_error)?;
            handle.set_keepalive(keepalive);
            handle.wait_keepalive().map_err(classify_idle_error)
        }));
        match outcome {
            Ok(result) => result,
            Err(_) => Err(IdleError::Rejected(
                "IDLE failed: the server rejected the command".into(),
            )),
        }
    }

    /// Closes the socket without a LOGOUT handshake. Used when an IDLE wait
    /// was interrupted and the session state is no longer trustworthy.
    pub fn shutdown(&self) {
        let _ = self.control.shutdown(Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_errors_keep_connection_and_protocol_failures_apart() {
        let connection = classify_idle_error(imap::Error::ConnectionLost);
        assert!(matches!(connection, IdleError::Connection(_)));
        let rejected = classify_idle_error(imap::Error::Bad("IDLE".into()));
        assert!(matches!(rejected, IdleError::Rejected(_)));
        assert!(connection.message().contains("Connection"));
    }

    #[test]
    fn special_folder_detection() {
        let folder = |name: &str, attributes: &[&str]| RawFolder {
            name: name.into(),
            delimiter: Some("/".into()),
            attributes: attributes.iter().map(|a| a.to_string()).collect(),
        };
        assert_eq!(
            folder("INBOX", &[]).special(),
            super::super::types::SpecialFolder::Inbox
        );
        assert_eq!(
            folder("INBOX", &["\\Sent"]).special(),
            super::super::types::SpecialFolder::Inbox
        );
        assert_eq!(
            folder("Sent", &[]).special(),
            super::super::types::SpecialFolder::Sent
        );
        assert_eq!(
            folder("INBOX.Sent", &["\\Sent"]).special(),
            super::super::types::SpecialFolder::Sent
        );
        assert_eq!(
            folder("[Gmail]/Spam", &["\\Junk"]).special(),
            super::super::types::SpecialFolder::Spam
        );
        assert_eq!(
            folder("Archive", &[]).special(),
            super::super::types::SpecialFolder::Archive
        );
        assert_eq!(
            folder("Projects/2024", &[]).special(),
            super::super::types::SpecialFolder::Custom
        );
        assert_eq!(folder("Projects/2024", &[]).display_name(), "2024");
        assert!(folder("Lists", &["\\Noselect"]).no_select());
    }

    #[test]
    fn flag_bitmask_roundtrip() {
        use imap::types::Flag;
        let flags = vec![Flag::Seen, Flag::Flagged, Flag::Custom("custom".into())];
        let bits = flags_bitmask(&flags);
        assert_eq!(bits, FLAG_SEEN | FLAG_FLAGGED);
        assert_eq!(bitmask_atoms(bits), "\\Seen \\Flagged");
        assert_eq!(bitmask_atoms(0), "");
    }
}
