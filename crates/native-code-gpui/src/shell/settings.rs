//! The settings surface replaces the rail body and the workspace, preserving
//! open conversations. Its breadcrumb/actions occupy the inset title bar.
use super::*;
use crate::settings::{
    ArchivedSession, BotSetting, Section, SettingsContext, SettingsEvent, SettingsView,
};
use std::path::Path;
impl Shell {
    fn settings_context(&self, cx: &App) -> SettingsContext {
        let mut archived: Vec<_> = self
            .order
            .iter()
            .map(|&id| self.session_metadata(id, cx).summary)
            .filter(|s| s.archived && s.cwd == self.workspace.project)
            .map(|s| ArchivedSession {
                id: s.id,
                title: s.title.clone(),
                provider: s.provider.clone(),
                updated_at: s.updated_at,
            })
            .collect();
        archived.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
        let mut catalogs = HashMap::new();
        let active = self
            .bots
            .as_ref()
            .filter(|_| self.bot_active(cx))
            .and_then(|m| m.read(cx).chat())
            .or_else(|| {
                self.workspace.active.and_then(|id| {
                    self.sessions
                        .get(&self.workspace.session_for_pane(id))
                        .cloned()
                })
            });
        let mut profiles: HashMap<_, _> = Kind::ALL
            .into_iter()
            .map(|kind| {
                (
                    kind,
                    crate::accounts::get(cx)
                        .map(|center| center.read(cx).selected(kind, &self.workspace.project).id)
                        .unwrap_or_else(|| native_code_core::accounts::DEFAULT.into()),
                )
            })
            .collect();
        if let Some(active) = &active {
            let v = active.read(cx);
            profiles.insert(
                Kind::from_id(&v.summary.provider),
                v.settings.account.id.clone(),
            );
        }
        for session in active.iter().chain(self.sessions.values()) {
            let session = session.read(cx);
            if profiles.get(&Kind::from_id(&session.summary.provider))
                != Some(&session.settings.account.id)
            {
                continue;
            }
            if catalogs.contains_key(&session.summary.provider) {
                continue;
            }
            let models = session.settings_models();
            if !models.is_empty() {
                catalogs.insert(session.summary.provider.clone(), models);
            }
        }
        let data_dir = self.settings_data_dir.get().cloned().or_else(|| {
            let dir = crate::runtime::read_store(&self.store)
                .lock()
                .ok()?
                .data_dir()?
                .to_path_buf();
            Some(self.settings_data_dir.get_or_init(|| dir).clone())
        });
        let bots: Vec<BotSetting> = self
            .bots
            .as_ref()
            .map(|m| {
                m.read(cx)
                    .roster
                    .bots
                    .iter()
                    .map(|bot| BotSetting {
                        id: bot.id.clone(),
                        name: bot.label(),
                        mascot: bot.mascot.clone(),
                        color: bot.color,
                        projects: bot.projects.iter().map(|p| self.project_label(p)).collect(),
                        show: bot.show_started_sessions_in_sidebar,
                        folders: bot.use_sidebar_folders,
                        archived: bot.archived,
                        heartbeat_minutes: bot.heartbeat_minutes,
                        max_active_sessions: bot.max_active_sessions,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let (proactivity, proactivity_board) = self
            .bots
            .as_ref()
            .map(|manager| {
                let bots = manager.read(cx);
                (
                    bots.proactivity_settings().clone(),
                    bots.proactivity_board().clone(),
                )
            })
            .unwrap_or_default();
        SettingsContext {
            proactivity,
            proactivity_board,
            remote: Some(self.remote.clone()),
            data_dir,
            store: Some(self.store.clone()),
            webhooks: self
                .webhook_service
                .clone()
                .or_else(native_code_core::webhooks::global),
            vault: native_code_core::vault::global(),
            cloud: Some(self.cloud.clone()),
            telegram: self.telegram_service(),
            mobile: self.mobile.status.clone(),
            mobile_invite: self.mobile.invite.clone(),
            quick_error: self.quick.error.clone(),
            ask_screen_error: self.ask.error.clone(),
            inbox_connections: self
                .inbox
                .as_ref()
                .map(|inbox| inbox.read(cx).connection_statuses())
                .unwrap_or_default(),
            sessions: self
                .order
                .iter()
                .map(|&id| {
                    (
                        id,
                        self.session_working_copy(id, cx).to_owned(),
                        self.session_metadata(id, cx).busy,
                    )
                })
                .collect(),
            bots,
            catalogs,
            classic: self.workspace.classic_layout,
            new_layout_boxy: self.workspace.new_layout_boxy,
            cwd: self.workspace.project.clone(),
            project_label: self.project_label(&self.workspace.project),
            archived,
            archived_projects: self
                .workspace
                .archived_projects
                .iter()
                .map(|path| (path.clone(), self.project_label(path)))
                .collect(),
            projects: self
                .workspace
                .projects
                .iter()
                .map(|path| (path.clone(), self.project_label(path)))
                .collect(),
        }
    }
    #[cfg(test)]
    pub(crate) fn settings_view(&self) -> Option<Entity<SettingsView>> {
        self.settings.clone()
    }

    pub(crate) fn open_settings(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_app_search(cx);
        self.close_preview(cx);
        self.menu = None;
        if self.settings.is_some() {
            self.select_settings(section, cx);
            return;
        }
        self.settings_restore = window.focused(cx);
        self.navigation_revision += 1;
        self.refresh_mobile_status(cx);
        let context = self.settings_context(cx);
        let prefs = self.workspace.preferences.clone();
        let view = cx.new(|cx| SettingsView::new(section, prefs, context, cx));
        self.settings_events = Some(cx.subscribe_in(
            &view,
            window,
            |this, _, event: &SettingsEvent, window, cx| match event {
                SettingsEvent::Section(section) => this.select_settings(*section, cx),
                SettingsEvent::WebhooksChanged => this.sync_webhook_server(false, cx),
                SettingsEvent::TelegramChanged => this.sync_telegram_runtime(true, cx),
                SettingsEvent::BudgetsChanged => this.budgets_changed(cx),
                SettingsEvent::OpenMarketplace => this.open_marketplace(window, cx),
                SettingsEvent::ManageInboxProvider(provider) => {
                    this.open_inbox(window, cx);
                    if let Some(inbox) = &this.inbox {
                        inbox.update(cx, |inbox, cx| inbox.open_connection(provider.clone(), cx));
                    }
                }
                SettingsEvent::WhatsNew => {
                    this.open_whats_new(crate::notifications::updater::version().into(), cx)
                }
                SettingsEvent::SendFeedback => this.open_feedback_dialog(cx),
                SettingsEvent::CheckAppUpdates => {
                    this.notification_state
                        .updater
                        .update(cx, |updater, cx| updater.check(true, cx));
                }
                SettingsEvent::CheckHarnessUpdates => {
                    let hidden = this.workspace.preferences.hidden_providers.clone();
                    this.notification_state
                        .harness
                        .update(cx, |notice, cx| notice.check_now(hidden, cx));
                }
                SettingsEvent::RuntimeInstalled(kind) => {
                    native_code_core::catalog::invalidate_all(*kind);
                    this.sync_settings(cx);
                    cx.notify();
                }
                SettingsEvent::Changed(prefs) => {
                    #[cfg(target_os = "linux")]
                    if this.workspace.preferences.wayland_window_decorations
                        != prefs.wayland_window_decorations
                        && let Some(decorations) = prefs.wayland_decorations(cx.compositor_name())
                    {
                        window.request_decorations(decorations);
                    }
                    this.workspace.preferences = *prefs.clone();
                    this.apply_preferences(cx);
                    this.persist(cx);
                    this.invalidate_chrome(cx);
                    cx.notify();
                }
                SettingsEvent::NewLayout(on) => {
                    if this.workspace.classic_layout == *on {
                        this.toggle_layout(cx);
                    }
                    this.sync_settings(cx);
                }
                SettingsEvent::NewLayoutBoxy(boxy) => {
                    this.workspace.new_layout_boxy = *boxy;
                    this.layout_changed(cx);
                    this.sync_settings(cx);
                }
                SettingsEvent::OpenSession(id) => {
                    this.close_settings(window, cx);
                    this.open(*id, window, cx);
                }
                SettingsEvent::Archive(id, archived) => {
                    if this.session_summaries.contains_key(id)
                        && this.session_metadata(*id, cx).summary.archived != *archived
                    {
                        this.toggle_archive(*id, cx);
                    }
                }
                SettingsEvent::Delete(id) => this.delete_from_settings(*id, window, cx),
                SettingsEvent::UnarchiveProject(path) => this.unarchive_project(path, cx),
                SettingsEvent::DeleteProject(path) => {
                    this.confirm_delete_project(path.clone(), window, cx)
                }
                SettingsEvent::RemoveWorktree {
                    cwd,
                    path,
                    delete_sessions,
                } => this.remove_settings_worktree(
                    cwd.clone(),
                    path.clone(),
                    *delete_sessions,
                    window,
                    cx,
                ),
                SettingsEvent::ChooseBackground => this.choose_chat_background(cx),
                SettingsEvent::ExportTheme => this.export_theme(cx),
                SettingsEvent::ImportTheme => this.import_theme(cx),
                SettingsEvent::ResetBot(id) => {
                    if let Some(m) = this.bots.clone() {
                        let reset = m.update(cx, |m, cx| m.reset_defaults(id, cx));
                        cx.spawn(async move |this, cx| {
                            let result = reset.await;
                            let _ = this.update(cx, |this, cx| {
                                if let Some(settings) = &this.settings {
                                    settings.update(cx, |s, cx| s.management_finished(result, cx));
                                }
                                this.sync_settings(cx);
                            });
                        })
                        .detach();
                    }
                }
                SettingsEvent::Proactivity(settings) => {
                    if let Some(m) = this.bots.clone() {
                        let next = *settings.clone();
                        m.update(cx, |m, cx| m.set_proactivity(next, cx));
                    }
                    this.sync_settings(cx);
                }
                SettingsEvent::ProactivityAction(action) => {
                    if let Some(m) = this.bots.clone() {
                        let action = action.clone();
                        m.update(cx, |m, cx| m.proactivity_action(action, cx));
                    }
                    this.sync_settings(cx);
                }
                SettingsEvent::ProactivityOpen(id) => {
                    let proposal = this.bots.as_ref().and_then(|m| {
                        let board = m.read(cx).proactivity_board().clone();
                        board
                            .pending
                            .iter()
                            .chain(board.history.iter())
                            .find(|item| &item.id == id)
                            .cloned()
                    });
                    let Some(proposal) = proposal else {
                        return;
                    };
                    this.close_settings(window, cx);
                    if let Some(session) = proposal
                        .session
                        .filter(|session| this.session_summaries.contains_key(session))
                    {
                        this.open(session, window, cx);
                    } else if let Some(m) = this.bots.clone() {
                        m.update(cx, |m, cx| {
                            m.open_followup(&proposal.id, window, cx);
                        });
                    }
                }
                SettingsEvent::BotSidebar(id, show, folders) => {
                    if let Some(m) = this.bots.clone() {
                        m.update(cx, |m, cx| m.sidebar_preferences(id, *show, *folders, cx));
                    }
                    this.sync_settings(cx);
                }
                SettingsEvent::BotArchive(id, archived) => {
                    // Archiving reads the shell to stop what the Bot launched.
                    if let Some(m) = this.bots.clone() {
                        let (shell, id, archived) = (cx.entity(), id.clone(), *archived);
                        cx.defer(move |cx| {
                            m.update(cx, |m, cx| m.archive_bot(&id, archived, cx));
                            shell.update(cx, |shell, cx| shell.sync_settings(cx));
                        });
                    }
                }
                SettingsEvent::RetryAskScreen => this.retry_ask_screen_hotkey(cx),
                SettingsEvent::ExportBotTemplate(id) => {
                    if let Some(m) = this.bots.clone() {
                        m.update(cx, |m, cx| m.export_template_dialog(Some(id.clone()), cx));
                    }
                }
                SettingsEvent::ExportTeamTemplate => {
                    if let Some(m) = this.bots.clone() {
                        m.update(cx, |m, cx| m.export_template_dialog(None, cx));
                    }
                }
                SettingsEvent::ImportBotTemplate => {
                    if let Some(m) = this.bots.clone() {
                        m.update(cx, |m, cx| m.choose_template_import(cx));
                    }
                }
                SettingsEvent::DescribeBot => {
                    this.close_settings(window, cx);
                    if let Some(m) = this.bots.clone() {
                        m.update(cx, |m, cx| {
                            m.open_creator(crate::bots::CreatorTab::Describe, window, cx)
                        });
                    }
                }
                SettingsEvent::TeamPacks => {
                    this.close_settings(window, cx);
                    if let Some(m) = this.bots.clone() {
                        m.update(cx, |m, cx| {
                            m.open_creator(crate::bots::CreatorTab::Packs, window, cx)
                        });
                    }
                }
                SettingsEvent::MobileRefresh => this.refresh_mobile_status(cx),
                SettingsEvent::MobileConfigure {
                    enabled,
                    open_router,
                    remote_address,
                } => this.mobile_configure(*enabled, *open_router, remote_address.clone(), cx),
                SettingsEvent::MobilePair => this.pair_mobile(cx),
                SettingsEvent::MobileCancelInvite => this.mobile_cancel_invite(cx),
                SettingsEvent::MobileRevoke(id) => this.mobile_revoke(id, cx),
                SettingsEvent::RestartApp => this.restart_for_backup(cx),
            },
        ));
        // This dialog is painted at the window root, like React's portal.
        // Redraw it for countdown/copy/close changes even when only the
        // Settings entity was notified, without rebuilding the shell for
        // ordinary settings edits.
        let mut overlay_was_open = false;
        // The search lives in the cached rail, so redraw it as the query moves.
        let mut search_was = view.read(cx).search_state();
        self.settings_overlay_watch = Some(cx.observe(&view, move |this, view, cx| {
            let open = view.read(cx).mobile_overlay_open();
            if open || overlay_was_open {
                cx.notify();
            }
            overlay_was_open = open;
            let search = view.read(cx).search_state();
            if search != search_was {
                search_was = search;
                this.invalidate_chrome(cx);
                cx.notify();
            }
        }));
        self.settings = Some(view.clone());
        // Settings has its own complete rail, even when the project rail was hidden.
        self.settings_nav_visible = true;
        self.sidebar_slide = None;
        self.sidebar_fraction = 1.;
        window.focus(&view.focus_handle(cx), cx);
        this_update(self, cx);
    }
    /// Restarts the app after a staged backup restore. The next launch
    /// applies `.backup-pending/` before opening the store.
    fn restart_for_backup(&mut self, cx: &mut Context<Self>) {
        let shutdown = cx
            .background_executor()
            .spawn(async { native_code_core::process::shutdown_all() });
        cx.spawn(async move |_, cx| {
            shutdown.await;
            cx.update(crate::restart_app);
        })
        .detach();
    }
    pub(super) fn select_settings(&mut self, section: Section, cx: &mut Context<Self>) {
        if let Some(view) = &self.settings {
            view.update(cx, |v, cx| v.select_section(section, cx));
        }
        this_update(self, cx);
    }
    pub(crate) fn sync_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_stale = false;
        if let Some(view) = self.settings.clone() {
            let context = self.settings_context(cx);
            let prefs = &self.workspace.preferences;
            view.update(cx, |v, cx| {
                v.set_context(context, cx);
                v.set_preferences(prefs, cx);
            });
        }
    }
    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let restore = self.settings_restore.take();
        self.settings = None;
        self.settings_events = None;
        self.settings_overlay_watch = None;
        // A code nobody can see should not stay usable.
        if self.mobile.invite.is_some() {
            self.mobile_cancel_invite(cx);
        }
        self.sidebar_slide = None;
        self.sidebar_fraction = if self.workspace.sidebar_visible {
            1.
        } else {
            0.
        };
        if let Some(restore) = restore {
            window.focus(&restore, cx);
        } else {
            self.focus_active(window, cx);
        }
        this_update(self, cx);
    }
    /// MobileSettings.tsx's pair: the desktop listens only while a phone is
    /// paired or being paired, so start listening before making the code.
    fn pair_mobile(&mut self, cx: &mut Context<Self>) {
        let Some(status) = self.mobile.status.clone() else {
            return;
        };
        if self.mobile_ready() {
            self.mobile_invite(cx);
            return;
        }
        self.mobile_configure(true, status.open_router, status.remote_address, cx);
        cx.spawn(async move |this, cx| {
            // Binding runs in the background; a failure lands in `error`.
            for _ in 0..100 {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
                let Ok(ready) = this.update(cx, |this, _| this.mobile_ready()) else {
                    return;
                };
                if ready {
                    let _ = this.update(cx, |this, cx| this.mobile_invite(cx));
                    return;
                }
            }
        })
        .detach();
    }
    pub(super) fn apply_preferences(&mut self, cx: &mut Context<Self>) {
        crate::app_log::set_crash_reports(self.workspace.preferences.voluntary_reports);
        if !self.workspace.preferences.voluntary_reports {
            let _ = native_code_core::feedback::clear_crash_marker(&self.feedback_data_dir);
        }
        self.refresh_notification_permission();
        self.configure_quick_composer(cx);
        self.configure_ask_screen(cx);
        // "Close to tray" owns the notification-area icon.
        self.init_tray(cx);
        // Switching search styles closes an open search of the other style.
        if self
            .app_search
            .as_ref()
            .is_some_and(|s| s.panel != self.workspace.preferences.search_panel)
        {
            self.leave_app_search(cx);
            self.update_chat_visibility(cx);
            self.invalidate_chrome(cx);
        }
        native_code_core::cli::initialize(&self.workspace.preferences.binary_paths);
        self.keep_visible_idle_agents(cx);
        native_code_core::provider::configure_idle_agents(
            self.workspace.preferences.idle_agents as usize,
        );
        native_code_core::accounts::set_claude_entrypoint(
            self.workspace.preferences.claude_entrypoint,
        );
        native_code_core::capabilities::set_global(
            native_code_core::capabilities::GlobalCapabilities {
                browser: self.workspace.preferences.browser_enabled,
                computer: self.workspace.preferences.computer_use_enabled,
                sandbox: self.workspace.preferences.sandbox_enabled,
                vault: self.workspace.preferences.vault_enabled,
                email: self.workspace.preferences.email_enabled,
                connectors: self.workspace.preferences.connectors_enabled,
                desktop: self.workspace.preferences.bot_desktops_enabled,
            },
        );
        if let Some(desktops) = native_code_core::desktops::global() {
            desktops.configure(self.workspace.preferences.desktop_config());
        }
        native_code_core::control::set_global_prefs(native_code_core::control::ControlPrefs {
            global_instructions: self.workspace.preferences.agent_instructions.clone(),
            project_instructions: self.workspace.preferences.project_instructions,
            disabled_skill_paths: self.workspace.preferences.disabled_skill_paths.clone(),
        });
        native_code_core::computer::configure_global(native_code_core::computer::ComputerConfig {
            enabled: self.workspace.preferences.computer_use_enabled,
            permission_mode: self.workspace.preferences.computer_permission_mode.clone(),
            background_only: self.workspace.preferences.computer_background_only,
            preview: self.workspace.preferences.computer_use_preview,
        });
        if !self.workspace.preferences.computer_use_preview && self.pip_computer_open {
            self.close_computer_pip(cx, false);
        }
        if let Some(bots) = &self.bots {
            let prefs = self.workspace.preferences.clone();
            bots.update(cx, |m, cx| m.set_preferences(prefs, cx));
        }
        crate::settings::apply_keybindings(&self.workspace.preferences, cx);
        // After the keymap, so the menu shows rebound shortcuts.
        crate::app_menu::install(&self.workspace.preferences, cx);
        cx.set_global(self.workspace.preferences.clone());
        self.sync_right_panel(cx);
        if let Some(center) = crate::accounts::get(cx) {
            center.update(cx, |center, cx| {
                let changed = center.mask_emails != self.workspace.preferences.mask_emails
                    || center.show_remaining != self.workspace.preferences.show_remaining_usage;
                center.mask_emails = self.workspace.preferences.mask_emails;
                center.show_remaining = self.workspace.preferences.show_remaining_usage;
                if changed {
                    cx.notify();
                }
            });
        }
        for session in self.sessions.values() {
            session.read(cx).transcript.clone().update(cx, |view, cx| {
                view.apply_preferences(&self.workspace.preferences, cx)
            });
        }
        self.usage_footer.update(cx, |footer, cx| {
            footer.set_remaining(self.workspace.preferences.show_remaining_usage, cx)
        });
        self.sync_dock_deferred(cx);
    }
    /// Appearance's Export: write the current theme as a versioned JSON file
    /// through the native save dialog.
    fn export_theme(&mut self, cx: &mut Context<Self>) {
        let file =
            crate::settings::theme_file::theme_file_from_preferences(&self.workspace.preferences);
        let Ok(json) = serde_json::to_string_pretty(&file) else {
            return;
        };
        let prompt = cx.prompt_for_new_path(&crate::data_dir(), Some("native-code-theme.json"));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = prompt.await {
                let work = cx
                    .background_executor()
                    .spawn(async move { std::fs::write(&path, json) });
                let result = work.await;
                let _ = this.update_in(cx, |_, window, cx| {
                    if let Err(error) = result {
                        let prompt = window.prompt(
                            gpui::PromptLevel::Critical,
                            "Cannot export this theme",
                            Some(&error.to_string()),
                            &["OK"],
                            cx,
                        );
                        cx.spawn(async move |_, _| {
                            let _ = prompt.await;
                        })
                        .detach();
                    }
                });
            }
        })
        .detach();
    }

    /// Appearance's Import: read, validate and apply a theme file. An invalid
    /// file is rejected with a legible error and changes nothing.
    fn import_theme(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await
                && let Some(path) = paths.first()
            {
                let path = path.clone();
                let work = cx.background_executor().spawn(async move {
                    std::fs::read_to_string(&path).map_err(|e| e.to_string())
                });
                let text = work.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let result = text
                        .map_err(|e| format!("Cannot read this file: {e}"))
                        .and_then(|text| {
                            native_code_core::theme_file::parse(&text).map_err(|e| e.to_string())
                        })
                        .and_then(|file| {
                            let mut prefs = this.workspace.preferences.clone();
                            crate::settings::theme_file::apply_theme_file(&file, &mut prefs)
                                .map_err(|e| e.to_string())
                                .map(|()| prefs)
                        });
                    match result {
                        Ok(prefs) => {
                            this.workspace.preferences = prefs;
                            this.apply_preferences(cx);
                            this.persist(cx);
                            this.sync_settings(cx);
                            cx.notify();
                        }
                        Err(error) => {
                            let prompt = window.prompt(
                                gpui::PromptLevel::Critical,
                                "Cannot import this theme",
                                Some(&error),
                                &["OK"],
                                cx,
                            );
                            cx.spawn(async move |_, _| {
                                let _ = prompt.await;
                            })
                            .detach();
                        }
                    }
                });
            }
        })
        .detach();
    }

    fn choose_chat_background(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await
                && let Some(path) = paths.first()
            {
                let source = path.clone();
                let directory = crate::data_dir().join("backgrounds");
                let work = cx.background_executor().spawn(async move {
                    native_code_core::project_appearance::import_image(
                        &source, &directory, "global", false,
                    )
                });
                let result = work.await;
                let _ = this.update_in(cx, |this, window, cx| match result {
                    Ok(path) => {
                        this.workspace.preferences.chat_background = Some(path);
                        this.persist(cx);
                        this.sync_settings(cx);
                        cx.notify();
                    }
                    Err(error) => {
                        let prompt = window.prompt(
                            gpui::PromptLevel::Critical,
                            "Cannot use this image",
                            Some(&error),
                            &["OK"],
                            cx,
                        );
                        cx.spawn(async move |_, _| {
                            let _ = prompt.await;
                        })
                        .detach();
                    }
                });
            }
        })
        .detach();
    }
    fn finish_worktree_action(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        if let Some(view) = &self.settings {
            view.update(cx, |v, cx| v.management_finished(result, cx));
        }
        self.sync_git(cx);
        self.sync_settings(cx);
        self.invalidate_chrome(cx);
        cx.notify();
    }
    fn remove_settings_worktree(
        &mut self,
        cwd: String,
        path: String,
        delete_sessions: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use native_code_core::files::is_equal_or_inside;
        if self
            .terminals
            .values()
            .flatten()
            .any(|t| is_equal_or_inside(&t.read(cx).cwd, &path))
        {
            self.finish_worktree_action(
                Err("Close the terminals using this worktree first.".into()),
                cx,
            );
            return;
        }
        let ids = self
            .session_summaries
            .keys()
            .filter(|id| is_equal_or_inside(self.session_working_copy(**id, cx), &path))
            .copied()
            .collect::<Vec<_>>();
        if ids
            .iter()
            .any(|id| self.sessions.get(id).is_some_and(|v| v.read(cx).busy))
        {
            self.finish_worktree_action(
                Err("Stop the running sessions using this worktree first.".into()),
                cx,
            );
            return;
        }
        let check_cwd = cwd.clone();
        let check_path = path.clone();
        let work = cx.background_executor().spawn(async move {
            native_code_core::worktree_management::check(
                Path::new(&check_cwd),
                Path::new(&check_path),
            )
        });
        cx.spawn(async move|this,cx|{
            let result=work.await;
            if let Err(e)=result {let _=this.update(cx,|this,cx|this.finish_worktree_action(Err(e),cx));return;}
            let pending=match this.update_in(cx,|this,window,cx| {
                // Recheck before deleting any conversations after the preflight worker.
                if this.terminals.values().flatten().any(|t|is_equal_or_inside(&t.read(cx).cwd,&path))||ids.iter().any(|id|this.sessions.get(id).is_some_and(|s|s.read(cx).busy)) {return Err("This worktree is now in use. Close its terminals and stop its sessions first.".to_owned());}
                if delete_sessions {for id in &ids{this.delete_session(*id,window,cx);}}
                Ok((this.group_writes.take(),this.store.clone()))
            }) {Ok(Ok(v))=>v,Ok(Err(e))=>{let _=this.update(cx,|this,cx|this.finish_worktree_action(Err(e),cx));return;},Err(_)=>return};
            if let Some(task)=pending.0 {task.await;}
            let worker_ids=ids.clone();let worker_cwd=cwd.clone();let worker_path=path.clone();let store=pending.1;
            let work=cx.background_executor().spawn(async move{
                let store=locked(&store)?;
                if delete_sessions {let paths=store.session_worktrees()?;if store.sessions()?.iter().any(|s|is_equal_or_inside(paths.get(&s.id).and_then(|p|p.as_deref()).unwrap_or(&s.cwd),&worker_path)){return Err("Some sessions could not be deleted, so the worktree was kept.".into());}}
                let detached=native_code_core::worktree_management::remove_and_detach(&store,Path::new(&worker_cwd),Path::new(&worker_path))?;
                native_code_core::session_plan::complete_open_plan_todos(&store,&worker_ids)?;
                Ok(detached)
            });let result=work.await;
            let _=this.update(cx,|this,cx|{let result=result.map(|detached|{for(summary,settings)in detached{this.session_summaries.insert(summary.id, summary.clone());this.session_worktrees.insert(summary.id,settings.worktree_cwd.clone());if let Some(view)=this.sessions.get(&summary.id){view.update(cx,|v,cx|v.worktree_deleted(summary,settings,cx));}}this.worktree_focus.retain(|_,focus|!is_equal_or_inside(&focus.path,&path));});if result.is_ok(){this.todos_changed(cx);}this.finish_worktree_action(result,cx);});
        }).detach();
        let _ = window;
    }
    fn delete_from_settings(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = window.prompt(
            gpui::PromptLevel::Warning,
            "Delete this conversation permanently?",
            Some("Its messages and saved settings will be removed."),
            &["Delete", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if prompt.await != Ok(0) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.delete_session(id, window, cx);
            });
        })
        .detach();
    }
}
fn this_update(this: &mut Shell, cx: &mut Context<Shell>) {
    this.invalidate_chrome(cx);
    this.update_chat_visibility(cx);
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::tests::window;
    use gpui::TestAppContext;

    #[gpui::test]
    fn pairing_dialog_is_a_window_overlay_and_updates_from_settings_notifications(
        cx: &mut TestAppContext,
    ) {
        cx.update(super::super::bind_keys);
        let (window, _, _) = window(cx);
        window
            .update(cx, |shell, w, cx| {
                shell.open_settings(Section::Connections, w, cx)
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(visual.debug_bounds("mobile-pair-overlay").is_none());
        window
            .update(visual, |shell, _, cx| {
                shell.mobile.invite = Some(native_code_core::mobile::Invite {
                    url: format!("monocode://pair?invite={}", "q".repeat(500)),
                    expires: native_code_core::time::now_ms() / 1000 + 900,
                });
                // This notifies Settings alone. The root overlay must observe it.
                shell.sync_settings(cx);
            })
            .unwrap();
        visual.run_until_parked();
        let viewport = window.update(visual, |_, w, _| w.viewport_size()).unwrap();
        let scrim = visual
            .debug_bounds("mobile-pair-overlay")
            .expect("Settings changes show the portal at the shell root");
        assert_eq!(scrim.origin, gpui::point(px(0.), px(0.)));
        assert_eq!(scrim.size, viewport);
        let dialog = visual.debug_bounds("mobile-pair-dialog").unwrap();
        assert_eq!(dialog.size.width, px(560.));
        assert!((dialog.center().x - viewport.width / 2.).abs() < px(1.));
        assert!((dialog.center().y - viewport.height / 2.).abs() < px(1.));
        let qr = visual.debug_bounds("mobile-pair-code").unwrap();
        visual.simulate_click(qr.center(), Default::default());
        visual.run_until_parked();
        assert!(
            visual.debug_bounds("mobile-pair-overlay").is_some(),
            "clicking inside does not dismiss or reach Settings"
        );
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        assert!(visual.debug_bounds("mobile-pair-overlay").is_none());
        window
            .update(visual, |shell, _, _| {
                assert!(
                    shell.settings.is_some(),
                    "Escape only dismisses the pairing dialog"
                );
                assert!(shell.mobile.invite.is_none());
            })
            .unwrap();
    }

    #[gpui::test]
    fn settings_skill_form_opens_and_cancels_without_leaving_settings(cx: &mut TestAppContext) {
        cx.update(super::super::bind_keys);
        let (window, _, _) = window(cx);
        window
            .update(cx, |shell, w, cx| {
                shell.open_settings(Section::Skills, w, cx)
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let add = visual.debug_bounds("settings-add-skill").unwrap();
        visual.simulate_click(add.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("settings-skill-form").is_some());
        assert!(visual.debug_bounds("settings-management-dialog").is_none());
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        assert!(visual.debug_bounds("settings-skill-form").is_none());
        window
            .update(visual, |shell, _, _| assert!(shell.settings.is_some()))
            .unwrap();
    }

    #[gpui::test]
    fn escape_closes_the_inner_settings_dialog_first(cx: &mut TestAppContext) {
        cx.update(super::super::bind_keys);
        let (window, _, _) = window(cx);
        window
            .update(cx, |shell, w, cx| shell.open_settings(Section::Mcp, w, cx))
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let add = visual.debug_bounds("settings-add-mcp").unwrap();
        visual.simulate_click(add.center(), Default::default());
        visual.run_until_parked();
        // The MCP redesign replaced the management modal with the inline form.
        assert!(visual.debug_bounds("settings-mcp-form-name").is_some());
        assert!(visual.debug_bounds("settings-management-dialog").is_none());
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| assert!(shell.settings.is_some()))
            .unwrap();
        assert!(visual.debug_bounds("settings-mcp-form-name").is_none());
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| assert!(shell.settings.is_none()))
            .unwrap();
    }
    #[gpui::test]
    fn settings_nav_search_steps_through_results_with_arrows(cx: &mut TestAppContext) {
        cx.update(|cx| {
            super::super::bind_keys(cx);
            crate::input::bind(cx);
            crate::popover::bind(cx);
        });
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, _, _) = window(cx);
        window
            .update(cx, |shell, w, cx| {
                shell.open_settings(Section::General, w, cx)
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let back = visual.debug_bounds("settings-nav-back").unwrap();
        let search = visual.debug_bounds("settings-search").unwrap();
        let first = visual.debug_bounds("settings-nav-general").unwrap();
        assert!(search.bottom() < first.top() && first.bottom() < back.top());
        visual.simulate_click(search.center(), Default::default());
        visual.simulate_input("theme");
        visual.run_until_parked();
        assert!(visual.debug_bounds("settings-result-1").is_some());
        visual.simulate_keystrokes("down");
        visual.run_until_parked();
        window
            .update(visual, |shell, _, cx| {
                assert_eq!(
                    shell.settings.as_ref().unwrap().read(cx).search_state().1,
                    1
                )
            })
            .unwrap();
    }
    #[gpui::test]
    fn settings_context_is_rebuilt_only_when_the_shell_changes(cx: &mut TestAppContext) {
        cx.update(super::super::bind_keys);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, _, _) = window(cx);
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        window
            .update(visual, |shell, window, cx| {
                shell.open_settings(Section::General, window, cx);
            })
            .unwrap();
        visual.run_until_parked();
        let view = window
            .update(visual, |shell, _, _| shell.settings.clone().unwrap())
            .unwrap();
        // A mark no real context carries: it lives until the next rebuild.
        view.update(visual, |view, _| {
            view.ctx.sessions = vec![(-1, "mark".into(), false)]
        });
        // Pointing at rows and repainting the page is not a change.
        for selector in ["settings-toggle-sounds", "settings-nav-appearance"] {
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_mouse_move(bounds.center(), None, Default::default());
            view.update(visual, |_, cx| cx.notify());
            visual.run_until_parked();
        }
        view.read_with(visual, |view, _| assert_eq!(view.ctx.sessions[0].0, -1));
        // The Shell changing is.
        window.update(visual, |_, _, cx| cx.notify()).unwrap();
        visual.run_until_parked();
        view.read_with(visual, |view, _| {
            assert!(view.ctx.sessions.iter().all(|session| session.0 != -1))
        });
    }

    #[gpui::test]
    fn settings_replace_native_rail_and_tabs_and_return_to_the_same_session(
        cx: &mut TestAppContext,
    ) {
        cx.update(super::super::bind_keys);
        let (window, _, active) = window(cx);
        window
            .update(cx, |shell, w, cx| shell.focus_active(w, cx))
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_keystrokes("secondary-,");
        visual.run_until_parked();
        let card = visual.debug_bounds("main-pane-frame").unwrap();
        let header = visual.debug_bounds("settings-header").unwrap();
        let page = visual.debug_bounds("settings-page-header").unwrap();
        assert!(
            header.bottom() <= px(40.),
            "breadcrumb and search live in the title bar"
        );
        assert!(
            (page.left()
                - card.left()
                - (card.size.width - px(8.) - px(760.)).max(px(0.)) / 2.
                - px(29.))
            .abs()
                < px(1.),
            "Compact 28px page padding plus the card border: page={page:?}, frame={card:?}"
        );
        assert!(visual.debug_bounds("settings-toggle-sounds").is_some());
        assert!(visual.debug_bounds("sidebar-content").is_none());
        for section in Section::ALL {
            let selector: &'static str =
                Box::leak(format!("settings-nav-{}", section.id()).into_boxed_str());
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Default::default());
            visual.run_until_parked();
            window
                .update(visual, |shell, _, cx| {
                    assert_eq!(shell.settings.as_ref().unwrap().read(cx).section, section)
                })
                .unwrap();
            assert!(
                visual.debug_bounds("settings-page-header").is_some(),
                "page {} renders",
                section.label()
            );
            if section == Section::Usage {
                let card = visual
                    .debug_bounds("settings-group-usage-global")
                    .expect("usage global card is painted");
                let empty = visual
                    .debug_bounds("usage-global-empty")
                    .expect("the empty global-budget state is painted");
                assert!(
                    card.size.height < px(300.),
                    "the empty global-budget card hugs its content instead of stretching: {card:?}"
                );
                assert!(
                    card.contains(&empty.center()),
                    "the empty state stays inside its card: {card:?} {empty:?}"
                );
            }
        }
        let back = visual.debug_bounds("settings-nav-back").unwrap();
        visual.simulate_click(back.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert!(shell.settings.is_none());
                assert_eq!(shell.workspace.active, Some(active));
                assert_eq!(shell.workspace.tabs.len(), 2);
            })
            .unwrap();
        assert!(visual.debug_bounds("sidebar-content").is_some());
    }

    #[gpui::test]
    fn settings_nav_collapses_with_search_on_top_and_back_at_the_bottom(cx: &mut TestAppContext) {
        cx.update(super::super::bind_keys);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, _, _) = window(cx);
        window
            .update(cx, |shell, w, cx| shell.focus_active(w, cx))
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_keystrokes("secondary-,");
        visual.run_until_parked();
        let back = visual.debug_bounds("settings-nav-back").unwrap();
        let search = visual.debug_bounds("settings-search").unwrap();
        let general = visual.debug_bounds("settings-nav-general").unwrap();
        let header = visual.debug_bounds("settings-header").unwrap();
        assert!(
            search.bottom() <= general.top(),
            "search heads the nav, above the pages"
        );
        assert!(general.bottom() <= back.top(), "Back sits below the pages");
        assert!(search.right() <= header.left(), "search lives in the nav");

        let toggle = visual.debug_bounds("toggle-sidebar").unwrap();
        visual.simulate_click(toggle.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert!(shell.settings.is_some());
                assert_eq!(shell.sidebar_fraction, 0.);
                assert!(
                    shell.workspace.sidebar_visible,
                    "the project sidebar is untouched"
                );
            })
            .unwrap();
        let search = visual.debug_bounds("settings-search").unwrap();
        let header = visual.debug_bounds("settings-header").unwrap();
        assert!(
            search.left() >= header.left() && search.bottom() <= header.bottom(),
            "collapsed, search moves to the title bar"
        );

        let toggle = visual.debug_bounds("toggle-sidebar").unwrap();
        visual.simulate_click(toggle.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| assert_eq!(shell.sidebar_fraction, 1.))
            .unwrap();
    }

    #[gpui::test]
    fn settings_search_opens_an_advanced_disclosure(cx: &mut TestAppContext) {
        cx.update(|cx| {
            super::super::bind_keys(cx);
            crate::input::bind(cx);
            crate::popover::bind(cx);
        });
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, _, _) = window(cx);
        window
            .update(cx, |shell, w, cx| shell.open_settings(Section::Chat, w, cx))
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(
            visual
                .debug_bounds("settings-toggle-bot-activity")
                .is_none()
        );
        let search = visual.debug_bounds("settings-search").unwrap();
        visual.simulate_click(search.center(), Default::default());
        visual.simulate_input("bot activity");
        visual.run_until_parked();
        let result = visual
            .debug_bounds("settings-result-0")
            .expect("Bot activity is searchable");
        visual.simulate_click(result.center(), Default::default());
        visual.run_until_parked();
        assert!(
            visual
                .debug_bounds("settings-toggle-bot-activity")
                .is_some(),
            "choosing the search result opens Chat's Advanced disclosure"
        );
        assert!(
            visual
                .debug_bounds("settings-disclosure-chat-advanced")
                .is_some()
        );
    }

    #[gpui::test]
    fn bot_activity_setting_toggles_and_persists(cx: &mut TestAppContext) {
        cx.update(super::super::bind_keys);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, _, _) = window(cx);
        window
            .update(cx, |shell, w, cx| shell.open_settings(Section::Chat, w, cx))
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert!(shell.workspace.preferences.show_bot_activity);
            })
            .unwrap();
        // Bot activity lives in Chat's compact Advanced disclosure.
        let disclosure = visual
            .debug_bounds("settings-disclosure-chat-advanced")
            .expect("Chat settings exposes its Advanced disclosure");
        visual.simulate_click(disclosure.center(), Default::default());
        visual.run_until_parked();
        let toggle = visual
            .debug_bounds("settings-toggle-bot-activity")
            .expect("Chat settings exposes the Bot activity toggle");
        visual.simulate_click(toggle.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert!(!shell.workspace.preferences.show_bot_activity);
                let saved = shell.latest_state.lock().unwrap().clone();
                let restored: Workspace = serde_json::from_str(&saved).unwrap();
                assert!(
                    !restored.preferences.show_bot_activity,
                    "the toggle persists in the saved workspace"
                );
            })
            .unwrap();
        let toggle = visual.debug_bounds("settings-toggle-bot-activity").unwrap();
        visual.simulate_click(toggle.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert!(shell.workspace.preferences.show_bot_activity);
                let saved = shell.latest_state.lock().unwrap().clone();
                let restored: Workspace = serde_json::from_str(&saved).unwrap();
                assert!(restored.preferences.show_bot_activity);
            })
            .unwrap();
    }

    #[gpui::test]
    fn native_setting_edits_persist_and_theme_switches_live(cx: &mut TestAppContext) {
        let (window, _, _) = window(cx);
        window
            .update(cx, |shell, w, cx| {
                shell.open_settings(Section::Appearance, w, cx)
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let light = visual.debug_bounds("settings-theme-light").unwrap();
        visual.simulate_click(light.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert_eq!(shell.workspace.preferences.theme, "light");
                let saved = shell.latest_state.lock().unwrap().clone();
                let restored: Workspace = serde_json::from_str(&saved).unwrap();
                assert_eq!(restored.preferences.theme, "light");
                assert!(
                    content(1.).l < 0.3,
                    "the native text ink switched to the light palette"
                );
            })
            .unwrap();
        let glass = visual
            .debug_bounds("settings-toggle-main-pane-glass")
            .unwrap();
        assert!(glass.size.width > px(0.));
        let dark = visual.debug_bounds("settings-theme-dark").unwrap();
        visual.simulate_click(dark.center(), Default::default());
        visual.run_until_parked();
    }

    #[gpui::test]
    fn shortcut_recording_rebinds_native_settings_and_reset_restores_it(cx: &mut TestAppContext) {
        cx.update(crate::input::bind);
        cx.update(super::super::bind_keys);
        let (window, _, _) = window(cx);
        window
            .update(cx, |shell, w, cx| {
                shell.open_settings(Section::Keybindings, w, cx)
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let recorder = visual.debug_bounds("shortcut-App: Settings").unwrap();
        visual.simulate_click(recorder.center(), Default::default());
        visual.simulate_keystrokes("secondary-k");
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert!(
                    !shell
                        .workspace
                        .preferences
                        .keybindings
                        .contains_key("App: Settings"),
                    "a default shortcut cannot be claimed twice"
                )
            })
            .unwrap();
        visual.simulate_keystrokes("secondary-alt-y");
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert!(
                    shell.workspace.preferences.keybindings["App: Settings"]
                        .as_ref()
                        .unwrap()
                        .ends_with('y')
                )
            })
            .unwrap();
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| assert!(shell.settings.is_none()))
            .unwrap();
        visual.simulate_keystrokes("secondary-,");
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert!(shell.settings.is_none(), "old chord is removed")
            })
            .unwrap();
        visual.simulate_keystrokes("secondary-alt-y");
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert!(
                    shell.settings.is_some(),
                    "the newly recorded chord dispatches the native action"
                )
            })
            .unwrap();
        window
            .update(visual, |shell, _, cx| {
                shell.select_settings(Section::Keybindings, cx)
            })
            .unwrap();
        visual.run_until_parked();
        let reset = visual.debug_bounds("reset-shortcut-App: Settings").unwrap();
        visual.simulate_click(reset.center(), Default::default());
        visual.run_until_parked();
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        visual.simulate_keystrokes("secondary-,");
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert!(
                    shell.settings.is_some(),
                    "reset restores the native default shortcut"
                )
            })
            .unwrap();
    }

    #[gpui::test]
    fn closing_settings_restores_focus_to_the_previous_control(cx: &mut TestAppContext) {
        cx.update(super::super::bind_keys);
        let (window, _, active) = window(cx);
        let composer = window
            .update(cx, |shell, window, cx| {
                let input = shell.sessions[&active].read(cx).input.clone();
                window.focus(&input.focus_handle(cx), cx);
                input
            })
            .unwrap();
        window
            .update(cx, |shell, window, cx| {
                shell.open_settings(Section::General, window, cx)
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        window
            .update(visual, |shell, window, cx| {
                assert!(
                    shell
                        .settings
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window)
                );
                assert!(!composer.focus_handle(cx).is_focused(window));
            })
            .unwrap();
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        window
            .update(visual, |shell, window, cx| {
                assert!(shell.settings.is_none());
                assert!(
                    composer.focus_handle(cx).is_focused(window),
                    "closing Settings restores the control that opened it"
                );
                assert_eq!(shell.workspace.active, Some(active));
            })
            .unwrap();
    }
}
