//! The machines paired in Connections as the interface sees them: one shared
//! picture of who answers, what runs there and what its owner allows.
use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use native_code_core::remote::{Connections, Machine};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

const EVERY: Duration = Duration::from_secs(10);
/// A machine that is away is asked less and less often.
const PATIENCE: u32 = 4;

/// What a machine says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Host {
    pub(crate) version: String,
    pub(crate) os: String,
    pub(crate) platform: String,
    pub(crate) providers: Vec<String>,
    capabilities: HashSet<String>,
    pub(crate) allows_bots: bool,
    pub(crate) allows_computer: bool,
    pub(crate) notice: Option<String>,
}

impl Host {
    pub(crate) fn read(environment: &str, value: &Value) -> Result<Self, String> {
        if value["environmentId"].as_str() != Some(environment) {
            return Err("Host identity changed".into());
        }
        let texts = |key: &str| {
            value[key].as_array().map(|all| {
                all.iter()
                    .filter_map(|one| one.as_str().map(str::to_owned))
                    .collect::<Vec<_>>()
            })
        };
        let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
        Ok(Self {
            version: text("hostVersion"),
            os: text("osVersion"),
            platform: text("platform"),
            providers: texts("providers").ok_or("Host returned an invalid provider list")?,
            capabilities: texts("capabilities")
                .unwrap_or_default()
                .into_iter()
                .collect(),
            allows_bots: value["policy"]["bots"] == true,
            allows_computer: value["policy"]["computer"] == true,
            notice: value["notice"].as_str().map(str::to_owned),
        })
    }

    pub(crate) fn offers(&self, capability: &str) -> bool {
        self.capabilities.contains(capability)
    }

    /// The host is older than this app, or lacks something it needs.
    pub(crate) fn needs_update(&self) -> bool {
        [
            "workspace.run",
            "git.worktreeCreate",
            "bots",
            "policy",
            "bridge.tools",
        ]
        .iter()
        .any(|one| !self.offers(one))
            || native_code_core::harness_updates::compare_versions(
                &self.version,
                env!("CARGO_PKG_VERSION"),
            )
            .is_lt()
    }

    pub(crate) fn is_mac(&self) -> bool {
        self.platform == "macos"
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Paired {
    pub(crate) machine: Machine,
    /// The last answer, kept while the machine is away.
    pub(crate) host: Option<Host>,
    /// Why it does not answer now.
    pub(crate) error: Option<String>,
    checked: bool,
    misses: u32,
    due: Option<Instant>,
}

impl Paired {
    fn new(machine: Machine) -> Self {
        Self {
            machine,
            host: None,
            error: None,
            checked: false,
            misses: 0,
            due: None,
        }
    }

    pub(crate) fn online(&self) -> bool {
        self.checked && self.error.is_none()
    }

    pub(crate) fn offline(&self) -> bool {
        self.error.is_some()
    }

    /// Why Bots cannot run there now, for the person to settle.
    pub(crate) fn unfit_for_bots(&self) -> Option<String> {
        let name = &self.machine.name;
        if self.machine.paused {
            return Some(format!(
                "You disconnected {name}. Messages wait here until you connect it again in Settings → Connections."
            ));
        }
        if self.offline() {
            return Some(format!(
                "{name} is offline. Messages wait here and are sent when it is back."
            ));
        }
        let host = self.host.as_ref()?;
        if !host.offers("bots") {
            Some(format!(
                "Update Native Code on {name} in Settings → Connections to run Bots there."
            ))
        } else if !host.allows_bots {
            Some(format!(
                "Bots are not allowed on {name} yet. Allow them in Settings → Connections."
            ))
        } else if host.providers.is_empty() {
            Some(format!(
                "{name} has no coding agent. Install and sign in to one there, such as Claude Code or Codex."
            ))
        } else {
            None
        }
    }

    /// How it is in a few words, and whether the person's threads can run there.
    pub(crate) fn for_threads(&self) -> (String, bool) {
        if self.machine.paused {
            return ("Disconnected in Settings → Connections".into(), false);
        }
        if self.offline() {
            return ("Offline".into(), false);
        }
        let Some(host) = self.host.as_ref().filter(|_| self.checked) else {
            return ("Checking…".into(), false);
        };
        let system = match host.platform.as_str() {
            "macos" => "macOS",
            "linux" => "Linux",
            other => other,
        };
        if host.providers.is_empty() {
            (format!("{system} · No coding agent there"), false)
        } else if host.needs_update() {
            (
                format!("{system} · Online · Update Native Code there"),
                true,
            )
        } else {
            (format!("{system} · Online"), true)
        }
    }

    fn settle(&mut self, answer: Result<Host, String>) {
        self.checked = true;
        match answer {
            Ok(host) => {
                self.host = Some(host);
                self.error = None;
                self.misses = 0;
                self.due = None;
            }
            Err(error) => {
                self.error = Some(error);
                self.misses = (self.misses + 1).min(PATIENCE);
                self.due = Some(Instant::now() + EVERY * (1 << (self.misses - 1)));
            }
        }
    }
}

pub(crate) struct Machines {
    remote: Option<Arc<Connections>>,
    pub(crate) paired: Vec<Paired>,
    pub(crate) loaded: bool,
    pub(crate) error: Option<String>,
    watchers: HashSet<&'static str>,
    asking: HashMap<String, Task<()>>,
    listing: Option<Task<()>>,
    /// Ask the machines once they are listed; `true` also those due later.
    ask: Option<bool>,
    clock: Option<Task<()>>,
}

struct Shared(Entity<Machines>);
impl Global for Shared {}

/// The app's one view of its machines, created on first use.
pub(crate) fn get(cx: &mut App) -> Entity<Machines> {
    if let Some(shared) = cx.try_global::<Shared>() {
        return shared.0.clone();
    }
    let entity = cx.new(|_| Machines::new(native_code_core::remote::default_connections().ok()));
    cx.set_global(Shared(entity.clone()));
    entity
}

impl Machines {
    fn new(remote: Option<Arc<Connections>>) -> Self {
        Self {
            remote,
            paired: Vec::new(),
            loaded: false,
            error: None,
            watchers: HashSet::new(),
            asking: HashMap::new(),
            listing: None,
            ask: None,
            clock: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn install_for_test(
        machines: Vec<(Machine, Result<Host, String>)>,
        cx: &mut App,
    ) -> Entity<Self> {
        let entity = cx.new(|_| {
            let mut shared = Self::new(None);
            shared.loaded = true;
            shared.paired = machines
                .into_iter()
                .map(|(machine, answer)| {
                    let mut paired = Paired::new(machine);
                    paired.settle(answer);
                    paired
                })
                .collect();
            shared
        });
        cx.set_global(Shared(entity.clone()));
        entity
    }

    /// Asks real machines, as the app does.
    #[cfg(test)]
    pub(crate) fn connect_for_test(remote: Arc<Connections>, cx: &mut App) -> Entity<Self> {
        let entity = cx.new(|_| Self::new(Some(remote)));
        cx.set_global(Shared(entity.clone()));
        entity
    }

    pub(crate) fn find(&self, environment: &str) -> Option<&Paired> {
        self.paired
            .iter()
            .find(|paired| paired.machine.environment_id == environment)
    }

    /// Keeps the picture current while someone needs it.
    pub(crate) fn watch(&mut self, who: &'static str, on: bool, cx: &mut Context<Self>) {
        let changed = if on {
            self.watchers.insert(who)
        } else {
            self.watchers.remove(who)
        };
        if self.watchers.is_empty() {
            self.clock = None;
            return;
        }
        if changed && on {
            self.refresh(true, cx);
        }
        if self.clock.is_none() && self.remote.is_some() {
            self.clock = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(EVERY).await;
                    if this.update(cx, |this, cx| this.refresh(false, cx)).is_err() {
                        break;
                    }
                }
            }));
        }
    }

    /// Lists the machines and asks each how it is. `now` also asks the ones
    /// that did not answer lately.
    pub(crate) fn refresh(&mut self, now: bool, cx: &mut Context<Self>) {
        self.ask = Some(now || self.ask == Some(true));
        self.list(cx);
    }

    /// Learns which machines there are, without reaching any of them.
    pub(crate) fn know(&mut self, cx: &mut Context<Self>) {
        if !self.loaded {
            self.list(cx);
        }
    }

    fn list(&mut self, cx: &mut Context<Self>) {
        if self.listing.is_some() {
            return;
        }
        let Some(remote) = self.remote.clone() else {
            self.loaded = true;
            return;
        };
        let work = cx.background_executor().spawn(async move { remote.list() });
        self.listing = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let before = (
                    this.loaded,
                    this.error.clone(),
                    this.paired
                        .iter()
                        .map(|paired| {
                            (
                                paired.machine.id.clone(),
                                paired.machine.endpoint.clone(),
                                paired.machine.environment_id.clone(),
                                paired.host.clone(),
                                paired.error.clone(),
                            )
                        })
                        .collect::<Vec<_>>(),
                );
                this.listing = None;
                this.loaded = true;
                match result {
                    Ok(machines) => {
                        this.error = None;
                        let mut known: HashMap<_, _> = this
                            .paired
                            .drain(..)
                            .map(|paired| (paired.machine.id.clone(), paired))
                            .collect();
                        this.paired = machines
                            .into_iter()
                            .map(|machine| match known.remove(&machine.id) {
                                Some(paired) => Paired { machine, ..paired },
                                None => Paired::new(machine),
                            })
                            .collect();
                        let ask = this.ask.take();
                        let due: Vec<_> = this
                            .paired
                            .iter()
                            .filter(|_| ask.is_some())
                            .filter(|one| {
                                ask == Some(true) || one.due.is_none_or(|at| at <= Instant::now())
                            })
                            .map(|one| one.machine.clone())
                            .collect();
                        for machine in due {
                            this.ask(machine, cx);
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
                let after = (
                    this.loaded,
                    this.error.clone(),
                    this.paired
                        .iter()
                        .map(|paired| {
                            (
                                paired.machine.id.clone(),
                                paired.machine.endpoint.clone(),
                                paired.machine.environment_id.clone(),
                                paired.host.clone(),
                                paired.error.clone(),
                            )
                        })
                        .collect::<Vec<_>>(),
                );
                if after != before {
                    cx.notify();
                }
            });
        }));
    }

    fn ask(&mut self, machine: Machine, cx: &mut Context<Self>) {
        let Some(remote) = self.remote.clone() else {
            return;
        };
        if self.asking.contains_key(&machine.id) {
            return;
        }
        let id = machine.id.clone();
        let work = cx.background_executor().spawn(async move {
            remote
                .request(&machine.id, "environment.describe", json!({}))
                .and_then(|value| Host::read(&machine.environment_id, &value))
        });
        let target = id.clone();
        self.asking.insert(
            id,
            cx.spawn(async move |this, cx| {
                let answer = work.await;
                let _ = this.update(cx, |this, cx| {
                    this.asking.remove(&target);
                    if let Some(paired) =
                        this.paired.iter_mut().find(|one| one.machine.id == target)
                    {
                        paired.settle(answer);
                    }
                    cx.notify();
                });
            }),
        );
    }
}

#[cfg(test)]
pub(crate) fn host_for_test() -> Host {
    Host::read(
        "mac",
        &json!({
            "environmentId":"mac",
            "hostVersion":env!("CARGO_PKG_VERSION"),
            "osVersion":"macOS 15.8.5",
            "platform":"macos",
            "providers":["claude"],
            "capabilities":["workspace.run","git.worktreeCreate","bots","policy","bridge","bridge.tools"],
            "policy":{"bots":true,"computer":false}
        }),
    )
    .unwrap()
}

/// A host from before the app lent it the Vault, sandboxes, images and MCP.
#[cfg(test)]
pub(crate) fn old_host_for_test() -> Host {
    let mut host = host_for_test();
    host.capabilities.remove("bridge.tools");
    host
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mac() -> Paired {
        Paired::new(Machine {
            id: "m".into(),
            name: "Mac".into(),
            endpoint: "http://127.0.0.1:1".into(),
            environment_id: "mac".into(),
            ssh: None,
            paused: false,
            relay: None,
            relay_online: None,
            last_seen_at: None,
        })
    }

    #[test]
    fn another_identity_is_never_a_healthy_machine() {
        assert_eq!(
            Host::read(
                "known",
                &json!({"environmentId":"other","providers":["codex"]})
            ),
            Err("Host identity changed".into())
        );
    }

    #[test]
    fn an_old_or_lesser_host_needs_an_update_and_a_newer_one_does_not() {
        let current = host_for_test();
        assert!(!current.needs_update());
        assert!(
            Host {
                version: "0.1.0".into(),
                ..current.clone()
            }
            .needs_update()
        );
        assert!(
            !Host {
                version: "99.0.0".into(),
                ..current.clone()
            }
            .needs_update()
        );
        assert!(
            Host {
                capabilities: ["workspace.run".to_owned()].into(),
                ..current
            }
            .needs_update()
        );
    }

    #[test]
    fn a_machine_that_goes_away_is_remembered_and_asked_less_often() {
        let mut mac = mac();
        assert!(!mac.online() && !mac.offline());
        mac.settle(Ok(host_for_test()));
        assert!(mac.online() && mac.unfit_for_bots().is_none());
        mac.settle(Err("Machine is unreachable.".into()));
        let first = mac.due.unwrap();
        mac.settle(Err("Machine is unreachable.".into()));
        assert!(mac.due.unwrap() > first);
        assert!(mac.offline());
        assert_eq!(mac.host.as_ref().unwrap().os, "macOS 15.8.5");
        assert!(mac.unfit_for_bots().unwrap().contains("offline"));
        mac.settle(Ok(Host {
            allows_bots: false,
            ..host_for_test()
        }));
        assert!(mac.unfit_for_bots().unwrap().contains("not allowed"));
    }
}
