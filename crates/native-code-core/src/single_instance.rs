//! One Native Code process per data directory.
//!
//! A second launch for the same database must not open the store, start the
//! external grant server or build a Shell: that overwrote the live instance's
//! `external-access.json` with a dead endpoint. The guard is acquired before
//! any of that work; a second process asks the primary instance to bring its
//! window forward and exits. The lock is scoped to the data directory, so a
//! development build and the installed app (or two `NATIVE_CODE_DATA_DIR`
//! sandboxes) can run side by side.
//!
//! Platform primitives:
//! - Windows: a named mutex (`Local\NativeCode.SingleInstance.<hash>`) and a
//!   named auto-reset event for focus requests. Both disappear with the
//!   process, so a crash never leaves a stale lock behind.
//! - macOS/Linux: `flock(LOCK_EX | LOCK_NB)` on `<data_dir>/native-code.instance.lock`
//!   plus a loopback-less Unix socket in the temp directory for focus requests.
//!   The kernel releases the flock when the process dies, so a leftover lock
//!   file or socket is recovered on the next launch.
//!
//! Relaunches (updater and Settings restart) start the new process only after
//! the old one exits, so they release the lock through normal process death;
//! no special bypass flag is needed. CLI subcommands that talk to the running
//! app never acquire the lock.
use async_channel::{unbounded, Receiver};
use std::path::Path;

/// A held instance lock. Drop it (or exit the process) to release the data dir.
pub struct InstanceLock {
    _guard: platform::Guard,
    focus: Receiver<()>,
}

impl InstanceLock {
    /// Focus requests sent by later launches for the same data directory.
    pub fn focus_requests(&self) -> Receiver<()> {
        self.focus.clone()
    }
}

/// Result of trying to become the primary instance for a data directory.
pub enum Acquired {
    /// This process owns the data directory.
    Primary(InstanceLock),
    /// Another live process owns it and was asked to focus its window.
    Secondary,
}

/// Acquires the instance lock for `data_dir`. On `Secondary`, a focus request
/// has already been signalled to the primary instance.
pub fn acquire(data_dir: &Path) -> Result<Acquired, String> {
    std::fs::create_dir_all(data_dir).map_err(|error| {
        format!(
            "Cannot create the Native Code data directory {}: {error}",
            data_dir.display()
        )
    })?;
    let canonical = data_dir
        .canonicalize()
        .unwrap_or_else(|_| data_dir.to_path_buf());
    let key = key_for(&canonical);
    let (sender, receiver) = unbounded();
    match platform::try_lock(&canonical, &key, sender)? {
        Some(guard) => Ok(Acquired::Primary(InstanceLock {
            _guard: guard,
            focus: receiver,
        })),
        None => {
            platform::signal_focus(&key);
            Ok(Acquired::Secondary)
        }
    }
}

fn key_for(data_dir: &Path) -> String {
    use sha2::{Digest, Sha256};
    let text = data_dir.to_string_lossy();
    // Windows and default macOS volumes are case-insensitive: the same folder
    // typed with different case must map to the same lock.
    #[cfg(any(windows, target_os = "macos"))]
    let text = text.to_lowercase();
    let digest = Sha256::digest(text.as_bytes());
    digest[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use std::thread::JoinHandle;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
    };

    pub struct Guard {
        mutex: HANDLE,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    struct EventHandle(HANDLE);

    // The handle is owned by this wrapper and only used through Win32 calls.
    unsafe impl Send for EventHandle {}
    unsafe impl Sync for EventHandle {}

    impl Drop for EventHandle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
            unsafe {
                CloseHandle(self.mutex);
            }
        }
    }

    fn wide(name: &str) -> Vec<u16> {
        name.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn mutex_name(key: &str) -> Vec<u16> {
        wide(&format!("Local\\NativeCode.SingleInstance.{key}"))
    }

    fn event_name(key: &str) -> Vec<u16> {
        wide(&format!("Local\\NativeCode.Focus.{key}"))
    }

    pub fn try_lock(
        _data_dir: &Path,
        key: &str,
        sender: async_channel::Sender<()>,
    ) -> Result<Option<Guard>, String> {
        let name = mutex_name(key);
        let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if mutex.is_null() {
            return Err(format!(
                "Cannot create the Native Code instance lock: {}",
                std::io::Error::last_os_error()
            ));
        }
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                CloseHandle(mutex);
            }
            return Ok(None);
        }
        let name = event_name(key);
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
        if event.is_null() {
            let error = std::io::Error::last_os_error();
            unsafe {
                CloseHandle(mutex);
            }
            return Err(format!(
                "Cannot create the Native Code focus signal: {error}"
            ));
        }
        let event = Arc::new(EventHandle(event));
        let stop = Arc::new(AtomicBool::new(false));
        let listen_event = event.clone();
        let listen_stop = stop.clone();
        let thread = match std::thread::Builder::new()
            .name("native-code-focus".into())
            .spawn(move || {
                while !listen_stop.load(Ordering::Relaxed) {
                    let wait = unsafe { WaitForSingleObject(listen_event.0, 100) };
                    if wait == WAIT_OBJECT_0 {
                        let _ = sender.try_send(());
                    }
                }
            }) {
            Ok(thread) => thread,
            Err(error) => {
                unsafe {
                    CloseHandle(mutex);
                }
                return Err(format!(
                    "Cannot start the Native Code focus listener: {error}"
                ));
            }
        };
        Ok(Some(Guard {
            mutex,
            stop,
            thread: Some(thread),
        }))
    }

    pub fn signal_focus(key: &str) {
        let name = event_name(key);
        for attempt in 0..50 {
            let event = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
            if !event.is_null() {
                unsafe {
                    SetEvent(event);
                    CloseHandle(event);
                }
                return;
            }
            if attempt < 49 {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::{
        fs::{File, OpenOptions},
        io::Write,
        os::{
            fd::AsRawFd,
            unix::{
                fs::{OpenOptionsExt, PermissionsExt},
                net::{UnixListener, UnixStream},
            },
        },
        path::PathBuf,
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
        thread::JoinHandle,
        time::Duration,
    };

    const LOCK_FILE: &str = "native-code.instance.lock";

    pub struct Guard {
        lock_file: File,
        socket_path: PathBuf,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            // Wake the blocking accept so the listener thread exits. The lock
            // is still held; the socket is removed before the lock is released.
            let _ = UnixStream::connect(&self.socket_path);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
            let _ = std::fs::remove_file(&self.socket_path);
            unsafe {
                libc::flock(self.lock_file.as_raw_fd(), libc::LOCK_UN);
            }
        }
    }

    pub(super) fn socket_path(key: &str) -> PathBuf {
        std::env::temp_dir().join(format!("native-code-instance-{key}.sock"))
    }

    pub fn try_lock(
        data_dir: &Path,
        key: &str,
        sender: async_channel::Sender<()>,
    ) -> Result<Option<Guard>, String> {
        let lock_path = data_dir.join(LOCK_FILE);
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        options.mode(0o600);
        let mut lock_file = options.open(&lock_path).map_err(|error| {
            format!(
                "Cannot open the Native Code instance lock {}: {error}",
                lock_path.display()
            )
        })?;
        let locked = unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if locked != 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::WouldBlock {
                return Ok(None);
            }
            return Err(format!(
                "Cannot lock the Native Code data directory {}: {error}",
                data_dir.display()
            ));
        }
        // Informational only: the flock is the lock, so a stale pid in this
        // file never blocks the next launch.
        let _ = lock_file.set_len(0);
        let _ = writeln!(lock_file, "{}", std::process::id());
        let _ = lock_file.flush();

        let socket_path = socket_path(key);
        // The lock proves no live instance owns this socket path.
        let _ = std::fs::remove_file(&socket_path);
        let listener = UnixListener::bind(&socket_path).map_err(|error| {
            format!(
                "Cannot bind the Native Code focus socket {}: {error}",
                socket_path.display()
            )
        })?;
        let _ = std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600));

        let stop = Arc::new(AtomicBool::new(false));
        let listen_stop = stop.clone();
        let thread = std::thread::Builder::new()
            .name("native-code-focus".into())
            .spawn(move || {
                while !listen_stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.write_all(b"ok\n");
                            let _ = sender.try_send(());
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
            })
            .map_err(|error| {
                let _ = std::fs::remove_file(&socket_path);
                format!("Cannot start the Native Code focus listener: {error}")
            })?;

        Ok(Some(Guard {
            lock_file,
            socket_path,
            stop,
            thread: Some(thread),
        }))
    }

    pub fn signal_focus(key: &str) {
        let socket_path = socket_path(key);
        for attempt in 0..50 {
            if let Ok(mut stream) = UnixStream::connect(&socket_path) {
                let _ = stream.write_all(b"show\n");
                let _ = stream.flush();
                return;
            }
            if attempt < 49 {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::net::UnixListener;
    use std::time::Duration;

    fn primary(dir: &Path) -> InstanceLock {
        match acquire(dir).unwrap() {
            Acquired::Primary(lock) => lock,
            Acquired::Secondary => panic!("expected the first acquire to own the lock"),
        }
    }

    #[test]
    fn a_second_instance_is_rejected_and_signals_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let first = primary(dir.path());
        let requests = first.focus_requests();

        let second = acquire(dir.path()).unwrap();
        assert!(matches!(second, Acquired::Secondary));

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let mut signalled = false;
        while std::time::Instant::now() < deadline {
            if requests.try_recv().is_ok() {
                signalled = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(signalled, "the second launch must ask the first to focus");
    }

    #[test]
    fn releasing_the_lock_allows_a_new_instance() {
        let dir = tempfile::tempdir().unwrap();
        let first = primary(dir.path());
        assert!(matches!(acquire(dir.path()).unwrap(), Acquired::Secondary));
        drop(first);
        let second = primary(dir.path());
        drop(second);
        let _third = primary(dir.path());
    }

    #[test]
    fn a_stale_lock_file_or_socket_does_not_block_startup() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("native-code.instance.lock"), "999999\n").unwrap();
        #[cfg(unix)]
        {
            let canonical = dir.path().canonicalize().unwrap();
            let socket = platform::socket_path(&key_for(&canonical));
            let stale = UnixListener::bind(&socket).unwrap();
            drop(stale);
            assert!(socket.exists(), "the stale socket file is left behind");
        }
        let lock = primary(dir.path());
        drop(lock);
    }
}
