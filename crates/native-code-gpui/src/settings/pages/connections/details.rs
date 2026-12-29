//! What a paired machine is, what its owner allows Bots to do there, and how
//! to get a new one ready.
use super::*;
use crate::settings::widgets::{note, switch};
use native_code_core::{
    computer::{ComputerStatus, PrivacyPermissions},
    provider::Kind,
};
use serde_json::Value;
use std::collections::HashMap;

pub(super) const GUIDE: &str = "machine-guide";
const GUIDE_URL: &str =
    "https://github.com/eSagraAI/native-code/blob/main/docs/REMOTE_ACCESS.md#add-a-machine";

/// How Computer Use is on each machine, or why it could not be read.
pub(super) type Computers = HashMap<String, Result<ComputerStatus, String>>;

fn read_computer(value: &Value) -> Result<ComputerStatus, String> {
    serde_json::from_value(value["status"].clone())
        .map_err(|_| "The machine returned an invalid Computer Use state".into())
}

/// Computer Use on a machine, in one line, and what is missing for it.
#[derive(Debug, PartialEq)]
enum Desktop {
    Checking,
    Unavailable(String),
    NoDriver(Option<String>),
    NoPrivacy(PrivacyPermissions),
    Ready(String),
}

fn desktop_of(answer: Option<&Result<ComputerStatus, String>>) -> Desktop {
    let status = match answer {
        None => return Desktop::Checking,
        Some(Err(error)) => return Desktop::Unavailable(error.clone()),
        Some(Ok(status)) => status,
    };
    if !status.platform_supported {
        return Desktop::Unavailable("Computer Use does not work on this system.".into());
    }
    if !status.engine.found || !status.engine.supported {
        return Desktop::NoDriver(status.engine.error.clone());
    }
    match status.privacy {
        Some(privacy) if !privacy.granted() => Desktop::NoPrivacy(privacy),
        _ => Desktop::Ready(status.engine.version.clone().unwrap_or_default()),
    }
}

fn agents(host: &machines::Host) -> String {
    host.providers
        .iter()
        .map(|id| Kind::parse(id).map_or_else(|| id.clone(), |kind| kind.label().into()))
        .collect::<Vec<String>>()
        .join(", ")
}

impl SettingsView {
    /// The open machine may have changed what it allows, or come back.
    pub(super) fn machines_moved(&mut self, cx: &mut Context<Self>) {
        let machines = machines::get(cx);
        let open = machines
            .read(cx)
            .paired
            .iter()
            .find(|one| self.connections.open.as_ref() == Some(&one.machine.id))
            .filter(|one| one.online() && one.host.as_ref().is_some_and(|h| h.allows_computer))
            .map(|one| one.machine.id.clone());
        if let Some(id) = open
            && !self.connections.computer.contains_key(&id)
            && self.connections.asking.is_none()
        {
            self.ask_computer(id, "computer.status", cx);
        }
        cx.notify();
    }

    pub(in crate::settings) fn open_first_machine(&mut self, open: bool, cx: &mut Context<Self>) {
        self.connections.open = machines::get(cx)
            .read(cx)
            .paired
            .first()
            .filter(|_| open)
            .map(|one| one.machine.id.clone());
        self.machines_moved(cx);
    }

    fn ask_computer(&mut self, id: String, method: &'static str, cx: &mut Context<Self>) {
        self.ask_machine(id, method, json!({}), cx, move |this, id, answer, cx| {
            if method == "computer.ask" {
                match answer {
                    Ok(_) => this.connections.notice =
                        "The Mac is showing its own window for these permissions. Turn both on there, then choose Check again.".into(),
                    Err(error) => this.connections.error = error,
                }
            } else {
                let state = answer.and_then(|value| read_computer(&value));
                if method == "computer.install"
                    && let Err(error) = state
                {
                    this.connections.error = error;
                    this.ask_computer(id, "computer.status", cx);
                } else {
                    this.connections.computer.insert(id, state);
                }
            }
        });
    }

    fn ask_machine(
        &mut self,
        id: String,
        method: &'static str,
        params: Value,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, String, Result<Value, String>, &mut Context<Self>) + 'static,
    ) {
        let Some(remote) = self.ctx.remote.clone() else {
            return;
        };
        if self.connections.asking.is_some() {
            return;
        }
        self.connections.asking = Some((id.clone(), method));
        self.connections.error.clear();
        self.connections.notice.clear();
        let generation = self.connections.generation;
        let machine = id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { remote.request(&machine, method, params) });
        cx.spawn(async move |this, cx| {
            let answer = work.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.connections.generation {
                    return;
                }
                this.connections.asking = None;
                then(this, id, answer, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn allow_on_machine(&mut self, id: String, bots: bool, computer: bool, cx: &mut Context<Self>) {
        let policy = json!({"policy":{"bots":bots,"computer":computer}});
        self.ask_machine(id, "policy.set", policy, cx, |this, id, answer, cx| {
            this.connections.computer.remove(&id);
            if let Err(error) = answer {
                this.connections.error = error;
            }
            this.ask_machines_again(cx);
        });
    }

    fn asking(&self, id: &str, method: &str) -> bool {
        self.connections
            .asking
            .as_ref()
            .is_some_and(|(machine, asked)| machine == id && *asked == method)
    }

    pub(super) fn machine_details(
        &mut self,
        one: &Paired,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = one.machine.id.clone();
        let name = one.machine.name.clone();
        let mut rows = Vec::new();
        if one.machine.paused {
            rows.push(note(format!(
                "{name} is disconnected from this computer. What runs there goes on."
            )));
        } else if let Some(error) = &one.error {
            let ssh = one.machine.ssh.is_some();
            rows.push(self.row(
                None,
                rows.is_empty(),
                "Not answering",
                Some(error.clone().into()),
                vec![
                    secondary_button(
                        SharedString::from(format!("reconnect-now-{id}")),
                        "Reconnect",
                        false,
                        disabled,
                    )
                    .when(!disabled, |d| {
                        let id = id.clone();
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.reconnect(id.clone(), ssh, cx)
                        }))
                    })
                    .into_any_element(),
                ],
            ));
        }
        let Some(host) = one.host.clone() else {
            if rows.is_empty() {
                rows.push(loading("Asking the machine…"));
            }
            return self.details_frame(rows);
        };
        if let Some(notice) = &host.notice {
            rows.push(note(notice.clone()));
        }
        let away = disabled || !one.online() || self.connections.asking.is_some();
        let agents = agents(&host);
        rows.push(self.row(
            None,
            rows.is_empty(),
            "Coding agents",
            Some(if agents.is_empty() {
                "None found. Install and sign in to one there, such as Claude Code or Codex.".into()
            } else {
                agents.into()
            }),
            Vec::new(),
        ));
        if !host.offers("policy") {
            rows.push(note("Update this host to let Bots work there."));
            return self.details_frame(rows);
        }
        let (bots, computer) = (host.allows_bots, host.allows_computer);
        rows.push(self.row(
            None,
            false,
            "Let Bots live and work here",
            Some("Each has its own folder and can use the shell, files, Git, web and browser of this machine as your user there.".into()),
            vec![
                switch(
                    SharedString::from(format!("allow-bots-{id}")),
                    format!("Let Bots work on {name}"),
                    bots,
                    away,
                )
                .debug_selector(|| "machine-allow-bots".into())
                .when(!away, |d| {
                    let id = id.clone();
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.allow_on_machine(id.clone(), !bots, computer && !bots, cx)
                    }))
                })
                .into_any_element(),
            ],
        ));
        rows.push(self.row(
            None,
            false,
            "Allow Computer Use",
            Some("Bots you also allow one by one can see its screen and use its mouse, keyboard and apps.".into()),
            vec![
                switch(
                    SharedString::from(format!("allow-computer-{id}")),
                    format!("Allow Computer Use on {name}"),
                    computer,
                    away || !bots,
                )
                .debug_selector(|| "machine-allow-computer".into())
                .when(!away && bots, |d| {
                    let id = id.clone();
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.allow_on_machine(id.clone(), bots, !computer, cx)
                    }))
                })
                .into_any_element(),
            ],
        ));
        if computer && one.online() {
            rows.push(self.computer_there(&id, away, cx));
        }
        self.details_frame(rows)
    }

    fn details_frame(&self, rows: Vec<AnyElement>) -> AnyElement {
        div()
            .debug_selector(|| "machine-details".into())
            .border_t_1()
            .border_color(content(0.05))
            .bg(content(0.02))
            .pl(px(48.))
            .children(rows)
            .into_any_element()
    }

    /// What Computer Use still needs on that machine.
    fn computer_there(&mut self, id: &str, away: bool, cx: &mut Context<Self>) -> AnyElement {
        let button = |label: &'static str, method: &'static str, cx: &mut Context<Self>| {
            let id = id.to_owned();
            secondary_button(
                SharedString::from(format!("{method}-{id}")),
                label,
                false,
                away,
            )
            .debug_selector(move || format!("machine-{method}"))
            .when(!away, |d| {
                d.on_click(
                    cx.listener(move |this, _, _, cx| this.ask_computer(id.clone(), method, cx)),
                )
            })
            .into_any_element()
        };
        if self.asking(id, "computer.install") {
            return loading("Downloading and checking the driver there…");
        }
        let (text, controls) = match desktop_of(self.connections.computer.get(id)) {
            Desktop::Checking => return loading("Checking its desktop…"),
            Desktop::Unavailable(reason) => (
                reason,
                vec![button("Check again", "computer.status", cx)],
            ),
            Desktop::NoDriver(error) => (
                error.unwrap_or_else(|| {
                    "It needs Cua Driver, which Native Code downloads there and checks before using.".into()
                }),
                vec![button("Install driver", "computer.install", cx)],
            ),
            Desktop::NoPrivacy(privacy) => {
                let missing = match (privacy.accessibility, privacy.screen_recording) {
                    (false, false) => "Accessibility and Screen Recording",
                    (false, true) => "Accessibility",
                    _ => "Screen Recording",
                };
                (
                    format!("On the Mac itself, open System Settings → Privacy & Security and turn on CuaDriver under {missing}."),
                    vec![
                        button("Ask on the Mac", "computer.ask", cx),
                        button("Check again", "computer.status", cx),
                    ],
                )
            }
            Desktop::Ready(version) => (
                format!("Cua Driver {version} is ready."),
                vec![status_badge("Ready", status_ok(), false)],
            ),
        };
        self.row(None, false, "Its desktop", Some(text.into()), controls)
    }

    pub(super) fn machine_guide(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let step = |title: &'static str, text: &'static str, first: bool, this: &Self| {
            this.row(None, first, title, Some(text.into()), Vec::new())
        };
        let rows = vec![
            step(
                "On a Mac",
                "Open System Settings → General → Sharing, turn on Remote Login and allow your user. Keep the Mac signed in, and awake while you need it.",
                true,
                self,
            ),
            step(
                "On Linux",
                "Install and start an SSH server, such as openssh-server. Any computer, server or container with a home folder works.",
                false,
                self,
            ),
            step(
                "Reaching it",
                "Both computers need the same network, or a private one such as Tailscale. If ssh user@computer works in a terminal here, it works in Native Code.",
                false,
                self,
            ),
            self.row(
                None,
                false,
                "Agents",
                Some("Install and sign in to Claude Code, Codex or another agent there. Accounts and keys of this computer are never copied.".into()),
                vec![
                    secondary_button("machine-guide-more", "Full guide", false, false)
                        .on_click(|_, _, cx| cx.open_url(GUIDE_URL))
                        .into_any_element(),
                ],
            ),
        ];
        self.disclosure(GUIDE, "Get a computer ready", None, rows, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(change: impl FnOnce(&mut Value)) -> Result<ComputerStatus, String> {
        let root = std::env::temp_dir().join("native-code-no-driver");
        let service = native_code_core::computer::ComputerService::start(root).unwrap();
        let mut value = json!({"status": service.status()});
        change(&mut value["status"]);
        read_computer(&value)
    }

    #[test]
    fn computer_use_says_what_is_missing_in_the_order_it_is_solved() {
        assert_eq!(desktop_of(None), Desktop::Checking);
        let supported = |status: &mut Value| {
            status["platform_supported"] = json!(true);
        };
        let installed = |status: &mut Value| {
            supported(status);
            status["engine"]["found"] = json!(true);
            status["engine"]["supported"] = json!(true);
            status["engine"]["version"] = json!("0.87.0");
        };
        let missing = status(supported);
        assert!(matches!(desktop_of(Some(&missing)), Desktop::NoDriver(_)));
        let refused = status(|status| {
            installed(status);
            status["privacy"] = json!({"accessibility":true,"screen_recording":false});
        });
        assert_eq!(
            desktop_of(Some(&refused)),
            Desktop::NoPrivacy(PrivacyPermissions {
                accessibility: true,
                screen_recording: false
            })
        );
        let ready = status(|status| {
            installed(status);
            status["privacy"] = json!({"accessibility":true,"screen_recording":true});
        });
        assert_eq!(desktop_of(Some(&ready)), Desktop::Ready("0.87.0".into()));
    }
}

#[cfg(test)]
mod page_tests {
    use super::*;
    use crate::{
        machines::Machines,
        runtime::remote::live::Live,
        settings::{Preferences, SettingsContext},
    };
    use gpui::{
        Bounds, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, point, size,
    };

    fn click(visual: &mut VisualTestContext, selector: &str) {
        let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        for _ in 0..2 {
            visual.run_until_parked();
            visual.refresh().unwrap();
        }
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} should be on the page"));
        visual.simulate_click(bounds.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
    }

    #[gpui::test]
    fn a_machine_starts_with_nothing_allowed_and_its_owner_decides_here(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let live = Live::new();
        native_code_host::policy::Policy::default()
            .save(&live.engine.store(), "test")
            .unwrap();
        let machines = cx.update(|cx| Machines::connect_for_test(live.client.clone(), cx));
        let context = SettingsContext {
            remote: Some(live.client.clone()),
            ..Default::default()
        };
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(1100.), px(1400.)),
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
        let policy = || native_code_host::policy::Policy::load(&live.engine.store()).unwrap();
        let machine = live.machine.id.clone();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        click(
            visual,
            &format!("machine-details-{}", live.machine.environment_id),
        );
        assert!(visual.debug_bounds("machine-details").is_some());

        // Computer Use waits for Bots: nobody else would use it there.
        click(visual, "machine-allow-computer");
        assert_eq!((policy().bots, policy().computer), (false, false));
        click(visual, "machine-allow-bots");
        assert_eq!((policy().bots, policy().computer), (true, false));
        machines.read_with(visual, |machines, _| {
            assert_eq!(machines.paired[0].unfit_for_bots(), None);
        });
        click(visual, "machine-allow-bots");
        assert_eq!((policy().bots, policy().computer), (false, false));

        // Disconnecting only stops this computer from talking to it.
        window
            .update(visual, |view, _, cx| {
                view.pause_machine(machine.clone(), true, cx)
            })
            .unwrap();
        visual.run_until_parked();
        machines.read_with(visual, |machines, _| {
            let one = &machines.paired[0];
            assert!(one.machine.paused && one.offline());
            assert!(
                one.unfit_for_bots()
                    .unwrap()
                    .starts_with("You disconnected")
            );
        });
        assert!(
            live.client
                .request(&machine, "projects.list", json!({}))
                .is_err()
        );
        window
            .update(visual, |view, _, cx| view.reconnect(machine, false, cx))
            .unwrap();
        visual.run_until_parked();
        machines.read_with(visual, |machines, _| assert!(machines.paired[0].online()));
        window
            .read_with(visual, |view, _| assert_eq!(view.connections.error, ""))
            .unwrap();
    }

    #[gpui::test]
    fn pairing_by_url_takes_a_code_and_opens_on_what_the_machine_allows(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let live = Live::new();
        live.client.disconnect(&live.machine.id).unwrap();
        cx.update(|cx| Machines::connect_for_test(live.client.clone(), cx));
        let context = SettingsContext {
            remote: Some(live.client.clone()),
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
        let (code, _) = live.engine.store().issue_pairing("Desk").unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        window
            .update(visual, |view, window, cx| {
                view.add_machine(true, window, cx);
                assert!(
                    view.disclosure_open(GUIDE),
                    "the first machine needs a guide"
                );
                view.fields[URL].update(cx, |input, cx| {
                    input.set_text(live.machine.endpoint.clone(), cx)
                });
                view.fields[TOKEN].update(cx, |input, cx| input.set_text(code, cx));
                view.connect_url(cx);
            })
            .unwrap();
        for _ in 0..3 {
            visual.run_until_parked();
            visual.refresh().unwrap();
        }
        window
            .read_with(visual, |view, cx| {
                assert_eq!(view.connections.error, "");
                assert!(view.connections.notice.contains("is connected"));
                assert!(view.fields[TOKEN].read(cx).content.is_empty());
            })
            .unwrap();
        assert!(visual.debug_bounds("machine-allow-bots").is_some());
    }
}
