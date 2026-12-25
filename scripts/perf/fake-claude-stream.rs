//! Windows launcher for `fake-claude-stream.py`.
//!
//! `std::process::Command` rejects batch files as Claude's provider arguments
//! are not cmd-safe, so the replay needs a real executable. Build it with:
//!
//! ```powershell
//! rustc -O scripts/perf/fake-claude-stream.rs -o <dir>/fake-claude.exe
//! ```
//!
//! Keep `fake-claude-stream.py` beside the executable. Python is taken from
//! `NATIVE_CODE_REPLAY_PYTHON` when set, otherwise from `PATH`.
use std::process::Command;

fn main() {
    let exe = std::env::current_exe().expect("current executable");
    let script = exe.with_file_name("fake-claude-stream.py");
    let python = std::env::var_os("NATIVE_CODE_REPLAY_PYTHON")
        .unwrap_or_else(|| std::ffi::OsString::from("python"));
    let status = Command::new(python)
        .arg(&script)
        .args(std::env::args_os().skip(1))
        .status()
        .unwrap_or_else(|error| {
            eprintln!(
                "cannot run {}: {error} (set NATIVE_CODE_REPLAY_PYTHON)",
                script.display()
            );
            std::process::exit(1);
        });
    std::process::exit(status.code().unwrap_or(1));
}
