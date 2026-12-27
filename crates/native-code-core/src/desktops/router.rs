//! Sends one turn's desktop calls to the place its Bot works in. The place is
//! chosen by the first call that needs a screen and kept until the turn ends, so
//! a turn that only talks starts nothing and one that works never jumps between
//! screens.
use super::{
    audit::{self, Entry},
    docker::ContainerState,
    place::{self, DesktopTarget, Plan, PolicyInput, Workplace},
    service::{DesktopService, Seat, StopOutcome},
    tools,
};
use crate::computer::{self, ComputerService, ToolOutput};
use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::Duration,
};

/// Kept under the provider's own tool timeout, so waiting for the shared screen
/// ends in an answer the model can act on.
const SCREEN_WAIT: Duration = Duration::from_secs(40);

#[derive(Clone, Debug)]
pub struct TurnOwner {
    pub session: i64,
    pub bot: String,
    pub name: String,
}

#[derive(Clone)]
enum Place {
    Host(Arc<ComputerService>),
    Docker {
        seat: Seat,
        driver: Arc<ComputerService>,
    },
}

impl Place {
    fn target(&self) -> DesktopTarget {
        match self {
            Self::Host(_) => DesktopTarget::Host,
            Self::Docker { seat, .. } => seat.target,
        }
    }
    fn driver(&self) -> &Arc<ComputerService> {
        match self {
            Self::Host(driver) | Self::Docker { driver, .. } => driver,
        }
    }
}

#[derive(Default)]
struct State {
    place: Option<Place>,
    /// Why earlier choices were skipped; told to the model once.
    notes: Vec<String>,
    ended: bool,
}

pub struct TurnRouter {
    service: Arc<DesktopService>,
    host: Option<Arc<ComputerService>>,
    owner: TurnOwner,
    input: PolicyInput,
    state: Mutex<State>,
    /// Starting a desktop takes seconds; parallel calls wait for the same one.
    choosing: Mutex<()>,
    screen_wait: Duration,
    ended: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Ends one screen call even if the driver panics.
struct Using<'a>(&'a super::service::Desk, i64);
impl Drop for Using<'_> {
    fn drop(&mut self) {
        self.0.queue.finish(self.1);
        self.0.touch();
    }
}

impl TurnRouter {
    pub fn new(
        service: Arc<DesktopService>,
        host: Option<Arc<ComputerService>>,
        owner: TurnOwner,
        input: PolicyInput,
    ) -> Self {
        Self {
            service,
            host,
            owner,
            input,
            state: Mutex::default(),
            choosing: Mutex::default(),
            screen_wait: SCREEN_WAIT,
            ended: AtomicBool::new(false),
        }
    }

    #[cfg(test)]
    pub(super) fn with_screen_wait(mut self, wait: Duration) -> Self {
        self.screen_wait = wait;
        self
    }

    /// The plan with what is known about Docker right now.
    pub fn plan(&self) -> Plan {
        let mut input = self.input.clone();
        input.docker = self.service.readiness();
        input.private_full = self.service.private_full(&self.owner.bot);
        place::plan(&input)
    }

    /// Whether this turn can only use the user's own computer.
    pub fn host_only(&self) -> bool {
        self.plan().desktop == [DesktopTarget::Host]
    }

    /// The desktop this turn uses, once it needed one.
    pub fn target(&self) -> Option<DesktopTarget> {
        lock(&self.state).place.as_ref().map(Place::target)
    }

    fn title(&self, target: DesktopTarget) -> String {
        match target {
            DesktopTarget::Shared => format!("{} on the shared desktop", self.owner.name),
            _ => format!("{}'s desktop", self.owner.name),
        }
    }

    fn choose(&self) -> Result<Place, String> {
        let _one = lock(&self.choosing);
        self.choose_locked()
    }

    /// Destination choice shared by `computer_*` and `desktop_start`. Owns
    /// `self.choosing`.
    fn choose_locked(&self) -> Result<Place, String> {
        if let Some(place) = &lock(&self.state).place {
            return Ok(place.clone());
        }
        if self.ended.load(Ordering::Acquire) {
            return Err("This turn already ended.".into());
        }
        // Stale Docker knowledge must not decide a turn's fallback: refresh
        // once when the first call actually needs a desktop.
        self.service.refresh_if_stale();
        let plan = self.plan();
        if plan.desktop.is_empty() {
            return Err(if plan.notes.is_empty() {
                format!("{} has no desktop.", self.owner.name)
            } else {
                plan.notes.join(" ")
            });
        }
        let mut errors: Vec<String> = Vec::new();
        for target in &plan.desktop {
            match self.open(*target) {
                Ok(place) => {
                    let mut state = lock(&self.state);
                    if state.ended {
                        drop(state);
                        self.close(&place);
                        return Err("This turn already ended.".into());
                    }
                    let mut notes = errors;
                    // Plan notes explain missing pieces; only a PC fallback
                    // needs them on success (why this PC instead of Docker).
                    // For a Docker destination they would be noise (for
                    // example the unattended-PC warning when Docker works).
                    if *target == DesktopTarget::Host {
                        let mut plan_notes = plan.notes.clone();
                        plan_notes.extend(notes);
                        notes = plan_notes;
                    }
                    state.place = Some(place.clone());
                    state.notes = if notes.is_empty() {
                        Vec::new()
                    } else {
                        notes.insert(0, working_on(*target));
                        notes
                    };
                    return Ok(place);
                }
                Err(error) => {
                    if !errors.contains(&error) {
                        errors.push(error);
                    }
                }
            }
        }
        let mut all = plan.notes;
        for error in errors {
            if !all.contains(&error) {
                all.push(error);
            }
        }
        Err(all.join(" "))
    }

    fn open(&self, target: DesktopTarget) -> Result<Place, String> {
        let session = self.owner.session;
        if target == DesktopTarget::Host {
            let host = self
                .host
                .clone()
                .ok_or("Computer Use is not available in this process.")?;
            host.session_started(session);
            return Ok(Place::Host(host));
        }
        let name = self.service.container_name(target, &self.owner.bot);
        // Attached first, so the idle check cannot stop it while it starts.
        self.service.attach(&name, session, &self.owner.name);
        let opened = (|| {
            let seat = self
                .service
                .ensure_for(target, &self.owner.bot, Some(session))?;
            self.service.prepare_seat(&seat)?;
            let driver = self.service.driver(&seat, &self.title(target))?;
            Ok(Place::Docker { seat, driver })
        })();
        match opened {
            Ok(place) => {
                place.driver().session_started(session);
                Ok(place)
            }
            Err(error) => {
                self.service.detach(&name, session);
                Err(error)
            }
        }
    }

    fn close(&self, place: &Place) {
        place.driver().session_ended(self.owner.session);
        if let Place::Docker { seat, .. } = place {
            self.service.detach(&seat.container, self.owner.session);
        }
    }

    /// The turn is over: gives up the screen and the driver.
    pub fn end(&self) {
        self.ended.store(true, Ordering::Release);
        let place = {
            let mut state = lock(&self.state);
            state.ended = true;
            state.place.take()
        };
        if let Some(place) = place {
            self.close(&place);
        }
    }

    pub fn handle(&self, tool: &str, args: &Value) -> Result<ToolOutput, String> {
        match tool {
            "computer_docs" => return Ok(tools::text(tools::documentation_text())),
            "computer_status" if self.host_only() => {}
            "desktop_status" | "computer_status" => return Ok(tools::text(self.status())),
            "desktop_start" | "desktop_stop" | "desktop_restart" => return self.power(tool),
            _ if computer::TOOL_NAMES.contains(&tool) || tools::NAMES.contains(&tool) => {}
            _ => {
                return Err(format!(
                    "Unknown computer tool {tool:?}. Call computer_docs."
                ))
            }
        }
        if tool == "desktop_release" {
            return Ok(tools::text(self.release().into()));
        }
        let place = self.choose()?;
        let result = match (&place, tool) {
            (Place::Host(_), "desktop_exec") => Err(
                "desktop_exec only runs inside a Bot desktop. This turn uses this PC; use your normal shell."
                    .into(),
            ),
            (Place::Host(host), _) => host.execute_tool(self.owner.session, tool, args),
            (Place::Docker { seat, .. }, "desktop_exec") => self.exec(seat, args),
            (Place::Docker { seat, driver }, _) => self.on_screen(seat, driver, tool, args),
        };
        self.service.audit.record(&Entry {
            at_ms: now_ms(),
            bot: self.owner.bot.clone(),
            session: self.owner.session,
            target: place.target().id().into(),
            tool: tool.into(),
            detail: audit::detail(tool, args),
            unattended: self.input.unattended,
            ok: result.is_ok(),
        });
        let notes = std::mem::take(&mut lock(&self.state).notes);
        match result {
            Ok(mut output) if !notes.is_empty() => {
                output.text = format!("Note: {}\n\n{}", notes.join(" "), output.text);
                Ok(output)
            }
            Err(error) if !notes.is_empty() => Err(format!("{error}\n\nNote: {}", notes.join(" "))),
            other => other,
        }
    }

    fn on_screen(
        &self,
        seat: &Seat,
        driver: &Arc<ComputerService>,
        tool: &str,
        args: &Value,
    ) -> Result<ToolOutput, String> {
        let session = self.owner.session;
        let desk = self.service.desk(&seat.container);
        let granted = desk
            .queue
            .acquire(session, &self.owner.bot, &self.owner.name, self.screen_wait)
            .map_err(|busy| {
                format!(
                    "The {} is in use by {}. You are number {} in line. Do something that does not need the screen, or call this tool again to keep waiting.",
                    seat.target.label(),
                    if busy.holder.is_empty() { "another turn" } else { &busy.holder },
                    busy.position
                )
            })?;
        let using = Using(&desk, session);
        if self.ended.load(Ordering::Acquire) {
            drop(using);
            desk.queue.release(session);
            return Err("This turn already ended.".into());
        }
        if seat.target == DesktopTarget::Shared {
            let inherited = desk.inherited.swap(false, Ordering::AcqRel);
            if granted.previous.is_some() || inherited {
                if let Err(error) = self.service.hand_over(seat, granted.previous.as_deref()) {
                    // Never drive a screen that may still show another Bot's apps.
                    desk.inherited.store(true, Ordering::Release);
                    return Err(error);
                }
            }
        }
        driver
            .execute_tool(session, tool, args)
            .map_err(|error| tools::for_bot_desktop(&error))
    }

    fn exec(&self, seat: &Seat, args: &Value) -> Result<ToolOutput, String> {
        let command = args["command"]
            .as_str()
            .map(str::trim)
            .filter(|command| !command.is_empty())
            .ok_or("desktop_exec needs a \"command\".")?;
        let seconds = args["timeoutSeconds"].as_u64().unwrap_or(60).clamp(1, 300);
        let background = args["background"].as_bool().unwrap_or(false);
        let output = self.service.exec(seat, command, seconds, background)?;
        tools::format_exec(&output, seconds, background)
    }

    /// Agent-facing power control: `desktop_start`, `desktop_stop` and
    /// `desktop_restart`. Every path follows this turn's plan and ownership;
    /// none of them ever starts, stops or restarts the user's own PC.
    fn power(&self, tool: &str) -> Result<ToolOutput, String> {
        let outcome = match tool {
            "desktop_start" => self.start_desktop(),
            "desktop_stop" => self.stop_desktop(),
            "desktop_restart" => self.restart_desktop(),
            _ => Err((format!("Unknown power tool {tool:?}."), "none".into())),
        };
        let notes = std::mem::take(&mut lock(&self.state).notes);
        match outcome {
            Ok(outcome) => {
                self.audit_power(tool, &outcome.target, true, &outcome.detail);
                let mut text = outcome.text;
                if !notes.is_empty() {
                    text = format!("Note: {}\n\n{text}", notes.join(" "));
                }
                Ok(tools::text(text))
            }
            Err((error, target)) => {
                self.audit_power(tool, &target, false, "refused");
                Err(if notes.is_empty() {
                    error
                } else {
                    format!("{error}\n\nNote: {}", notes.join(" "))
                })
            }
        }
    }

    fn audit_power(&self, tool: &str, target: &str, ok: bool, detail: &str) {
        self.service.audit.record(&Entry {
            at_ms: now_ms(),
            bot: self.owner.bot.clone(),
            session: self.owner.session,
            target: target.into(),
            tool: tool.into(),
            detail: detail.into(),
            unattended: self.input.unattended,
            ok,
        });
    }

    fn host_power_refusal(&self) -> String {
        "This turn works on this PC through Computer Use. Native Code never stops, restarts or starts your computer; these tools only manage a Bot desktop in Docker.".into()
    }

    /// The Docker destination this turn corresponds to right now, if any.
    fn docker_target(&self, plan: &Plan, place: Option<&Place>) -> Option<DesktopTarget> {
        match place {
            Some(Place::Docker { seat, .. }) => Some(seat.target),
            Some(Place::Host(_)) => None,
            None => plan
                .desktop
                .iter()
                .copied()
                .find(|target| *target != DesktopTarget::Host),
        }
    }

    fn no_desktop_target(&self, plan: &Plan) -> (String, String) {
        let host = plan.place == Workplace::Host || plan.desktop.contains(&DesktopTarget::Host);
        if host {
            (self.host_power_refusal(), DesktopTarget::Host.id().into())
        } else if !plan.notes.is_empty() {
            (
                format!(
                    "There is no Bot desktop to manage. {}",
                    plan.notes.join(" ")
                ),
                plan.place.id().into(),
            )
        } else {
            (
                format!("{} has no Bot desktop.", self.owner.name),
                plan.place.id().into(),
            )
        }
    }

    fn clear_place(&self, container: &str) {
        let taken = {
            let mut state = lock(&self.state);
            match &state.place {
                Some(Place::Docker { seat, .. }) if seat.container == container => {
                    state.place.take()
                }
                _ => None,
            }
        };
        if let Some(place) = taken {
            self.close(&place);
        }
    }

    fn start_desktop(&self) -> Result<PowerOutcome, (String, String)> {
        let _one = lock(&self.choosing);
        if self.ended.load(Ordering::Acquire) {
            return Err(("This turn already ended.".into(), "none".into()));
        }
        let existing = lock(&self.state).place.clone();
        match existing {
            Some(Place::Host(_)) => {
                let text = "This turn works on this PC through Computer Use. There is nothing to start, and Native Code never powers this PC on or off.".into();
                Ok(PowerOutcome {
                    text,
                    target: DesktopTarget::Host.id().into(),
                    detail: "host: nothing to start".into(),
                })
            }
            Some(Place::Docker { seat, .. }) => {
                // Idempotent: bring it back if something stopped it underneath
                // this turn, otherwise confirm it is running.
                let ensured = self
                    .service
                    .ensure_for(seat.target, &self.owner.bot, Some(self.owner.session))
                    .and_then(|seat| {
                        self.service.prepare_seat(&seat)?;
                        Ok(seat)
                    });
                match ensured {
                    Ok(seat) => Ok(PowerOutcome {
                        text: format!(
                            "The {} ({}) is running. Folder: {} (inside the desktop).",
                            seat.target.label(),
                            seat.container,
                            seat.workdir
                        ),
                        target: seat.target.id().into(),
                        detail: "running".into(),
                    }),
                    Err(error) => {
                        self.clear_place(&seat.container);
                        Err((error, seat.target.id().into()))
                    }
                }
            }
            None => {
                // A PC-only destination has nothing to start; report its real
                // state without opening a session on the host PC.
                self.service.refresh_if_stale();
                let planned = self.plan();
                if planned.desktop.is_empty() {
                    let message = if planned.notes.is_empty() {
                        format!("{} has no desktop.", self.owner.name)
                    } else {
                        planned.notes.join(" ")
                    };
                    return Err((message, planned.place.id().into()));
                }
                if planned.desktop == [DesktopTarget::Host] {
                    return Ok(PowerOutcome {
                        text: "This turn uses this PC through Computer Use; there is nothing to start, and Native Code never powers this PC on or off.".into(),
                        target: DesktopTarget::Host.id().into(),
                        detail: "host: nothing to start".into(),
                    });
                }
                let place = match self.choose_locked() {
                    Ok(place) => place,
                    Err(error) => {
                        let target = self.power_target_for_audit();
                        return Err((error, target));
                    }
                };
                let target = place.target();
                let text = match &place {
                    Place::Host(_) => "This turn uses this PC through Computer Use (the destination allowed by its policy). There is nothing to start; Native Code never powers this PC on or off.".to_string(),
                    Place::Docker { seat, .. } => {
                        let state = self.service.cached_state(&seat.container);
                        let already = state.as_ref().is_some_and(|c| c.state == ContainerState::Running);
                        if already {
                            format!(
                                "The {} ({}) is running. Folder: {} (inside the desktop).",
                                seat.target.label(),
                                seat.container,
                                seat.workdir
                            )
                        } else {
                            format!(
                                "Started the {} ({}). Folder: {} (inside the desktop).",
                                seat.target.label(),
                                seat.container,
                                seat.workdir
                            )
                        }
                    }
                };
                Ok(PowerOutcome {
                    text,
                    target: target.id().into(),
                    detail: if target == DesktopTarget::Host {
                        "host: nothing to start".into()
                    } else {
                        "running".into()
                    },
                })
            }
        }
    }

    fn power_target_for_audit(&self) -> String {
        let plan = self.plan();
        if plan.place == Workplace::Host || plan.desktop == [DesktopTarget::Host] {
            return "host".into();
        }
        if plan.desktop.is_empty() {
            return plan.place.id().into();
        }
        match &lock(&self.state).place {
            Some(Place::Docker { seat, .. }) => seat.target.id().into(),
            Some(Place::Host(_)) => "host".into(),
            None => plan
                .desktop
                .iter()
                .find(|target| **target != DesktopTarget::Host)
                .map_or_else(|| "host".into(), |target| target.id().into()),
        }
    }

    fn stop_desktop(&self) -> Result<PowerOutcome, (String, String)> {
        let _one = lock(&self.choosing);
        if self.ended.load(Ordering::Acquire) {
            return Err(("This turn already ended.".into(), "none".into()));
        }
        let existing = lock(&self.state).place.clone();
        if matches!(existing, Some(Place::Host(_))) {
            return Err((self.host_power_refusal(), DesktopTarget::Host.id().into()));
        }
        self.service.refresh_if_stale();
        let plan = self.plan();
        let Some(target) = self.docker_target(&plan, existing.as_ref()) else {
            let (error, audit) = self.no_desktop_target(&plan);
            return Err((error, audit));
        };
        let seat = self.service.seat(target, &self.owner.bot);
        match self.service.stop_for_turn(&seat, self.owner.session) {
            Ok(outcome) => {
                // The cached driver belongs to the stopped container; drop it
                // so the next computer_* call starts the desktop again cleanly.
                self.clear_place(&seat.container);
                let (text, detail) = match outcome {
                    StopOutcome::Stopped => (
                        format!(
                            "Stopped the {} ({}) without deleting data: /home/cua and the Bot's folder are kept. desktop_start or the next computer_* call starts it again.",
                            target.label(),
                            seat.container
                        ),
                        "stopped; data kept".to_string(),
                    ),
                    StopOutcome::AlreadyStopped(detail) => {
                        let why = if detail.trim().is_empty() {
                            String::new()
                        } else {
                            format!(" ({})", detail.trim())
                        };
                        (
                            format!(
                                "The {} ({}) is already stopped{why}. Its data is kept.",
                                target.label(),
                                seat.container
                            ),
                            "already stopped".to_string(),
                        )
                    }
                    StopOutcome::Missing => (
                        format!(
                            "No {} container exists for this Bot yet; nothing to stop.",
                            target.label()
                        ),
                        "not created yet".to_string(),
                    ),
                };
                Ok(PowerOutcome {
                    text,
                    target: target.id().into(),
                    detail,
                })
            }
            Err(error) => Err((error, target.id().into())),
        }
    }

    fn restart_desktop(&self) -> Result<PowerOutcome, (String, String)> {
        let _one = lock(&self.choosing);
        if self.ended.load(Ordering::Acquire) {
            return Err(("This turn already ended.".into(), "none".into()));
        }
        let existing = lock(&self.state).place.clone();
        if matches!(existing, Some(Place::Host(_))) {
            return Err((self.host_power_refusal(), DesktopTarget::Host.id().into()));
        }
        self.service.refresh_if_stale();
        let plan = self.plan();
        let Some(target) = self.docker_target(&plan, existing.as_ref()) else {
            let (error, audit) = self.no_desktop_target(&plan);
            return Err((error, audit));
        };
        let seat = self.service.seat(target, &self.owner.bot);
        match self.service.restart_for_turn(&seat, self.owner.session) {
            Ok(()) => {
                // The restart stopped this turn's driver runtime; reconnect the
                // same destination so later computer_* calls keep working.
                self.clear_place(&seat.container);
                match self.open(target) {
                    Ok(place) => {
                        let mut state = lock(&self.state);
                        if state.ended {
                            drop(state);
                            self.close(&place);
                            return Err(("This turn already ended.".into(), target.id().into()));
                        }
                        state.place = Some(place);
                    }
                    Err(error) => {
                        return Err((
                            format!(
                                "The {} restarted, but this turn could not reconnect: {error}",
                                target.label()
                            ),
                            target.id().into(),
                        ))
                    }
                }
                Ok(PowerOutcome {
                    text: format!(
                        "Restarted the {} ({}). Its data is kept and it is running again.",
                        target.label(),
                        seat.container
                    ),
                    target: target.id().into(),
                    detail: "restarted; data kept".into(),
                })
            }
            Err(error) => Err((error, target.id().into())),
        }
    }

    fn release(&self) -> &'static str {
        let place = lock(&self.state).place.clone();
        match place {
            Some(Place::Docker { seat, .. })
                if self
                    .service
                    .desk(&seat.container)
                    .queue
                    .release(self.owner.session) =>
            {
                "Screen released. The next computer_* call asks for it again."
            }
            _ => "This turn does not hold a Bot desktop's screen.",
        }
    }

    fn status(&self) -> String {
        let plan = self.plan();
        let place = lock(&self.state).place.clone();
        let checking_snapshot = self.service.overview();
        let mut lines = vec![format!("works in: {}", plan.place.label())];
        match &place {
            Some(place) => lines.push(format!("this turn uses: {}", place.target().label())),
            None if plan.desktop.is_empty() => lines.push("desktop: none".into()),
            None => lines.push(format!(
                "desktop: starts on the first computer_* call ({})",
                plan.desktop
                    .iter()
                    .map(|target| target.label())
                    .collect::<Vec<_>>()
                    .join(", then ")
            )),
        }
        if matches!(&place, Some(Place::Host(_))) || plan.desktop == [DesktopTarget::Host] {
            lines.push(
                "power: this PC (managed by you; the Bot desktop power tools never start, stop or restart it)"
                    .into(),
            );
        }
        let docker_seat = match &place {
            Some(Place::Docker { seat, .. }) => Some(seat.clone()),
            Some(Place::Host(_)) => None,
            None => plan
                .desktop
                .iter()
                .copied()
                .find(|target| *target != DesktopTarget::Host)
                .map(|target| self.service.seat(target, &self.owner.bot)),
        };
        if let Some(seat) = &docker_seat {
            if !checking_snapshot.checked {
                lines.push("power: unknown (Docker has not been checked yet)".into());
            } else if let Some(container) = checking_snapshot.find(&seat.container) {
                let mut power = format!("power: {}", container.state.label().to_lowercase());
                if container.outdated {
                    power.push_str(" (older image or limits; updates on its next start)");
                }
                if container.state == ContainerState::Stopped {
                    let reason = if !container.detail.trim().is_empty() {
                        container.detail.trim().to_string()
                    } else {
                        self.service
                            .stop_reason(&seat.container)
                            .unwrap_or_else(|| "stopped".into())
                    };
                    power.push_str(&format!(
                        " — {reason}; desktop_start or the next computer_* call starts it again"
                    ));
                } else if !container.detail.trim().is_empty() {
                    power.push_str(&format!(" — {}", container.detail.trim()));
                }
                lines.push(power);
            } else {
                lines.push(
                    "power: not created yet (desktop_start or the first computer_* call creates it)"
                        .into(),
                );
            }
            match self.service.last_used_secs(&seat.container) {
                Some(secs) => lines.push(format!("last used: {secs}s ago")),
                None => lines.push("last used: not yet in this app session".into()),
            }
            let config = self.service.config();
            lines.push(if config.idle_minutes == 0 {
                "idle limit: off (stays running until the app closes)".into()
            } else {
                format!(
                    "idle limit: stops after {} min without use",
                    config.idle_minutes
                )
            });
            lines.push(format!(
                "private desktops: {} of {} running (limit)",
                self.service.running_private(),
                config.max_private
            ));
            lines.push(format!(
                "folder: {} in the desktop is {} on this computer",
                seat.workdir,
                seat.host_dir.display()
            ));
            let desk = self.service.desk(&seat.container);
            let queue = desk.queue.view();
            match queue.holder {
                Some(holder) => lines.push(format!("screen in use by: {holder}")),
                None => lines.push("screen: free".into()),
            }
            if !queue.waiting.is_empty() {
                lines.push(format!(
                    "waiting for the screen: {}",
                    queue.waiting.join(", ")
                ));
            }
            if let Some(position) = desk.queue.position(self.owner.session) {
                lines.push(format!("your place in line: {position}"));
            }
            lines.push(if self.service.config().full_input {
                "input: background, or deliveryMode \"foreground\" for keys, scrolling and pixels"
                    .into()
            } else {
                "input: background only; keys and scrolling need \"Full input\" in Settings → Bot desktops".into()
            });
        } else if matches!(&place, Some(Place::Host(_))) {
            // Host power line was already added above.
        } else if plan.desktop.contains(&DesktopTarget::Host)
            && !matches!(&place, Some(Place::Host(_)))
        {
            lines.push(
                "fallback: this PC is allowed if the Bot desktop cannot run; the power tools never touch it"
                    .into(),
            );
        }
        if self.input.unattended {
            lines.push("nobody is in front of this turn".into());
        }
        lines.extend(plan.notes.iter().map(|note| format!("note: {note}")));
        lines.join("\n")
    }
}

struct PowerOutcome {
    text: String,
    target: String,
    detail: String,
}

fn working_on(target: DesktopTarget) -> String {
    match target {
        DesktopTarget::Host => "Working on this PC.".into(),
        DesktopTarget::Private => "Working on the private desktop.".into(),
        DesktopTarget::Shared => "Working on the shared desktop.".into(),
    }
}

impl Drop for TurnRouter {
    fn drop(&mut self) {
        self.end();
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}
