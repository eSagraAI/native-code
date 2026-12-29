//! Native Computer Use powered by a private Cua Driver MCP runtime.
//!
//! The desktop shell owns one [`ComputerService`] per app process. Model turns
//! receive an ephemeral capability bridge (MCP stdio `computer-mcp` or the CLI
//! `native-code computer ...`); both route curated `computer_*` tools to the
//! app process, which forwards them to its private `cua-driver mcp --direct`
//! child over stdio. Background delivery is the default and foreground use is
//! an explicit, user-enabled fallback.
mod driver;
#[cfg(all(test, windows))]
mod integration_tests;
mod mcp;
mod service;
mod tool_spec;
mod tools;

pub use driver::{
    bounded_apps, discover_driver, install_pinned, platform_name, platform_supported, probe_engine,
    run_doctor, BoundedApp, DaemonInfo, DoctorReport, EngineInfo, ProbeInfo, DOCS_URL,
    INSTALL_COMMAND, MIN_VERSION, PINNED_VERSION, RELEASE_TAG,
};
pub use mcp::{ImageBlock, McpError, ToolResult};
pub use service::{
    ComputerConfig, ComputerService, ComputerStatus, PreviewChannel, PreviewFrame, PreviewSnapshot,
    PrivacyPermissions, RemoteDriver, RuntimeInfo, ToolOutput,
};
pub use tool_spec::{
    definitions as tool_definitions, documentation_text, COMPUTER_GUIDE, TOOL_NAMES,
};
pub use tools::{build_call, compact_error, compact_success, format_status, DriverCall, MediaInfo};

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};

static GLOBAL: OnceLock<Mutex<Option<Arc<ComputerService>>>> = OnceLock::new();

fn global_slot() -> &'static Mutex<Option<Arc<ComputerService>>> {
    GLOBAL.get_or_init(|| Mutex::new(None))
}

/// Initializes the shared Computer Use service. Idempotent; the first root
/// wins for the lifetime of the process.
pub fn init_global(root: PathBuf) -> Result<Arc<ComputerService>, String> {
    let mut slot = global_slot()
        .lock()
        .map_err(|_| "Computer Use service state unavailable".to_owned())?;
    if let Some(service) = slot.as_ref() {
        return Ok(service.clone());
    }
    let service = Arc::new(ComputerService::start(root)?);
    *slot = Some(service.clone());
    Ok(service)
}

/// The shared Computer Use service when the desktop shell initialized it.
pub fn global() -> Option<Arc<ComputerService>> {
    global_slot()
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().cloned())
}

/// Executes a model tool against the shared Computer Use service.
pub fn execute_tool(
    session: i64,
    tool: &str,
    arguments: &serde_json::Value,
) -> Result<ToolOutput, String> {
    let service = global().ok_or(
        "Computer Use is not available in this process. Start a chat turn from the Native Code desktop app.",
    )?;
    service.execute_tool(session, tool, arguments)
}

/// Marks a turn's capability server as active for preview streaming.
pub fn session_started(session: i64) {
    if let Some(service) = global() {
        service.session_started(session);
    }
}

/// Marks a turn's capability server as ended; stops the preview stream when
/// no other Computer Use turn is active.
pub fn session_ended(session: i64) {
    if let Some(service) = global() {
        service.session_ended(session);
    }
}

/// Applies persisted desktop preferences to the shared service.
pub fn configure_global(config: ComputerConfig) {
    if let Some(service) = global() {
        service.configure(config);
    }
}

/// Stops the private Cua Driver runtime (app quit or disable).
pub fn shutdown_global() {
    if let Some(service) = global() {
        service.shutdown();
    }
}
