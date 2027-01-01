//! Settings -> Vault: the encrypted secrets vault in its frictionless form.
//!
//! The vault is ready when Native Code opens (AES-256-GCM at rest, master key
//! protected by the signed-in Windows user with DPAPI, by the desktop keyring
//! on Linux or by the macOS Keychain). Without a keyring the page asks for a
//! master passphrase
//! instead. It keeps only the essentials: status, simple search, add entry (name, kind, masked value),
//! delete with an inline confirmation, and encrypted export/import to move the vault between
//! Windows, macOS and Linux. On Windows a legacy passphrase vault shows a
//! single non-destructive migration card to move it to DPAPI.
//!
//! All vault work runs on the background executor; the page keeps only entry
//! metadata (never values) plus the inputs the user is typing. Secret inputs
//! are masked and wiped when the form closes or the page is left.
use super::super::widgets::{
    Tone, card, confirm, empty, field, form, form_actions, icon_action, labelled, loading, mark,
    note, notice, primary_button, search_box, secondary_button, status_badge, titled,
};
use super::super::{Section, SettingsView};
use crate::input::Input;
use crate::theme::*;
use gpui::{
    AnyElement, Context, Entity, PathPromptOptions, Role, SharedString, Task, Window, div,
    prelude::*, px,
};
use native_code_core::vault::{
    EntryInput, EntryKind, EntryView, KeyMode, Scope, VaultService, VaultStatusView,
};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug)]
pub(crate) struct VaultState {
    /// The last status snapshot; None until the first read lands.
    pub status: Option<VaultStatusView>,
    /// Entry metadata of the unlocked vault; never values.
    pub entries: Vec<EntryView>,
    pub loading: bool,
    pub busy: Option<String>,
    pub notice: Option<(String, bool)>,
    pub generation: u64,
    pub task: Option<Task<()>>,
    /// The client-side filter over loaded entries.
    pub query: String,
    /// The add-entry form.
    pub add_open: bool,
    pub add_kind: EntryKind,
    /// The entry awaiting inline delete confirmation.
    pub confirm_delete: Option<String>,
    /// The encrypted-export form (passphrase + confirmation) is open.
    pub export_open: bool,
    /// The encrypted-import form is open for the chosen file.
    pub import_open: bool,
    pub import_path: Option<PathBuf>,
    /// The import confirmation step is showing before anything is merged.
    pub import_confirm: bool,
}

impl Default for VaultState {
    fn default() -> Self {
        Self {
            status: None,
            entries: Vec::new(),
            loading: false,
            busy: None,
            notice: None,
            generation: 0,
            task: None,
            query: String::new(),
            add_open: false,
            add_kind: EntryKind::ApiKey,
            confirm_delete: None,
            export_open: false,
            import_open: false,
            import_path: None,
            import_confirm: false,
        }
    }
}

const VAULT_PORTABILITY_HINT: &str = "This is how a vault moves between Windows, macOS and Linux.";

fn validate_export_passphrase(passphrase: &str, confirmation: &str) -> Result<(), String> {
    if passphrase.is_empty() {
        return Err("Enter an export passphrase.".into());
    }
    if passphrase.chars().count() < 8 {
        return Err("Use at least 8 characters for the export passphrase.".into());
    }
    if passphrase != confirmation {
        return Err("The two passphrases are different.".into());
    }
    Ok(())
}

fn validate_import_passphrase(passphrase: &str) -> Result<(), String> {
    if passphrase.is_empty() {
        return Err("Enter the export passphrase.".into());
    }
    if passphrase.chars().count() < 8 {
        return Err("The export passphrase has at least 8 characters.".into());
    }
    Ok(())
}

/// The status and entry metadata read on a background thread. A vault that
/// opens with the user's session is normally already unlocked by the service at
/// startup; if a transient error left it closed, retry here without any UI
/// friction. Passphrase vaults remain for their own card.
fn vault_snapshot(service: &VaultService) -> (VaultStatusView, Vec<EntryView>) {
    let _ = service.ensure_ready();
    let mut status = service.status();
    if status.initialized
        && status.locked
        && !status.migration_required
        && status.key_mode.is_some_and(KeyMode::is_automatic)
        && service.unlock(None).is_ok()
    {
        status = service.status();
    }
    let entries = if status.initialized && !status.locked && !status.migration_required {
        service.list(None, None, None).unwrap_or_default()
    } else {
        Vec::new()
    };
    (status, entries)
}

/// What opens the vault, in words.
fn protection_of(status: &VaultStatusView) -> &'static str {
    match status.key_mode {
        Some(KeyMode::Passphrase) => "unlocked with your master passphrase",
        Some(KeyMode::Keyring) => "unlocked with your system keyring",
        Some(KeyMode::Dpapi) => "unlocked with your Windows account",
        None => "not created yet",
    }
}

fn vault_tags(text: &str) -> Vec<String> {
    text.split(',')
        .map(|tag| tag.trim().to_owned())
        .filter(|tag| !tag.is_empty())
        .collect()
}

/// The cached inputs of the page: key -> (label, placeholder, secret).
fn vault_field_spec(key: &str) -> (&'static str, &'static str, bool) {
    match key {
        "vault-search" => ("Search entries", "Search", false),
        "vault-add-name" => ("Name", "OpenAI production", false),
        "vault-add-value" => ("Value", "Paste the secret", true),
        "vault-add-notes" => ("Notes", "Optional", false),
        "vault-add-tags" => ("Tags", "tag1, tag2", false),
        "vault-migrate-passphrase" => ("Current master passphrase", "Old passphrase", true),
        "vault-passphrase" => ("Master passphrase", "At least 8 characters", true),
        "vault-passphrase-confirm" => ("Repeat the passphrase", "Repeat it", true),
        "vault-export-passphrase" => ("Export passphrase", "At least 8 characters", true),
        "vault-export-confirm" => ("Confirm export passphrase", "Type it again", true),
        "vault-import-passphrase" => (
            "Export passphrase",
            "The one the export was created with",
            true,
        ),
        _ => ("Value", "Value", false),
    }
}

fn kind_icon(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::ApiKey => "key",
        EntryKind::Password => "lock",
        EntryKind::Token => "ticket",
        EntryKind::ConnectionString => "link",
        EntryKind::Custom => "file-text",
    }
}

impl SettingsView {
    fn vault_service(&self) -> Option<Arc<VaultService>> {
        self.ctx
            .vault
            .clone()
            .or_else(native_code_core::vault::global)
    }

    /// Refreshes the page when Settings → Vault opens. No periodic timer or
    /// auto-lock polling: the vault is ready for the whole app session.
    pub(in crate::settings) fn watch_vault(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Vault {
            return;
        }
        self.refresh_vault(cx);
    }

    pub(in crate::settings) fn leave_vault(&mut self, cx: &mut Context<Self>) {
        self.vault.generation += 1;
        self.vault.task = None;
        self.vault.loading = false;
        self.vault.busy = None;
        self.vault.add_open = false;
        self.vault.confirm_delete = None;
        self.vault.export_open = false;
        self.vault.import_open = false;
        self.vault.import_path = None;
        self.vault.import_confirm = false;
        self.vault.query.clear();
        // Clear every field of the page; the secret ones must not linger.
        let keys: Vec<String> = self
            .fields
            .keys()
            .filter(|key| key.starts_with("vault-"))
            .cloned()
            .collect();
        for key in keys {
            if let Some(input) = self.fields.get(&key) {
                input.update(cx, |input, cx| input.set_text(String::new(), cx));
            }
        }
    }

    pub(in crate::settings) fn refresh_vault(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.vault_service() else {
            self.vault.status = None;
            self.vault.entries = Vec::new();
            self.vault.loading = false;
            cx.notify();
            return;
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.loading = true;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { vault_snapshot(&service) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let (status, entries) = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.status = Some(status);
                this.vault.entries = entries;
                this.vault.loading = false;
                cx.notify();
            });
        }));
    }

    /// The cached input for a key, created on first use like the other pages.
    fn vault_input(&mut self, key: &'static str, cx: &mut Context<Self>) -> Entity<Input> {
        match self.fields.get(key) {
            Some(input) => input.clone(),
            None => {
                let (label, placeholder, secret) = vault_field_spec(key);
                let input = cx.new(|cx| {
                    let mut input = Input::field(label, placeholder, content(0.35), cx);
                    input.set_font_size(12.);
                    input.set_secret(secret);
                    input
                });
                if key == "vault-search" {
                    self._subscriptions.push(cx.subscribe(
                        &input,
                        |this, input, _: &crate::input::Changed, cx| {
                            this.vault.query = input.read(cx).content.to_string();
                            cx.notify();
                        },
                    ));
                } else {
                    self._subscriptions.push(
                        cx.subscribe(&input, |_, _, _: &crate::input::Changed, cx| cx.notify()),
                    );
                }
                self.fields.insert(key.to_owned(), input.clone());
                input
            }
        }
    }

    fn vault_field(&mut self, key: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let input = self.vault_input(key, cx);
        let selector = format!("settings-{key}");
        field(input)
            .debug_selector(move || selector.clone())
            .into_any_element()
    }

    fn vault_value(&self, key: &str, cx: &Context<Self>) -> String {
        self.fields
            .get(key)
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_default()
    }

    fn vault_clear_field(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(input) = self.fields.get(key) {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
    }

    fn vault_toggle_add(&mut self, cx: &mut Context<Self>) {
        self.vault.add_open = !self.vault.add_open;
        self.vault.confirm_delete = None;
        self.vault.notice = None;
        if !self.vault.add_open {
            self.vault_clear_field("vault-add-name", cx);
            self.vault_clear_field("vault-add-value", cx);
            self.vault_clear_field("vault-add-notes", cx);
            self.vault_clear_field("vault-add-tags", cx);
        }
        cx.notify();
    }

    fn vault_add_entry(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let name = self.vault_value("vault-add-name", cx).trim().to_owned();
        let value = self.vault_value("vault-add-value", cx);
        let notes = self.vault_value("vault-add-notes", cx);
        let tags = vault_tags(&self.vault_value("vault-add-tags", cx));
        if name.is_empty() {
            self.vault.notice = Some(("Give the entry a name.".into(), true));
            cx.notify();
            return;
        }
        if value.is_empty() {
            self.vault.notice = Some(("Paste the secret value.".into(), true));
            cx.notify();
            return;
        }
        let Some(service) = self.vault_service() else {
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        let input = EntryInput {
            name: name.clone(),
            kind: self.vault.add_kind,
            value: Some(value),
            notes,
            tags,
            scope: Scope::Global,
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.busy = Some(format!("Saving {name}…"));
        self.vault.notice = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.add_entry(input) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.busy = None;
                match outcome {
                    Ok(_) => {
                        this.vault.notice = Some((format!("{name} saved to the vault."), false));
                        this.vault.add_open = false;
                        for key in [
                            "vault-add-name",
                            "vault-add-value",
                            "vault-add-notes",
                            "vault-add-tags",
                        ] {
                            this.vault_clear_field(key, cx);
                        }
                        this.refresh_vault(cx);
                    }
                    Err(error) => this.vault.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    fn vault_delete_entry(&mut self, id: String, label: String, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let Some(service) = self.vault_service() else {
            return;
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.busy = Some(format!("Deleting {label}…"));
        self.vault.notice = None;
        self.vault.confirm_delete = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.delete_entry(&id) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.busy = None;
                match outcome {
                    Ok(()) => {
                        this.vault.notice =
                            Some((format!("{label} deleted from the vault."), false));
                        this.refresh_vault(cx);
                    }
                    Err(error) => this.vault.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    fn vault_migrate(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let passphrase = self.vault_value("vault-migrate-passphrase", cx);
        if passphrase.is_empty() {
            self.vault.notice = Some(("Enter the old passphrase.".into(), true));
            cx.notify();
            return;
        }
        let Some(service) = self.vault_service() else {
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.busy = Some("Updating the vault…".into());
        self.vault.notice = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.migrate_passphrase_to_dpapi(&passphrase) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.busy = None;
                this.vault_clear_field("vault-migrate-passphrase", cx);
                match outcome {
                    Ok(()) => {
                        this.vault.notice =
                            Some(("Vault updated. Your entries are all there.".into(), false));
                        this.refresh_vault(cx);
                    }
                    Err(error) => this.vault.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    /// Creates the vault with a master passphrase, or unlocks an existing one,
    /// on a computer whose session cannot protect it.
    fn vault_submit_passphrase(&mut self, create: bool, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let passphrase = self.vault_value("vault-passphrase", cx);
        let problem = if passphrase.is_empty() {
            Some("Enter the master passphrase.")
        } else if create && passphrase.chars().count() < 8 {
            Some("Use at least 8 characters.")
        } else if create && passphrase != self.vault_value("vault-passphrase-confirm", cx) {
            Some("The two passphrases are different.")
        } else {
            None
        };
        if let Some(problem) = problem {
            self.vault.notice = Some((problem.into(), true));
            cx.notify();
            return;
        }
        let Some(service) = self.vault_service() else {
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.busy = Some(
            if create {
                "Creating the vault…"
            } else {
                "Unlocking the vault…"
            }
            .into(),
        );
        self.vault.notice = None;
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            if create {
                service.initialize(KeyMode::Passphrase, Some(&passphrase))
            } else {
                service.unlock(Some(&passphrase))
            }
        });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.busy = None;
                this.vault_clear_field("vault-passphrase", cx);
                this.vault_clear_field("vault-passphrase-confirm", cx);
                match outcome {
                    Ok(()) => this.refresh_vault(cx),
                    Err(error) => this.vault.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    /// Escape closes the portability forms before leaving Settings.
    pub(crate) fn dismiss_vault_transient(&mut self, cx: &mut Context<Self>) -> bool {
        if self.section != Section::Vault {
            return false;
        }
        if self.vault.busy.is_none() && (self.vault.export_open || self.vault.import_open) {
            self.vault.export_open = false;
            self.vault.import_open = false;
            self.vault.import_path = None;
            self.vault.import_confirm = false;
            self.vault_clear_field("vault-export-passphrase", cx);
            self.vault_clear_field("vault-export-confirm", cx);
            self.vault_clear_field("vault-import-passphrase", cx);
            cx.notify();
            return true;
        }
        false
    }

    fn vault_close_export(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        self.vault.export_open = false;
        self.vault_clear_field("vault-export-passphrase", cx);
        self.vault_clear_field("vault-export-confirm", cx);
        cx.notify();
    }

    fn vault_toggle_export(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let open = !self.vault.export_open;
        self.vault.export_open = open;
        self.vault.import_open = false;
        self.vault.import_path = None;
        self.vault.import_confirm = false;
        self.vault.add_open = false;
        self.vault.confirm_delete = None;
        self.vault.notice = None;
        self.vault_clear_field("vault-export-passphrase", cx);
        self.vault_clear_field("vault-export-confirm", cx);
        self.vault_clear_field("vault-import-passphrase", cx);
        cx.notify();
    }

    fn vault_close_import(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        self.vault.import_open = false;
        self.vault.import_path = None;
        self.vault.import_confirm = false;
        self.vault_clear_field("vault-import-passphrase", cx);
        cx.notify();
    }

    /// Opens the native save dialog for the encrypted export. Kept separate
    /// from `vault_export_to` so tests can drive the real export directly.
    fn vault_export_choose(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let passphrase = self.vault_value("vault-export-passphrase", cx);
        let confirmation = self.vault_value("vault-export-confirm", cx);
        if let Err(problem) = validate_export_passphrase(&passphrase, &confirmation) {
            self.vault.notice = Some((problem, true));
            cx.notify();
            return;
        }
        let directory = self
            .ctx
            .data_dir
            .clone()
            .filter(|dir| dir.is_dir())
            .unwrap_or_else(crate::data_dir);
        let filename = format!(
            "native-code-vault-{}.ncv",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        );
        let prompt = cx.prompt_for_new_path(&directory, Some(filename.as_str()));
        let generation = self.vault.generation;
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = prompt.await {
                let _ = this.update(cx, |this, cx| {
                    if this.vault.generation == generation && this.vault.export_open {
                        this.vault_export_to(path, cx);
                    }
                });
            }
        }));
    }

    /// Exports every entry to an encrypted file at `path`. Kept separate from
    /// the native save dialog so tests can drive the real flow deterministically.
    pub(in crate::settings) fn vault_export_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let passphrase = self.vault_value("vault-export-passphrase", cx);
        let confirmation = self.vault_value("vault-export-confirm", cx);
        if let Err(problem) = validate_export_passphrase(&passphrase, &confirmation) {
            self.vault.notice = Some((problem, true));
            cx.notify();
            return;
        }
        let Some(service) = self.vault_service() else {
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.busy = Some("Exporting the vault…".into());
        self.vault.notice = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.export_to(&path, Some(&passphrase)) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.busy = None;
                this.vault_clear_field("vault-export-passphrase", cx);
                this.vault_clear_field("vault-export-confirm", cx);
                match outcome {
                    Ok(report) => {
                        this.vault.export_open = false;
                        let noun = if report.entries == 1 {
                            "entry"
                        } else {
                            "entries"
                        };
                        this.vault.notice = Some((
                            format!(
                                "Vault exported: {} ({} {}). You need that passphrase to import it on any computer.",
                                report.path, report.entries, noun
                            ),
                            false,
                        ));
                    }
                    Err(error) => this.vault.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    fn vault_toggle_import(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        self.vault.export_open = false;
        self.vault.add_open = false;
        self.vault.confirm_delete = None;
        self.vault.notice = None;
        self.vault_clear_field("vault-export-passphrase", cx);
        self.vault_clear_field("vault-export-confirm", cx);
        if self.vault.import_open {
            self.vault.import_open = false;
            self.vault.import_path = None;
            self.vault.import_confirm = false;
            self.vault_clear_field("vault-import-passphrase", cx);
            cx.notify();
            return;
        }
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let generation = self.vault.generation;
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await
                && let Some(path) = paths.first().cloned()
            {
                let _ = this.update(cx, |this, cx| {
                    if this.vault.generation == generation && this.vault.busy.is_none() {
                        this.vault_import_path(path, cx);
                    }
                });
            }
        }));
        cx.notify();
    }

    /// Shows the import form for a chosen export file. Kept separate from the
    /// native open dialog so tests can drive the real flow deterministically.
    pub(in crate::settings) fn vault_import_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        self.vault.export_open = false;
        self.vault.add_open = false;
        self.vault.confirm_delete = None;
        self.vault.import_open = true;
        self.vault.import_path = Some(path);
        self.vault.import_confirm = false;
        self.vault.notice = None;
        self.vault_clear_field("vault-export-passphrase", cx);
        self.vault_clear_field("vault-export-confirm", cx);
        self.vault_clear_field("vault-import-passphrase", cx);
        cx.notify();
    }

    fn vault_import_review(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let Some(path) = self.vault.import_path.clone() else {
            self.vault.notice = Some(("Choose an encrypted vault export first.".into(), true));
            cx.notify();
            return;
        };
        if !path.is_file() {
            self.vault.notice = Some((
                format!(
                    "Cannot read {}: choose an encrypted vault export.",
                    path.display()
                ),
                true,
            ));
            cx.notify();
            return;
        }
        let passphrase = self.vault_value("vault-import-passphrase", cx);
        if let Err(problem) = validate_import_passphrase(&passphrase) {
            self.vault.notice = Some((problem, true));
            cx.notify();
            return;
        }
        self.vault.import_confirm = true;
        self.vault.notice = None;
        cx.notify();
    }

    fn vault_import_confirm_cancel(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        self.vault.import_confirm = false;
        cx.notify();
    }

    fn vault_import_apply(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let Some(path) = self.vault.import_path.clone() else {
            self.vault.import_confirm = false;
            self.vault.notice = Some(("Choose an encrypted vault export first.".into(), true));
            cx.notify();
            return;
        };
        let passphrase = self.vault_value("vault-import-passphrase", cx);
        if let Err(problem) = validate_import_passphrase(&passphrase) {
            self.vault.import_confirm = false;
            self.vault.notice = Some((problem, true));
            cx.notify();
            return;
        }
        let Some(service) = self.vault_service() else {
            self.vault.import_confirm = false;
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.busy = Some("Importing vault entries…".into());
        self.vault.notice = None;
        self.vault.import_confirm = false;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.import_from(&path, Some(&passphrase)) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.busy = None;
                this.vault_clear_field("vault-import-passphrase", cx);
                match outcome {
                    Ok(report) => {
                        this.vault.import_open = false;
                        this.vault.import_path = None;
                        this.vault.import_confirm = false;
                        this.vault.notice = Some((
                            format!(
                                "Vault imported: {} added, {} already in the vault ({} in the export).",
                                report.added, report.skipped, report.total
                            ),
                            false,
                        ));
                        this.refresh_vault(cx);
                    }
                    Err(error) => {
                        this.vault.import_confirm = false;
                        this.vault.notice = Some((error, true));
                    }
                }
                cx.notify();
            });
        }));
    }

    fn vault_passphrase_group(&mut self, create: bool, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.vault.busy.is_some();
        let mut rows = Vec::new();
        let passphrase = self.vault_field("vault-passphrase", cx);
        let submit = primary_button(
            "vault-passphrase-submit",
            if create { "Create vault" } else { "Unlock" },
            busy,
        )
        .on_click(cx.listener(move |this, _, _, cx| this.vault_submit_passphrase(create, cx)))
        .into_any_element();
        let field = |input: AnyElement| div().w(px(240.)).child(input).into_any_element();
        let first = vec![field(passphrase.into_any_element())];
        if create {
            rows.push(self.row(None, true, "Passphrase", None, first));
            let confirm = self.vault_field("vault-passphrase-confirm", cx);
            rows.push(self.row(
                None,
                false,
                "Repeat it",
                None,
                vec![field(confirm.into_any_element()), submit],
            ));
        } else {
            let mut controls = first;
            controls.push(submit);
            rows.push(self.row(None, true, "Passphrase", None, controls));
        }
        let (title, detail, footer) = if create {
            (
                "Protect your vault",
                "This session has no system keyring, so a passphrase encrypts your secrets.",
                "You type it once each time Native Code starts. It is never saved, and nobody can recover it.",
            )
        } else {
            (
                "Unlock your vault",
                "Your secrets are encrypted with your master passphrase.",
                "It stays unlocked until Native Code closes. The passphrase is never saved.",
            )
        };
        self.group(
            None,
            true,
            titled(title, detail),
            Some(footer.into()),
            None,
            rows,
        )
    }

    fn vault_add_form(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let busy = self.vault.busy.is_some();
        let kinds = div()
            .id("vault-add-kind")
            .role(Role::RadioGroup)
            .aria_label("Entry kind")
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .children(EntryKind::ALL.into_iter().map(|kind| {
                let selected = self.vault.add_kind == kind;
                secondary_button(
                    SharedString::from(format!("vault-kind-{}", kind.id())),
                    kind.label(),
                    false,
                    false,
                )
                .debug_selector(move || format!("vault-kind-{}", kind.id()))
                .role(Role::RadioButton)
                .aria_selected(selected)
                .when(selected, |d| d.bg(content(0.16)).text_color(content(1.)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.vault.add_kind = kind;
                    cx.notify();
                }))
            }));
        vec![
            labelled("Name", self.vault_field("vault-add-name", cx)).into_any_element(),
            labelled("Kind", kinds).into_any_element(),
            labelled(
                titled(
                    "Value",
                    "Encrypted before it is saved, and never shown again.",
                ),
                self.vault_field("vault-add-value", cx),
            )
            .into_any_element(),
            labelled("Notes", self.vault_field("vault-add-notes", cx)).into_any_element(),
            labelled("Tags", self.vault_field("vault-add-tags", cx)).into_any_element(),
            form_actions(vec![
                secondary_button("vault-add-cancel", "Cancel", false, busy)
                    .on_click(cx.listener(|this, _, _, cx| this.vault_toggle_add(cx)))
                    .into_any_element(),
                primary_button("vault-add-save", "Save", busy)
                    .aria_label("Save to vault")
                    .on_click(cx.listener(|this, _, _, cx| this.vault_add_entry(cx)))
                    .into_any_element(),
            ]),
        ]
    }

    fn vault_entry_row(
        &self,
        ix: usize,
        entry: &EntryView,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, name) = (entry.id.clone(), entry.name.clone());
        let confirming = self.vault.confirm_delete.as_deref() == Some(entry.id.as_str());
        let mut facts = vec![entry.kind.label().to_owned()];
        if !entry.notes.trim().is_empty() {
            facts.push(entry.notes.trim().to_owned());
        }
        if !entry.tags.is_empty() {
            facts.push(entry.tags.join(", "));
        }
        let delete = {
            let (id, selector) = (id.clone(), format!("vault-delete-{id}"));
            icon_action(
                SharedString::from(selector.clone()),
                format!("Delete {name}"),
                "trash",
                28.,
                14.,
                0.5,
                busy,
            )
            .debug_selector(move || selector.clone())
            .when(!busy, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| {
                    this.vault.confirm_delete = Some(id.clone());
                    this.vault.add_open = false;
                    cx.notify();
                }))
            })
            .into_any_element()
        };
        let selector = format!("settings-vault-row-{id}");
        div()
            .id(SharedString::from(format!("vault-row-{id}")))
            .debug_selector(move || selector.clone())
            .child(
                self.row_with(
                    None,
                    ix == 0,
                    Some(
                        mark(icon(kind_icon(entry.kind), 15.).text_color(content(0.65)))
                            .into_any_element(),
                    ),
                    name.clone(),
                    Some(facts.join(" · ").into()),
                    vec![delete],
                ),
            )
            .when(confirming, |d| {
                let cancel = secondary_button(
                    SharedString::from(format!("vault-cancel-delete-{id}")),
                    "Cancel",
                    false,
                    busy,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.vault.confirm_delete = None;
                    cx.notify();
                }))
                .into_any_element();
                let question = format!("Delete {name}? Whatever uses it stops working.");
                let accept = secondary_button(
                    SharedString::from(format!("vault-confirm-delete-{id}")),
                    "Delete",
                    true,
                    busy,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.vault_delete_entry(id.clone(), name.clone(), cx);
                }))
                .into_any_element();
                d.child(confirm(question, vec![cancel, accept]))
            })
            .into_any_element()
    }

    /// Add entry, beside the page's name.
    pub(super) fn vault_action(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let status = self.vault.status.as_ref()?;
        if status.locked || !status.initialized || status.migration_required {
            return None;
        }
        let busy = self.vault.busy.is_some();
        let button = if self.vault.add_open {
            secondary_button("vault-add-toggle", "Close", false, busy)
        } else {
            primary_button("vault-add-toggle", "Add entry", busy)
        };
        Some(
            button
                .on_click(cx.listener(|this, _, _, cx| this.vault_toggle_add(cx)))
                .into_any_element(),
        )
    }

    fn vault_entries_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.vault.busy.is_some();
        let query = self.vault.query.trim().to_lowercase();
        let entries: Vec<EntryView> = self
            .vault
            .entries
            .iter()
            .filter(|entry| {
                query.is_empty()
                    || entry.name.to_lowercase().contains(&query)
                    || entry.notes.to_lowercase().contains(&query)
                    || entry
                        .tags
                        .iter()
                        .any(|tag| tag.to_lowercase().contains(&query))
            })
            .cloned()
            .collect();
        let total = self.vault.entries.len();
        let rows = if total == 0 {
            vec![
                empty(
                    "square-lock",
                    "No secrets yet",
                    Some(
                        "Add an API key, password or token. Agents can also ask for one in chat."
                            .into(),
                    ),
                    None,
                )
                .into_any_element(),
            ]
        } else if entries.is_empty() {
            vec![note("No matching secrets")]
        } else {
            entries
                .iter()
                .enumerate()
                .map(|(ix, entry)| self.vault_entry_row(ix, entry, busy, cx))
                .collect()
        };
        let search = (total > 0).then(|| {
            let input = self.vault_input("vault-search", cx);
            search_box(input).w(px(200.)).into_any_element()
        });
        self.group(
            Some("vault-entries"),
            true,
            titled(
                "Secrets",
                "Values stay encrypted. Agents use them without ever seeing them.",
            ),
            None,
            search,
            rows,
        )
    }

    fn vault_tools(&self, status: &VaultStatusView, cx: &mut Context<Self>) -> AnyElement {
        let tools = self.toggle_row(
            "vault-tools",
            true,
            "Let agents ask for secrets",
            Some("You approve each request in the chat."),
            self.prefs.vault_enabled,
            cx,
            |p, on| p.vault_enabled = on,
        );
        let protection = self.row(
            None,
            false,
            titled(
                "Protection",
                format!("AES-256-GCM, {}. {}", protection_of(status), status.file),
            ),
            None,
            vec![match status.key_mode {
                Some(KeyMode::Passphrase) if status.migration_required => {
                    status_badge("Old passphrase", status_warn(), false)
                }
                Some(KeyMode::Passphrase) if status.locked => {
                    status_badge("Locked", status_warn(), false)
                }
                Some(_) if !status.locked => status_badge("Ready", status_ok(), false),
                None if !status.initialized => status_badge("Not set up", status_warn(), false),
                _ => status_badge("Unavailable", status_fail(), false),
            }],
        );
        self.group(None, false, "Agents", None, None, vec![tools, protection])
    }

    fn vault_portability_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.vault.busy.is_some();
        let export_button = secondary_button(
            "vault-export-open",
            if self.vault.export_open {
                "Close"
            } else {
                "Export…"
            },
            false,
            busy,
        )
        .debug_selector(|| "vault-export-open".into())
        .on_click(cx.listener(|this, _, _, cx| this.vault_toggle_export(cx)))
        .into_any_element();
        let import_button = secondary_button(
            "vault-import-open",
            if self.vault.import_open {
                "Close"
            } else {
                "Import…"
            },
            false,
            busy,
        )
        .debug_selector(|| "vault-import-open".into())
        .on_click(cx.listener(|this, _, _, cx| this.vault_toggle_import(cx)))
        .into_any_element();
        let mut rows = vec![
            self.row(
                Some("vault-export"),
                true,
                "Export vault",
                Some(
                    "Saves every entry to an encrypted file protected by a passphrase you choose."
                        .into(),
                ),
                vec![export_button],
            ),
            self.row(
                Some("vault-import"),
                false,
                "Import vault",
                Some(
                    "Adds entries from an encrypted export; entries already present are kept."
                        .into(),
                ),
                vec![import_button],
            ),
        ];
        if self.vault.export_open {
            let passphrase = self.vault_field("vault-export-passphrase", cx);
            let confirmation = self.vault_field("vault-export-confirm", cx);
            let actions = form_actions(vec![
                secondary_button("vault-export-cancel", "Cancel", false, busy)
                    .debug_selector(|| "vault-export-cancel".into())
                    .on_click(cx.listener(|this, _, _, cx| this.vault_close_export(cx)))
                    .into_any_element(),
                primary_button("vault-export-save", "Choose file and export…", busy)
                    .debug_selector(|| "vault-export-save".into())
                    .on_click(cx.listener(|this, _, _, cx| this.vault_export_choose(cx)))
                    .into_any_element(),
            ]);
            rows.push(
                div()
                    .border_t_1()
                    .border_color(content(0.05))
                    .child(form(vec![
                        labelled(
                            titled(
                                "Export passphrase",
                                "At least 8 characters. You will need it to import this export.",
                            ),
                            passphrase,
                        )
                        .into_any_element(),
                        labelled(
                            titled("Confirm passphrase", "Type the export passphrase again."),
                            confirmation,
                        )
                        .into_any_element(),
                        actions,
                    ]))
                    .into_any_element(),
            );
        }
        if self.vault.import_open
            && let Some(path) = self.vault.import_path.clone()
        {
            let passphrase = self.vault_field("vault-import-passphrase", cx);
            let file_name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let mut fields = vec![
                labelled(
                    "Export file",
                    div()
                        .debug_selector(|| "vault-import-file".into())
                        .text_size(px(12.5))
                        .line_height(px(18.))
                        .text_color(content(0.8))
                        .child(path.display().to_string()),
                )
                .into_any_element(),
                labelled(
                    titled(
                        "Export passphrase",
                        "The passphrase that protected the export you chose.",
                    ),
                    passphrase,
                )
                .into_any_element(),
            ];
            if self.vault.import_confirm {
                let cancel = secondary_button("vault-import-confirm-cancel", "Cancel", false, busy)
                    .debug_selector(|| "vault-import-confirm-cancel".into())
                    .on_click(cx.listener(|this, _, _, cx| this.vault_import_confirm_cancel(cx)))
                    .into_any_element();
                let apply = primary_button("vault-import-apply", "Import", busy)
                    .debug_selector(|| "vault-import-apply".into())
                    .on_click(cx.listener(|this, _, _, cx| this.vault_import_apply(cx)))
                    .into_any_element();
                fields.push(
                    div()
                        .id("vault-import-confirm")
                        .debug_selector(|| "vault-import-confirm".into())
                        .rounded_lg()
                        .bg(content(0.04))
                        .px_3()
                        .py_3()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .min_w(px(200.))
                                .flex_1()
                                .text_size(px(12.5))
                                .line_height(px(18.))
                                .text_color(content(0.8))
                                .child(format!(
                                    "Import the entries from {file_name}? Entries already in this vault are kept; new ones are added."
                                )),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(cancel)
                                .child(apply),
                        )
                        .into_any_element(),
                );
            } else {
                fields.push(form_actions(vec![
                    secondary_button("vault-import-cancel", "Cancel", false, busy)
                        .debug_selector(|| "vault-import-cancel".into())
                        .on_click(cx.listener(|this, _, _, cx| this.vault_close_import(cx)))
                        .into_any_element(),
                    primary_button("vault-import-review", "Review import", busy)
                        .debug_selector(|| "vault-import-review".into())
                        .on_click(cx.listener(|this, _, _, cx| this.vault_import_review(cx)))
                        .into_any_element(),
                ]));
            }
            rows.push(
                div()
                    .border_t_1()
                    .border_color(content(0.05))
                    .child(form(fields))
                    .into_any_element(),
            );
        }
        self.group(
            Some("vault-portability"),
            false,
            titled(
                "Move your vault",
                "Encrypted export and import for this vault.",
            ),
            Some(VAULT_PORTABILITY_HINT.into()),
            None,
            rows,
        )
    }

    fn vault_migration_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.vault.busy.is_some();
        let passphrase = self.vault_field("vault-migrate-passphrase", cx);
        self.group(
            None,
            true,
            titled(
                "Update your vault",
                "Your entries stay as they are and an encrypted copy is kept. The passphrase is never saved.",
            ),
            Some("Enter the old passphrase once; Windows protects the vault from then on.".into()),
            None,
            vec![self.row(
                None,
                true,
                "Passphrase",
                None,
                vec![
                    div().w(px(240.)).child(passphrase).into_any_element(),
                    primary_button("vault-migrate-submit", "Update", busy)
                        .on_click(cx.listener(|this, _, _, cx| this.vault_migrate(cx)))
                        .into_any_element(),
                ],
            )],
        )
    }

    pub(in crate::settings) fn vault_page(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut page: Vec<AnyElement> = Vec::new();
        if let Some((message, error)) = self.vault.notice.clone() {
            page.push(notice(
                "vault-notice",
                if error { Tone::Bad } else { Tone::Good },
                message,
                None,
            ));
        }
        if let Some(busy) = self.vault.busy.clone() {
            page.push(notice("vault-busy", Tone::Info, busy, None));
        }
        if self.vault_service().is_none() {
            page.push(self.lead(vec![note("The vault is not available on this PC.")]));
            return page;
        }
        let Some(status) = self.vault.status.clone() else {
            page.push(self.lead(vec![loading("Opening the vault…")]));
            return page;
        };
        if status.migration_required {
            page.push(self.vault_migration_group(cx));
            page.push(self.vault_tools(&status, cx));
        } else if status.needs_passphrase()
            || (!status.initialized && KeyMode::SYSTEM == KeyMode::Keyring)
        {
            // Why the system keyring could not keep the vault (locked keychain,
            // no Secret Service): the form offers the passphrase instead.
            if let Some(reason) = status.notice.as_ref().filter(|_| !status.initialized) {
                page.push(notice("vault-notice", Tone::Bad, reason.clone(), None));
            }
            page.push(self.vault_passphrase_group(!status.initialized, cx));
            page.push(self.vault_tools(&status, cx));
        } else if status.locked || !status.initialized {
            let message = status.notice.clone().unwrap_or_else(|| {
                if status.locked {
                    "The vault could not be unlocked for this account.".into()
                } else {
                    "The vault has not been created yet.".into()
                }
            });
            page.push(self.lead(vec![self.row(
                None,
                true,
                "Vault",
                Some(message.into()),
                vec![status_badge("Unavailable", status_fail(), false)],
            )]));
        } else {
            if self.vault.add_open {
                let fields = self.vault_add_form(cx);
                page.push(card().mb(px(30.)).child(form(fields)).into_any_element());
            }
            page.push(self.vault_entries_group(cx));
            page.push(self.vault_tools(&status, cx));
            page.push(self.vault_portability_group(cx));
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Preferences, SettingsContext};
    use gpui::{
        Bounds, TestAppContext, VisualTestContext, WindowBounds, WindowHandle, WindowOptions,
        point, size,
    };

    #[test]
    fn field_specs_flag_the_secret_value_and_migration_passphrase() {
        let mut keys = std::collections::HashSet::new();
        for key in [
            "vault-search",
            "vault-add-name",
            "vault-add-value",
            "vault-add-notes",
            "vault-add-tags",
            "vault-migrate-passphrase",
            "vault-passphrase",
            "vault-passphrase-confirm",
            "vault-export-passphrase",
            "vault-export-confirm",
            "vault-import-passphrase",
        ] {
            assert!(keys.insert(key), "duplicate field key {key}");
        }
        assert!(vault_field_spec("vault-add-value").2);
        assert!(vault_field_spec("vault-migrate-passphrase").2);
        assert!(vault_field_spec("vault-passphrase").2);
        assert!(vault_field_spec("vault-passphrase-confirm").2);
        assert!(vault_field_spec("vault-export-passphrase").2);
        assert!(vault_field_spec("vault-export-confirm").2);
        assert!(vault_field_spec("vault-import-passphrase").2);
        assert!(!vault_field_spec("vault-add-name").2);
        assert!(!vault_field_spec("vault-search").2);
        // Only the export/import passphrase fields are added: the old v1
        // unlock/auto-lock/change-master controls stay out of the page.
        assert!(!keys.contains("vault-unlock-passphrase"));
        assert!(!keys.contains("vault-change-current"));
        assert!(!keys.contains("vault-auto-lock"));
        assert_eq!(
            vault_field_spec("vault-export-passphrase").0,
            "Export passphrase"
        );
        assert_eq!(
            vault_field_spec("vault-import-passphrase").0,
            "Export passphrase"
        );
    }

    #[test]
    fn export_and_import_passphrases_are_validated_before_use() {
        assert!(
            validate_export_passphrase("", "")
                .unwrap_err()
                .contains("Enter")
        );
        assert!(
            validate_export_passphrase("short", "short")
                .unwrap_err()
                .contains("at least 8")
        );
        let mismatch =
            validate_export_passphrase("long-enough-one", "long-enough-two").unwrap_err();
        assert!(mismatch.contains("different"), "{mismatch}");
        assert!(validate_export_passphrase("long-enough-one", "long-enough-one").is_ok());
        assert!(validate_import_passphrase("").is_err());
        assert!(validate_import_passphrase("short").is_err());
        assert!(validate_import_passphrase("export-passphrase").is_ok());
    }

    #[test]
    fn tags_split_on_commas() {
        assert_eq!(vault_tags("a, b ,,c"), vec!["a", "b", "c"]);
        assert!(vault_tags("  ").is_empty());
    }

    fn vault_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nc-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn unlocked_test_vault(root: &std::path::Path) -> Arc<VaultService> {
        let service = Arc::new(VaultService::start(root.join("vault")).unwrap());
        let master = "master-test-passphrase";
        service
            .initialize(KeyMode::Passphrase, Some(master))
            .unwrap();
        // On Windows a passphrase vault is the legacy mode; the page only
        // offers the unlocked vault controls after the one-time migration.
        #[cfg(windows)]
        if service.status().migration_required {
            service.migrate_passphrase_to_dpapi(master).unwrap();
        }
        service
    }

    fn test_entry(name: &str, value: &str) -> EntryInput {
        EntryInput {
            name: name.into(),
            kind: EntryKind::ApiKey,
            value: Some(value.into()),
            notes: "fixture".into(),
            tags: Vec::new(),
            scope: Scope::Global,
        }
    }

    fn vault_window(
        cx: &mut TestAppContext,
        service: Arc<VaultService>,
    ) -> WindowHandle<SettingsView> {
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(1200.), px(1400.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|cx| {
                        let mut view = SettingsView::new(
                            Section::Vault,
                            Preferences::default(),
                            SettingsContext {
                                vault: Some(service),
                                ..Default::default()
                            },
                            cx,
                        );
                        view.discovery_task = None;
                        view.discovery_loading = false;
                        view
                    })
                },
            )
            .unwrap()
        });
        cx.refresh().unwrap();
        cx.run_until_parked();
        window
    }

    fn vault_settle(visual: &mut VisualTestContext) {
        for _ in 0..6 {
            visual.run_until_parked();
        }
    }

    fn vault_click(visual: &mut VisualTestContext, selector: &'static str) {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} should be rendered"));
        visual.simulate_click(bounds.center(), Default::default());
        visual.run_until_parked();
    }

    #[gpui::test]
    fn vault_page_exports_with_a_masked_confirmed_passphrase(cx: &mut TestAppContext) {
        let root = vault_temp_dir("vault-ui-export");
        let service = unlocked_test_vault(&root);
        service
            .add_entry(test_entry("OpenAI", "fixture-value-1"))
            .unwrap();
        let archive = root.join("exported-vault.ncv");
        let window = vault_window(cx, service.clone());
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        vault_settle(visual);

        window
            .update(visual, |view, _, cx| {
                assert!(
                    view.vault
                        .status
                        .as_ref()
                        .is_some_and(|status| status.initialized),
                    "the injected vault should be ready"
                );
                assert!(!view.vault.loading);
                assert!(!view.vault.export_open);
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();
        for selector in [
            "settings-group-vault-portability",
            "vault-export-open",
            "vault-import-open",
        ] {
            assert!(
                visual.debug_bounds(selector).is_some(),
                "{selector} should be rendered"
            );
        }
        // Unlock/change-master controls are still not shown on an unlocked vault.
        assert!(visual.debug_bounds("settings-vault-passphrase").is_none());
        assert!(
            visual
                .debug_bounds("settings-vault-export-passphrase")
                .is_none()
        );

        vault_click(visual, "vault-export-open");
        for selector in [
            "settings-vault-export-passphrase",
            "settings-vault-export-confirm",
            "vault-export-save",
            "vault-export-cancel",
        ] {
            assert!(
                visual.debug_bounds(selector).is_some(),
                "{selector} should be rendered"
            );
        }

        // Short passphrases are rejected before any file is written.
        window
            .update(visual, |view, _, cx| {
                for (key, text) in [
                    ("vault-export-passphrase", "short"),
                    ("vault-export-confirm", "short"),
                ] {
                    view.fields
                        .get(key)
                        .unwrap()
                        .update(cx, |input, cx| input.set_text(text.into(), cx));
                }
                view.vault_export_to(archive.clone(), cx);
                cx.notify();
            })
            .unwrap();
        vault_settle(visual);
        window
            .update(visual, |view, _, cx| {
                assert!(view.vault.busy.is_none());
                assert!(view.vault.export_open);
                assert!(
                    view.vault
                        .notice
                        .as_ref()
                        .is_some_and(|(message, error)| *error && message.contains("at least 8")),
                    "notice: {:?}",
                    view.vault.notice
                );
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();
        assert!(visual.debug_bounds("vault-notice").is_some());
        assert!(!archive.exists());

        // A mismatched confirmation is rejected too.
        window
            .update(visual, |view, _, cx| {
                for (key, text) in [
                    ("vault-export-passphrase", "export-passphrase-one"),
                    ("vault-export-confirm", "export-passphrase-two"),
                ] {
                    view.fields
                        .get(key)
                        .unwrap()
                        .update(cx, |input, cx| input.set_text(text.into(), cx));
                }
                view.vault_export_to(archive.clone(), cx);
                cx.notify();
            })
            .unwrap();
        vault_settle(visual);
        window
            .update(visual, |view, _, cx| {
                assert!(view.vault.busy.is_none());
                assert!(
                    view.vault
                        .notice
                        .as_ref()
                        .is_some_and(|(message, error)| *error && message.contains("different")),
                    "notice: {:?}",
                    view.vault.notice
                );
                cx.notify();
            })
            .unwrap();
        assert!(!archive.exists());

        // The matching confirmation exports through the real vault service.
        window
            .update(visual, |view, _, cx| {
                view.fields
                    .get("vault-export-confirm")
                    .unwrap()
                    .update(cx, |input, cx| {
                        input.set_text("export-passphrase-one".into(), cx)
                    });
                view.vault_export_to(archive.clone(), cx);
                cx.notify();
            })
            .unwrap();
        vault_settle(visual);
        window
            .update(visual, |view, _, cx| {
                assert!(view.vault.busy.is_none());
                assert!(!view.vault.export_open);
                assert!(
                    view.vault
                        .notice
                        .as_ref()
                        .is_some_and(|(message, error)| !*error
                            && message.contains("Vault exported")
                            && message.contains("1 entry")),
                    "notice: {:?}",
                    view.vault.notice
                );
                assert!(
                    view.fields
                        .get("vault-export-passphrase")
                        .unwrap()
                        .read(cx)
                        .content
                        .is_empty()
                );
                assert!(
                    view.fields
                        .get("vault-export-confirm")
                        .unwrap()
                        .read(cx)
                        .content
                        .is_empty()
                );
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();
        assert!(visual.debug_bounds("vault-notice").is_some());
        assert!(
            visual
                .debug_bounds("settings-vault-export-passphrase")
                .is_none()
        );
        assert!(archive.is_file());
        let bytes = std::fs::read(&archive).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("native-code-vault-export"));
        assert!(!text.contains("export-passphrase-one"));
        assert!(!text.contains("fixture-value-1"));

        // The exported file really imports into a fresh vault with that passphrase.
        let other_root = vault_temp_dir("vault-ui-export-target");
        let other = unlocked_test_vault(&other_root);
        let imported = other
            .import_from(&archive, Some("export-passphrase-one"))
            .unwrap();
        assert_eq!(imported.added, 1);
        assert_eq!(imported.skipped, 0);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&other_root);
    }

    #[gpui::test]
    fn vault_page_imports_after_confirmation_and_reports_counts(cx: &mut TestAppContext) {
        let source_root = vault_temp_dir("vault-ui-import-source");
        let source = unlocked_test_vault(&source_root);
        source
            .add_entry(test_entry("Source", "fixture-value-source"))
            .unwrap();
        let export = source_root.join("shared-vault.ncv");
        source
            .export_to(&export, Some("export-passphrase"))
            .unwrap();
        let target_root = vault_temp_dir("vault-ui-import-target");
        let target = unlocked_test_vault(&target_root);
        target
            .add_entry(test_entry("Existing", "fixture-value-existing"))
            .unwrap();
        let window = vault_window(cx, target.clone());
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        vault_settle(visual);

        window
            .update(visual, |view, _, cx| {
                assert!(
                    view.vault
                        .status
                        .as_ref()
                        .is_some_and(|status| status.initialized)
                );
                assert_eq!(view.vault.entries.len(), 1);
                view.vault_import_path(export.clone(), cx);
                cx.notify();
            })
            .unwrap();
        vault_settle(visual);
        for selector in [
            "vault-import-file",
            "settings-vault-import-passphrase",
            "vault-import-review",
            "vault-import-cancel",
        ] {
            assert!(
                visual.debug_bounds(selector).is_some(),
                "{selector} should be rendered"
            );
        }
        assert!(visual.debug_bounds("vault-import-confirm").is_none());

        // A short passphrase is rejected and no confirmation is offered.
        window
            .update(visual, |view, _, cx| {
                view.fields
                    .get("vault-import-passphrase")
                    .unwrap()
                    .update(cx, |input, cx| input.set_text("short".into(), cx));
                view.vault_import_review(cx);
                cx.notify();
            })
            .unwrap();
        vault_settle(visual);
        window
            .update(visual, |view, _, cx| {
                assert!(!view.vault.import_confirm);
                assert!(
                    view.vault
                        .notice
                        .as_ref()
                        .is_some_and(|(message, error)| *error && message.contains("at least 8")),
                    "notice: {:?}",
                    view.vault.notice
                );
                view.fields
                    .get("vault-import-passphrase")
                    .unwrap()
                    .update(cx, |input, cx| {
                        input.set_text("wrong-passphrase".into(), cx)
                    });
                view.vault_import_review(cx);
                cx.notify();
            })
            .unwrap();
        vault_settle(visual);
        // Confirmation step renders before anything changes in the vault.
        for selector in [
            "vault-import-confirm",
            "vault-import-apply",
            "vault-import-confirm-cancel",
        ] {
            assert!(
                visual.debug_bounds(selector).is_some(),
                "{selector} should be rendered"
            );
        }
        assert!(visual.debug_bounds("vault-import-review").is_none());
        window
            .update(visual, |_, _, _| {
                assert_eq!(target.list(None, None, None).unwrap().len(), 1);
            })
            .unwrap();

        // Cancelling the confirmation leaves the vault untouched.
        vault_click(visual, "vault-import-confirm-cancel");
        window
            .update(visual, |view, _, cx| {
                assert!(!view.vault.import_confirm);
                assert!(view.vault.import_open);
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();
        assert!(visual.debug_bounds("vault-import-review").is_some());

        // Wrong passphrase at apply fails cleanly and keeps the form open.
        window
            .update(visual, |view, _, cx| {
                view.vault_import_review(cx);
                cx.notify();
            })
            .unwrap();
        vault_settle(visual);
        vault_click(visual, "vault-import-apply");
        vault_settle(visual);
        window
            .update(visual, |view, _, cx| {
                assert!(view.vault.busy.is_none());
                assert!(view.vault.import_open);
                assert!(!view.vault.import_confirm);
                assert!(
                    view.vault
                        .notice
                        .as_ref()
                        .is_some_and(|(message, error)| *error && message.contains("Incorrect")),
                    "notice: {:?}",
                    view.vault.notice
                );
                assert_eq!(target.list(None, None, None).unwrap().len(), 1);
                cx.notify();
            })
            .unwrap();

        // The right passphrase merges after confirmation and reports counts.
        window
            .update(visual, |view, _, cx| {
                view.fields
                    .get("vault-import-passphrase")
                    .unwrap()
                    .update(cx, |input, cx| {
                        input.set_text("export-passphrase".into(), cx)
                    });
                view.vault_import_review(cx);
                cx.notify();
            })
            .unwrap();
        vault_settle(visual);
        vault_click(visual, "vault-import-apply");
        vault_settle(visual);
        window
            .update(visual, |view, _, cx| {
                assert!(view.vault.busy.is_none());
                assert!(!view.vault.import_open);
                assert!(view.vault.import_path.is_none());
                assert!(
                    view.vault
                        .notice
                        .as_ref()
                        .is_some_and(|(message, error)| !*error
                            && message.contains("1 added")
                            && message.contains("0 already")
                            && message.contains("1 in the export")),
                    "notice: {:?}",
                    view.vault.notice
                );
                assert!(
                    view.fields
                        .get("vault-import-passphrase")
                        .unwrap()
                        .read(cx)
                        .content
                        .is_empty()
                );
                cx.notify();
            })
            .unwrap();
        vault_settle(visual);
        assert_eq!(target.list(None, None, None).unwrap().len(), 2);
        assert!(
            visual
                .debug_bounds("settings-vault-import-passphrase")
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&source_root);
        let _ = std::fs::remove_dir_all(&target_root);
    }
}
