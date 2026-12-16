//! Native integrated browser.
//!
//! A real Chromium-family engine (installed Edge/Chrome) runs headless with an
//! isolated profile under the app's data directory. A loopback CDP connection
//! streams the active tab into GPUI, handles uploads/downloads and lets both the
//! UI and model tools drive the same tabs. No Node, Tauri or user browser
//! profile is involved.
mod cdp;
mod launch;
mod service;
mod snapshot;
mod store;
mod tool_spec;
mod util;
mod ws;

pub use launch::open_with_os;
pub use service::{
    AnnotationResult, BrowserService, BrowserViewer, ClickOutcome, DialogInfo, DownloadInfo,
    ElementDetails, FramePixels, TabInfo, UiSnapshot,
};
pub use store::{Bookmark, HistoryEntry};
pub use tool_spec::{
    definitions as tool_definitions, documentation_text, BROWSER_GUIDE, TOOL_NAMES,
};
pub use util::{normalize_address, normalize_tool_url};

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};

static GLOBAL: OnceLock<Mutex<Option<Arc<BrowserService>>>> = OnceLock::new();

fn global_slot() -> &'static Mutex<Option<Arc<BrowserService>>> {
    GLOBAL.get_or_init(|| Mutex::new(None))
}

/// Sets the app data root for the shared browser service. Called once by the
/// desktop shell before any provider turn; later calls keep the first service.
pub fn init_global(root: PathBuf) -> Result<BrowserService, String> {
    let mut slot = global_slot()
        .lock()
        .map_err(|_| "Browser service state unavailable".to_owned())?;
    if let Some(service) = slot.as_ref() {
        return Ok((**service).clone());
    }
    let service = Arc::new(BrowserService::start(root)?);
    *slot = Some(service.clone());
    Ok((*service).clone())
}

/// The shared browser service, if the desktop shell initialized it.
pub fn global() -> Option<BrowserService> {
    global_slot()
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(|service| (**service).clone()))
}

/// Executes a model tool against the shared integrated browser.
pub fn execute_tool(tool: &str, arguments: &serde_json::Value) -> Result<String, String> {
    let service = global().ok_or(
        "The integrated browser is not available in this process. Open Native Code and start a chat turn from the app.",
    )?;
    service.execute_tool(tool, arguments)
}

/// Stops the browser engine and its isolated process tree (app quit).
pub fn shutdown_global() {
    if let Ok(slot) = global_slot().lock() {
        if let Some(service) = slot.as_ref() {
            service.shutdown();
        }
    }
}

#[cfg(test)]
mod integration_tests;
