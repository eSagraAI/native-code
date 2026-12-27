//! Where a Bot works: the persisted choice, the permissions that go with it and
//! the pure policy that turns them into one turn's plan.
//!
//! The policy never inspects the wording of a task. A turn's need shows in the
//! tools the model picks: `browser_*` is web work, `computer_*` is desktop work
//! and `sandbox_*` is cloud work. The plan decides which of those exist and, for
//! the desktop, an ordered list of destinations; the first one that works is
//! chosen when the first `computer_*` call arrives. A turn that only talks never
//! starts anything.
use crate::capabilities::EffectiveCapabilities;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Workplace {
    #[default]
    Automatic,
    /// A Docker desktop of its own.
    Private,
    /// One Docker desktop for every Bot; one drives the screen at a time.
    Shared,
    /// Computer Use on the user's own computer.
    Host,
    /// Cloud sandboxes only.
    Sandbox,
    /// The chat's integrated browser only.
    Browser,
    Off,
}

impl Workplace {
    pub const ALL: [Self; 7] = [
        Self::Automatic,
        Self::Private,
        Self::Shared,
        Self::Host,
        Self::Sandbox,
        Self::Browser,
        Self::Off,
    ];
    /// Choices for the default every Bot inherits. The user's own computer is
    /// absent on purpose: it is granted Bot by Bot.
    pub const DEFAULTS: [Self; 6] = [
        Self::Automatic,
        Self::Private,
        Self::Shared,
        Self::Sandbox,
        Self::Browser,
        Self::Off,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::Private => "private",
            Self::Shared => "shared",
            Self::Host => "host",
            Self::Sandbox => "sandbox",
            Self::Browser => "browser",
            Self::Off => "off",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|place| place.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::Private => "Private desktop",
            Self::Shared => "Shared desktop",
            Self::Host => "This PC",
            Self::Sandbox => "Cloud sandbox",
            Self::Browser => "Browser",
            Self::Off => "Off",
        }
    }

    /// A saved default that names the user's computer falls back to Automatic.
    pub fn as_default(self) -> Self {
        match self {
            Self::Host => Self::Automatic,
            other => other,
        }
    }

    pub fn uses_docker(self) -> bool {
        matches!(self, Self::Automatic | Self::Private | Self::Shared)
    }
}

fn lenient_place<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Workplace>, D::Error> {
    // An id from a newer version must not make the whole roster unreadable.
    let id = Option::<String>::deserialize(deserializer)?;
    Ok(id.as_deref().and_then(Workplace::from_id))
}

/// What one Bot saves. Everything unset inherits, so rosters written before
/// this existed read as "inherit, and never this PC".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BotWorkplace {
    #[serde(
        deserialize_with = "lenient_place",
        skip_serializing_if = "Option::is_none"
    )]
    pub place: Option<Workplace>,
    /// Automatic may fall back to the user's own computer for this Bot.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub allow_host: bool,
    /// It may also do so when nobody is there: heartbeats, habits, automations,
    /// webhooks, delegations and the sessions it starts.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub host_unattended: bool,
}

impl BotWorkplace {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn effective(&self, default: Workplace) -> Workplace {
        self.place.unwrap_or_else(|| default.as_default())
    }

    /// Whether this Bot may ever touch the user's computer at `place`.
    pub fn host_permitted(&self, place: Workplace, unattended: bool) -> bool {
        let chosen = match place {
            Workplace::Host => self.place == Some(Workplace::Host),
            Workplace::Automatic => self.allow_host,
            _ => false,
        };
        chosen && (!unattended || self.host_unattended)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DesktopTarget {
    Private,
    Shared,
    Host,
}

impl DesktopTarget {
    pub fn id(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Shared => "shared",
            Self::Host => "host",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Private => "private desktop",
            Self::Shared => "shared desktop",
            Self::Host => "this PC",
        }
    }
}

/// What is known about Docker without waiting for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DockerReadiness {
    /// Not probed yet in this process: worth trying.
    #[default]
    Unknown,
    /// The engine answers and the desktop image is there.
    Ready,
    /// Why a Docker desktop cannot be used, and what to do about it.
    Unavailable(String),
}

#[derive(Clone, Debug)]
pub struct PolicyInput {
    pub bot: BotWorkplace,
    pub default: Workplace,
    pub capabilities: EffectiveCapabilities,
    /// Nobody is in front of this turn.
    pub unattended: bool,
    pub docker: DockerReadiness,
    /// A cloud sandbox provider is connected and enabled.
    pub sandbox_connected: bool,
    /// As many private desktops as allowed are already running, and this Bot's
    /// is not one of them.
    pub private_full: bool,
}

/// One turn's tools. `desktop` is ordered: later entries are fallbacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub place: Workplace,
    pub unattended: bool,
    pub browser: bool,
    pub sandbox: bool,
    pub desktop: Vec<DesktopTarget>,
    /// Why something the user might expect is missing. Shown in Settings and
    /// returned to the model instead of a bare refusal.
    pub notes: Vec<String>,
}

pub const HOST_DISABLED: &str =
    "Computer Use on this PC is off. Turn it on in Settings → Computer Use.";
pub const HOST_UNATTENDED: &str =
    "Nobody is in front of this turn, and this Bot may not use this PC on its own.";
pub const DESKTOPS_DISABLED: &str = "Bot desktops are turned off for this Bot.";
pub const PRIVATE_FULL: &str =
    "The limit of private desktops is reached; Automatic uses the shared desktop instead.";
pub const HOST_NOT_ALLOWED: &str =
    "This Bot may not use this PC as a fallback. Turn on \"Use this PC when no desktop is available\" in its settings if Docker is unavailable and it should work on this PC.";

pub fn plan(input: &PolicyInput) -> Plan {
    let caps = &input.capabilities;
    let place = input.bot.effective(input.default);
    let mut plan = Plan {
        place,
        unattended: input.unattended,
        browser: caps.browser,
        sandbox: caps.sandbox,
        desktop: Vec::new(),
        notes: Vec::new(),
    };
    match place {
        Workplace::Off => {
            plan.browser = false;
            plan.sandbox = false;
        }
        Workplace::Browser => {
            plan.sandbox = false;
            if !caps.browser {
                plan.notes
                    .push("The integrated browser is turned off for this Bot.".into());
            }
        }
        Workplace::Sandbox => {
            plan.browser = false;
            if !caps.sandbox {
                plan.notes
                    .push("Cloud sandboxes are turned off for this Bot.".into());
            } else if !input.sandbox_connected {
                plan.notes.push(
                    "No sandbox provider is connected. Add one in Settings → Sandbox Providers."
                        .into(),
                );
            }
        }
        Workplace::Private | Workplace::Shared => {
            if caps.desktop {
                // An explicit choice is kept even when Docker is down: the first
                // call explains what to fix instead of moving somewhere else.
                plan.desktop.push(if place == Workplace::Private {
                    DesktopTarget::Private
                } else {
                    DesktopTarget::Shared
                });
                if let DockerReadiness::Unavailable(reason) = &input.docker {
                    plan.notes.push(reason.clone());
                }
            } else {
                plan.notes.push(DESKTOPS_DISABLED.into());
            }
        }
        Workplace::Host => host(input, place, &mut plan),
        Workplace::Automatic => {
            plan.sandbox = caps.sandbox && input.sandbox_connected;
            match (&input.docker, caps.desktop) {
                (_, false) => plan.notes.push(DESKTOPS_DISABLED.into()),
                (DockerReadiness::Unavailable(reason), true) => plan.notes.push(reason.clone()),
                (_, true) if input.private_full => {
                    plan.notes.push(PRIVATE_FULL.into());
                    plan.desktop.push(DesktopTarget::Shared);
                }
                (_, true) => plan
                    .desktop
                    .extend([DesktopTarget::Private, DesktopTarget::Shared]),
            }
            if input.bot.allow_host {
                host(input, place, &mut plan);
            } else if plan.desktop.is_empty() {
                // Nothing can run here: say what is missing instead of a bare
                // refusal. Never grants the PC; only points at the Bot setting.
                plan.notes.push(if caps.computer {
                    HOST_NOT_ALLOWED.into()
                } else {
                    HOST_DISABLED.into()
                });
            }
        }
    }
    plan
}

fn host(input: &PolicyInput, place: Workplace, plan: &mut Plan) {
    if !input.capabilities.computer {
        plan.notes.push(HOST_DISABLED.into());
    } else if input.bot.host_permitted(place, input.unattended) {
        plan.desktop.push(DesktopTarget::Host);
    } else if input.unattended {
        plan.notes.push(HOST_UNATTENDED.into());
    }
}

/// The line under the choices: what the current one means for this Bot.
pub fn describe(place: Workplace, name: &str, allow_host: bool) -> String {
    match place {
        Workplace::Automatic if allow_host => "Uses the integrated browser for web pages, a private desktop on this computer for apps, or this computer's own screen when no Docker desktop can be used. Nothing starts until a task needs it.".into(),
        Workplace::Automatic => "Uses the integrated browser for web pages and a private desktop on this computer for apps, whichever the task needs. It never touches your own screen.".into(),
        Workplace::Private => format!("{name} has its own Linux desktop in Docker. Its files, browser profile and sign-ins stay there, away from your screen and from other Bots."),
        Workplace::Shared => format!("One Linux desktop for all Bots, to save memory. One drives the screen at a time and the rest wait their turn; {name} keeps its own folder and browser profile."),
        Workplace::Host => format!("{name} uses the apps on this computer through Computer Use, in the background and without taking your pointer or focus."),
        Workplace::Sandbox => format!("{name} works in cloud machines from your connected sandbox provider. Nothing runs on this computer's screen."),
        Workplace::Browser => format!("{name} only uses the browser built into its chat. No desktop and no cloud machine."),
        Workplace::Off => format!("{name} has no screen: no browser, desktop or cloud machine. It can still chat and work on files."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::{resolve, GlobalCapabilities};

    fn input(place: Workplace) -> PolicyInput {
        PolicyInput {
            bot: BotWorkplace {
                place: Some(place),
                ..Default::default()
            },
            default: Workplace::Automatic,
            capabilities: resolve(
                GlobalCapabilities {
                    computer: true,
                    ..Default::default()
                },
                Default::default(),
                None,
            ),
            unattended: false,
            docker: DockerReadiness::Ready,
            sandbox_connected: true,
            private_full: false,
        }
    }

    #[test]
    fn automatic_prefers_docker_and_never_reaches_the_host_unasked() {
        let mut case = input(Workplace::Automatic);
        let auto = plan(&case);
        assert_eq!(
            auto.desktop,
            [DesktopTarget::Private, DesktopTarget::Shared]
        );
        assert!(auto.browser && auto.sandbox);

        // Docker is gone: no desktop at all, with the reason, even though
        // Computer Use is on for the user's own threads; the missing Bot
        // permission is named so Settings can point at it.
        case.docker = DockerReadiness::Unavailable("Docker is not running.".into());
        let down = plan(&case);
        assert!(down.desktop.is_empty());
        assert_eq!(down.notes, ["Docker is not running.", HOST_NOT_ALLOWED]);

        case.bot.allow_host = true;
        let host_only = plan(&case);
        assert_eq!(host_only.desktop, [DesktopTarget::Host]);
        assert_eq!(host_only.notes, ["Docker is not running."]);
        case.docker = DockerReadiness::Ready;
        assert_eq!(
            plan(&case).desktop,
            [
                DesktopTarget::Private,
                DesktopTarget::Shared,
                DesktopTarget::Host
            ]
        );
        // The memory budget moves new Bots to the shared desktop.
        case.private_full = true;
        assert_eq!(
            plan(&case).desktop,
            [DesktopTarget::Shared, DesktopTarget::Host]
        );
        case.sandbox_connected = false;
        assert!(!plan(&case).sandbox);
    }

    #[test]
    fn unattended_turns_need_a_second_permission_for_this_pc() {
        for place in [Workplace::Automatic, Workplace::Host] {
            let mut case = input(place);
            case.bot.allow_host = true;
            assert!(plan(&case).desktop.contains(&DesktopTarget::Host));
            case.unattended = true;
            let refused = plan(&case);
            assert!(!refused.desktop.contains(&DesktopTarget::Host), "{place:?}");
            assert!(refused.notes.contains(&HOST_UNATTENDED.to_owned()));
            case.bot.host_unattended = true;
            assert!(plan(&case).desktop.contains(&DesktopTarget::Host));
            // The global switch still wins over every Bot permission.
            case.capabilities.computer = false;
            let off = plan(&case);
            assert!(!off.desktop.contains(&DesktopTarget::Host));
            assert!(off.notes.contains(&HOST_DISABLED.to_owned()));
        }
    }

    #[test]
    fn the_inherited_default_cannot_grant_this_pc() {
        let mut case = input(Workplace::Host);
        case.bot.place = None;
        case.default = Workplace::Host;
        let inherited = plan(&case);
        assert_eq!(inherited.place, Workplace::Automatic);
        assert!(!inherited.desktop.contains(&DesktopTarget::Host));
        assert!(!Workplace::DEFAULTS.contains(&Workplace::Host));
    }

    #[test]
    fn explicit_places_expose_only_their_own_tools() {
        let tools = |place| {
            let plan = plan(&input(place));
            (plan.browser, plan.sandbox, plan.desktop)
        };
        assert_eq!(tools(Workplace::Off), (false, false, vec![]));
        assert_eq!(tools(Workplace::Browser), (true, false, vec![]));
        assert_eq!(tools(Workplace::Sandbox), (false, true, vec![]));
        assert_eq!(
            tools(Workplace::Private),
            (true, true, vec![DesktopTarget::Private])
        );
        assert_eq!(
            tools(Workplace::Shared),
            (true, true, vec![DesktopTarget::Shared])
        );
        assert_eq!(
            tools(Workplace::Host),
            (true, true, vec![DesktopTarget::Host])
        );

        // An explicit Docker choice does not wander off when Docker is down.
        let mut case = input(Workplace::Private);
        case.docker = DockerReadiness::Unavailable("Docker is not running.".into());
        case.bot.allow_host = true;
        let down = plan(&case);
        assert_eq!(down.desktop, [DesktopTarget::Private]);
        assert_eq!(down.notes, ["Docker is not running."]);
        case.capabilities.desktop = false;
        assert!(plan(&case).desktop.is_empty());
    }

    #[test]
    fn saved_choices_are_compact_lenient_and_safe_by_default() {
        let empty: BotWorkplace = serde_json::from_str("{}").unwrap();
        assert!(empty.is_default() && !empty.allow_host && !empty.host_unattended);
        assert_eq!(serde_json::to_string(&empty).unwrap(), "{}");
        let future: BotWorkplace = serde_json::from_str(r#"{"place":"moon"}"#).unwrap();
        assert_eq!(future.place, None);
        let saved = BotWorkplace {
            place: Some(Workplace::Shared),
            allow_host: true,
            host_unattended: false,
        };
        let text = serde_json::to_string(&saved).unwrap();
        assert_eq!(text, r#"{"place":"shared","allowHost":true}"#);
        assert_eq!(serde_json::from_str::<BotWorkplace>(&text).unwrap(), saved);
        for place in Workplace::ALL {
            assert_eq!(Workplace::from_id(place.id()), Some(place));
            assert!(!describe(place, "Ada", false).is_empty());
        }
        assert_ne!(
            describe(Workplace::Automatic, "Ada", false),
            describe(Workplace::Automatic, "Ada", true)
        );
    }

    #[test]
    fn automatic_matrix_names_what_is_missing_and_never_widens_permissions() {
        // Docker down, no host permission, Computer Use on: guidance note.
        let mut case = input(Workplace::Automatic);
        case.docker = DockerReadiness::Unavailable("Docker is not running.".into());
        let refused = plan(&case);
        assert!(refused.desktop.is_empty());
        assert_eq!(refused.notes, ["Docker is not running.", HOST_NOT_ALLOWED]);

        // Docker down, host allowed, attended: this PC is the fallback.
        case.bot.allow_host = true;
        assert_eq!(plan(&case).desktop, [DesktopTarget::Host]);
        assert_eq!(plan(&case).notes, ["Docker is not running."]);

        // Unattended needs the second permission and says why.
        case.unattended = true;
        let unattended = plan(&case);
        assert!(unattended.desktop.is_empty());
        assert!(unattended.notes.contains(&HOST_UNATTENDED.to_owned()));
        case.bot.host_unattended = true;
        assert_eq!(plan(&case).desktop, [DesktopTarget::Host]);

        // Global Computer Use off disables the PC even with Bot permissions.
        case.capabilities.computer = false;
        let off = plan(&case);
        assert!(off.desktop.is_empty());
        assert!(off.notes.contains(&HOST_DISABLED.to_owned()));

        // Docker ready with the private limit reached: shared first, then PC
        // only when allowed; the reason is named.
        let mut full = input(Workplace::Automatic);
        full.bot.allow_host = true;
        full.private_full = true;
        let limited = plan(&full);
        assert_eq!(
            limited.desktop,
            [DesktopTarget::Shared, DesktopTarget::Host]
        );
        assert!(limited.notes.contains(&PRIVATE_FULL.to_owned()));

        // Bot desktops off: only the PC remains if allowed, and says why.
        let mut no_docker_cap = input(Workplace::Automatic);
        no_docker_cap.capabilities.desktop = false;
        no_docker_cap.bot.allow_host = true;
        let only_host = plan(&no_docker_cap);
        assert_eq!(only_host.desktop, [DesktopTarget::Host]);
        assert!(only_host.notes.contains(&DESKTOPS_DISABLED.to_owned()));

        // Explicit Docker choices never become Host, whatever allow_host says.
        for place in [Workplace::Private, Workplace::Shared] {
            let mut explicit = input(place);
            explicit.bot.allow_host = true;
            explicit.bot.host_unattended = true;
            explicit.docker = DockerReadiness::Unavailable("Docker is not running.".into());
            let only = plan(&explicit);
            assert_eq!(
                only.desktop,
                [if place == Workplace::Private {
                    DesktopTarget::Private
                } else {
                    DesktopTarget::Shared
                }]
            );
            assert!(!only.notes.iter().any(|note| note == HOST_UNATTENDED));
        }
    }
}
