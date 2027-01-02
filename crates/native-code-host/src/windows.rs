//! Minimal Win32 bindings for the host: process liveness and termination plus
//! the console close handler. Everything OS-specific for Windows lives here so
//! the rest of the crate only depends on `std`.
use std::sync::OnceLock;

const PROCESS_TERMINATE: u32 = 0x0001;

/// `GetStdHandle` takes these as unsigned DWORDs (`STD_INPUT_HANDLE`, ...).
const STD_INPUT_HANDLE: u32 = 0xFFFF_FFF6;
const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5;
const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4;
const HANDLE_FLAG_INHERIT: u32 = 0x0001;
const INVALID_HANDLE_VALUE: usize = usize::MAX;

const CTRL_C_EVENT: u32 = 0;
const CTRL_BREAK_EVENT: u32 = 1;
const CTRL_CLOSE_EVENT: u32 = 2;
const CTRL_LOGOFF_EVENT: u32 = 5;
const CTRL_SHUTDOWN_EVENT: u32 = 6;

type HandlerRoutine = unsafe extern "system" fn(u32) -> i32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
    fn TerminateProcess(process: *mut std::ffi::c_void, status: u32) -> i32;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    fn SetConsoleCtrlHandler(handler: Option<HandlerRoutine>, add: i32) -> i32;
    fn GetStdHandle(which: u32) -> *mut std::ffi::c_void;
    fn SetHandleInformation(handle: *mut std::ffi::c_void, mask: u32, flags: u32) -> i32;
}

/// Stops our standard handles (the caller's capture pipes) from being
/// inherited by a detached child. Rust's `Command` asks `CreateProcessW` to
/// inherit handles so it can redirect the child's stdio; without this, a
/// daemon spawned from a CLI whose stdout is a pipe keeps that pipe open and
/// the caller waits forever.
pub fn detach_standard_handles() {
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: GetStdHandle/SetHandleInformation only inspect the standard
        // handles of this process; failures are harmless (nothing to clear).
        unsafe {
            let handle = GetStdHandle(which);
            if !handle.is_null() && handle as usize != INVALID_HANDLE_VALUE {
                SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

/// Ends a host process we own (the data directory lock proves it is ours).
pub fn terminate_process(pid: u32) -> bool {
    // SAFETY: the caller holds the host's data directory lock, so the PID is
    // our live host; the handle is closed after TerminateProcess.
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if handle.is_null() {
            return false;
        }
        let ended = TerminateProcess(handle, 1) != 0;
        CloseHandle(handle);
        ended
    }
}

type StopCallback = Box<dyn Fn() + Send + Sync>;
static STOP: OnceLock<StopCallback> = OnceLock::new();

unsafe extern "system" fn console_handler(event: u32) -> i32 {
    match event {
        CTRL_C_EVENT | CTRL_BREAK_EVENT => {
            if let Some(stop) = STOP.get() {
                stop();
            }
            1
        }
        CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT => {
            if let Some(stop) = STOP.get() {
                stop();
            }
            // Windows ends the process once this handler returns; give the
            // serve loop a moment to close SQLite and remove running.json.
            std::thread::sleep(std::time::Duration::from_millis(1000));
            1
        }
        _ => 0,
    }
}

/// Runs `callback` when the console receives Ctrl+C, Ctrl+Break, close,
/// logoff or shutdown. Returns an error only if registration fails.
pub fn on_console_stop(callback: impl Fn() + Send + Sync + 'static) -> Result<(), String> {
    STOP.set(Box::new(callback))
        .map_err(|_| "The console stop handler is already registered".to_string())?;
    // SAFETY: `console_handler` is a static function and Windows calls it on a
    // system thread while the process is alive.
    if unsafe { SetConsoleCtrlHandler(Some(console_handler), 1) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}
