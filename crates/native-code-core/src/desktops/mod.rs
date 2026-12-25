//! Where Bots work: a private or shared Linux desktop in Docker, the user's own
//! computer, cloud sandboxes, the integrated browser, or nothing.
//!
//! [`place`] holds the saved choice and the policy, [`docker`] talks to the
//! engine, [`service`] owns the containers, [`lease`] shares one screen fairly
//! and [`router`] sends a turn's `computer_*` calls to the right desktop. See
//! `docs/BOT_DESKTOPS.md`.
pub mod audit;
mod cli;
mod docker;
mod lease;
mod place;
#[cfg(test)]
mod real_tests;
mod router;
mod service;
#[cfg(test)]
mod tests;
mod tools;
mod turn;

pub use cli::client;
pub use docker::{
    image_tag, Container, ContainerState, Engine, EngineState, Image, BASE_IMAGE, NOT_INSTALLED,
};
pub use lease::QueueView;
pub use place::{
    describe, plan, BotWorkplace, DesktopTarget, DockerReadiness, Plan, PolicyInput, Workplace,
};
pub use router::{TurnOwner, TurnRouter};
pub use service::{
    BuildState, DesktopConfig, DesktopService, DesktopView, Overview, Seat, IMAGE_MISSING,
};
pub use tools::{definitions as tool_definitions, documentation_text, NAMES as TOOL_NAMES};

pub use turn::{owner as turn_owner, policy as turn_policy, unattended};

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

static GLOBAL: Mutex<Option<Arc<DesktopService>>> = Mutex::new(None);

/// Starts the shared service. The first root wins for the life of the process.
pub fn init_global(root: PathBuf) -> Result<Arc<DesktopService>, String> {
    let mut slot = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(service) = slot.as_ref() {
        return Ok(service.clone());
    }
    let service = DesktopService::start(root)?;
    *slot = Some(service.clone());
    Ok(service)
}

pub fn global() -> Option<Arc<DesktopService>> {
    GLOBAL.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn shutdown_global() {
    if let Some(service) = global() {
        service.shutdown();
    }
}
