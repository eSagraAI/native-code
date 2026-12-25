//! Sends one turn's desktop calls to the place its Bot works in. The place is
//! chosen by the first call that needs a screen and kept until the turn ends, so
//! a turn that only talks starts nothing and one that works never jumps between
//! screens.
use super::{
    audit::{self, Entry},
    place::{self, DesktopTarget, Plan, PolicyInput},
    service::{DesktopService, Seat},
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
        if let Some(place) = &lock(&self.state).place {
            return Ok(place.clone());
        }
        if self.ended.load(Ordering::Acquire) {
            return Err("This turn already ended.".into());
        }
        let plan = self.plan();
        if plan.desktop.is_empty() {
            return Err(if plan.notes.is_empty() {
                format!("{} has no desktop.", self.owner.name)
            } else {
                plan.notes.join(" ")
            });
        }
        // What the plan already ruled out explains a fallback too.
        let mut notes = plan.notes.clone();
        for target in plan.desktop {
            match self.open(target) {
                Ok(place) => {
                    let mut state = lock(&self.state);
                    if state.ended {
                        drop(state);
                        self.close(&place);
                        return Err("This turn already ended.".into());
                    }
                    state.place = Some(place.clone());
                    state.notes = if notes.is_empty() {
                        Vec::new()
                    } else {
                        notes.insert(0, format!("Working on the {}.", target.label()));
                        notes
                    };
                    return Ok(place);
                }
                Err(error) => {
                    if !notes.contains(&error) {
                        notes.push(error);
                    }
                }
            }
        }
        Err(notes.join(" "))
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
        self.service.attach(&name, session);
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
        let docker_seat = match &place {
            Some(Place::Docker { seat, .. }) => Some(seat.clone()),
            Some(Place::Host(_)) => None,
            None => plan
                .desktop
                .first()
                .filter(|target| **target != DesktopTarget::Host)
                .map(|target| self.service.seat(*target, &self.owner.bot)),
        };
        if let Some(seat) = docker_seat {
            lines.push(format!(
                "folder: {} in the desktop is {} on this computer",
                seat.workdir,
                seat.host_dir.display()
            ));
            let queue = self.service.desk(&seat.container).queue.view();
            if let Some(holder) = queue.holder {
                lines.push(format!("screen in use by: {holder}"));
            }
            if !queue.waiting.is_empty() {
                lines.push(format!(
                    "waiting for the screen: {}",
                    queue.waiting.join(", ")
                ));
            }
            lines.push(if self.service.config().full_input {
                "input: background, or deliveryMode \"foreground\" for keys, scrolling and pixels"
                    .into()
            } else {
                "input: background only; keys and scrolling need \"Full input\" in Settings → Bot desktops".into()
            });
        }
        if self.input.unattended {
            lines.push("nobody is in front of this turn".into());
        }
        lines.extend(plan.notes.iter().map(|note| format!("note: {note}")));
        lines.join("\n")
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
