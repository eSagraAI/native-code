//! Port of src/features/settings/model/settings.ts: the pages, their rail
//! groups and the index Settings search jumps through.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Section {
    #[default]
    General,
    Account,
    Connections,
    Appearance,
    Usage,
    Keybindings,
    Vault,
    Diagnostics,
    Privacy,
    Backup,
    Chat,
    Voice,
    Instructions,
    ComputerUse,
    Desktops,
    Providers,
    Images,
    Sandbox,
    Mcp,
    Web,
    Skills,
    #[serde(alias = "monos")]
    Bots,
    Telegram,
    Proactivity,
    Inbox,
    Email,
    Webhooks,
    Archive,
    Worktrees,
}

/// The nav, top to bottom. The first group needs no name.
pub(crate) const GROUPS: [(&str, &[Section]); 5] = [
    (
        "",
        &[
            Section::General,
            Section::Account,
            Section::Appearance,
            Section::Keybindings,
        ],
    ),
    (
        "Agents",
        &[
            Section::Providers,
            Section::Chat,
            Section::Voice,
            Section::Instructions,
            Section::Skills,
            Section::Mcp,
            Section::Web,
            Section::Images,
        ],
    ),
    (
        "Bots",
        &[
            Section::Bots,
            Section::Telegram,
            Section::Proactivity,
            Section::Desktops,
            Section::ComputerUse,
            Section::Sandbox,
        ],
    ),
    (
        "Workspace",
        &[
            Section::Inbox,
            Section::Email,
            Section::Webhooks,
            Section::Worktrees,
            Section::Archive,
        ],
    ),
    (
        "System",
        &[
            Section::Connections,
            Section::Usage,
            Section::Vault,
            Section::Backup,
            Section::Diagnostics,
            Section::Privacy,
        ],
    ),
];
/// The navigation group a page sits in.
pub(crate) fn group_of(section: Section) -> usize {
    GROUPS
        .iter()
        .position(|(_, sections)| sections.contains(&section))
        .unwrap_or(0)
}

impl Section {
    pub(crate) const ALL: [Section; 29] = [
        Section::General,
        Section::Account,
        Section::Appearance,
        Section::Keybindings,
        Section::Providers,
        Section::Chat,
        Section::Voice,
        Section::Instructions,
        Section::Skills,
        Section::Mcp,
        Section::Web,
        Section::Images,
        Section::Bots,
        Section::Telegram,
        Section::Proactivity,
        Section::Desktops,
        Section::ComputerUse,
        Section::Sandbox,
        Section::Inbox,
        Section::Email,
        Section::Webhooks,
        Section::Worktrees,
        Section::Archive,
        Section::Connections,
        Section::Usage,
        Section::Vault,
        Section::Backup,
        Section::Diagnostics,
        Section::Privacy,
    ];
    pub(crate) fn id(self) -> &'static str {
        match self {
            Section::General => "general",
            Section::Account => "account",
            Section::Connections => "connections",
            Section::Appearance => "appearance",
            Section::Usage => "usage",
            Section::Keybindings => "keybindings",
            Section::Vault => "vault",
            Section::Diagnostics => "diagnostics",
            Section::Privacy => "privacy",
            Section::Backup => "backup",
            Section::Chat => "chat",
            Section::Voice => "voice",
            Section::Instructions => "instructions",
            Section::ComputerUse => "computer-use",
            Section::Desktops => "bot-desktops",
            Section::Providers => "providers",
            Section::Images => "images",
            Section::Sandbox => "sandbox",
            Section::Mcp => "mcp",
            Section::Web => "web",
            Section::Skills => "skills",
            Section::Bots => "bots",
            Section::Telegram => "telegram",
            Section::Proactivity => "proactivity",
            Section::Inbox => "inbox",
            Section::Email => "email",
            Section::Webhooks => "webhooks",
            Section::Archive => "archive",
            Section::Worktrees => "worktrees",
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Account => "Account",
            Section::Connections => "Connections",
            Section::Appearance => "Appearance",
            Section::Usage => "Usage",
            Section::Keybindings => "Keybindings",
            Section::Vault => "Vault",
            Section::Diagnostics => "Diagnostics",
            Section::Privacy => "Privacy & feedback",
            Section::Backup => "Backup & Restore",
            Section::Chat => "Chat",
            Section::Voice => "Voice",
            Section::Instructions => "Agent instructions",
            Section::ComputerUse => "Computer Use",
            Section::Desktops => "Bot desktops",
            Section::Providers => "Providers",
            Section::Images => "Images",
            Section::Sandbox => "Sandbox Providers",
            Section::Mcp => "MCP",
            Section::Web => "Web",
            Section::Skills => "Skills",
            Section::Bots => "Bots",
            Section::Telegram => "Telegram",
            Section::Proactivity => "Proactivity",
            Section::Inbox => "Inbox",
            Section::Email => "Email",
            Section::Webhooks => "Webhooks",
            Section::Archive => "Archive",
            Section::Worktrees => "Worktrees",
        }
    }
    /// The one line under a page's title, for the pages whose name alone
    /// does not say what they hold.
    pub(crate) fn caption(self) -> Option<&'static str> {
        match self {
            Section::Account => Some("Optional sign-in for the Native Code relay."),
            Section::Instructions => Some("Added to every agent, on every turn."),
            Section::Skills => Some("Reusable instructions agents can load."),
            Section::Mcp => Some("Tool servers your agents can use."),
            Section::Web => Some("Search and read public web pages from any agent."),
            Section::Desktops => Some("Where Bots work."),
            Section::Sandbox => Some("Cloud machines agents can run code on."),
            Section::Proactivity => Some("Agents that write to you on their own."),
            Section::Webhooks => Some("Private URLs that wake Bots and automations."),
            Section::Telegram => Some("Give each Bot its own Telegram bot."),
            Section::Worktrees => Some("Extra working copies of a project."),
            Section::Connections => Some("Other machines and phones."),
            Section::Usage => Some("Budgets that warn you or pause work."),
            Section::Vault => Some("Secrets, encrypted on this PC."),
            Section::Backup => Some("Encrypted copies of your app data."),
            Section::Voice => Some("On-device dictation and speech models."),
            _ => None,
        }
    }
    /// What the page holds, for search.
    fn description(self) -> &'static str {
        match self {
            Section::General => "App, workspace and updates.",
            Section::Account => "Native Code account, sign-in and local-first privacy.",
            Section::Connections => "Remote machines and phones.",
            Section::Appearance => "Theme, tint, layout and backgrounds.",
            Section::Usage => "Spending budgets, warnings and automatic pause.",
            Section::Keybindings => "Shortcuts for every action.",
            Section::Vault => "Secrets ready at startup, encrypted for your user account.",
            Section::Diagnostics => "Persistent diagnostic logs and redacted summary.",
            Section::Privacy => "Voluntary feedback and opt-in crash reports.",
            Section::Backup => "Encrypted .ncbak backups of threads, Bots, memory and settings.",
            Section::Chat => "Transcript, composer, editor and review.",
            Section::Voice => "Dictation language, speech models and storage.",
            Section::Instructions => "Global and project instructions injected into every harness.",
            Section::ComputerUse => "Computer Use, browser and global capability switches.",
            Section::Desktops => "Where Bots work, and their own desktops in Docker.",
            Section::Providers => "Accounts, CLIs and default models.",
            Section::Images => "Image generation providers, models, Vault key and limits.",
            Section::Sandbox => "Cloud sandboxes and provider keys.",
            Section::Mcp => "MCP servers and connections.",
            Section::Web => {
                "Web search and page reading providers, Vault keys and connection tests."
            }
            Section::Skills => "File skills from project, personal and harness folders.",
            Section::Bots => "Bots beside your tabs.",
            Section::Telegram => {
                "Telegram bot per Bot: BotFather token, pairing link, linked chats and runner state."
            }
            Section::Proactivity => {
                "Lead and member agents, topics, follow-ups, notice hours and sources."
            }
            Section::Inbox => "Inbox services and notifications.",
            Section::Email => "Accounts, servers and filtering rules.",
            Section::Webhooks => "Incoming URLs that wake Bots and automations.",
            Section::Archive => "Archived projects and conversations.",
            Section::Worktrees => "Extra worktrees for each project.",
        }
    }
    fn keywords(self) -> &'static str {
        match self {
            Section::General => "version update sounds notifications notes todos to-dos tasks rail",
            Section::Account => {
                "account sign in login signin sign out signout logout log out cloud zitadel relay google github profile email identity local-first optional"
            }
            Section::Connections => "ssh remote host machine server environment always on",
            Section::Appearance => {
                "theme dark light color accent glass blur zoom scale wallpaper rail sidebar"
            }
            Section::Usage => {
                "usage budget budgets spending spend cost costs usd limit cap threshold warning alert pause paused resume monthly weekly daily bot global"
            }
            Section::Keybindings => "shortcut hotkey keyboard binding",
            Section::Vault => {
                "vault secrets password api key token connection string store add delete search dpapi protected"
            }
            Section::Diagnostics => {
                "logs log file diagnostic tracing panic debug support folder open copy summary redacted"
            }
            Section::Privacy => {
                "privacy feedback crash report reports voluntary telemetry install id anonymous contact send bug problem"
            }
            Section::Backup => {
                "backup restore export import ncbak encrypted archive passphrase copy safety threads bots memory settings artifacts"
            }
            Section::Chat => {
                "transcript composer prompt message diff review layout format save editor"
            }
            Section::Voice => {
                "voice dictation speech microphone mic stt transcription asr tinyasr language models download"
            }
            Section::Instructions => {
                "agents.md claude.md cursorrules instructions system prompt global project skills control layer"
            }
            Section::ComputerUse => {
                "computer use cua driver desktop screen accessibility click type screenshot browser capabilities tools permissions doctor"
            }
            Section::Desktops => {
                "docker container vm virtual machine linux desktop private shared bot workplace where works image download novnc cua limits memory isolated"
            }
            Section::Providers => {
                "account sign in login model harness claude codex gemini cli default hooks"
            }
            Section::Images => {
                "image images generate edit picture art openai images openrouter gemini dalle gpt-image vault api key model limit per-turn limit per-call limit"
            }
            Section::Sandbox => {
                "sandbox sandboxes instabox cloud machine api key connect validate exec files"
            }
            Section::Mcp => {
                "tools servers connections oauth authenticate login claude codex cursor opencode"
            }
            Section::Web => {
                "web search fetch scrape read page reader duckduckgo brave serper tavily exa tinyfish firecrawl jina http markdown api key vault test"
            }
            Section::Skills => "skill instructions prompt",
            Section::Bots => "bot resident agent avatar claim project title bar",
            Section::Telegram => {
                "telegram botfather token pairing link chat bot t.me messages long polling"
            }
            Section::Proactivity => {
                "proactivity proactive follow up follow-up deadlines replies next steps ideas lead agent notices quiet hours timezone level budget credits sources chats memory email automations pending history clear"
            }
            Section::Inbox => {
                "github gitlab gitea linear jira atlassian azure devops connect token integration"
            }
            Section::Email => {
                "email mail imap smtp account inbox server password rule filter folder"
            }
            Section::Webhooks => {
                "webhook webhooks incoming url hmac secret github stripe ifttt zapier ci receiver port lan bot automation trigger"
            }
            Section::Archive => "archived restore delete hidden",
            Section::Worktrees => "git branch worktree working copy project create delete",
        }
    }
    /// SettingsRail.tsx's SECTION_ICONS.
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Section::General => "sliders",
            Section::Account => "account-user",
            Section::Connections => "internet",
            Section::Appearance => "palette",
            Section::Usage => "chart-square",
            Section::Keybindings => "keyboard",
            Section::Vault => "square-lock",
            Section::Diagnostics => "bug",
            Section::Privacy => "message-square",
            Section::Backup => "shield",
            Section::Chat => "message-square",
            Section::Voice => "microphone",
            Section::Instructions => "file-text",
            Section::ComputerUse => "cursor-magic",
            Section::Desktops => "desktop",
            Section::Providers => "bot",
            Section::Images => "image-add",
            Section::Sandbox => "cloud-upload",
            Section::Mcp => "globe",
            Section::Web => "search-01",
            Section::Skills => "sparkles",
            Section::Bots => "bot",
            Section::Telegram => "send",
            Section::Proactivity => "sparkles",
            Section::Inbox => "inbox-hi",
            Section::Email => "mail",
            Section::Webhooks => "zap",
            Section::Archive => "archive",
            Section::Worktrees => "folder-tree",
        }
    }
}

/// SETTINGS_INDEX: (id, section, label, keywords).
pub(crate) const INDEX: &[(&str, Section, &str, &str)] = &[
    (
        "account-signin",
        Section::Account,
        "Native Code account and sign-in",
        "account sign in login signin sign out signout logout log out cloud zitadel google github relay profile email identity local privacy",
    ),
    (
        "usage-budgets",
        Section::Usage,
        "Spending budgets",
        "budget budgets spending limit cap usd warning pause resume monthly weekly daily global bot",
    ),
    (
        "diagnostics-logs",
        Section::Diagnostics,
        "Diagnostic logs",
        "logs log file diagnostic tracing panic debug support folder open copy summary redacted",
    ),
    (
        "voluntary-reports",
        Section::Privacy,
        "Voluntary reports",
        "privacy feedback crash report reports voluntary telemetry install id anonymous contact send bug problem",
    ),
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
        "web-search-provider",
        Section::Web,
        "Web search and page reading",
        "web search fetch scrape page reader duckduckgo brave serper tavily exa tinyfish firecrawl jina http markdown api key vault",
    ),
    (
        "bots-enabled",
        Section::Bots,
        "Show bots",
        "bot agent rail hide",
    ),
    (
        "rail-bots-pinned",
        Section::Bots,
        "Pin bots to the icon rail",
        "bot rail compact collapsed icons top divider project picker",
    ),
    (
        "bot-list",
        Section::Bots,
        "Your bots",
        "bot reset soul name projects sessions sidebar visibility hidden show",
    ),
    (
        "proactivity-enabled",
        Section::Proactivity,
        "Proactivity",
        "proactive follow-ups follow ups agents message write on their own lead member",
    ),
    (
        "proactivity-topic-deadlines",
        Section::Proactivity,
        "Proactivity topics",
        "deadlines replies next steps ideas topics notifications",
    ),
    (
        "proactivity-following",
        Section::Proactivity,
        "Following up",
        "pending history follow-ups follow ups clear filter agent open done dismiss",
    ),
    (
        "proactivity-notices-enabled",
        Section::Proactivity,
        "Proactivity notices",
        "notify me notices hours timezone level quiet normal frequent from until",
    ),
    (
        "proactivity-source-chats",
        Section::Proactivity,
        "Proactivity sources",
        "chats threads memory notes todos email automations connectors permissions",
    ),
    (
        "proactivity-agents",
        Section::Proactivity,
        "Proactivity agents",
        "lead principal member agents select bots",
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
        "inbox-agent-grants",
        Section::General,
        "Let agents answer Needs you",
        "inbox approvals permissions questions agents bots cli mcp allow answer pending",
    ),
    (
        "quick-composer",
        Section::General,
        "Quick composer",
        "spotlight global shortcut hotkey floating prompt anywhere",
    ),
    (
        "ask-screen",
        Section::General,
        "Ask the screen",
        "capture screenshot region global shortcut hotkey alt q overlay screen ask",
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
        "show-live-steps",
        Section::Chat,
        "Show steps while working",
        "tool calls commands steps expand collapse closed compact activity live",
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
        "bots activity inline steps ticker show hide",
    ),
    (
        "dictation",
        Section::Voice,
        "Dictation",
        "voice speech microphone mic dictation stt asr tinyasr enabled shortcut",
    ),
    (
        "dictation-language",
        Section::Voice,
        "Dictation language",
        "voice language auto detect english spanish pack model",
    ),
    (
        "dictation-pack",
        Section::Voice,
        "Speech pack",
        "voice model pack download delete size storage tinyasr offline",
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
        "agent-instructions",
        Section::Instructions,
        "Global instructions",
        "agent instructions global system prompt agents.md claude.md control layer",
    ),
    (
        "project-instructions",
        Section::Instructions,
        "Project instructions",
        "agents.md claude.md cursorrules project instructions dedupe preview",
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
        "bot-workplace",
        Section::Desktops,
        "Where Bots work",
        "default place automatic private shared desktop docker sandbox browser off this pc",
    ),
    (
        "bot-desktops-enabled",
        Section::Desktops,
        "Bot desktops",
        "docker linux desktop vm container toggle",
    ),
    (
        "bot-desktop-full-input",
        Section::Desktops,
        "Full input inside Bot desktops",
        "keys shortcuts scroll foreground pointer keyboard",
    ),
    (
        "bot-desktop-reset",
        Section::Desktops,
        "Clear the shared desktop between Bots",
        "handoff reset isolate shared",
    ),
    (
        "desktop-engine",
        Section::Desktops,
        "Docker",
        "docker engine status installed running",
    ),
    (
        "desktop-image",
        Section::Desktops,
        "Desktop image",
        "download build image docker cua xfce",
    ),
    (
        "desktop-list",
        Section::Desktops,
        "Desktops",
        "containers stop start open remove",
    ),
    (
        "bot-desktop-memory",
        Section::Desktops,
        "Memory for each desktop",
        "ram limit docker container",
    ),
    (
        "bot-desktop-cpus",
        Section::Desktops,
        "Processors for each desktop",
        "cpu limit docker container",
    ),
    (
        "bot-desktop-idle",
        Section::Desktops,
        "Stop when unused",
        "idle timeout auto stop docker desktop",
    ),
    (
        "bot-desktop-private",
        Section::Desktops,
        "Private desktops at once",
        "maximum private desktops",
    ),
    (
        "browser-enabled",
        Section::ComputerUse,
        "Integrated browser",
        "browser tools hub sidebar toggle per thread bot",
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
        "secrets passwords api keys tokens add delete search protect dpapi",
    ),
    (
        "backup",
        Section::Backup,
        "Encrypted backup",
        "backup restore export import ncbak encrypted archive passphrase threads bots memory settings artifacts copy safety",
    ),
    (
        "malibu",
        Section::Providers,
        "Malibu free preset",
        "malibu free daily quota browser sign in device auth connect pi harness api key models",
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
        "gitea",
        Section::Inbox,
        "Gitea",
        "token self-managed issues pull requests connect",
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
    (
        "telegram",
        Section::Telegram,
        "Telegram bots",
        "telegram botfather token pairing link chat bot t.me messages long polling bot",
    ),
    (
        "webhooks",
        Section::Webhooks,
        "Incoming webhooks",
        "webhook webhooks url hmac secret github stripe ifttt zapier ci receiver port lan bot automation wake",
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
    fn account_section_is_searchable_by_signin_and_local_first_terms() {
        for query in [
            "account", "sign in", "login", "sign out", "relay", "zitadel",
        ] {
            assert!(
                search(query, "Wayland")
                    .iter()
                    .any(|result| result.section == Section::Account),
                "{query} should reach the Account page"
            );
        }
        assert_eq!(Section::Account.id(), "account");
        assert_eq!(Section::Account.label(), "Account");
        assert!(Section::ALL.contains(&Section::Account));
        assert!(
            Section::Account
                .caption()
                .is_some_and(|caption| caption.contains("Optional"))
        );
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

    #[test]
    fn web_section_is_searchable_by_provider_and_key_terms() {
        for query in ["web search", "duckduckgo", "fetch", "api key", "firecrawl"] {
            assert!(
                search(query, "Wayland")
                    .iter()
                    .any(|result| result.section == Section::Web),
                "{query} should reach the Web page"
            );
        }
        assert_eq!(Section::Web.id(), "web");
        assert_eq!(Section::Web.label(), "Web");
        assert!(Section::ALL.contains(&Section::Web));
    }

    #[test]
    fn backup_section_is_searchable_by_backup_terms() {
        assert_eq!(Section::Backup.id(), "backup");
        assert_eq!(Section::Backup.label(), "Backup & Restore");
        assert!(Section::ALL.contains(&Section::Backup));
        for query in ["backup", "restore", "ncbak", "passphrase"] {
            assert!(
                search(query, "Wayland")
                    .iter()
                    .any(|result| result.section == Section::Backup),
                "{query} should reach the Backup & Restore page"
            );
        }
        assert!(
            search("restore", "Wayland")
                .iter()
                .any(|result| result.setting == Some("backup"))
        );
    }

    #[test]
    fn images_section_is_searchable_by_provider_key_and_limits() {
        for query in ["image", "openai images", "vault key", "per-turn limit"] {
            assert!(
                search(query, "Wayland")
                    .iter()
                    .any(|result| result.section == Section::Images),
                "{query} should reach Settings -> Images"
            );
        }
        assert_eq!(Section::Images.id(), "images");
        assert_eq!(Section::Images.label(), "Images");
        assert!(Section::ALL.contains(&Section::Images));
    }

    #[test]
    fn privacy_section_is_searchable_and_voluntary_reports_default_off() {
        for query in ["privacy", "feedback", "crash report", "telemetry"] {
            assert!(
                search(query, "Wayland")
                    .iter()
                    .any(|result| result.section == Section::Privacy),
                "{query} should reach Settings -> Privacy & feedback"
            );
        }
        assert_eq!(Section::Privacy.id(), "privacy");
        assert_eq!(Section::Privacy.label(), "Privacy & feedback");
        assert!(Section::ALL.contains(&Section::Privacy));
        assert!(
            search("voluntary reports", "Wayland")
                .iter()
                .any(|result| result.setting == Some("voluntary-reports"))
        );
        let prefs = crate::settings::Preferences::default();
        assert!(!prefs.voluntary_reports, "voluntary reports default OFF");
        let saved = serde_json::to_string(&prefs).unwrap();
        assert!(saved.contains("\"voluntary_reports\":false"));
        let restored: crate::settings::Preferences = serde_json::from_str(&saved).unwrap();
        assert!(!restored.voluntary_reports);
        // Settings saved before the toggle existed load it off.
        let legacy: crate::settings::Preferences = serde_json::from_str("{}").unwrap();
        assert!(!legacy.voluntary_reports);
        let enabled: crate::settings::Preferences =
            serde_json::from_str(r#"{"voluntary_reports":true}"#).unwrap();
        assert!(enabled.voluntary_reports);
    }

    #[test]
    fn diagnostics_section_is_searchable_by_logs_and_support() {
        for query in ["logs", "diagnostic", "support"] {
            assert!(
                search(query, "Wayland")
                    .iter()
                    .any(|result| result.section == Section::Diagnostics),
                "{query} should reach Settings -> Diagnostics"
            );
        }
        assert_eq!(Section::Diagnostics.id(), "diagnostics");
        assert_eq!(Section::Diagnostics.label(), "Diagnostics");
        assert!(Section::ALL.contains(&Section::Diagnostics));
    }
}
