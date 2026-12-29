//! What the host writes about itself. Never prompts, replies or credentials.
use crate::home::{Home, private_file};
use std::io::Write;

const MAX_BYTES: u64 = 4 * 1024 * 1024;

pub fn write(text: &str) {
    let line = text.lines().next().unwrap_or_default();
    eprintln!(
        "{} {}",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        native_code_core::bot::memory::redact(line)
    );
}

/// Keeps one previous log. The service manager holds the file open, so it is
/// emptied in place instead of moved.
pub fn trim(home: &Home) {
    let path = home.log();
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > MAX_BYTES)
        && let Ok(text) = std::fs::read(&path)
        && let Ok(mut old) = private_file(&path.with_extension("log.old"))
    {
        let _ = old.set_len(0);
        let _ = old.write_all(&text);
        let _ = std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_len(0));
    }
}
