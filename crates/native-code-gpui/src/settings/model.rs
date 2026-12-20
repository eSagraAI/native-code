//! Port of src/features/settings/model/settings.ts: the pages, their rail
//! groups and the index Settings search jumps through.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Section {
    #[default]
    General,
    Connections,
    Appearance,
    Keybindings,
    Vault,
    Chat,
    ComputerUse,
    Providers,
    Sandbox,
    Mcp,
    Connectors,
    Skills,
    Monos,
    Inbox,
    Email,
    Archive,
    Worktrees,
}

pub(crate) const GROUPS: [(&str, &[Section]); 3] = [
    (
        "App",
        &[
            Section::General,
            Section::Connections,
            Section::Appearance,
            Section::Keybindings,
            Section::Vault,
        ],
    ),
    (
        "Agents",
        &[
            Section::Chat,
            Section::ComputerUse,
            Section::Providers,
            Section::Sandbox,
            Section::Mcp,
            Section::Connectors,
            Section::Skills,
            Section::Monos,
        ],
    ),
    (
        "Workspace",
        &[
            Section::Inbox,
            Section::Email,
            Section::Archive,
            Section::Worktrees,
        ],
    ),
];

impl Section {
    pub(crate) const ALL: [Section; 17] = [
        Section::General,
        Section::Connections,
        Section::Appearance,
        Section::Keybindings,
        Section::Vault,
        Section::Chat,
        Section::ComputerUse,
        Section::Providers,
        Section::Sandbox,
        Section::Mcp,
        Section::Connectors,
        Section::Skills,
        Section::Monos,
        Section::Inbox,
        Section::Email,
        Section::Archive,
        Section::Worktrees,
    ];
    pub(crate) fn id(self) -> &'static str {
        match self {
            Section::General => "general",
            Section::Connections => "connections",
            Section::Appearance => "appearance",
            Section::Keybindings => "keybindings",
            Section::Vault => "vault",
            Section::Chat => "chat",
            Section::ComputerUse => "computer-use",
            Section::Providers => "providers",
            Section::Sandbox => "sandbox",
            Section::Mcp => "mcp",
            Section::Connectors => "connectors",
            Section::Skills => "skills",
            Section::Monos => "monos",
            Section::Inbox => "inbox",
            Section::Email => "email",
            Section::Archive => "archive",
            Section::Worktrees => "worktrees",
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Connections => "Connections",
            Section::Appearance => "Appearance",
            Section::Keybindings => "Keybindings",
            Section::Vault => "Vault",
            Section::Chat => "Chat",
            Section::ComputerUse => "Computer Use",
            Section::Providers => "Providers",
            Section::Sandbox => "Sandbox Providers",
            Section::Mcp => "MCP",
            Section::Connectors => "Connectors",
            Section::Skills => "Skills",
            Section::Monos => "Bots",
            Section::Inbox => "Inbox",
            Section::Email => "Email",
            Section::Archive => "Archive",
            Section::Worktrees => "Worktrees",
        }
    }
    pub(crate) fn description(self) -> &'static str {
        match self {
            Section::General => {
                "The build you are running, how Native Code reaches you, and the panels it shows."
            }
            Section::Connections => "Connect your machines and run agents remotely through SSH.",
            Section::Appearance => {
                "Theme, tint, translucency, workspace layout, and conversation backgrounds."
            }
            Section::Keybindings => {
                "Every shortcut the workspace handles, from the app menu and the key handler."
            }
            Section::Vault => {
                "The encrypted secrets vault: entries, the master key, auto-lock, and encrypted exports."
            }
            Section::Chat => {
                "How transcripts read, what the composer does with a follow-up, how files save, and how diffs open."
            }
            Section::ComputerUse => {
                "Native Windows Computer Use and the integrated browser: enablement, permissions, diagnostics and per-thread or per-Bot access."
            }
            Section::Providers => {
                "Provider accounts, agent CLIs Native Code can drive, and the model new sessions start with."
            }
            Section::Sandbox => {
                "Cloud sandboxes your agents can create, run commands in and move files through, with the keys kept on this machine."
            }
            Section::Mcp => "Find MCP servers across providers and manage their connections.",
            Section::Connectors => {
                "Connected apps for agents: GitHub, Google Workspace, Slack, Notion, Linear, Jira, Microsoft 365 and more through Composio or direct MCP."
            }
            Section::Skills => {
                "Discover and manage file skills from project, personal, and harness folders."
            }
            Section::Monos => "The resident bots beside your tabs, and which projects have one.",
            Section::Inbox => {
                "Manage Inbox services and notification preferences for each project."
            }
            Section::Email => {
                "Your email accounts, their IMAP and SMTP servers, and the rules that filter incoming mail."
            }
            Section::Archive => "Projects and conversations you have archived.",
            Section::Worktrees => "Manage additional worktrees for each project.",
        }
    }
    fn keywords(self) -> &'static str {
        match self {
            Section::General => "version update sounds notifications notes todos to-dos tasks rail",
            Section::Connections => "ssh remote host machine server environment always on",
            Section::Appearance => {
                "theme dark light color accent glass blur zoom scale wallpaper rail sidebar"
            }
            Section::Keybindings => "shortcut hotkey keyboard binding",
            Section::Vault => {
                "vault secrets password api key token connection string store lock unlock dpapi passphrase export import generator"
            }
            Section::Chat => {
                "transcript composer prompt message diff review layout format save editor"
            }
            Section::ComputerUse => {
                "computer use cua driver desktop screen accessibility click type screenshot browser capabilities tools threads bots permissions doctor"
            }
            Section::Providers => {
                "account sign in login model harness claude codex gemini cli default hooks"
            }
            Section::Sandbox => {
                "sandbox sandboxes instabox cloud machine api key connect validate exec files"
            }
            Section::Mcp => {
                "tools servers connections oauth authenticate login claude codex cursor opencode"
            }
            Section::Connectors => {
                "connectors connected apps composio mcp direct github gmail google workspace calendar drive docs sheets slack notion linear jira microsoft 365 discord figma dropbox stripe trello oauth api key"
            }
            Section::Skills => "skill instructions prompt",
            Section::Monos => "bot resident agent avatar claim project title bar",
            Section::Inbox => {
                "github gitlab linear jira atlassian azure devops connect token integration"
            }
            Section::Email => {
                "email mail imap smtp account inbox server password rule filter folder"
            }
            Section::Archive => "archived restore delete hidden",
            Section::Worktrees => "git branch worktree working copy project create delete",
        }
    }
    /// SettingsRail.tsx's SECTION_ICONS.
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Section::General => "sliders",
            Section::Connections => "internet",
            Section::Appearance => "palette",
            Section::Keybindings => "keyboard",
            Section::Vault => "square-lock",
            Section::Chat => "message-square",
            Section::ComputerUse => "cursor-magic",
            Section::Providers => "bot",
            Section::Sandbox => "cloud-upload",
            Section::Mcp => "globe",
            Section::Connectors => "share",
            Section::Skills => "sparkles",
            Section::Monos => "bot",
            Section::Inbox => "inbox-hi",
            Section::Email => "mail",
            Section::Archive => "archive",
            Section::Worktrees => "folder-tree",
        }
    }
}

/// SETTINGS_INDEX: (id, section, label, keywords).
pub(crate) const INDEX: &[(&str, Section, &str, &str)] = &[
    (
        "remote-machines",
        Section::Connections,
        "Your machines",
        "ssh remote connect host server environment",
    ),
    (
        "mobile-access",
        Section::Connections,
        "Your phones",
        "phone iphone android mobile app pair qr code device revoke remove testflight",
    ),
    (
        "mobile-remote",
        Section::Connections,
        "Connect away from home",
        "router port upnp nat remote address public hostname vpn wifi",
    ),
    (
        "mcp-servers",
        Section::Mcp,
        "MCP servers",
        "claude tools connections oauth authenticate login add remove",
    ),
    (
        "connectors-apps",
        Section::Connectors,
        "Connected apps",
        "connectors composio mcp direct github gmail google calendar drive docs sheets slack notion linear jira microsoft 365 discord figma dropbox stripe trello oauth",
    ),
    (
        "connectors-composio-key",
        Section::Connectors,
        "Composio API key",
        "composio api key vault oauth backend aggregator",
    ),
    (
        "connectors-direct",
        Section::Connectors,
        "Direct MCP detection",
        "github gh auth token google cloud workspace-mcp uvx adc gcloud",
    ),
    (
        "monos-enabled",
        Section::Monos,
        "Show bots",
        "bot agent rail hide",
    ),
    (
        "rail-monos-pinned",
        Section::Monos,
        "Pin bots to the icon rail",
        "bot rail compact collapsed icons top divider project picker",
    ),
    (
        "mono-list",
        Section::Monos,
        "Your bots",
        "bot reset soul name projects sessions sidebar visibility hidden show",
    ),
    (
        "project-worktrees",
        Section::Worktrees,
        "Project worktrees",
        "git branch working copy create delete manage",
    ),
    (
        "update",
        Section::General,
        "Version",
        "update upgrade release what's new build changelog",
    ),
    (
        "sounds",
        Section::General,
        "Sounds",
        "audio cue chime mute volume",
    ),
    (
        "notifications",
        Section::General,
        "Notifications",
        "notify alert toast permission reminder background",
    ),
    (
        "todos",
        Section::General,
        "To-dos",
        "todo to-do task tasks board checklist kanban rail notes legacy",
    ),
    (
        "quick-composer",
        Section::General,
        "Quick composer",
        "spotlight global shortcut hotkey floating prompt anywhere",
    ),
    (
        "working-agents",
        Section::General,
        "Working agents",
        "live running sessions rail card",
    ),
    (
        "action-opens-terminal",
        Section::General,
        "Show terminal for actions",
        "actions commands run script dock background",
    ),
    (
        "terminal-placement",
        Section::General,
        "Terminal",
        "terminal placement dock bottom side right panel title bar tab shell focused layout",
    ),
    (
        "file-tabs",
        Section::General,
        "File tabs",
        "editor open top workspace normal session pane beside chat",
    ),
    (
        "file-word-wrap",
        Section::General,
        "Word wrap",
        "files editor long lines horizontal scroll wrapping",
    ),
    (
        "tab-animations",
        Section::General,
        "Tab animations",
        "motion open close resize transition",
    ),
    (
        "theme",
        Section::Appearance,
        "Theme",
        "dark light system appearance mode",
    ),
    (
        "wayland-window-decorations",
        Section::Appearance,
        "Wayland window decorations",
        "wayland linux compositor title bar titlebar border decorations minimize maximize close",
    ),
    (
        "workspace-theme",
        Section::Appearance,
        "Workspace theme",
        "workspace theme color colour text accent syntax scheme preset harbor moss ember orchid",
    ),
    (
        "accent-color",
        Section::Appearance,
        "Accent color",
        "highlight bubble send button tint",
    ),
    (
        "diff-colors",
        Section::Appearance,
        "Diff colors",
        "colorblind color blind accessibility added removed red green blue orange high contrast changes",
    ),
    ("hue", Section::Appearance, "Hue", "tint color chrome"),
    (
        "saturation",
        Section::Appearance,
        "Saturation",
        "tint color neutral grey gray",
    ),
    (
        "dark-lightness",
        Section::Appearance,
        "Dark-mode lightness",
        "black brightness contrast background",
    ),
    (
        "sidebar-opacity",
        Section::Appearance,
        "Sidebar opacity",
        "glass translucent transparency vibrancy",
    ),
    (
        "main-pane-glass",
        Section::Appearance,
        "Main pane glass",
        "translucent transparency body window",
    ),
    (
        "inset-layout",
        Section::Appearance,
        "Layout",
        "classic focused new preview sidebar navigation tabs inset workspace card rounded floating linear frame",
    ),
    (
        "interface-scale",
        Section::Appearance,
        "Interface scale",
        "zoom font size bigger smaller ui",
    ),
    (
        "collapsed-project-rail",
        Section::Appearance,
        "Collapsed project rail",
        "sidebar compact icons hidden navigation layout",
    ),
    (
        "show-excluded-files",
        Section::Appearance,
        "Show excluded files",
        "explorer gitignore ignored hidden files tree",
    ),
    (
        "chat-background",
        Section::Appearance,
        "Chat background",
        "wallpaper image picture opacity backdrop",
    ),
    (
        "transcript-layout",
        Section::Chat,
        "Transcript layout",
        "full width chat bubble message",
    ),
    (
        "anchor-prompts",
        Section::Chat,
        "Anchor prompts to top",
        "scroll position sticky message",
    ),
    (
        "paced-reveal",
        Section::Chat,
        "Smooth text reveal",
        "streaming pacing immediate latency performance animation",
    ),
    (
        "collapse-tool-groups",
        Section::Chat,
        "Collapse tool groups",
        "tool calls commands steps expand closed mobile compact activity",
    ),
    (
        "fold-finished-work",
        Section::Chat,
        "Fold finished work",
        "worked for collapse tool calls reply inline expanded history turns",
    ),
    (
        "bot-activity",
        Section::Chat,
        "Bot activity",
        "bots monos activity inline steps ticker show hide",
    ),
    (
        "follow-up",
        Section::Chat,
        "Follow-up behavior",
        "queue steer interrupt send while running",
    ),
    (
        "model-controls",
        Section::Chat,
        "Model controls",
        "effort thinking reasoning fast service tier model picker composer",
    ),
    (
        "composer-autocorrect",
        Section::Chat,
        "Autocorrect",
        "spelling spell check autocorrect typo macos composer",
    ),
    (
        "composer-mascot",
        Section::Chat,
        "Composer avatar",
        "runner animation coin fun",
    ),
    (
        "format-on-save",
        Section::Chat,
        "Format on save",
        "prettier quotes editor save format",
    ),
    (
        "diff-view",
        Section::Chat,
        "Diff view",
        "unified editor review changes working tree",
    ),
    (
        "empty-session",
        Section::Chat,
        "Empty session",
        "ink dither trails ripple games pacman snake arcade fun",
    ),
    (
        "computer-use-enabled",
        Section::ComputerUse,
        "Enable Computer Use",
        "computer use cua driver desktop automation windows toggle",
    ),
    (
        "computer-permission-mode",
        Section::ComputerUse,
        "Permission mode",
        "computer use cua driver standard bounded manifest security",
    ),
    (
        "computer-background-only",
        Section::ComputerUse,
        "Background only",
        "non intrusive focus cursor foreground fallback preview",
    ),
    (
        "browser-enabled",
        Section::ComputerUse,
        "Integrated browser",
        "browser tools hub sidebar toggle per thread bot",
    ),
    (
        "capability-overrides",
        Section::ComputerUse,
        "Thread and Bot access",
        "browser computer use capabilities per thread bot inherit on off",
    ),
    (
        "sandbox-enabled",
        Section::Sandbox,
        "Cloud sandbox tools",
        "sandbox providers enable disable agents tools cloud machines",
    ),
    (
        "sandbox-providers",
        Section::Sandbox,
        "Sandbox providers",
        "instabox api key connect validate url template",
    ),
    (
        "vault-enabled",
        Section::Vault,
        "Vault tools",
        "vault secrets enable disable agents tools",
    ),
    (
        "vault-entries",
        Section::Vault,
        "Vault entries",
        "secrets passwords api keys tokens store manage reveal generate export import",
    ),
    (
        "agent-clis",
        Section::Providers,
        "Agent CLIs",
        "codex opencode cursor grok pi omp fx hermes antigravity devin mistral vibe vibe-acp uv setup binary path",
    ),
    (
        "background-model",
        Section::Providers,
        "Background model",
        "title generation commit message branch worktree name pull request haiku fast small",
    ),
    (
        "provider-accounts",
        Section::Providers,
        "Provider accounts",
        "account sign in login rename remove delete credentials profile usage limit quota exhausted",
    ),
    (
        "show-remaining-usage",
        Section::Providers,
        "Show remaining usage",
        "usage limit meter bar left used quota percent",
    ),
    (
        "mask-emails",
        Section::Providers,
        "Mask account emails",
        "email privacy blur hide screenshot account",
    ),
    (
        "claude-hooks",
        Section::Providers,
        "Claude Code hooks",
        "pretooluse settings.json block command notification",
    ),
    (
        "claude-entrypoint",
        Section::Providers,
        "Identify as Native Code to Claude",
        "entrypoint sdk-cli label usage limit 5-hour window rate experimental",
    ),
    (
        "idle-agents",
        Section::Providers,
        "Keep idle agents ready",
        "memory ram cpu performance process warm park background",
    ),
    (
        "project-notifications",
        Section::Inbox,
        "Project notifications",
        "mute resume sounds banners reminders categories",
    ),
    (
        "github",
        Section::Inbox,
        "GitHub",
        "gh cli connect pull request sign in",
    ),
    (
        "gitlab",
        Section::Inbox,
        "GitLab",
        "token self-managed merge request connect",
    ),
    (
        "azuredevops",
        Section::Inbox,
        "ADO",
        "azure devops boards repos pull request pat organization connect",
    ),
    (
        "jira",
        Section::Inbox,
        "Jira",
        "atlassian cloud site email api token issues projects connect",
    ),
    (
        "linear",
        Section::Inbox,
        "Linear",
        "api key issues teams connect",
    ),
    (
        "show-archived",
        Section::Archive,
        "Show archived in the sidebar",
        "hidden conversations list",
    ),
];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SearchResult {
    pub section: Section,
    pub setting: Option<&'static str>,
    pub label: &'static str,
}

fn score(needle: &str, label: &str, keywords: &str) -> Option<f32> {
    let lower = label.to_lowercase();
    if lower.starts_with(needle) {
        Some(0.)
    } else if lower.contains(needle) {
        Some(1.)
    } else if keywords.to_lowercase().contains(needle) {
        Some(2.)
    } else {
        None
    }
}

/// searchSettings: individual settings first, then whole sections.
pub(crate) fn search(query: &str, compositor: &str) -> Vec<SearchResult> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(f32, SearchResult)> = Vec::new();
    for &(id, section, label, keywords) in INDEX {
        if id == "wayland-window-decorations" && compositor != "Wayland" {
            continue;
        }
        if let Some(s) = score(&needle, label, keywords) {
            scored.push((
                s,
                SearchResult {
                    section,
                    setting: Some(id),
                    label,
                },
            ));
        }
    }
    for section in Section::ALL {
        let keywords = format!("{} {}", section.description(), section.keywords());
        if let Some(s) = score(&needle, section.label(), &keywords) {
            scored.push((
                s + 0.5,
                SearchResult {
                    section,
                    setting: None,
                    label: section.label(),
                },
            ));
        }
    }
    scored.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.label.to_lowercase().cmp(&b.1.label.to_lowercase()))
    });
    scored.into_iter().take(8).map(|(_, r)| r).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wayland_decorations_are_searchable_only_on_wayland() {
        for query in ["Wayland", "window decorations", "compositor", "title bar"] {
            let results = search(query, "Wayland");
            let result = results
                .iter()
                .find(|r| r.setting == Some("wayland-window-decorations"))
                .unwrap();
            assert_eq!(result.section, Section::Appearance);
            for compositor in ["X11", "Headless", ""] {
                assert!(
                    search(query, compositor)
                        .iter()
                        .all(|r| r.setting != Some("wayland-window-decorations"))
                );
            }
        }
    }

    #[test]
    fn sandbox_providers_are_searchable_by_name_key_and_tool() {
        for query in ["sandbox", "instabox", "api key"] {
            assert!(
                search(query, "Wayland")
                    .iter()
                    .any(|result| result.section == Section::Sandbox),
                "{query} should reach the Sandbox Providers page"
            );
        }
        assert_eq!(Section::Sandbox.id(), "sandbox");
        assert_eq!(Section::Sandbox.label(), "Sandbox Providers");
        assert!(Section::ALL.contains(&Section::Sandbox));
    }

    #[test]
    fn rows_win_their_own_name_and_shared_appearance_rows_are_searchable() {
        let results = search("theme", "Wayland");
        assert_eq!(results[0].setting, Some("theme"));
        assert_eq!(results[1].setting, Some("workspace-theme"));
        assert!(
            search("hue", "Wayland")
                .iter()
                .any(|r| r.setting == Some("hue"))
        );
        assert!(
            search("workspace theme", "Wayland")
                .iter()
                .any(|r| r.setting == Some("workspace-theme"))
        );
        let pages = search("archive", "Wayland");
        assert!(
            pages
                .iter()
                .any(|r| r.section == Section::Archive && r.setting.is_none())
        );
    }
}
