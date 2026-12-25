//! Settings -> Backup & Restore: create one encrypted `.ncbak` file with a
//! passphrase (save dialog + confirmation), inspect a chosen backup and
//! confirm the destructive replacement, then queue it for the next launch.
//!
//! All encryption, snapshotting and restoration work runs on the background
//! executor. Passphrase inputs are masked (`set_secret(true)`) and cleared as
//! soon as the operation finishes or the page is left.
use super::super::widgets::{note, primary_button, secondary_button};
use super::super::{Section, SettingsEvent, SettingsView};
use crate::input::Input;
use crate::theme::*;
use gpui::{
    AnyElement, Context, Div, Entity, FontWeight, PathPromptOptions, Role, SharedString, Task,
    Window, div, prelude::*, px,
};
use native_code_core::backup::{self, BackupInfo};
use std::path::PathBuf;

#[derive(Debug, Default)]
pub(crate) struct BackupState {
    pub loaded: bool,
    pub busy: Option<String>,
    pub notice: Option<(String, bool)>,
    /// The create dialog is open (passphrase + confirmation).
    pub export_open: bool,
    pub dialog_error: Option<String>,
    /// Backup selected and previewed for restore, if any.
    pub inspected: Option<BackupInfo>,
    pub inspected_path: Option<PathBuf>,
    /// Verified restore waiting for the next launch.
    pub pending: Option<BackupInfo>,
    pub generation: u64,
    pub task: Option<Task<()>>,
}

fn backup_field_spec(key: &str) -> (&'static str, &'static str, bool) {
    match key {
        "backup-export-passphrase" => ("Backup passphrase", "At least 8 characters", true),
        "backup-export-confirm" => ("Confirm passphrase", "Type the passphrase again", true),
        "backup-restore-passphrase" => (
            "Backup passphrase",
            "Passphrase used when this backup was created",
            true,
        ),
        _ => ("Value", "Value", true),
    }
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let value = bytes as f64;
    if value >= GIB {
        format!("{:.2} GiB", value / GIB)
    } else if value >= MIB {
        format!("{:.1} MiB", value / MIB)
    } else if value >= KIB {
        format!("{:.1} KiB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn format_date(ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "unknown date".into())
}

fn backup_fact(label: &'static str, value: String) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(1.))
        .rounded_md()
        .border_1()
        .border_color(content(0.07))
        .bg(content(0.025))
        .px(px(9.))
        .py(px(6.))
        .child(
            div()
                .text_size(px(10.5))
                .line_height(px(14.))
                .text_color(content(0.42))
                .child(label),
        )
        .child(
            div()
                .text_size(px(12.))
                .line_height(px(16.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(0.92))
                .child(value),
        )
        .into_any_element()
}

impl SettingsView {
    /// Refreshes the pending-restore banner when Settings -> Backup opens.
    pub(in crate::settings) fn watch_backup(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Backup {
            return;
        }
        self.backup.loaded = true;
        self.backup.notice = None;
        self.backup.inspected = None;
        self.backup.inspected_path = None;
        self.backup.export_open = false;
        self.backup.dialog_error = None;
        self.backup.pending = match self.ctx.data_dir.clone() {
            Some(dir) => match backup::pending_restore(&dir) {
                Ok(pending) => pending,
                Err(error) => {
                    self.backup.notice = Some((error, true));
                    None
                }
            },
            None => None,
        };
        cx.notify();
    }

    pub(in crate::settings) fn leave_backup(&mut self, cx: &mut Context<Self>) {
        self.backup.generation += 1;
        self.backup.task = None;
        self.backup.loading_clear();
        let keys: Vec<String> = self
            .fields
            .keys()
            .filter(|key| key.starts_with("backup-"))
            .cloned()
            .collect();
        for key in keys {
            if let Some(input) = self.fields.get(&key) {
                input.update(cx, |input, cx| input.set_text(String::new(), cx));
            }
        }
    }

    /// The cached masked input for a Backups field, created on first use.
    fn backup_input(&mut self, key: &'static str, cx: &mut Context<Self>) -> Entity<Input> {
        if let Some(input) = self.fields.get(key) {
            return input.clone();
        }
        let (label, placeholder, secret) = backup_field_spec(key);
        let input = cx.new(|cx| {
            let mut input = Input::field(label, placeholder, content(0.35), cx);
            input.set_font_size(12.);
            input.set_secret(secret);
            input
        });
        self._subscriptions
            .push(cx.subscribe(&input, |_, _, _: &crate::input::Changed, cx| cx.notify()));
        self.fields.insert(key.to_owned(), input.clone());
        input
    }

    fn backup_field(&mut self, key: &'static str, cx: &mut Context<Self>) -> Div {
        let input = self.backup_input(key, cx);
        let selector = format!("settings-{key}");
        div()
            .debug_selector(move || selector.clone())
            .w_full()
            .max_w(px(360.))
            .h(px(32.))
            .flex()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(content(0.12))
            .bg(content(0.03))
            .px(px(8.))
            .child(input)
    }

    fn backup_value(&self, key: &str, cx: &Context<Self>) -> String {
        self.fields
            .get(key)
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_default()
    }

    fn backup_clear_field(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(input) = self.fields.get(key) {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
    }

    fn backup_export_passphrase(&mut self, cx: &mut Context<Self>) -> Result<String, String> {
        let passphrase = self.backup_value("backup-export-passphrase", cx);
        let confirmation = self.backup_value("backup-export-confirm", cx);
        if passphrase.len() < 8 {
            return Err("Use a passphrase of at least 8 characters.".into());
        }
        if passphrase != confirmation {
            return Err("The passphrases do not match.".into());
        }
        Ok(passphrase)
    }

    pub(in crate::settings) fn backup_open_export(&mut self, cx: &mut Context<Self>) {
        if self.backup.busy.is_some() {
            return;
        }
        self.backup.export_open = true;
        self.backup.dialog_error = None;
        self.backup.notice = None;
        self.backup_clear_field("backup-export-passphrase", cx);
        self.backup_clear_field("backup-export-confirm", cx);
        cx.notify();
    }

    pub(in crate::settings) fn backup_close_export(&mut self, cx: &mut Context<Self>) {
        if self.backup.busy.is_some() {
            return;
        }
        self.backup.export_open = false;
        self.backup.dialog_error = None;
        self.backup_clear_field("backup-export-passphrase", cx);
        self.backup_clear_field("backup-export-confirm", cx);
        cx.notify();
    }

    fn backup_choose_export_path(&mut self, cx: &mut Context<Self>) {
        if self.backup.busy.is_some() {
            return;
        }
        if let Err(error) = self.backup_export_passphrase(cx) {
            self.backup.dialog_error = Some(error);
            cx.notify();
            return;
        }
        self.backup.dialog_error = None;
        cx.notify();
        let directory = self
            .ctx
            .data_dir
            .clone()
            .filter(|dir| dir.is_dir())
            .unwrap_or_else(crate::data_dir);
        let filename = format!(
            "native-code-backup-{}.ncbak",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        );
        let prompt = cx.prompt_for_new_path(&directory, Some(filename.as_str()));
        let generation = self.backup.generation;
        self.backup.task = Some(cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = prompt.await {
                let _ = this.update(cx, |this, cx| {
                    if this.backup.generation == generation {
                        this.backup_export_to(path, cx);
                    }
                });
            }
        }));
    }

    /// Runs the export for an explicit destination. Kept separate from the
    /// native save dialog so tests can drive the real flow deterministically.
    pub(in crate::settings) fn backup_export_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.backup.busy.is_some() {
            return;
        }
        let passphrase = match self.backup_export_passphrase(cx) {
            Ok(passphrase) => passphrase,
            Err(error) => {
                self.backup.dialog_error = Some(error);
                cx.notify();
                return;
            }
        };
        let Some(data_dir) = self.ctx.data_dir.clone() else {
            self.backup.dialog_error =
                Some("The app data folder is unavailable on this machine.".into());
            cx.notify();
            return;
        };
        self.backup.generation += 1;
        let generation = self.backup.generation;
        self.backup.busy = Some("Creating encrypted backup…".into());
        self.backup.notice = None;
        self.backup.dialog_error = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { backup::export(&data_dir, &path, &passphrase) });
        self.backup.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.backup.generation != generation {
                    return;
                }
                this.backup.busy = None;
                this.backup_clear_field("backup-export-passphrase", cx);
                this.backup_clear_field("backup-export-confirm", cx);
                match outcome {
                    Ok(report) => {
                        let message = format!(
                            "Backup created: {} ({}).",
                            report.info.path.display(),
                            format_bytes(report.bytes)
                        );
                        this.backup.export_open = false;
                        this.backup.dialog_error = None;
                        this.backup.notice = Some((message, false));
                    }
                    Err(error) => {
                        if this.backup.export_open {
                            this.backup.dialog_error = Some(error);
                        } else {
                            this.backup.notice = Some((error, true));
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    pub(in crate::settings) fn backup_choose_restore(&mut self, cx: &mut Context<Self>) {
        if self.backup.busy.is_some() {
            return;
        }
        self.backup.notice = None;
        cx.notify();
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let generation = self.backup.generation;
        self.backup.task = Some(cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await
                && let Some(path) = paths.first().cloned()
            {
                let _ = this.update(cx, |this, cx| {
                    if this.backup.generation == generation {
                        this.backup_inspect_path(path, cx);
                    }
                });
            }
        }));
    }

    /// Inspects a chosen `.ncbak` file and shows its preview. Kept separate
    /// from the native open dialog so tests can drive it directly.
    pub(in crate::settings) fn backup_inspect_path(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if self.backup.busy.is_some() {
            return;
        }
        self.backup.generation += 1;
        let generation = self.backup.generation;
        self.backup.busy = Some("Reading backup…".into());
        self.backup.notice = None;
        self.backup.inspected = None;
        self.backup.inspected_path = None;
        self.backup_clear_field("backup-restore-passphrase", cx);
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { backup::inspect(&path) });
        self.backup.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.backup.generation != generation {
                    return;
                }
                this.backup.busy = None;
                match outcome {
                    Ok(info) => {
                        this.backup.inspected_path = Some(info.path.clone());
                        this.backup.inspected = Some(info);
                    }
                    Err(error) => this.backup.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    pub(in crate::settings) fn backup_cancel_restore(&mut self, cx: &mut Context<Self>) {
        if self.backup.busy.is_some() {
            return;
        }
        self.backup.inspected = None;
        self.backup.inspected_path = None;
        self.backup_clear_field("backup-restore-passphrase", cx);
        cx.notify();
    }

    pub(in crate::settings) fn backup_confirm_restore(&mut self, cx: &mut Context<Self>) {
        if self.backup.busy.is_some() {
            return;
        }
        let Some(path) = self.backup.inspected_path.clone() else {
            self.backup.notice = Some(("Choose a backup to restore first.".into(), true));
            cx.notify();
            return;
        };
        let passphrase = self.backup_value("backup-restore-passphrase", cx);
        if passphrase.is_empty() {
            self.backup.notice = Some((
                "Enter the backup passphrase. Nothing was changed.".into(),
                true,
            ));
            cx.notify();
            return;
        }
        let Some(data_dir) = self.ctx.data_dir.clone() else {
            self.backup.notice = Some((
                "The app data folder is unavailable on this machine.".into(),
                true,
            ));
            cx.notify();
            return;
        };
        self.backup.generation += 1;
        let generation = self.backup.generation;
        self.backup.busy = Some("Verifying and staging restore…".into());
        self.backup.notice = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { backup::stage_restore(&data_dir, &path, &passphrase) });
        self.backup.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.backup.generation != generation {
                    return;
                }
                this.backup.busy = None;
                this.backup_clear_field("backup-restore-passphrase", cx);
                match outcome {
                    Ok(report) => {
                        this.backup.pending = Some(report.info);
                        this.backup.inspected = None;
                        this.backup.inspected_path = None;
                        this.backup.notice = Some((
                            "Backup verified. Restart Native Code to replace the current data with this restore."
                                .into(),
                            false,
                        ));
                    }
                    Err(error) => this.backup.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    pub(in crate::settings) fn backup_discard_pending(&mut self, cx: &mut Context<Self>) {
        if self.backup.busy.is_some() {
            return;
        }
        let Some(data_dir) = self.ctx.data_dir.clone() else {
            return;
        };
        self.backup.generation += 1;
        match backup::discard_pending_restore(&data_dir) {
            Ok(_) => {
                self.backup.pending = None;
                self.backup.notice = Some((
                    "Pending restore discarded. Current data was not changed.".into(),
                    false,
                ));
            }
            Err(error) => self.backup.notice = Some((error, true)),
        }
        cx.notify();
    }

    fn backup_restart(&mut self, cx: &mut Context<Self>) {
        cx.emit(SettingsEvent::RestartApp);
    }

    /// Escape closes the create dialog or cancels a restore preview before
    /// the shell closes Settings.
    pub(crate) fn dismiss_backup_transient(&mut self, cx: &mut Context<Self>) -> bool {
        if self.section != Section::Backup {
            return false;
        }
        if self.backup.export_open {
            if self.backup.busy.is_none() {
                self.backup_close_export(cx);
            }
            return true;
        }
        if self.backup.inspected.is_some() && self.backup.busy.is_none() {
            self.backup_cancel_restore(cx);
            return true;
        }
        false
    }

    fn backup_pending_card(&mut self, pending: &BackupInfo, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.backup.busy.is_some();
        div()
            .debug_selector(|| "backup-pending-banner".into())
            .mb_4()
            .rounded_xl()
            .border_1()
            .border_color(status_warn().opacity(0.4))
            .bg(status_warn().opacity(0.08))
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon("loader", 13.).text_color(status_warn()))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.92))
                            .child(format!(
                                "Restore pending: backup from {} · {} threads · {} Bots · {}",
                                format_date(pending.created_at_ms),
                                pending.summary.threads,
                                pending.summary.bots,
                                format_bytes(pending.file_bytes)
                            )),
                    )
                    .child(
                        primary_button("backup-restart", "Restart now", busy)
                            .debug_selector(|| "backup-restart".into())
                            .on_click(cx.listener(|this, _, _, cx| this.backup_restart(cx))),
                    )
                    .child(
                        secondary_button("backup-pending-cancel", "Discard restore", false, busy)
                            .debug_selector(|| "backup-pending-cancel".into())
                            .on_click(
                                cx.listener(|this, _, _, cx| this.backup_discard_pending(cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .id("backup-pending-warning")
                    .role(Role::Alert)
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(content(0.66))
                    .child(
                        "The verified restore will replace threads, Bots, memory, artifacts and settings on the next launch. Current data is untouched until then.",
                    ),
            )
            .into_any_element()
    }

    fn backup_create_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.backup.busy.is_some();
        self.group(
            Some("backup-create"),
            true,
            "Create backup",
            Some(SharedString::from(
                "One AES-256-GCM encrypted .ncbak file. The passphrase is never stored and cannot be recovered.",
            )),
            None,
            vec![
                div()
                    .px_4()
                    .py_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(content(0.7))
                            .child(
                                "Choose where to save the file and protect it with a passphrase of at least 8 characters. Threads, Bots, memory, skills, artifacts and settings travel inside the encrypted container; Vault secrets and provider credentials never do.",
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                primary_button("backup-create-open", "Create backup…", busy)
                                    .debug_selector(|| "backup-create-open".into())
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.backup_open_export(cx)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(content(0.42))
                                    .child("The passphrase is asked before the save dialog."),
                            ),
                    )
                    .into_any_element(),
            ],
        )
    }

    fn backup_restore_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.backup.busy.is_some();
        let children = if let Some(info) = self.backup.inspected.clone() {
            let pass_field = self.backup_field("backup-restore-passphrase", cx);
            vec![div()
                .debug_selector(|| "backup-restore-preview".into())
                .px_4()
                .py_4()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(content(0.95))
                                .child("Review this backup before replacing current data"),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(content(0.45))
                                .child(info.path.display().to_string()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(backup_fact("Created", format_date(info.created_at_ms)))
                        .child(backup_fact("Size", format_bytes(info.file_bytes)))
                        .child(backup_fact("Threads", info.summary.threads.to_string()))
                        .child(backup_fact("Messages", info.summary.messages.to_string()))
                        .child(backup_fact("Bots", info.summary.bots.to_string()))
                        .child(backup_fact("Artifacts", info.summary.artifacts.to_string()))
                        .child(backup_fact("Files", info.summary.files.to_string()))
                        .child(backup_fact("App", info.app_version.clone())),
                )
                .child(
                    div()
                        .id("backup-restore-warning")
                        .debug_selector(|| "backup-restore-warning".into())
                        .role(Role::Alert)
                        .rounded_md()
                        .border_1()
                        .border_color(status_warn().opacity(0.4))
                        .bg(status_warn().opacity(0.08))
                        .px_3()
                        .py_2()
                        .text_size(px(11.5))
                        .line_height(px(17.))
                        .text_color(content(0.78))
                        .child(
                            "Restoring replaces all current threads, Bots, memory, skills, artifacts and settings with the contents of this backup. Vault secrets and provider credentials are not part of the backup and are left as they are. If anything fails, current data is kept intact; because the running app holds its databases open, the verified restore is applied on the next restart.",
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(content(0.62))
                                .child("Backup passphrase"),
                        )
                        .child(pass_field),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            secondary_button("backup-restore-cancel", "Cancel", false, busy)
                                .debug_selector(|| "backup-restore-cancel".into())
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.backup_cancel_restore(cx)),
                                ),
                        )
                        .child(
                            secondary_button(
                                "backup-restore-confirm",
                                if busy {
                                    "Restoring…"
                                } else {
                                    "Restore and replace"
                                },
                                true,
                                busy,
                            )
                            .debug_selector(|| "backup-restore-confirm".into())
                            .on_click(
                                cx.listener(|this, _, _, cx| this.backup_confirm_restore(cx)),
                            ),
                        ),
                )
                .into_any_element()]
        } else {
            vec![div()
                .px_4()
                .py_4()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    secondary_button("backup-restore-choose", "Choose backup file…", false, busy)
                        .debug_selector(|| "backup-restore-choose".into())
                        .on_click(cx.listener(|this, _, _, cx| this.backup_choose_restore(cx))),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .text_color(content(0.42))
                        .child(
                            "Pick a .ncbak file to inspect its date, size, threads, messages and Bots first. Nothing is changed until you confirm the replacement.",
                        ),
                )
                .into_any_element()]
        };
        self.group(
            Some("backup-restore"),
            false,
            "Restore backup",
            Some(SharedString::from(
                "Preview a backup, confirm the replacement and restart Native Code to apply it.",
            )),
            None,
            children,
        )
    }

    fn backup_scope_group(&self) -> AnyElement {
        self.group(
            Some("backup-scope"),
            false,
            "What the backup includes",
            Some(SharedString::from(
                "Credentials stay out of the archive; included settings are encrypted.",
            )),
            None,
            vec![
                div()
                    .px_4()
                    .py_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(content(0.62))
                    .child(
                        "Included: threads and messages, Bot definitions and files (SOUL.md, MEMORY.md, DIARY.md, habits, heartbeat, memory topics and revision journal), the skills library, native artifacts, To-dos, and settings/preferences (engines, MCP servers, images, remote machines, incoming webhooks, connector preferences, visual backgrounds, project images and generated images).",
                    )
                    .child(
                        "Excluded: Vault secrets, provider account logins, sandbox credentials, mobile and external access grants, Bot workspaces, checkpoints, browser and computer profiles, managed runtimes, email cache and ephemeral staging. The included settings never appear in clear text outside the encrypted container.",
                    )
                    .into_any_element(),
            ],
        )
    }

    pub(in crate::settings) fn backup_page(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut page: Vec<AnyElement> = Vec::new();
        if let Some((message, error)) = self.backup.notice.clone() {
            page.push(
                div()
                    .id("backup-notice")
                    .debug_selector(|| "backup-notice".into())
                    .role(if error { Role::Alert } else { Role::Status })
                    .mb_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(if error {
                        status_fail().opacity(0.4)
                    } else {
                        status_ok().opacity(0.35)
                    })
                    .bg(if error {
                        status_fail().opacity(0.08)
                    } else {
                        status_ok().opacity(0.08)
                    })
                    .px_3()
                    .py_2()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(if error { status_fail() } else { content(0.85) })
                    .child(message)
                    .into_any_element(),
            );
        }
        if let Some(busy) = self.backup.busy.clone() {
            page.push(
                div()
                    .id("backup-progress")
                    .debug_selector(|| "backup-progress".into())
                    .role(Role::Status)
                    .mb_4()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(content(0.6))
                    .child(icon("loader", 13.))
                    .child(busy)
                    .into_any_element(),
            );
        }
        if self.ctx.data_dir.is_none() {
            page.push(self.group(
                None,
                true,
                "Backup & Restore",
                None,
                None,
                vec![note("The app data folder is unavailable on this machine.")],
            ));
            return page;
        }
        if let Some(pending) = self.backup.pending.clone() {
            page.push(self.backup_pending_card(&pending, cx));
        }
        page.push(self.backup_create_group(cx));
        page.push(self.backup_restore_group(cx));
        page.push(self.backup_scope_group());
        page.push(
            div()
                .pt_5()
                .text_size(px(11.))
                .line_height(px(16.))
                .text_color(content(0.38))
                .child(
                    "The passphrase is the only key to the backup. Keep it safe: it is never stored and cannot be recovered.",
                )
                .into_any_element(),
        );
        page
    }

    /// The create-backup dialog, painted over the whole Settings viewport.
    pub(crate) fn backup_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.section != Section::Backup || !self.backup.export_open {
            return None;
        }
        let busy = self.backup.busy.is_some();
        let viewport = window.viewport_size();
        let width = 520f32.min((viewport.width.as_f32() - 24.).max(0.));
        let max_height = (viewport.height.as_f32() - 32.).max(0.);
        let pass_field = self.backup_field("backup-export-passphrase", cx);
        let confirm_field = self.backup_field("backup-export-confirm", cx);
        let error = self.backup.dialog_error.clone();
        let label = |text: &'static str, hint: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(0.72))
                        .child(text),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .text_color(content(0.42))
                        .child(hint),
                )
        };
        Some(
            div()
                .id("backup-export-overlay")
                .debug_selector(|| "backup-export-overlay".into())
                .absolute()
                .inset_0()
                .occlude()
                .child(crate::modal::scrim("backup-export-scrim"))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.backup_close_export(cx);
                    }),
                )
                .child(
                    div()
                        .id("backup-export-dialog")
                        .debug_selector(|| "backup-export-dialog".into())
                        .role(Role::Dialog)
                        .aria_label("Create encrypted backup")
                        .relative()
                        .w(px(width))
                        .max_h(px(max_height))
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .rounded(px(16.))
                        .shadow_2xl()
                        .border_1()
                        .border_color(content(0.08))
                        .bg(shell_fill())
                        .text_color(content(1.))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(18.))
                                .py(px(14.))
                                .border_b_1()
                                .border_color(content(0.07))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Create encrypted backup"),
                                )
                                .child(
                                    div()
                                        .id("backup-export-close")
                                        .debug_selector(|| "backup-export-close".into())
                                        .role(Role::Button)
                                        .aria_label("Close")
                                        .tab_index(0)
                                        .focus(crate::primitives::focus_ring)
                                        .size(px(26.))
                                        .rounded(px(6.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(content(0.5))
                                        .when(!busy, |d| {
                                            d.cursor_pointer()
                                                .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.backup_close_export(cx)
                                                }))
                                        })
                                        .child(icon("close", 14.)),
                                ),
                        )
                        .child(
                            div()
                                .id("backup-export-scroll")
                                .min_h_0()
                                .overflow_y_scroll()
                                .p(px(18.))
                                .flex()
                                .flex_col()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .line_height(px(18.))
                                        .text_color(content(0.7))
                                        .child(
                                            "The backup is one AES-256-GCM encrypted .ncbak file containing threads, Bots, memory, skills, artifacts and settings. Vault secrets and provider credentials are never included.",
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(5.))
                                        .child(label(
                                            "Passphrase",
                                            "At least 8 characters. It is never stored; if you lose it the backup cannot be opened.",
                                        ))
                                        .child(pass_field),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(5.))
                                        .child(label(
                                            "Confirm passphrase",
                                            "Type the same passphrase again.",
                                        ))
                                        .child(confirm_field),
                                )
                                .when_some(error, |d, error| {
                                    d.child(
                                        div()
                                            .id("backup-export-error")
                                            .debug_selector(|| "backup-export-error".into())
                                            .role(Role::Alert)
                                            .rounded_md()
                                            .border_1()
                                            .border_color(status_fail().opacity(0.4))
                                            .bg(status_fail().opacity(0.08))
                                            .px_3()
                                            .py_2()
                                            .text_size(px(11.5))
                                            .line_height(px(17.))
                                            .text_color(status_fail())
                                            .child(error),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(18.))
                                .py(px(12.))
                                .border_t_1()
                                .border_color(content(0.07))
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    secondary_button("backup-export-cancel", "Cancel", false, busy)
                                        .debug_selector(|| "backup-export-cancel".into())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.backup_close_export(cx)
                                        })),
                                )
                                .child(
                                    primary_button(
                                        "backup-export-save",
                                        if busy {
                                            "Creating backup…"
                                        } else {
                                            "Choose file & create"
                                        },
                                        busy,
                                    )
                                    .debug_selector(|| "backup-export-save".into())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.backup_choose_export_path(cx)
                                    })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

impl BackupState {
    fn loading_clear(&mut self) {
        self.loaded = false;
        self.busy = None;
        self.notice = None;
        self.export_open = false;
        self.dialog_error = None;
        self.inspected = None;
        self.inspected_path = None;
        self.pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_specs_mask_every_passphrase() {
        for key in [
            "backup-export-passphrase",
            "backup-export-confirm",
            "backup-restore-passphrase",
        ] {
            assert!(backup_field_spec(key).2, "{key} must be masked");
        }
    }

    #[test]
    fn sizes_and_dates_render_readably() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1024), "1.0 KiB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MiB");
        assert!(format_date(1_700_000_000_000).contains("2023"));
        assert!(format_date(0).starts_with("1970"));
    }
}
