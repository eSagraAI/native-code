//! The Mac and Linux machines paired with this desktop: adding one over SSH or
//! by URL, how each is doing, what it allows, and taking it off again.
mod details;

use crate::{
    input::{self, Input},
    machines::{self, Paired},
    popover::AnchorSlot,
    settings::{
        Section, SettingsView,
        widgets::{
            Choice, Tone, confirm, empty, field, form, form_actions, help, icon_action, labelled,
            loading, mark, notice, primary_button, secondary_button, status_badge,
        },
    },
    theme::*,
};
use gpui::{
    AnyElement, Context, Div, Focusable, FontWeight, Role, SharedString, Task, Window, div,
    prelude::*, px,
};
use native_code_core::remote::{Connections, JobView, Machine};
use serde_json::json;
use std::{sync::Arc, time::Duration};

const TARGET: &str = "SSH target";
const NAME: &str = "Machine name";
const PORT: &str = "SSH port";
const KEY: &str = "SSH private key";
const URL: &str = "Host URL";
const TOKEN: &str = "Host token";
const ANSWER: &str = "SSH password or passphrase";
const RELAY_NAME: &str = "Relay machine name";
const RELAY_KEY: &str = "Host relay public key";

#[derive(Default)]
pub(in crate::settings) struct ConnectionsState {
    adding: bool,
    url: bool,
    initialized: bool,
    /// The machine whose details are showing.
    open: Option<String>,
    /// The machine being asked something, and what for.
    asking: Option<(String, &'static str)>,
    computer: details::Computers,
    busy: bool,
    error: String,
    notice: String,
    updating: Option<String>,
    removing: Option<String>,
    revoking: bool,
    job: Option<JobView>,
    lease: Option<JobLease>,
    answering: bool,
    generation: u64,
    poll: Option<Task<()>>,
    progress: AnchorSlot,
    reveal_prompt: bool,
    /// Add machine menu shows the relay registration form.
    relay: bool,
    /// One-time enrollment command after registering a machine on the relay.
    enrollment: Option<RelayEnrollment>,
    /// The relay's own machine list (online / last seen), when signed in.
    relay_list: Option<Result<Vec<native_code_core::cloud::RelayMachine>, String>>,
    relay_busy: bool,
    relay_removing: Option<String>,
    relay_generation: u64,
}

/// The one-time command that enrolls a freshly registered machine on its host.
#[derive(Clone)]
struct RelayEnrollment {
    machine_id: String,
    name: String,
    public_key: String,
    command: String,
    copied: bool,
}

/// Dropping Settings while an SSH job is waiting must terminate its askpass wait.
struct JobLease {
    remote: Arc<Connections>,
    id: Option<String>,
}
impl Drop for JobLease {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            let remote = self.remote.clone();
            std::thread::spawn(move || {
                let _ = remote.ssh_cancel(&id);
            });
        }
    }
}

fn parse_port(value: &str) -> Result<Option<u16>, String> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    value
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
        .map(Some)
        .ok_or_else(|| "SSH port must be between 1 and 65535.".into())
}

fn remove_machine(remote: &Connections, machine: Machine, revoke: bool) -> Result<Machine, String> {
    if revoke {
        remote.request(&machine.id, "devices.revokeSelf", json!({})).map_err(|reason| format!(
            "Could not revoke access, so {} was not removed: {reason}. Reconnect and try again, or remove it from this desktop only and take its access away there with native-code-host devices revoke ID.", machine.name
        ))?;
    }
    remote.disconnect(&machine.id)?;
    Ok(machine)
}

impl SettingsView {
    fn initialize_connection_fields(&mut self, cx: &mut Context<Self>) {
        if self.connections.initialized {
            return;
        }
        self.connections.initialized = true;
        for (key, placeholder, secret) in [
            (TARGET, "user@my-mac-mini or an SSH alias", false),
            (NAME, "Optional, e.g. Home Mac mini", false),
            (PORT, "From SSH config", false),
            (KEY, "From your SSH agent or config", false),
            (URL, "http://127.0.0.1:3774", false),
            (TOKEN, "XXXXX-XXXXX-XXXXX", true),
            (ANSWER, "Password or passphrase", true),
            (RELAY_NAME, "Optional, e.g. Office Mac mini", false),
            (
                RELAY_KEY,
                "Paste the public key printed by native-code-host relay key",
                false,
            ),
        ] {
            let input = cx.new(|cx| {
                let mut input = Input::field(key, placeholder, content(0.35), cx);
                input.set_font_size(13.);
                input.set_secret(secret);
                if key == URL {
                    input.set_text("http://127.0.0.1:3774".into(), cx);
                }
                input
            });
            self._subscriptions
                .push(cx.subscribe(&input, |_, _, _: &input::Changed, cx| cx.notify()));
            self._subscriptions.push(cx.subscribe(
                &input,
                move |this, _, _: &input::Submitted, cx| match key {
                    TARGET | NAME | PORT | KEY => this.begin_connection(None, false, cx),
                    URL | TOKEN => this.connect_url(cx),
                    ANSWER => this.answer_connection(None, cx),
                    RELAY_NAME | RELAY_KEY => this.register_relay_machine(cx),
                    _ => {}
                },
            ));
            self.fields.insert(key.to_owned(), input);
        }
        let machines = machines::get(cx);
        self._subscriptions
            .push(cx.observe(&machines, |this, _, cx| this.machines_moved(cx)));
    }

    fn paired(&self, cx: &mut Context<Self>) -> Vec<Paired> {
        machines::get(cx).read(cx).paired.clone()
    }

    fn ask_machines_again(&self, cx: &mut Context<Self>) {
        machines::get(cx).update(cx, |machines, cx| machines.refresh(true, cx));
    }

    fn connection_value(&self, key: &'static str, cx: &Context<Self>) -> String {
        self.fields
            .get(key)
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_default()
    }

    fn clear_connection_field(&mut self, key: &'static str, cx: &mut Context<Self>) {
        if let Some(input) = self.fields.get(key) {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
    }

    fn connection_field(
        &mut self,
        key: &'static str,
        label: &'static str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let input = self.fields[key].clone();
        input.update(cx, |input, _| input.set_read_only(disabled));
        labelled(label, field(input).when(disabled, |d| d.opacity(0.4)))
    }

    pub(in crate::settings) fn watch_connections(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Connections || self.ctx.remote.is_none() {
            return;
        }
        self.initialize_connection_fields(cx);
        machines::get(cx).update(cx, |machines, cx| machines.watch("connections", true, cx));
        if self.connections.relay_list.is_none() && self.relay_signed_in(cx) {
            self.refresh_relay_machines(cx);
        }
    }

    pub(in crate::settings) fn leave_connections(&mut self, cx: &mut Context<Self>) {
        self.connections.generation += 1;
        self.connections.poll = None;
        self.connections.asking = None;
        self.connections.computer.clear();
        self.connections.lease = None;
        self.connections.job = None;
        self.connections.busy = false;
        self.connections.revoking = false;
        self.connections.answering = false;
        self.connections.removing = None;
        self.connections.relay = false;
        self.connections.relay_removing = None;
        self.connections.enrollment = None;
        self.clear_connection_field(ANSWER, cx);
        self.clear_connection_field(TOKEN, cx);
        if self.connections.initialized {
            machines::get(cx).update(cx, |machines, cx| machines.watch("connections", false, cx));
        }
    }

    pub(in crate::settings) fn dismiss_connections(&mut self, cx: &mut Context<Self>) -> bool {
        if self.section != Section::Connections
            || self.connections.busy
            || self.connections.revoking
        {
            return false;
        }
        if self.connections.removing.take().is_some() {
            cx.notify();
            return true;
        }
        if self.connections.adding || self.connections.url || self.connections.relay {
            self.connections.adding = false;
            self.connections.url = false;
            self.connections.relay = false;
            cx.notify();
            return true;
        }
        false
    }

    pub(in crate::settings) fn connections_window_state(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.connections.reveal_prompt {
            return;
        }
        self.connections.reveal_prompt = false;
        let weak = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = weak.update(cx, |this, cx| {
                if this.section != Section::Connections || !this.connections.busy {
                    return;
                }
                if let Some(target) = this.connections.progress.get() {
                    let viewport = this.scroll.bounds();
                    if target.top() < viewport.top() || target.bottom() > viewport.bottom() {
                        let offset = this.scroll.offset();
                        let delta = target.center().y - viewport.center().y;
                        let y = (offset.y - delta).clamp(-this.scroll.max_offset().y, px(0.));
                        this.scroll.set_offset(gpui::point(offset.x, y));
                    }
                }
                if this
                    .connections
                    .job
                    .as_ref()
                    .and_then(|job| job.prompt.as_ref())
                    .is_some_and(|prompt| !prompt.confirm)
                    && let Some(input) = this.fields.get(ANSWER)
                {
                    window.focus(&input.focus_handle(cx), cx);
                }
                cx.notify();
            });
        });
    }

    fn begin_connection(&mut self, machine: Option<String>, upgrade: bool, cx: &mut Context<Self>) {
        if self.connections.busy || self.connections.revoking {
            return;
        }
        let Some(remote) = self.ctx.remote.clone() else {
            return;
        };
        let target = self.connection_value(TARGET, cx).trim().to_owned();
        if machine.is_none() && target.is_empty() {
            return;
        }
        let port = match if machine.is_some() {
            Ok(None)
        } else {
            parse_port(&self.connection_value(PORT, cx))
        } {
            Ok(port) => port,
            Err(error) => {
                self.connections.error = error;
                cx.notify();
                return;
            }
        };
        let name = self.connection_value(NAME, cx).trim().to_owned();
        let key = self.connection_value(KEY, cx).trim().to_owned();
        self.connections.busy = true;
        self.connections.error.clear();
        self.connections.notice.clear();
        self.connections.job = None;
        self.connections.updating = machine.clone().filter(|_| upgrade);
        self.connections.generation += 1;
        let generation = self.connections.generation;
        let begin_remote = remote.clone();
        let work = cx.background_executor().spawn(async move {
            if let Some(id) = machine {
                begin_remote.ssh_reconnect(&id, upgrade)
            } else {
                begin_remote.ssh_begin(target, name, port, &key)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let id = result.as_ref().ok().cloned();
            let accepted = this
                .update(cx, |this, cx| {
                    if generation != this.connections.generation {
                        return false;
                    }
                    match result {
                        Ok(id) => {
                            this.connections.lease = Some(JobLease {
                                remote: remote.clone(),
                                id: Some(id.clone()),
                            });
                            this.connections.reveal_prompt = true;
                            this.poll_connection(id, generation, cx);
                        }
                        Err(error) => {
                            this.connections.error = error;
                            this.connections.busy = false;
                        }
                    }
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !accepted && let Some(id) = id {
                cx.background_executor()
                    .spawn(async move {
                        let _ = remote.ssh_cancel(&id);
                    })
                    .detach();
            }
        })
        .detach();
        cx.notify();
    }

    fn poll_connection(&mut self, id: String, generation: u64, cx: &mut Context<Self>) {
        let Some(remote) = self.ctx.remote.clone() else {
            return;
        };
        self.connections.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                let poll_remote = remote.clone();
                let poll_id = id.clone();
                let next = cx
                    .background_executor()
                    .spawn(async move { poll_remote.ssh_poll(&poll_id) })
                    .await;
                let keep_polling = this
                    .update(cx, |this, cx| {
                        if generation != this.connections.generation {
                            return false;
                        }
                        match next {
                            Ok(job) => {
                                let old_prompt = this
                                    .connections
                                    .job
                                    .as_ref()
                                    .and_then(|j| j.prompt.as_ref())
                                    .map(|p| p.id.as_str());
                                let next_prompt = job.prompt.as_ref().map(|p| p.id.as_str());
                                if old_prompt != next_prompt {
                                    this.connections.reveal_prompt = next_prompt.is_some();
                                    this.connections.answering = false;
                                    this.clear_connection_field(ANSWER, cx);
                                }
                                let done = job.done;
                                if done {
                                    if let Some(lease) = this.connections.lease.as_mut() {
                                        lease.id = None;
                                    }
                                    this.connections.lease = None;
                                    this.connections.busy = false;
                                    this.clear_connection_field(ANSWER, cx);
                                    if let Some(error) = &job.error {
                                        this.connections.error = error.clone();
                                    } else if let Some(machine) = &job.machine {
                                        this.connections.adding = false;
                                        this.connections.notice =
                                            if this.connections.updating.take().is_some() {
                                                format!(
                                                    "{} was updated and reconnected.",
                                                    machine.name
                                                )
                                            } else {
                                                this.connected(machine)
                                            };
                                        for key in [TARGET, NAME, PORT, KEY] {
                                            this.clear_connection_field(key, cx);
                                        }
                                    }
                                }
                                this.connections.job = Some(job);
                                if done {
                                    this.ask_machines_again(cx);
                                }
                                cx.notify();
                                !done
                            }
                            Err(error) => {
                                this.connections.error = error;
                                this.connections.busy = false;
                                this.connections.lease = None;
                                cx.notify();
                                false
                            }
                        }
                    })
                    .unwrap_or(false);
                if !keep_polling {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
            }
        }));
    }

    fn answer_connection(&mut self, value: Option<&str>, cx: &mut Context<Self>) {
        if self.connections.answering {
            return;
        }
        let Some(id) = self
            .connections
            .lease
            .as_ref()
            .and_then(|lease| lease.id.clone())
        else {
            return;
        };
        let Some(prompt) = self
            .connections
            .job
            .as_ref()
            .and_then(|job| job.prompt.clone())
        else {
            return;
        };
        let Some(remote) = self.ctx.remote.clone() else {
            return;
        };
        let answer = value.map(str::to_owned).unwrap_or_else(|| {
            if prompt.confirm {
                "yes".into()
            } else {
                self.connection_value(ANSWER, cx)
            }
        });
        self.connections.answering = true;
        self.connections.error.clear();
        let generation = self.connections.generation;
        let work = cx
            .background_executor()
            .spawn(async move { remote.ssh_answer(&id, &prompt.id, answer) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.connections.generation {
                    return;
                }
                match result {
                    Ok(()) => this.clear_connection_field(ANSWER, cx),
                    Err(error) => {
                        this.connections.error = error;
                        this.connections.answering = false;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn cancel_connection(&mut self, cx: &mut Context<Self>) {
        let Some(lease) = self.connections.lease.as_ref() else {
            return;
        };
        let Some(id) = lease.id.clone() else {
            return;
        };
        let remote = lease.remote.clone();
        let generation = self.connections.generation;
        let work = cx
            .background_executor()
            .spawn(async move { remote.ssh_cancel(&id) });
        cx.spawn(async move |this, cx| {
            if let Err(error) = work.await {
                let _ = this.update(cx, |this, cx| {
                    if generation == this.connections.generation {
                        this.connections.error = error;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn connect_url(&mut self, cx: &mut Context<Self>) {
        if self.connections.busy || self.connections.revoking {
            return;
        }
        let Some(remote) = self.ctx.remote.clone() else {
            return;
        };
        let url = self.connection_value(URL, cx);
        let token = self.connection_value(TOKEN, cx);
        if url.trim().is_empty() || token.trim().is_empty() {
            self.connections.error = "Enter the host URL and a pairing code.".into();
            cx.notify();
            return;
        }
        self.connections.busy = true;
        self.connections.error.clear();
        self.connections.notice.clear();
        self.connections.generation += 1;
        let generation = self.connections.generation;
        let work = cx
            .background_executor()
            .spawn(async move { remote.connect("".into(), url, token) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.connections.generation {
                    return;
                }
                this.connections.busy = false;
                match result {
                    Ok(machine) => {
                        this.clear_connection_field(TOKEN, cx);
                        this.connections.url = false;
                        this.connections.notice = this.connected(&machine);
                        this.ask_machines_again(cx);
                    }
                    Err(error) => this.connections.error = error,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn remove_connection(&mut self, machine: Machine, revoke: bool, cx: &mut Context<Self>) {
        if self.connections.busy || self.connections.revoking {
            return;
        }
        let Some(remote) = self.ctx.remote.clone() else {
            return;
        };
        self.connections.error.clear();
        self.connections.notice.clear();
        self.connections.revoking = true;
        self.connections.generation += 1;
        let generation = self.connections.generation;
        let work = cx
            .background_executor()
            .spawn(async move { remove_machine(&remote, machine, revoke) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.connections.generation { return; }
                this.connections.revoking = false;
                match result {
                    Ok(machine) => {
                        this.connections.removing = None;
                        this.connections.notice = if machine.relay.is_some() {
                            format!("{} was removed from this desktop. It is still registered on the relay until you remove it there.", machine.name)
                        } else if revoke {
                            format!("{} was removed and this desktop's access was revoked. The host and its sessions keep running.", machine.name)
                        } else {
                            format!("{} was removed from this desktop. The host and its sessions keep running, and it still accepts this desktop's credential.", machine.name)
                        };
                        this.ask_machines_again(cx);
                    }
                    Err(error) => this.connections.error = error,
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// A new machine opens on what it allows, which starts as nothing.
    fn connected(&mut self, machine: &Machine) -> String {
        self.connections.open = Some(machine.id.clone());
        format!(
            "{} is connected. Choose below what Bots may do there. To open a project of its own, use + next to Projects.",
            machine.name
        )
    }

    /// Opens one of the two ways to add a machine, with its first field ready.
    fn add_machine(&mut self, by_url: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.connections.busy || self.connections.revoking || self.ctx.remote.is_none() {
            return;
        }
        if self.paired(cx).is_empty() {
            self.disclosures.entry(details::GUIDE).or_insert(true);
        }
        self.connections.adding = !by_url;
        self.connections.url = by_url;
        self.connections.relay = false;
        self.connections.error.clear();
        self.connections.notice.clear();
        if let Some(input) = self.fields.get(if by_url { TOKEN } else { TARGET }) {
            window.focus(&input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    pub(super) fn connections_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.initialize_connection_fields(cx);
        let busy = self.connections.busy;
        let disabled = busy || self.ctx.remote.is_none() || self.connections.revoking;
        let mut page = Vec::new();
        let list_error = machines::get(cx).read(cx).error.clone();
        let error = Some(self.connections.error.clone())
            .filter(|error| !error.is_empty())
            .or(list_error);
        if let Some(error) = error {
            page.push(notice("remote-connection-error", Tone::Bad, error, None));
        } else if !self.connections.notice.is_empty() {
            page.push(notice(
                "remote-connection-notice",
                Tone::Good,
                self.connections.notice.clone(),
                None,
            ));
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        let paired = self.paired(cx);
        for one in &paired {
            rows.push(self.machine_row(one, rows.is_empty(), disabled, cx));
        }
        if busy && self.connections.lease.is_some() {
            rows.push(self.connection_progress(cx));
        } else if self.connections.adding {
            rows.push(self.ssh_form(disabled, cx));
        } else if self.connections.url {
            rows.push(self.url_form(disabled, cx));
        } else if self.connections.relay {
            rows.push(self.relay_form(disabled, cx));
        }
        if let Some(enrollment) = self.connections.enrollment.clone() {
            rows.push(self.relay_enrollment_panel(&enrollment, cx));
        }
        if rows.is_empty() {
            rows.push(
                if machines::get(cx).read(cx).loaded || self.ctx.remote.is_none() {
                    empty(
                        "desktop",
                        "No machines yet",
                        Some(
                            "Add a Mac or Linux computer, and let agents and Bots work there."
                                .into(),
                        ),
                        None,
                    )
                    .into_any_element()
                } else {
                    loading("Loading machines…")
                },
            );
        }
        let add = self.menu_button(
            "add-machine",
            "Add machine",
            disabled,
            vec![
                Choice::new(
                    "add-machine-ssh",
                    "Connect over SSH",
                    "terminal",
                    |this, window, cx| this.add_machine(false, window, cx),
                ),
                Choice::new(
                    "add-machine-url",
                    "Connect by URL",
                    "link",
                    |this, window, cx| this.add_machine(true, window, cx),
                ),
                Choice::new(
                    "add-machine-relay",
                    "Connect through the relay",
                    "globe",
                    |this, window, cx| this.add_relay_machine(window, cx),
                ),
            ],
            cx,
        );
        page.push(self.group(
            Some("remote-machines"),
            true,
            "Machines",
            None,
            Some(add),
            rows,
        ));
        if let Some(group) = self.relay_machines_group(cx) {
            page.push(group);
        }
        page.push(self.machine_guide(cx));
        page
    }

    /// Machines registered to the signed-in account on the relay, including
    /// ones not paired on this desktop yet (online / offline / last seen), and
    /// removal from the relay.
    fn relay_machines_group(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.relay_signed_in(cx) {
            return None;
        }
        let listed = self.connections.relay_list.as_ref()?;
        let machines = match listed {
            Ok(machines) => machines.clone(),
            Err(error) => {
                let rows = vec![
                    notice("relay-list-error", Tone::Bad, error.clone(), None).into_any_element(),
                ];
                return Some(self.group(
                    Some("relay-account-machines"),
                    false,
                    "Relay machines",
                    None,
                    None,
                    rows,
                ));
            }
        };
        let local: std::collections::HashMap<String, String> = self
            .paired(cx)
            .into_iter()
            .filter_map(|one| {
                one.machine
                    .relay
                    .as_ref()
                    .map(|binding| (binding.machine_id.clone(), one.machine.name.clone()))
            })
            .collect();
        let disabled = self.connections.relay_busy || self.connections.revoking;
        let mut rows = Vec::new();
        for machine in machines {
            let id = machine.id.clone();
            let label = local
                .get(&machine.id)
                .cloned()
                .unwrap_or_else(|| machine.name.clone());
            let (status, tint) = if machine.online {
                ("Online", status_ok())
            } else {
                ("Offline", content(0.5))
            };
            let detail = [
                Some(machine.platform.clone()),
                Some(machine.arch.clone()),
                (!machine.host_version.is_empty())
                    .then(|| format!("Native Code {}", machine.host_version)),
                machine
                    .last_seen_at
                    .clone()
                    .map(|seen| format!("Last seen {seen}")),
                (!local.contains_key(&machine.id)).then(|| "Not paired on this desktop".to_owned()),
            ]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
            let controls = vec![
                status_badge(status, tint, false),
                secondary_button(
                    SharedString::from(format!("relay-remove-{id}")),
                    "Remove",
                    true,
                    disabled,
                )
                .when(!disabled, |d| {
                    let id = id.clone();
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        if !this.connections.relay_busy && !this.connections.revoking {
                            this.connections.relay_removing = Some(id.clone());
                            cx.notify();
                        }
                    }))
                })
                .into_any_element(),
            ];
            rows.push(
                div()
                    .child(self.row_with(
                        None,
                        rows.is_empty(),
                        Some(mark(icon("globe", 17.).text_color(content(0.65))).into_any_element()),
                        label,
                        Some(detail.into()),
                        controls,
                    ))
                    .when(
                        self.connections.relay_removing.as_ref() == Some(&machine.id),
                        |d| {
                            d.child(self.relay_remove_confirmation(
                                machine.id.clone(),
                                machine.name.clone(),
                                disabled,
                                cx,
                            ))
                        },
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(
                empty(
                    "globe",
                    "No machines on the relay yet",
                    Some("Register a host's public key with Add machine → Connect through the relay.".into()),
                    None,
                )
                .into_any_element(),
            );
        }
        Some(self.group(
            Some("relay-account-machines"),
            true,
            "Relay machines",
            Some("Registered to your account".into()),
            None,
            rows,
        ))
    }

    fn relay_remove_confirmation(
        &mut self,
        relay_id: String,
        name: String,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        confirm(
            format!(
                "Remove {name} from the relay? This revokes its machine token and disconnects the host and any desktop using it."
            ),
            vec![
                secondary_button("cancel-remove-relay", "Cancel", false, disabled)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.connections.relay_busy {
                            this.connections.relay_removing = None;
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
                secondary_button("confirm-remove-relay", "Remove from relay", true, disabled)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.delete_relay_machine(relay_id.clone(), cx)
                    }))
                    .into_any_element(),
            ],
        )
        .id("relay-remove-confirmation")
        .role(Role::Group)
        .into_any_element()
    }

    fn machine_row(
        &mut self,
        one: &Paired,
        first: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let machine = one.machine.clone();
        let id = machine.id.clone();
        let endpoint = machine
            .ssh
            .as_ref()
            .map(|ssh| match ssh.port {
                Some(port) => format!("{} · port {port}", ssh.target),
                None => ssh.target.clone(),
            })
            .or_else(|| {
                machine
                    .relay
                    .as_ref()
                    .map(|relay| format!("Relay · {}", relay.machine_id))
            })
            .unwrap_or_else(|| machine.endpoint.clone());
        let update = one.host.as_ref().is_some_and(machines::Host::needs_update);
        let (label, tint) = if machine.paused {
            ("Disconnected", content(0.5))
        } else if one.offline() {
            ("Offline", status_fail())
        } else if !one.online() {
            ("Checking…", content(0.5))
        } else if update {
            ("Update needed", status_warn())
        } else if one
            .host
            .as_ref()
            .is_some_and(|host| host.providers.is_empty())
        {
            ("Needs an agent", status_warn())
        } else {
            ("Connected", status_ok())
        };
        let detail = [
            one.host.as_ref().map(|host| host.os.clone()),
            one.host
                .as_ref()
                .filter(|host| !host.version.is_empty())
                .map(|host| format!("Native Code {}", host.version)),
            Some(endpoint),
        ]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let mut controls = vec![status_badge(label, tint, false)];
        let ssh = machine.ssh.is_some();
        if ssh && update && one.online() {
            controls.push(self.update_button(&id, disabled, cx));
        }
        let open = self.connections.open.as_deref() == Some(id.as_str());
        controls.push(
            icon_action(
                SharedString::from(format!("machine-details-{id}")),
                if open {
                    format!("Hide details of {}", machine.name)
                } else {
                    format!("Details of {}", machine.name)
                },
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                28.,
                14.,
                0.55,
                false,
            )
            .aria_expanded(open)
            .debug_selector({
                let environment = machine.environment_id.clone();
                move || format!("machine-details-{environment}")
            })
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _, _, cx| {
                    this.connections.open = (!open).then(|| id.clone());
                    this.machines_moved(cx);
                }
            }))
            .into_any_element(),
        );
        let mut choices = Vec::new();
        {
            let id = id.clone();
            choices.push(Choice::new(
                format!("reconnect-{id}"),
                if machine.paused {
                    "Connect"
                } else {
                    "Reconnect"
                },
                "refresh-cw",
                move |this, _, cx| this.reconnect(id.clone(), ssh, cx),
            ));
        }
        if ssh {
            let id = id.clone();
            choices.push(Choice::new(
                format!("update-host-again-{id}"),
                "Update or repair",
                "arrow-down-circle",
                move |this, _, cx| this.begin_connection(Some(id.clone()), true, cx),
            ));
        }
        if !machine.paused {
            let id = id.clone();
            choices.push(Choice::new(
                format!("disconnect-machine-{id}"),
                "Disconnect",
                "logout-01",
                move |this, _, cx| this.pause_machine(id.clone(), true, cx),
            ));
        }
        let removed = id.clone();
        choices.push(
            Choice::new(
                format!("remove-machine-{id}"),
                "Remove",
                "trash",
                move |this, _, _| {
                    if !this.connections.busy && !this.connections.revoking {
                        this.connections.error.clear();
                        this.connections.removing = Some(removed.clone());
                    }
                },
            )
            .danger(),
        );
        controls.push(self.more_menu(
            format!("settings-machine-more-{id}"),
            format!("More for {}", machine.name),
            disabled,
            choices,
            cx,
        ));
        let glyph = if one.host.as_ref().is_some_and(machines::Host::is_mac) {
            "laptop"
        } else {
            "desktop"
        };
        let row = self.row_with(
            None,
            first,
            Some(mark(icon(glyph, 17.).text_color(content(0.65))).into_any_element()),
            machine.name.clone(),
            Some(detail.into()),
            controls,
        );
        div()
            .child(row)
            .when(open, |d| d.child(self.machine_details(one, disabled, cx)))
            .when(self.connections.removing.as_ref() == Some(&id), |d| {
                d.child(self.remove_connection_confirmation(machine, cx))
            })
            .into_any_element()
    }

    fn update_button(&self, id: &str, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = id.to_owned();
        secondary_button(
            SharedString::from(format!("update-host-{id}")),
            "Update",
            false,
            disabled,
        )
        .tooltip(super::super::widgets::tooltip(
            "Restarts the host and stops the agents running there.",
        ))
        .when(!disabled, |d| {
            d.on_click(
                cx.listener(move |this, _, _, cx| {
                    this.begin_connection(Some(id.clone()), true, cx)
                }),
            )
        })
        .into_any_element()
    }

    /// Over SSH this opens the tunnel again and may ask for a password; a host
    /// reached by URL only has to be asked again.
    fn reconnect(&mut self, id: String, ssh: bool, cx: &mut Context<Self>) {
        if ssh {
            self.begin_connection(Some(id), false, cx);
        } else {
            // Drop the cached relay link (if any) so the next probe opens a
            // fresh tunnel and resolves the host's environment id.
            if let Some(remote) = self.ctx.remote.clone() {
                let _ = remote.relay_reset(&id);
            }
            self.pause_machine(id, false, cx);
        }
    }

    fn pause_machine(&mut self, id: String, paused: bool, cx: &mut Context<Self>) {
        let Some(remote) = self.ctx.remote.clone() else {
            return;
        };
        self.connections.error.clear();
        self.connections.notice.clear();
        let work = cx
            .background_executor()
            .spawn(async move { remote.pause(&id, paused) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.connections.error = error;
                }
                this.ask_machines_again(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Opens the relay registration form and asks the relay for its current
    /// machine list (presence / last seen).
    fn add_relay_machine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connections.busy || self.connections.revoking || self.ctx.remote.is_none() {
            return;
        }
        if self.paired(cx).is_empty() {
            self.disclosures.entry(details::GUIDE).or_insert(true);
        }
        self.connections.adding = false;
        self.connections.url = false;
        self.connections.relay = true;
        self.connections.error.clear();
        self.connections.notice.clear();
        if let Some(input) = self.fields.get(RELAY_KEY) {
            window.focus(&input.focus_handle(cx), cx);
        }
        self.refresh_relay_machines(cx);
        cx.notify();
    }

    fn relay_signed_in(&self, cx: &mut Context<Self>) -> bool {
        self.cloud.as_ref().is_some_and(|cloud| {
            matches!(
                cloud.read(cx).status(),
                native_code_core::cloud::CloudStatus::SignedIn(..)
            )
        })
    }

    fn refresh_relay_machines(&mut self, cx: &mut Context<Self>) {
        if !self.relay_signed_in(cx) {
            self.connections.relay_list = None;
            return;
        }
        let Some(remote) = self.ctx.remote.clone() else {
            return;
        };
        self.connections.relay_generation += 1;
        let generation = self.connections.relay_generation;
        let work = cx.background_executor().spawn(async move {
            remote
                .relay_sync_presence()
                .and_then(|_| remote.relay_machines())
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.connections.relay_generation {
                    return;
                }
                this.connections.relay_list = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    /// Registers the host's public key on the relay, saves the machine locally
    /// and shows the one-time `relay enroll` command with the machine token.
    fn register_relay_machine(&mut self, cx: &mut Context<Self>) {
        if self.connections.relay_busy || self.connections.revoking {
            return;
        }
        if !self.relay_signed_in(cx) {
            self.connections.error = "Sign in to Settings → Account to use the relay.".into();
            cx.notify();
            return;
        }
        let Some(remote) = self.ctx.remote.clone() else {
            return;
        };
        let public_key = self.connection_value(RELAY_KEY, cx).trim().to_owned();
        if public_key.is_empty() {
            self.connections.error =
                "Run native-code-host relay key on the machine and paste its public key.".into();
            cx.notify();
            return;
        }
        let name = self.connection_value(RELAY_NAME, cx).trim().to_owned();
        self.connections.relay_busy = true;
        self.connections.error.clear();
        self.connections.notice.clear();
        self.connections.generation += 1;
        let generation = self.connections.generation;
        let work = cx.background_executor().spawn(async move {
            let name = if name.is_empty() {
                "Remote machine".to_owned()
            } else {
                name
            };
            let enrolled = remote.relay_register(
                &name,
                std::env::consts::OS,
                std::env::consts::ARCH,
                env!("CARGO_PKG_VERSION"),
                &public_key,
            )?;
            let machine =
                remote.relay_save(&enrolled.id, &enrolled.name, &enrolled.public_key, None)?;
            let command = format!(
                "native-code-host relay enroll --id {} --token {}",
                enrolled.id, enrolled.machine_token
            );
            Ok::<_, String>((machine, enrolled, command))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.connections.generation {
                    return;
                }
                this.connections.relay_busy = false;
                match result {
                    Ok((machine, enrolled, command)) => {
                        this.connections.relay = false;
                        this.connections.enrollment = Some(RelayEnrollment {
                            machine_id: enrolled.id,
                            name: enrolled.name,
                            public_key: enrolled.public_key,
                            command,
                            copied: false,
                        });
                        this.connections.notice = format!(
                            "{} was registered. Run the command below on that machine once, then start the host with --relay.",
                            machine.name
                        );
                        this.clear_connection_field(RELAY_KEY, cx);
                        this.clear_connection_field(RELAY_NAME, cx);
                        this.ask_machines_again(cx);
                        this.refresh_relay_machines(cx);
                    }
                    Err(error) => this.connections.error = error,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn copy_enrollment(&mut self, cx: &mut Context<Self>) {
        let Some(enrollment) = self.connections.enrollment.as_mut() else {
            return;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(enrollment.command.clone()));
        enrollment.copied = true;
        cx.notify();
    }

    fn delete_relay_machine(&mut self, relay_machine_id: String, cx: &mut Context<Self>) {
        if self.connections.relay_busy || self.connections.revoking {
            return;
        }
        let Some(remote) = self.ctx.remote.clone() else {
            return;
        };
        self.connections.relay_busy = true;
        self.connections.error.clear();
        self.connections.notice.clear();
        let generation = self.connections.generation;
        let work = cx
            .background_executor()
            .spawn(async move { remote.relay_delete(&relay_machine_id) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.connections.generation {
                    return;
                }
                this.connections.relay_busy = false;
                this.connections.relay_removing = None;
                match result {
                    Ok(()) => {
                        this.connections.notice =
                            "The machine was removed from the relay and its token revoked.".into();
                        this.ask_machines_again(cx);
                        this.refresh_relay_machines(cx);
                    }
                    Err(error) => this.connections.error = error,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn relay_form(&mut self, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.connections.relay_busy;
        let blocked = disabled || busy || self.connection_value(RELAY_KEY, cx).trim().is_empty();
        let signed_in = self.relay_signed_in(cx);
        let title = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .text_size(px(13.))
            .line_height(px(19.))
            .font_weight(FontWeight::MEDIUM)
            .child("Connect through the relay")
            .child(help(
                "Reaches a Native Code Host without SSH or Tailscale. On the machine, run native-code-host relay key and paste the public key it prints. The desktop registers it with your account and gives you a one-time enroll command.",
            ));
        let mut fields = vec![title.into_any_element()];
        if !signed_in {
            fields.push(
                notice(
                    "relay-needs-account",
                    Tone::Warn,
                    "Sign in to Settings → Account first. Relay machines belong to your account.",
                    None,
                )
                .into_any_element(),
            );
        }
        fields.push(
            self.connection_field(RELAY_KEY, "Host relay public key", disabled, cx)
                .into_any_element(),
        );
        fields.push(
            self.connection_field(RELAY_NAME, "Name (optional)", disabled, cx)
                .into_any_element(),
        );
        fields.push(form_actions(vec![
            secondary_button("cancel-relay-machine", "Cancel", false, busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.connections.relay_busy {
                        this.connections.relay = false;
                        cx.notify();
                    }
                }))
                .into_any_element(),
            primary_button(
                "register-relay-machine",
                if busy { "Registering…" } else { "Register" },
                blocked || !signed_in,
            )
            .when(!blocked && signed_in, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.register_relay_machine(cx)))
            })
            .into_any_element(),
        ]));
        self.machine_form(fields, cx)
    }

    fn relay_enrollment_panel(
        &mut self,
        enrollment: &RelayEnrollment,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let command = enrollment.command.clone();
        let copied = enrollment.copied;
        let name = enrollment.name.clone();
        let machine_id = enrollment.machine_id.clone();
        let public_key = enrollment.public_key.clone();
        let fields = vec![
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .child(format!("Enroll {name} on its machine"))
                .child(help(
                    "The token is shown once. Run this in a terminal on that machine, then restart the host (serve or service restart). It also connects to the relay whenever it has an enrollment.",
                ))
                .into_any_element(),
            div()
                .id("relay-enroll-command")
                .debug_selector(|| "relay-enroll-command".to_owned())
                .rounded(px(8.))
                .border_1()
                .border_color(content(0.1))
                .bg(content(0.04))
                .px_3()
                .py_2()
                .text_size(px(12.))
                .line_height(px(18.))
                .font_family("monospace")
                .child(command)
                .into_any_element(),
            div()
                .text_size(px(12.))
                .text_color(content(0.6))
                .child(format!("Machine id: {machine_id}"))
                .into_any_element(),
            div()
                .text_size(px(12.))
                .text_color(content(0.6))
                .child(format!("Pinned host key: {public_key}"))
                .into_any_element(),
            form_actions(vec![
                secondary_button(
                    "copy-relay-enroll",
                    if copied { "Copied" } else { "Copy command" },
                    false,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| this.copy_enrollment(cx)))
                .into_any_element(),
                secondary_button("close-relay-enroll", "Done", false, false)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.connections.enrollment = None;
                        cx.notify();
                    }))
                    .into_any_element(),
            ]),
        ];
        self.machine_form(fields, cx)
    }

    /// The end of a machine form, under the list it adds to.
    fn machine_form(&self, fields: Vec<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let paired = !machines::get(cx).read(cx).paired.is_empty();
        div()
            .when(paired, |d| d.border_t_1().border_color(content(0.05)))
            .child(form(fields))
            .into_any_element()
    }

    fn ssh_form(&mut self, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.connections.busy;
        let blocked = disabled || self.connection_value(TARGET, cx).trim().is_empty();
        let title = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .text_size(px(13.))
            .line_height(px(19.))
            .font_weight(FontWeight::MEDIUM)
            .child("Connect over SSH")
            .child(help(
                "Installs Native Code Host in ~/.native-code-host on that computer and starts it at every login. Nothing opens to the network: it is reached through SSH.",
            ));
        let fields = vec![
            title.into_any_element(),
            self.connection_field(TARGET, "SSH address", disabled, cx)
                .into_any_element(),
            div()
                .flex()
                .gap_3()
                .child(
                    self.connection_field(NAME, "Name (optional)", disabled, cx)
                        .flex_1(),
                )
                .child(
                    self.connection_field(PORT, "Port (optional)", disabled, cx)
                        .w(px(150.)),
                )
                .into_any_element(),
            div()
                .flex()
                .items_end()
                .gap_2()
                .child(
                    self.connection_field(KEY, "Private key (optional)", disabled, cx)
                        .flex_1(),
                )
                .child(
                    secondary_button("choose-ssh-key", "Choose…", false, disabled)
                        .when(!disabled, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| this.choose_key(cx)))
                        }),
                )
                .into_any_element(),
            form_actions(vec![
                secondary_button("cancel-machine", "Cancel", false, busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.connections.busy {
                            this.connections.adding = false;
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
                primary_button(
                    "connect-machine",
                    if busy { "Connecting…" } else { "Connect" },
                    blocked,
                )
                .when(!blocked, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.begin_connection(None, false, cx)))
                })
                .into_any_element(),
            ]),
        ];
        self.machine_form(fields, cx)
    }

    fn choose_key(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose private key".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = prompt.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(Ok(Some(paths))) = picked
                    && let Some(path) = paths.first()
                    && let Some(input) = this.fields.get(KEY)
                {
                    let path = path.to_string_lossy().into_owned();
                    input.update(cx, |input, cx| input.set_text(path, cx));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn url_form(&mut self, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let title = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .text_size(px(13.))
            .line_height(px(19.))
            .font_weight(FontWeight::MEDIUM)
            .child("Connect by URL")
            .child(help(
                "For a host you installed yourself and forward here. Run native-code-host pair there: its code works once, for 10 minutes.",
            ));
        let fields = vec![
            title.into_any_element(),
            self.connection_field(URL, "Host URL", disabled, cx)
                .into_any_element(),
            self.connection_field(TOKEN, "Pairing code or device token", disabled, cx)
                .into_any_element(),
            form_actions(vec![
                secondary_button("cancel-host-url", "Cancel", false, disabled)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.connections.busy {
                            this.connections.url = false;
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
                primary_button("connect-host-url", "Connect", disabled)
                    .when(!disabled, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.connect_url(cx)))
                    })
                    .into_any_element(),
            ]),
        ];
        self.machine_form(fields, cx)
    }

    /// An SSH connection under way: what it is doing, and what it asks.
    fn connection_progress(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let job = self.connections.job.clone();
        let message = job
            .as_ref()
            .map(|job| job.message.clone())
            .unwrap_or_else(|| "Starting connection…".into());
        let mut fields = vec![
            div()
                .id("ssh-connection-progress")
                .role(Role::Status)
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(13.))
                .line_height(px(19.))
                .child(icon("loader", 15.).text_color(content(0.55)))
                .child(div().min_w_0().flex_1().child(message))
                .into_any_element(),
        ];
        let mut actions = vec![
            secondary_button("cancel-ssh-connection", "Cancel", false, false)
                .on_click(cx.listener(|this, _, _, cx| this.cancel_connection(cx)))
                .into_any_element(),
        ];
        if let Some(prompt) = job.and_then(|job| job.prompt) {
            let answering = self.connections.answering;
            fields.push(
                div()
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .text_color(content(0.75))
                    .child(prompt.message)
                    .into_any_element(),
            );
            if prompt.confirm {
                actions.push(
                    secondary_button("reject-ssh-host", "Reject", true, answering)
                        .on_click(
                            cx.listener(|this, _, _, cx| this.answer_connection(Some("no"), cx)),
                        )
                        .into_any_element(),
                );
            } else {
                fields.push(
                    self.connection_field(ANSWER, "Password or passphrase", answering, cx)
                        .into_any_element(),
                );
            }
            actions.push(
                primary_button(
                    "answer-ssh-prompt",
                    if prompt.confirm {
                        "Trust and continue"
                    } else {
                        "Continue"
                    },
                    answering,
                )
                .on_click(cx.listener(|this, _, _, cx| this.answer_connection(None, cx)))
                .into_any_element(),
            );
        }
        fields.push(form_actions(actions));
        div()
            .relative()
            .child(self.connections.progress.probe())
            .child(self.machine_form(fields, cx))
            .into_any_element()
    }

    fn remove_connection_confirmation(
        &mut self,
        machine: Machine,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(relay) = machine.relay.clone() {
            let disabled = self.connections.relay_busy || self.connections.revoking;
            let relay_id = relay.machine_id.clone();
            let name = machine.name.clone();
            return confirm(
                format!(
                    "Remove {name}? Removing it from the relay also revokes its machine token and disconnects the host. Removing only here keeps it registered on the relay."
                ),
                vec![
                    secondary_button("cancel-remove-relay-machine", "Cancel", false, disabled)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.connections.relay_busy {
                                this.connections.removing = None;
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                    secondary_button("remove-relay-machine-only", "Remove only", false, disabled)
                        .on_click(cx.listener({
                            let machine = machine.clone();
                            move |this, _, _, cx| {
                                this.remove_connection(machine.clone(), false, cx)
                            }
                        }))
                        .into_any_element(),
                    secondary_button(
                        "revoke-remove-relay-machine",
                        "Remove from relay",
                        true,
                        disabled,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.delete_relay_machine(relay_id.clone(), cx)
                    }))
                    .into_any_element(),
                ],
            )
            .id("remote-remove-relay-confirmation")
            .role(Role::Group)
            .into_any_element();
        }
        let revoke_machine = machine.clone();
        let disabled = self.connections.revoking;
        confirm(
            format!(
                "Remove {}? What runs there goes on, but its projects and Bots stop answering here. Revoking also ends this computer's access.",
                machine.name
            ),
            vec![
                secondary_button("cancel-remove-machine", "Cancel", false, disabled)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.connections.revoking {
                            this.connections.removing = None;
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
                secondary_button("remove-machine-only", "Remove only", false, disabled)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.remove_connection(machine.clone(), false, cx)
                    }))
                    .into_any_element(),
                secondary_button("revoke-remove-machine", "Revoke and remove", true, disabled)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.remove_connection(revoke_machine.clone(), true, cx)
                    }))
                    .into_any_element(),
            ],
        )
        .id("remote-remove-confirmation")
        .role(Role::Group)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud_ui::{CloudState, FakeCloud};
    use crate::machines::Machines;
    use crate::settings::{Preferences, SettingsContext};
    use gpui::{TestAppContext, VisualTestContext};
    use serde_json::Value;
    use std::io::{BufRead, Read, Write};

    #[test]
    fn failed_revocation_preserves_connection_until_local_only_removal() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut methods = vec![];
            for response in [
                json!({"result": {"protocolVersion": 1, "environmentId": "env", "name": "Server"}}),
                json!({"error": "device revocation failed"}),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((key, value)) = line.split_once(':')
                        && key.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let request: Value = serde_json::from_slice(&body).unwrap();
                methods.push(request["method"].as_str().unwrap().to_owned());
                let body = response.to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
            }
            methods
        });
        let directory = std::env::temp_dir().join(format!(
            "native-code-revocation-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let remote = Connections::new(&directory);
        let machine = remote.connect(String::new(), url, "a".repeat(43)).unwrap();
        let error = remove_machine(&remote, machine.clone(), true).unwrap_err();
        assert!(error.contains("Server was not removed"));
        assert_eq!(remote.list().unwrap(), vec![machine.clone()]);
        remove_machine(&remote, machine, false).unwrap();
        assert!(remote.list().unwrap().is_empty());
        assert_eq!(
            server.join().unwrap(),
            ["environment.describe", "devices.revokeSelf"]
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    const RELAY_TEST_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    struct FakeRelayAuth {
        register_calls: std::sync::Mutex<Vec<String>>,
        list: std::sync::Mutex<Vec<native_code_core::cloud::RelayMachine>>,
        deleted: std::sync::Mutex<Vec<String>>,
    }

    impl native_code_core::remote::relay::RelayAuth for FakeRelayAuth {
        fn api_base(&self) -> String {
            "https://relay.example.test".into()
        }
        fn access_token(&self) -> Result<Option<zeroize::Zeroizing<String>>, String> {
            Ok(Some(zeroize::Zeroizing::new("token".into())))
        }
        fn register_machine(
            &self,
            fields: &native_code_core::cloud::RegisterRelayMachine<'_>,
        ) -> Result<native_code_core::cloud::EnrolledRelayMachine, String> {
            self.register_calls.lock().unwrap().push(format!(
                "{}|{}|{}|{}|{}",
                fields.name, fields.platform, fields.arch, fields.host_version, fields.public_key
            ));
            Ok(native_code_core::cloud::EnrolledRelayMachine {
                id: "11111111-2222-4333-8444-555555555555".into(),
                name: fields.name.into(),
                machine_token: "A".repeat(43),
                public_key: fields.public_key.into(),
                created_at: "2027-01-01T00:00:00Z".into(),
            })
        }
        fn list_machines(&self) -> Result<Vec<native_code_core::cloud::RelayMachine>, String> {
            Ok(self.list.lock().unwrap().clone())
        }
        fn delete_machine(&self, id: &str) -> Result<(), String> {
            self.deleted.lock().unwrap().push(id.into());
            Ok(())
        }
    }

    fn signed_in_cloud(cx: &mut TestAppContext) -> gpui::Entity<CloudState> {
        let fake = std::sync::Arc::new(FakeCloud::new());
        fake.complete_signed_in(native_code_core::cloud::CloudProfile {
            sub: "sub".into(),
            email: "ada@example.test".into(),
            name: "Ada".into(),
            picture: None,
        });
        cx.update(|cx| cx.new(|cx| CloudState::new(fake, cx)))
    }

    #[gpui::test]
    fn relay_registration_shows_one_time_enroll_command_and_lists_machines(
        cx: &mut TestAppContext,
    ) {
        let directory = std::env::temp_dir().join(format!(
            "native-code-relay-ui-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let remote = Arc::new(Connections::new(&directory));
        let auth = Arc::new(FakeRelayAuth {
            register_calls: std::sync::Mutex::default(),
            list: std::sync::Mutex::new(vec![native_code_core::cloud::RelayMachine {
                id: "11111111-2222-4333-8444-555555555555".into(),
                name: "Office Mac".into(),
                platform: "macos".into(),
                arch: "aarch64".into(),
                host_version: "0.9.5".into(),
                public_key: "key".into(),
                online: true,
                last_seen_at: Some("2027-01-01T00:00:00Z".into()),
                created_at: "2027-01-01T00:00:00Z".into(),
            }]),
            deleted: std::sync::Mutex::default(),
        });
        remote.set_relay_auth(auth.clone());
        cx.update(|cx| Machines::connect_for_test(remote.clone(), cx));
        let cloud = signed_in_cloud(cx);
        let context = SettingsContext {
            remote: Some(remote.clone()),
            cloud: Some(cloud),
            ..Default::default()
        };
        let window = cx.update(|cx| {
            cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                        gpui::point(px(0.), px(0.)),
                        gpui::size(px(1200.), px(3600.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|cx| {
                        SettingsView::new(Section::Connections, Preferences::default(), context, cx)
                    })
                },
            )
            .unwrap()
        });
        cx.run_until_parked();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        window
            .update(visual, |view, window, cx| {
                view.add_relay_machine(window, cx);
                assert!(view.connections.relay);
                view.fields[RELAY_KEY]
                    .update(cx, |input, cx| input.set_text(RELAY_TEST_KEY.into(), cx));
                view.fields[RELAY_NAME]
                    .update(cx, |input, cx| input.set_text("Office Mac".into(), cx));
                view.register_relay_machine(cx);
            })
            .unwrap();
        for _ in 0..4 {
            visual.run_until_parked();
            visual.refresh().unwrap();
        }
        window
            .read_with(visual, |view, cx| {
                assert_eq!(view.connections.error, "");
                let enrollment = view.connections.enrollment.as_ref().unwrap();
                assert!(enrollment.command.starts_with(
                    "native-code-host relay enroll --id 11111111-2222-4333-8444-555555555555 --token AAAA"
                ));
                assert!(view.connections.notice.contains("registered"));
                assert!(
                    view.fields[RELAY_KEY].read(cx).content.is_empty(),
                    "public key is cleared after registration"
                );
                assert!(
                    view.connections.relay_list.is_some(),
                    "relay machine list is refreshed"
                );
            })
            .unwrap();
        let calls = auth.register_calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].starts_with("Office Mac|"), "{}", calls[0]);
        assert!(
            calls[0].ends_with(&format!("|{RELAY_TEST_KEY}")),
            "{}",
            calls[0]
        );
        for _ in 0..3 {
            visual.run_until_parked();
            visual.refresh().unwrap();
        }
        assert!(
            visual.debug_bounds("relay-enroll-command").is_some(),
            "enroll command panel should render"
        );
        assert!(
            visual
                .debug_bounds("settings-group-relay-account-machines")
                .is_some(),
            "relay machine group should render"
        );
        // Copy puts the exact command on the clipboard and marks it copied.
        window
            .update(visual, |view, _, cx| view.copy_enrollment(cx))
            .unwrap();
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(
            copied.as_deref(),
            Some(
                "native-code-host relay enroll --id 11111111-2222-4333-8444-555555555555 --token AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
            )
        );
        window
            .read_with(visual, |view, _| {
                assert!(view.connections.enrollment.as_ref().unwrap().copied);
            })
            .unwrap();
        // Removing from the relay calls DELETE and clears the local machine.
        window
            .update(visual, |view, _, cx| {
                view.delete_relay_machine("11111111-2222-4333-8444-555555555555".into(), cx)
            })
            .unwrap();
        for _ in 0..3 {
            visual.run_until_parked();
        }
        assert_eq!(
            auth.deleted.lock().unwrap().as_slice(),
            ["11111111-2222-4333-8444-555555555555"]
        );
        assert!(remote.list().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[gpui::test]
    fn relay_registration_requires_a_signed_in_account(cx: &mut TestAppContext) {
        let directory = std::env::temp_dir().join(format!(
            "native-code-relay-ui-signedout-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let remote = Arc::new(Connections::new(&directory));
        cx.update(|cx| Machines::connect_for_test(remote.clone(), cx));
        let fake = std::sync::Arc::new(FakeCloud::new());
        let cloud = cx.update(|cx| cx.new(|cx| CloudState::new(fake, cx)));
        let context = SettingsContext {
            remote: Some(remote.clone()),
            cloud: Some(cloud),
            ..Default::default()
        };
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    SettingsView::new(Section::Connections, Preferences::default(), context, cx)
                })
            })
            .unwrap()
        });
        cx.run_until_parked();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        window
            .update(visual, |view, window, cx| {
                view.add_relay_machine(window, cx);
                view.fields[RELAY_KEY].update(cx, |input, cx| input.set_text("key".into(), cx));
                view.register_relay_machine(cx);
            })
            .unwrap();
        visual.run_until_parked();
        window
            .read_with(visual, |view, _| {
                assert!(
                    view.connections.error.contains("Sign in"),
                    "{}",
                    view.connections.error
                );
                assert!(view.connections.enrollment.is_none());
                assert!(remote.list().unwrap().is_empty());
            })
            .unwrap();
        assert!(visual.debug_bounds("relay-needs-account").is_some());
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn ssh_port_uses_config_by_default_and_rejects_invalid_ports() {
        assert_eq!(parse_port(""), Ok(None));
        assert_eq!(parse_port(" 2222 "), Ok(Some(2222)));
        for value in ["0", "65536", "-1", "22.5", "ssh"] {
            assert!(parse_port(value).is_err());
        }
    }
}
