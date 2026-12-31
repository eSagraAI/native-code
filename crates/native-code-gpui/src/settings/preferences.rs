//! App-wide preferences the Settings pages edit. Defaults are the React
//! app's (`settings.ts`, `appearance.ts`, `displayPrefs.ts`, `sounds.ts`).
use native_code_core::provider::Kind;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    // General
    pub sounds: bool,
    pub notifications: bool,
    pub project_notifications: serde_json::Value,
    pub notification_projects: serde_json::Value,
    pub file_tabs: String,
    pub file_word_wrap: bool,
    pub file_view_mode: String,
    pub tab_animations: bool,
    #[serde(alias = "notes")]
    pub todos: bool,
    pub quick_composer: bool,
    /// System-wide Ask the screen capture shortcut (Windows; default Alt+Q).
    pub ask_screen: bool,
    /// Let agents, Bots, MCP clients and the CLI answer and approve items in
    /// "Needs you". Off, only the user grants; they can still deny or dismiss.
    pub inbox_agent_grants: bool,
    /// Global search floats as a command panel instead of opening a page.
    pub search_panel: bool,
    pub working_agents: bool,
    // Capabilities (global defaults; threads and Bots can override)
    /// Integrated browser tools and Browser panel availability by default.
    pub browser_enabled: bool,
    /// Native Windows Computer Use (Cua Driver) enabled by default.
    pub computer_use_enabled: bool,
    /// Cloud sandbox providers exposed to agents by default.
    pub sandbox_enabled: bool,
    /// Docker desktops Bots work on, apart from the user's screen. On is safe:
    /// nothing starts until their image was downloaded from Settings.
    pub bot_desktops_enabled: bool,
    /// Where Bots without a choice of their own work: a [`Workplace`] id.
    ///
    /// [`Workplace`]: native_code_core::desktops::Workplace
    pub bot_workplace: String,
    /// Keys, scrolling and raw pointer input inside Bot desktops.
    pub bot_desktop_full_input: bool,
    pub bot_desktop_cpus: u32,
    pub bot_desktop_memory_mb: u32,
    /// 0 keeps them running until the app closes.
    pub bot_desktop_idle_minutes: u32,
    pub bot_desktop_max_private: u32,
    /// Close a Bot's apps before another takes the shared screen.
    pub bot_desktop_reset: bool,
    /// Encrypted vault tools exposed to agents by default (opt-in: the vault
    /// lists secret metadata and brokers secret use).
    pub vault_enabled: bool,
    /// Email tools exposed to agents by default (opt-in: read-only tools plus
    /// draft saving; no tool ever sends mail).
    pub email_enabled: bool,
    /// Connected-app tools exposed to agents by default (opt-in: reaches the
    /// user's external apps through Composio or direct MCP).
    pub connectors_enabled: bool,
    /// Cua Driver permission mode: "standard" or "bounded".
    pub computer_permission_mode: String,
    /// Non-intrusive background-only mode: no focus steal, real pointer or
    /// foreground switching. Off unlocks explicit foreground fallback.
    pub computer_background_only: bool,
    /// Show the floating live Computer Use preview while the agent acts.
    pub computer_use_preview: bool,
    pub close_to_tray: bool,
    /// Running an action shows the terminal it runs in.
    pub action_opens_terminal: bool,
    /// Legacy: the new layout opens the terminal as a right panel tab, not a
    /// dock. Read when `terminal_placement` is unset, and kept in step with it.
    pub terminal_in_panel: bool,
    /// Where terminals open: "bottom" (the dock), "panel" (the right panel's
    /// Terminal tab) or "title" (their own title bar tabs). Empty falls back
    /// to `terminal_in_panel`.
    pub terminal_placement: String,
    // Appearance
    pub theme: String,
    pub wayland_window_decorations: bool,
    pub workspace_theme: String,
    // Retain the legacy inset-only key when reading and saving preferences.
    // Window materials now use the shared opacity and main-pane glass values.
    pub inset_glass: bool,
    pub accent_color: Option<String>,
    pub diff_palette: String,
    pub theme_hue: u32,
    pub theme_saturation: u32,
    pub theme_dark_lightness: u32,
    pub sidebar_opacity: u32,
    // Retain the saved value for compatibility; native window blur is fixed.
    pub sidebar_blur: u32,
    pub body_glass: bool,
    pub chat_background: Option<String>,
    pub chat_background_effect: String,
    pub chat_background_scope: String,
    pub chat_background_empty: u32,
    pub chat_background_session: u32,
    /// The readability veil dimmed over the chat background image, 0..100.
    pub chat_background_dim: u32,
    /// The ambient procedural backdrop behind every chat, by kind id
    /// (`native_code_core::backdrop::BackdropKind`); threads can override it.
    pub chat_backdrop: String,
    /// The backdrop's strength, 0..100.
    pub chat_backdrop_intensity: u32,
    /// The chat transcript's text scale, 90..130 in steps of 5 (percent).
    pub chat_text_scale: u32,
    pub collapsed_project_rail: String,
    pub ui_scale: u32,
    pub show_excluded_files: bool,
    // Chat
    pub transcript_layout: String,
    pub anchor_prompts: bool,
    pub paced_reveal: bool,
    /// A running phase lists its steps as they happen; off keeps routine work
    /// a one-line summary until it is opened.
    pub show_live_steps: bool,
    /// A finished reply folds its work under "worked for"; off keeps the
    /// text and tool groups inline.
    pub fold_finished_work: bool,
    /// Show a Bot's activity button and inline timeline in its chat.
    pub show_bot_activity: bool,
    pub follow_up: String,
    pub model_controls: String,
    pub autocorrect: bool,
    pub format_on_save: bool,
    pub autosave: bool,
    pub diff_view: String,
    pub composer_mascot: bool,
    /// What fills an empty session: "ink", "games" or "none".
    pub empty_session: String,
    // Providers
    pub show_remaining_usage: bool,
    pub mask_emails: bool,
    pub idle_agents: u32,
    pub claude_hooks: bool,
    /// Experimental: report Native Code instead of `sdk-cli` as Claude's entrypoint.
    pub claude_entrypoint: bool,
    pub binary_paths: HashMap<String, String>,
    pub disabled_skill_paths: Vec<String>,
    pub skill_source_paths: Vec<String>,
    /// Native Code global agent instructions injected into every harness
    /// (Settings -> Agent instructions).
    pub agent_instructions: String,
    /// Inject project AGENTS.md / CLAUDE.md / .cursorrules (deduplicated per
    /// harness) through Native Code's control layer.
    pub project_instructions: bool,
    pub default_provider: Option<String>,
    pub default_models: HashMap<String, String>,
    pub hidden_providers: Vec<String>,
    pub project_providers: HashMap<String, ProviderDefaults>,
    pub favorite_models: Vec<ModelChoice>,
    pub recent_models: Vec<ModelChoice>,
    pub model_picker_tab: Option<String>,
    /// On-device dictation (TinyASR) enabled: shows the microphone button in
    /// the composer and listens for the dictation shortcut.
    pub dictation: bool,
    /// Dictation language: `"auto"` (tinylid) or a base language code of the
    /// active speech pack.
    pub dictation_language: String,
    /// Active speech pack id (`en-es-it-pt`); also what the composer
    /// downloads when dictation starts without models.
    pub dictation_pack: String,
    /// The last access mode picked in a composer; new chats start with it.
    pub default_access: Option<String>,
    /// Last New thread selector choice: project path, `"~"` for Sin proyecto.
    pub new_thread_project: Option<String>,
    /// Last New thread mode: `"thread"` or `"bot"`.
    pub new_thread_mode: Option<String>,
    /// Last Bot chosen in the New thread selector.
    pub new_thread_bot: Option<String>,
    /// Last explicit effort choice for each provider, shared across projects.
    pub provider_efforts: HashMap<String, String>,
    /// The model for session titles, branch names, commit messages and pull
    /// requests; `None` lets each use its own harness's quick model.
    pub background_model: Option<ModelChoice>,
    // Bots
    #[serde(alias = "monos")]
    pub bots: bool,
    #[serde(alias = "rail_monos_pinned")]
    pub rail_bots_pinned: bool,
    #[serde(alias = "mono_menu_bar_icon")]
    pub bot_menu_bar_icon: bool,
    // Dock
    /// The floating dock beside every app, with Bots and working threads.
    pub top_dock: bool,
    /// The dock tucks away behind a thin strip when idle and comes back when
    /// the pointer touches it; off keeps it on screen.
    pub top_dock_autohide: bool,
    /// The Bots kept in the dock, in order; `None` keeps every one.
    pub dock_bots: Option<Vec<String>>,
    /// How far down the side of the screen the dock is, from 0 to 1.
    pub dock_offset: f32,
    /// A tray balloon when a turn finishes while the window is in the tray.
    pub tray_finish_notifications: bool,
    /// Voluntary reports (feedback and, after a crash, an optional report).
    /// Off by default: while off no crash marker is written and nothing is
    /// ever sent without the user pressing Send.
    pub voluntary_reports: bool,
    // Archive
    pub show_archived: bool,
    // Keybindings: a changed shortcut, or `None` for a disabled one.
    pub keybindings: HashMap<String, Option<String>>,
}

pub(crate) const UI_SCALE_PERCENTS: [u32; 16] = [
    50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150, 160, 170, 180, 190, 200,
];

/// The chat text scale steps, 90..130 in steps of 5 (percent).
pub(crate) const CHAT_TEXT_SCALE_PERCENTS: [u32; 9] = [90, 95, 100, 105, 110, 115, 120, 125, 130];

impl Preferences {
    pub(crate) fn desktop_config(&self) -> native_code_core::desktops::DesktopConfig {
        use native_code_core::desktops::{DesktopConfig, Workplace};
        DesktopConfig {
            default_place: Workplace::from_id(&self.bot_workplace)
                .unwrap_or_default()
                .as_default(),
            cpus: self.bot_desktop_cpus as f32,
            memory_mb: self.bot_desktop_memory_mb,
            idle_minutes: self.bot_desktop_idle_minutes,
            max_private: self.bot_desktop_max_private,
            reset_between_bots: self.bot_desktop_reset,
            full_input: self.bot_desktop_full_input,
            preview: self.computer_use_preview,
        }
    }
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            sounds: true,
            notifications: false,
            project_notifications: serde_json::json!({}),
            notification_projects: serde_json::json!([]),
            file_tabs: "pane".into(),
            file_word_wrap: true,
            file_view_mode: "preview".into(),
            tab_animations: false,
            todos: true,
            quick_composer: true,
            ask_screen: true,
            inbox_agent_grants: false,
            search_panel: false,
            working_agents: true,
            browser_enabled: true,
            computer_use_enabled: false,
            sandbox_enabled: true,
            bot_desktops_enabled: true,
            bot_workplace: "automatic".into(),
            bot_desktop_full_input: false,
            bot_desktop_cpus: 2,
            bot_desktop_memory_mb: 3072,
            bot_desktop_idle_minutes: 15,
            bot_desktop_max_private: 3,
            bot_desktop_reset: true,
            vault_enabled: false,
            email_enabled: false,
            connectors_enabled: false,
            computer_permission_mode: "standard".into(),
            computer_background_only: true,
            computer_use_preview: true,
            close_to_tray: true,
            action_opens_terminal: true,
            terminal_in_panel: false,
            terminal_placement: String::new(),
            theme: "dark".into(),
            wayland_window_decorations: true,
            workspace_theme: "default".into(),
            inset_glass: true,
            accent_color: None,
            diff_palette: "default".into(),
            theme_hue: 0,
            theme_saturation: 0,
            theme_dark_lightness: 8,
            sidebar_opacity: 85,
            sidebar_blur: 24,
            body_glass: true,
            chat_background: None,
            chat_background_effect: "none".into(),
            chat_background_scope: "all".into(),
            chat_background_empty: 24,
            chat_background_session: 24,
            chat_background_dim: 30,
            chat_backdrop: "none".into(),
            chat_backdrop_intensity: 40,
            chat_text_scale: 100,
            collapsed_project_rail: "compact".into(),
            ui_scale: 100,
            show_excluded_files: false,
            transcript_layout: "chat".into(),
            anchor_prompts: true,
            paced_reveal: true,
            show_live_steps: false,
            fold_finished_work: true,
            show_bot_activity: true,
            follow_up: "steer".into(),
            model_controls: "menu".into(),
            autocorrect: false,
            format_on_save: true,
            autosave: false,
            diff_view: "editor".into(),
            composer_mascot: true,
            empty_session: "ink".into(),
            show_remaining_usage: false,
            mask_emails: true,
            idle_agents: 3,
            claude_hooks: true,
            claude_entrypoint: false,
            binary_paths: HashMap::new(),
            disabled_skill_paths: Vec::new(),
            skill_source_paths: Vec::new(),
            agent_instructions: String::new(),
            project_instructions: true,
            default_provider: None,
            default_models: HashMap::new(),
            hidden_providers: Vec::new(),
            project_providers: HashMap::new(),
            favorite_models: Vec::new(),
            recent_models: Vec::new(),
            model_picker_tab: None,
            dictation: true,
            dictation_language: "auto".into(),
            dictation_pack: native_code_core::stt::DEFAULT_PACK.into(),
            default_access: None,
            new_thread_project: None,
            new_thread_mode: None,
            new_thread_bot: None,
            provider_efforts: HashMap::new(),
            background_model: None,
            bots: true,
            rail_bots_pinned: false,
            bot_menu_bar_icon: true,
            top_dock: true,
            top_dock_autohide: true,
            dock_bots: None,
            dock_offset: 0.5,
            tray_finish_notifications: true,
            voluntary_reports: false,
            show_archived: false,
            keybindings: HashMap::new(),
        }
    }
}

impl Preferences {
    /// "bottom", "panel" or "title".
    pub(crate) fn terminal_placement(&self) -> &str {
        match self.terminal_placement.as_str() {
            placement @ ("bottom" | "panel" | "title") => placement,
            _ if self.terminal_in_panel => "panel",
            _ => "bottom",
        }
    }

    pub(crate) fn set_terminal_placement(&mut self, placement: &str) {
        self.terminal_placement = placement.to_owned();
        self.terminal_in_panel = placement == "panel";
    }

    pub(crate) fn apply_workspace_theme(&mut self, id: String) {
        let color: gpui::Hsla = gpui::rgb(super::palette(&id, false).surface).into();
        self.theme_hue = (color.h * 360.).round() as u32;
        self.theme_saturation = (color.s * 100.).round() as u32;
        self.theme_dark_lightness = ((color.l * 100.).round() as u32).min(30);
        self.workspace_theme = id;
    }

    /// The default theme used to tint its shell cool graphite (hue 220,
    /// saturation 18). It is strictly monochrome now: reset the tint only
    /// when the saved values are exactly the untouched legacy defaults —
    /// an explicit slider or palette choice keeps its colors.
    pub(crate) fn migrate_legacy_default_tint(&mut self) {
        let legacy: gpui::Hsla = gpui::rgb(0x111318).into();
        let derived = (
            (legacy.h * 360.).round() as u32,
            (legacy.s * 100.).round() as u32,
            ((legacy.l * 100.).round() as u32).min(30),
        );
        let current = (
            self.theme_hue,
            self.theme_saturation,
            self.theme_dark_lightness,
        );
        if self.workspace_theme == "default"
            && self.accent_color.is_none()
            && (current == (220, 18, 8) || current == derived)
        {
            self.theme_hue = 0;
            self.theme_saturation = 0;
        }
    }

    /// The color settings a project copies when it gets its own theme.
    pub(crate) fn project_theme(&self) -> native_code_core::project_appearance::ProjectTheme {
        native_code_core::project_appearance::ProjectTheme {
            workspace_theme: self.workspace_theme.clone(),
            accent_color: self.accent_color.clone(),
            hue: self.theme_hue,
            saturation: self.theme_saturation,
            dark_lightness: self.theme_dark_lightness,
        }
    }

    /// A chat text scale clamped into 90..130 and rounded to its step of 5,
    /// so a saved or imported value always lands on a selectable step.
    pub(crate) fn normalize_chat_text_scale(value: u32) -> u32 {
        let clamped = value.clamp(
            native_code_core::theme_file::TEXT_SCALE_MIN,
            native_code_core::theme_file::TEXT_SCALE_MAX,
        );
        let step = native_code_core::theme_file::TEXT_SCALE_STEP;
        (((clamped + step / 2) / step) * step).clamp(
            native_code_core::theme_file::TEXT_SCALE_MIN,
            native_code_core::theme_file::TEXT_SCALE_MAX,
        )
    }

    /// The transcript's text scale as a multiplier: 1.0 at 100%.
    pub(crate) fn chat_text_scale_factor(&self) -> f32 {
        Self::normalize_chat_text_scale(self.chat_text_scale) as f32 / 100.
    }

    /// The global ambient backdrop kind; an unknown saved id paints none.
    pub(crate) fn chat_backdrop_kind(&self) -> native_code_core::backdrop::BackdropKind {
        native_code_core::backdrop::BackdropKind::from_id(&self.chat_backdrop).unwrap_or_default()
    }

    pub(crate) fn wayland_decorations(&self, compositor: &str) -> Option<gpui::WindowDecorations> {
        (compositor == "Wayland").then_some(if self.wayland_window_decorations {
            gpui::WindowDecorations::Server
        } else {
            gpui::WindowDecorations::Client
        })
    }

    /// SettingsView's Restore defaults: the Appearance page only.
    pub(crate) fn restore_appearance(&mut self) {
        let d = Self::default();
        self.theme = d.theme;
        self.wayland_window_decorations = d.wayland_window_decorations;
        self.accent_color = d.accent_color;
        self.workspace_theme = d.workspace_theme;
        self.sidebar_opacity = d.sidebar_opacity;
        self.sidebar_blur = d.sidebar_blur;
        self.theme_hue = d.theme_hue;
        self.theme_saturation = d.theme_saturation;
        self.theme_dark_lightness = d.theme_dark_lightness;
        self.body_glass = d.body_glass;
        self.inset_glass = d.inset_glass;
        self.show_excluded_files = d.show_excluded_files;
        self.chat_background_empty = d.chat_background_empty;
        self.chat_background_session = d.chat_background_session;
        self.chat_background_scope = d.chat_background_scope;
        self.chat_background_dim = d.chat_background_dim;
        self.chat_backdrop = d.chat_backdrop;
        self.chat_backdrop_intensity = d.chat_backdrop_intensity;
        self.chat_text_scale = d.chat_text_scale;
        self.diff_palette = d.diff_palette;
        self.chat_background_effect = d.chat_background_effect;
        self.chat_background = d.chat_background;
        self.ui_scale = d.ui_scale;
        self.collapsed_project_rail = d.collapsed_project_rail;
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ProviderDefaults {
    pub provider: Option<String>,
    pub models: HashMap<String, String>,
    pub hidden: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ModelChoice {
    pub provider: String,
    pub model: Option<String>,
}

impl gpui::Global for Preferences {}
impl Preferences {
    /// The background model picked in Settings, if any.
    pub(crate) fn background_text_model(&self) -> Option<(Kind, Option<String>)> {
        let choice = self.background_model.as_ref()?;
        Some((Kind::parse(&choice.provider)?, choice.model.clone()))
    }
    pub(crate) fn hidden_for(&self, project: &str) -> Vec<String> {
        let mut hidden = self.hidden_providers.clone();
        if let Some(settings) = self.project_providers.get(project) {
            hidden.extend(settings.hidden.clone());
        }
        hidden.sort();
        hidden.dedup();
        hidden
    }
}

#[cfg(test)]
mod decoration_tests {
    use super::Preferences;

    #[test]
    fn decoration_requests_are_scoped_to_the_wayland_backend() {
        for enabled in [true, false] {
            let prefs = Preferences {
                wayland_window_decorations: enabled,
                ..Default::default()
            };
            for compositor in ["X11", "Headless", ""] {
                assert_eq!(prefs.wayland_decorations(compositor), None);
            }
            assert_eq!(
                prefs.wayland_decorations("Wayland"),
                Some(if enabled {
                    gpui::WindowDecorations::Server
                } else {
                    gpui::WindowDecorations::Client
                })
            );
        }
    }

    #[test]
    fn decorations_default_persist_and_restore() {
        let mut prefs: Preferences = serde_json::from_str("{}").unwrap();
        assert!(prefs.wayland_window_decorations);
        prefs.wayland_window_decorations = false;
        let saved = serde_json::to_string(&prefs).unwrap();
        let mut restored: Preferences = serde_json::from_str(&saved).unwrap();
        assert!(!restored.wayland_window_decorations);
        restored.restore_appearance();
        assert!(restored.wayland_window_decorations);
    }
}

#[cfg(test)]
mod chat_delight_tests {
    use super::*;

    #[test]
    fn the_chat_text_scale_clamps_and_lands_on_its_steps() {
        for (input, expected) in [
            (0, 90),
            (85, 90),
            (90, 90),
            (93, 95),
            (97, 95),
            (98, 100),
            (100, 100),
            (112, 110),
            (113, 115),
            (130, 130),
            (135, 130),
            (200, 130),
        ] {
            assert_eq!(
                Preferences::normalize_chat_text_scale(input),
                expected,
                "scale {input}"
            );
        }
        for step in CHAT_TEXT_SCALE_PERCENTS {
            assert_eq!(Preferences::normalize_chat_text_scale(step), step);
        }
    }

    #[test]
    fn the_scale_factor_and_backdrop_kind_read_safely() {
        let mut prefs = Preferences::default();
        assert_eq!(prefs.chat_text_scale_factor(), 1.);
        prefs.chat_text_scale = 130;
        assert_eq!(prefs.chat_text_scale_factor(), 1.3);
        prefs.chat_text_scale = 90;
        assert!((prefs.chat_text_scale_factor() - 0.9).abs() < 1e-6);
        // A corrupt saved value still lands on a valid step.
        prefs.chat_text_scale = 777;
        assert_eq!(prefs.chat_text_scale_factor(), 1.3);
        assert_eq!(
            prefs.chat_backdrop_kind(),
            native_code_core::backdrop::BackdropKind::None
        );
        prefs.chat_backdrop = "starfield".into();
        assert_eq!(
            prefs.chat_backdrop_kind(),
            native_code_core::backdrop::BackdropKind::Starfield
        );
        prefs.chat_backdrop = "aurora".into();
        assert_eq!(
            prefs.chat_backdrop_kind(),
            native_code_core::backdrop::BackdropKind::None
        );
    }

    #[test]
    fn the_new_fields_persist_and_restore_with_appearance() {
        let mut prefs: Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(prefs.chat_text_scale, 100);
        assert_eq!(prefs.chat_backdrop, "none");
        assert_eq!(prefs.chat_backdrop_intensity, 40);
        assert_eq!(prefs.chat_background_dim, 30);
        prefs.chat_text_scale = 115;
        prefs.chat_backdrop = "mesh".into();
        prefs.chat_backdrop_intensity = 70;
        prefs.chat_background_dim = 55;
        let saved = serde_json::to_string(&prefs).unwrap();
        let mut restored: Preferences = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.chat_text_scale, 115);
        assert_eq!(restored.chat_backdrop, "mesh");
        assert_eq!(restored.chat_backdrop_intensity, 70);
        assert_eq!(restored.chat_background_dim, 55);
        restored.restore_appearance();
        assert_eq!(restored.chat_text_scale, 100);
        assert_eq!(restored.chat_backdrop, "none");
        assert_eq!(restored.chat_backdrop_intensity, 40);
        assert_eq!(restored.chat_background_dim, 30);
    }

    #[test]
    fn bot_activity_defaults_on_and_persists_when_toggled() {
        let fresh: Preferences = serde_json::from_str("{}").unwrap();
        assert!(
            fresh.show_bot_activity,
            "default keeps Bot activity visible"
        );
        assert!(Preferences::default().show_bot_activity);
        let prefs = Preferences {
            show_bot_activity: false,
            ..Default::default()
        };
        let saved = serde_json::to_string(&prefs).unwrap();
        assert!(saved.contains("\"show_bot_activity\":false"));
        let restored: Preferences = serde_json::from_str(&saved).unwrap();
        assert!(!restored.show_bot_activity);
        let back: Preferences = serde_json::from_str("{\"show_bot_activity\":true}").unwrap();
        assert!(back.show_bot_activity);
    }
}

#[cfg(test)]
mod desktop_tests {
    use super::Preferences;
    use native_code_core::desktops::Workplace;

    #[test]
    fn settings_saved_before_bot_desktops_get_the_safe_defaults() {
        let prefs: Preferences = serde_json::from_str("{}").unwrap();
        assert!(prefs.bot_desktops_enabled);
        let config = prefs.desktop_config();
        assert_eq!(config.default_place, Workplace::Automatic);
        assert!(!config.full_input, "background input unless asked");
        assert!(config.reset_between_bots);
        assert_eq!((config.memory_mb, config.idle_minutes), (3072, 15));
        assert_eq!(config.max_private, 3);
    }

    #[test]
    fn this_pc_is_never_a_default_for_every_bot() {
        let prefs = Preferences {
            bot_workplace: "host".into(),
            ..Default::default()
        };
        assert_eq!(prefs.desktop_config().default_place, Workplace::Automatic);
    }
}
