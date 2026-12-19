//! Settings -> Vault: the encrypted secrets vault — create or unlock it, manage
//! entries, generate passwords, and export or import encrypted backups.
//!
//! All vault work runs on the background executor; the page keeps only entry
//! metadata (never values) plus the inputs the user is typing. A revealed
//! value is shown once, behind an explicit confirmation, and is never logged.
use super::super::widgets::{note, primary_button, secondary_button, status_badge};
use super::super::{Section, SettingsView};
use crate::input::Input;
use crate::theme::*;
use gpui::{
    AnyElement, ClipboardItem, Context, Div, Entity, FontWeight, MouseButton, Role, SharedString,
    Task, Window, div, prelude::*, px, rgb,
};
use native_code_core::vault::{
    EntryInput, EntryKind, EntryView, GeneratorOptions, KeyMode, Scope, VaultService,
    VaultStatusView,
};
use std::{sync::Arc, time::Duration};

/// A secret the page holds transiently (a revealed value or a generated
/// password). Its `Debug` redacts the text, so no derived `Debug` up the
/// tree can ever print it.
pub(crate) struct SecretText(String);

impl std::fmt::Debug for SecretText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretText(••••)")
    }
}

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
    /// The periodic status poll while the page is open.
    pub poll: Option<Task<()>>,
    /// The entry the inline editor is open on.
    pub editing: Option<String>,
    /// A value revealed to the user, shown once in the modal.
    pub revealed: Option<(String, SecretText)>,
    /// The last generated password, until used or discarded.
    pub generated: Option<SecretText>,
    /// The add-entry form.
    pub add_open: bool,
    pub add_kind: EntryKind,
    pub add_scope: String,
    /// The edit form's kind and scope while the editor is open.
    pub edit_kind: EntryKind,
    pub edit_scope: String,
    /// Password generator options.
    pub generator: GeneratorOptions,
    /// The key mode chosen in the creation card.
    pub create_mode: KeyMode,
    /// The client-side filter over the loaded entries.
    pub query: String,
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
            poll: None,
            editing: None,
            revealed: None,
            generated: None,
            add_open: false,
            add_kind: EntryKind::ApiKey,
            add_scope: "global".into(),
            edit_kind: EntryKind::ApiKey,
            edit_scope: "global".into(),
            generator: GeneratorOptions::default(),
            create_mode: KeyMode::Dpapi,
            query: String::new(),
        }
    }
}

fn service() -> Option<Arc<VaultService>> {
    native_code_core::vault::global()
}

/// The status and the entry metadata, read on a background thread. `status()`
/// runs the auto-lock check, so reading it also locks an idle vault.
fn vault_snapshot(service: &VaultService) -> (VaultStatusView, Vec<EntryView>) {
    let status = service.status();
    let entries = if status.initialized && !status.locked {
        service.list(None, None, None).unwrap_or_default()
    } else {
        Vec::new()
    };
    (status, entries)
}

fn vault_kind_options() -> Vec<(String, SharedString, Option<AnyElement>)> {
    EntryKind::ALL
        .into_iter()
        .map(|kind| (kind.id().to_owned(), kind.label().into(), None))
        .collect()
}

fn vault_scope(value: &str) -> Scope {
    if value == "global" {
        Scope::Global
    } else {
        Scope::Project(value.to_owned())
    }
}

fn vault_scope_value(scope: &Scope) -> String {
    match scope {
        Scope::Global => "global".into(),
        Scope::Project(path) => path.clone(),
    }
}

fn vault_scope_label(scope: &Scope) -> String {
    match scope {
        Scope::Global => "Global".into(),
        Scope::Project(path) => format!("Project: {path}"),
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
        "vault-create-passphrase" => ("Master passphrase", "Choose a master passphrase", true),
        "vault-unlock-passphrase" => ("Master passphrase", "Your master passphrase", true),
        "vault-search" => ("Search entries", "Filter by name, notes or tag", false),
        "vault-add-name" => ("Name", "e.g. OpenAI production", false),
        "vault-add-value" => ("Value", "Secret value", true),
        "vault-add-notes" => ("Notes", "Optional notes", false),
        "vault-add-tags" => ("Tags", "tag1, tag2", false),
        "vault-edit-name" => ("Name", "Entry name", false),
        "vault-edit-value" => ("New value", "Leave empty to keep the current value", true),
        "vault-edit-notes" => ("Notes", "Optional notes", false),
        "vault-edit-tags" => ("Tags", "tag1, tag2", false),
        "vault-gen-length" => ("Length", "8-128", false),
        "vault-export-passphrase" => (
            "Export passphrase",
            "Optional; makes the export portable",
            true,
        ),
        "vault-import-passphrase" => ("Import passphrase", "If the export has one", true),
        "vault-change-current" => ("Current passphrase", "Your current master passphrase", true),
        "vault-change-next" => ("New passphrase", "The new master passphrase", true),
        _ => ("Value", "Value", false),
    }
}

impl SettingsView {
    /// Reads the status once the page exists and, while the section is open,
    /// polls it so the auto-lock check runs on the UI timer too.
    pub(in crate::settings) fn watch_vault(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Vault {
            self.vault.poll = None;
            return;
        }
        self.refresh_vault(cx);
        self.vault.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(15))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if this.section != Section::Vault {
                        return false;
                    }
                    this.poll_vault(cx);
                    true
                });
                if !alive.unwrap_or(false) {
                    break;
                }
            }
        }));
    }

    pub(in crate::settings) fn leave_vault(&mut self, cx: &mut Context<Self>) {
        self.vault.generation += 1;
        self.vault.task = None;
        self.vault.poll = None;
        self.vault.loading = false;
        self.vault.busy = None;
        self.vault.editing = None;
        self.vault.revealed = None;
        self.vault.generated = None;
        self.vault.add_open = false;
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
        let Some(service) = service() else {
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

    /// Quiet refresh from the poll timer: applies only while no operation has
    /// bumped the generation since the read started.
    fn poll_vault(&mut self, cx: &mut Context<Self>) {
        let Some(service) = service() else {
            return;
        };
        let generation = self.vault.generation;
        let work = cx
            .background_executor()
            .spawn(async move { vault_snapshot(&service) });
        cx.spawn(async move |this, cx| {
            let (status, entries) = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.status = Some(status);
                this.vault.entries = entries;
                cx.notify();
            });
        })
        .detach();
    }

    /// The cached input for a key, created on first use like sandbox.rs does.
    fn vault_input(&mut self, key: &'static str, cx: &mut Context<Self>) -> Entity<Input> {
        match self.fields.get(key) {
            Some(input) => input.clone(),
            None => {
                let (label, placeholder, secret) = vault_field_spec(key);
                let initial =
                    (key == "vault-gen-length").then(|| self.vault.generator.length.to_string());
                let input = cx.new(|cx| {
                    let mut input = Input::field(label, placeholder, content(0.35), cx);
                    input.set_font_size(12.);
                    input.set_secret(secret);
                    if let Some(text) = initial {
                        input.set_text(text, cx);
                    }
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

    fn vault_field(&mut self, key: &'static str, cx: &mut Context<Self>) -> Div {
        let input = self.vault_input(key, cx);
        let selector = format!("settings-{key}");
        div()
            .debug_selector(move || selector.clone())
            .w(px(260.))
            .h(px(30.))
            .flex()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(content(0.12))
            .bg(content(0.03))
            .px(px(8.))
            .child(input)
    }

    fn vault_value(&self, key: &str, cx: &Context<Self>) -> String {
        self.fields
            .get(key)
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_default()
    }

    fn vault_set_field(&mut self, key: &'static str, text: &str, cx: &mut Context<Self>) {
        let input = self.vault_input(key, cx);
        input.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
    }

    fn vault_clear_field(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(input) = self.fields.get(key) {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
    }

    fn vault_scope_options(
        &self,
        current: &str,
    ) -> Vec<(String, SharedString, Option<AnyElement>)> {
        let mut options: Vec<(String, SharedString, Option<AnyElement>)> =
            vec![("global".to_owned(), SharedString::from("Global"), None)];
        for (path, label) in &self.ctx.projects {
            options.push((
                path.clone(),
                SharedString::from(label.clone()),
                Some(icon("folder", 14.).into_any_element()),
            ));
        }
        // Keep the current value selectable even when its project is not listed.
        if current != "global" && !options.iter().any(|(value, _, _)| value == current) {
            options.push((current.to_owned(), SharedString::from(current), None));
        }
        options
    }

    fn vault_initialize(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let mode = self.vault.create_mode;
        let passphrase = if mode == KeyMode::Passphrase {
            let text = self.vault_value("vault-create-passphrase", cx);
            if text.is_empty() {
                self.vault.notice = Some((
                    "Choose a master passphrase to protect this vault.".into(),
                    true,
                ));
                cx.notify();
                return;
            }
            Some(text)
        } else {
            None
        };
        let Some(service) = service() else {
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.busy = Some("Creating the vault…".into());
        self.vault.notice = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.initialize(mode, passphrase.as_deref()) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.busy = None;
                match outcome {
                    Ok(()) => {
                        this.vault.notice = Some(("Vault created and unlocked.".into(), false));
                        this.vault_clear_field("vault-create-passphrase", cx);
                        this.refresh_vault(cx);
                    }
                    Err(error) => this.vault.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    fn vault_unlock(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let passphrase = match self
            .vault
            .status
            .as_ref()
            .and_then(|status| status.key_mode)
        {
            Some(KeyMode::Passphrase) => {
                let text = self.vault_value("vault-unlock-passphrase", cx);
                if text.is_empty() {
                    self.vault.notice = Some(("Enter the master passphrase.".into(), true));
                    cx.notify();
                    return;
                }
                Some(text)
            }
            _ => None,
        };
        let Some(service) = service() else {
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.busy = Some("Unlocking the vault…".into());
        self.vault.notice = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.unlock(passphrase.as_deref()) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.busy = None;
                match outcome {
                    Ok(()) => {
                        this.vault.notice = Some(("Vault unlocked.".into(), false));
                        this.vault_clear_field("vault-unlock-passphrase", cx);
                        this.refresh_vault(cx);
                    }
                    Err(error) => this.vault.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    fn vault_lock(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            return;
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.busy = Some("Locking the vault…".into());
        self.vault.notice = None;
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            service.lock();
        });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.busy = None;
                this.vault.editing = None;
                this.vault.revealed = None;
                this.vault.generated = None;
                this.vault.notice = Some((
                    "Vault locked; secret values were wiped from memory.".into(),
                    false,
                ));
                this.refresh_vault(cx);
            });
        }));
    }

    fn vault_set_auto_lock(&mut self, value: &str, cx: &mut Context<Self>) {
        let Ok(minutes) = value.parse::<u64>() else {
            return;
        };
        if self.vault.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            return;
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.set_auto_lock_minutes(minutes) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                match outcome {
                    Ok(()) => this.refresh_vault(cx),
                    Err(error) => {
                        this.vault.notice = Some((error, true));
                        cx.notify();
                    }
                }
            });
        }));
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
            self.vault.notice = Some(("Provide the secret value.".into(), true));
            cx.notify();
            return;
        }
        let Some(service) = service() else {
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
            scope: vault_scope(&self.vault.add_scope),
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
                        this.vault.generated = None;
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

    fn vault_save_edit(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let Some(id) = self.vault.editing.clone() else {
            return;
        };
        let name = self.vault_value("vault-edit-name", cx).trim().to_owned();
        let value = self.vault_value("vault-edit-value", cx);
        let notes = self.vault_value("vault-edit-notes", cx);
        let tags = vault_tags(&self.vault_value("vault-edit-tags", cx));
        if name.is_empty() {
            self.vault.notice = Some(("Give the entry a name.".into(), true));
            cx.notify();
            return;
        }
        let Some(service) = service() else {
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        let input = EntryInput {
            name: name.clone(),
            kind: self.vault.edit_kind,
            // An empty value keeps the stored secret.
            value: if value.is_empty() { None } else { Some(value) },
            notes,
            tags,
            scope: vault_scope(&self.vault.edit_scope),
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.busy = Some(format!("Saving {name}…"));
        self.vault.notice = None;
        cx.notify();
        let entry_id = id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.update_entry(&entry_id, input) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.busy = None;
                match outcome {
                    Ok(_) => {
                        this.vault.notice = Some((format!("{name} updated."), false));
                        this.vault.editing = None;
                        for key in [
                            "vault-edit-name",
                            "vault-edit-value",
                            "vault-edit-notes",
                            "vault-edit-tags",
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

    fn vault_delete_entry(&mut self, id: String, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.busy = Some("Deleting the entry…".into());
        self.vault.notice = None;
        cx.notify();
        let entry_id = id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.delete_entry(&entry_id) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.busy = None;
                match outcome {
                    Ok(()) => {
                        this.vault.notice = Some(("Entry deleted.".into(), false));
                        if this.vault.editing.as_deref() == Some(id.as_str()) {
                            this.vault.editing = None;
                        }
                        this.refresh_vault(cx);
                    }
                    Err(error) => this.vault.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    fn vault_reveal_entry(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.busy = Some(format!("Revealing {name}…"));
        self.vault.notice = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.reveal(&id) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.busy = None;
                match outcome {
                    Ok(value) => {
                        // Shown once, in the modal; never logged or persisted.
                        this.vault.revealed = Some((name, SecretText(value.as_str().to_owned())));
                    }
                    Err(error) => this.vault.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    fn vault_generate(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        let length = self
            .vault_value("vault-gen-length", cx)
            .trim()
            .parse::<usize>()
            .unwrap_or(self.vault.generator.length)
            .clamp(8, 128);
        let options = GeneratorOptions {
            length,
            ..self.vault.generator.clone()
        };
        self.vault.generator.length = length;
        self.vault.generation += 1;
        let generation = self.vault.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.generate_password(&options) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                match outcome {
                    Ok(password) => this.vault.generated = Some(SecretText(password)),
                    Err(error) => this.vault.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    fn vault_use_generated(&mut self, cx: &mut Context<Self>) {
        let Some(SecretText(password)) = self.vault.generated.take() else {
            return;
        };
        self.vault.add_open = true;
        self.vault_set_field("vault-add-value", &password, cx);
        cx.notify();
    }

    fn vault_change_passphrase(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let current = self.vault_value("vault-change-current", cx);
        let next = self.vault_value("vault-change-next", cx);
        if current.is_empty() || next.is_empty() {
            self.vault.notice = Some((
                "Enter the current and the new master passphrase.".into(),
                true,
            ));
            cx.notify();
            return;
        }
        let Some(service) = service() else {
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        self.vault.generation += 1;
        let generation = self.vault.generation;
        self.vault.busy = Some("Changing the passphrase…".into());
        self.vault.notice = None;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.change_passphrase(&current, &next) });
        self.vault.task = Some(cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.vault.generation != generation {
                    return;
                }
                this.vault.busy = None;
                match outcome {
                    Ok(()) => {
                        this.vault.notice = Some(("Master passphrase changed.".into(), false));
                        this.vault_clear_field("vault-change-current", cx);
                        this.vault_clear_field("vault-change-next", cx);
                    }
                    Err(error) => this.vault.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    fn vault_export(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        let passphrase = self.vault_value("vault-export-passphrase", cx);
        let passphrase = if passphrase.trim().is_empty() {
            None
        } else {
            Some(passphrase)
        };
        let directory = self
            .vault
            .status
            .as_ref()
            .and_then(|status| {
                std::path::Path::new(&status.file)
                    .parent()
                    .map(|parent| parent.to_path_buf())
            })
            .unwrap_or_else(std::env::temp_dir);
        let picker = cx.prompt_for_new_path(&directory, Some("vault-export.ncv"));
        self.vault.busy = Some("Choose where to save the export…".into());
        self.vault.notice = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = match picker.await {
                Ok(Ok(Some(path))) => {
                    let work = cx
                        .background_executor()
                        .spawn(async move { service.export_to(&path, passphrase.as_deref()) });
                    Some(work.await)
                }
                Ok(Ok(None)) => None,
                _ => Some(Err("Could not open the file picker.".to_owned())),
            };
            let _ = this.update(cx, |this, cx| {
                this.vault.busy = None;
                if let Some(outcome) = outcome {
                    match outcome {
                        Ok(report) => {
                            this.vault.notice = Some((
                                format!(
                                    "Exported {} entries to {} ({}).",
                                    report.entries,
                                    report.path,
                                    report.key_mode.label()
                                ),
                                false,
                            ));
                            this.vault_clear_field("vault-export-passphrase", cx);
                        }
                        Err(error) => this.vault.notice = Some((error, true)),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn vault_import(&mut self, cx: &mut Context<Self>) {
        if self.vault.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.vault.notice = Some(("The vault service is unavailable.".into(), true));
            cx.notify();
            return;
        };
        let passphrase = self.vault_value("vault-import-passphrase", cx);
        let passphrase = if passphrase.trim().is_empty() {
            None
        } else {
            Some(passphrase)
        };
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a vault export".into()),
        });
        self.vault.busy = Some("Choose an export to import…".into());
        self.vault.notice = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = match picker.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    let path = paths[0].clone();
                    let work = cx
                        .background_executor()
                        .spawn(async move { service.import_from(&path, passphrase.as_deref()) });
                    Some(work.await)
                }
                Ok(Ok(_)) => None,
                _ => Some(Err("Could not open the file picker.".to_owned())),
            };
            let _ = this.update(cx, |this, cx| {
                this.vault.busy = None;
                if let Some(outcome) = outcome {
                    match outcome {
                        Ok(report) => {
                            this.vault.notice = Some((
                                format!(
                                    "Imported {} of {} entries ({} skipped).",
                                    report.added, report.total, report.skipped
                                ),
                                false,
                            ));
                            this.vault_clear_field("vault-import-passphrase", cx);
                            this.refresh_vault(cx);
                        }
                        Err(error) => this.vault.notice = Some((error, true)),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn vault_create_card(
        &mut self,
        status: &VaultStatusView,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.vault.busy.is_some();
        let mode = self.vault.create_mode;
        let mut children: Vec<AnyElement> = Vec::new();
        let mode_select = self.select(
            "vault-create-mode",
            "Key mode",
            mode.id(),
            vec![
                (
                    KeyMode::Dpapi.id().to_owned(),
                    KeyMode::Dpapi.label().into(),
                    None,
                ),
                (
                    KeyMode::Passphrase.id().to_owned(),
                    KeyMode::Passphrase.label().into(),
                    None,
                ),
            ],
            None,
            cx,
            |this, value, cx| {
                if let Some(mode) = KeyMode::from_id(&value) {
                    this.vault.create_mode = mode;
                }
                cx.notify();
            },
        );
        children.push(self.row(
            None,
            true,
            "Key mode",
            Some(
                "DPAPI unlocks with your Windows sign-in; a master passphrase travels with the vault file."
                    .into(),
            ),
            vec![mode_select],
        ));
        if mode == KeyMode::Passphrase {
            let input = self.vault_field("vault-create-passphrase", cx);
            children.push(self.row(
                None,
                false,
                "Master passphrase",
                Some("Required to unlock the vault; store it somewhere safe.".into()),
                vec![input.into_any_element()],
            ));
        }
        let create = primary_button("vault-create-button", "Create vault", busy)
            .child("Create vault")
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.vault_initialize(cx)))
            });
        children.push(self.row(
            None,
            false,
            "Create",
            Some("The vault is left unlocked once created.".into()),
            vec![create.into_any_element()],
        ));
        children.push(note(format!("The vault file lives at {}.", status.file)));
        self.group(
            Some("vault-create"),
            false,
            "Create the vault",
            Some("No vault exists in this data directory yet.".into()),
            None,
            children,
        )
    }

    fn vault_unlock_card(
        &mut self,
        status: &VaultStatusView,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.vault.busy.is_some();
        let passphrase_mode = status.key_mode == Some(KeyMode::Passphrase);
        let mode_label = status
            .key_mode
            .map(|mode| mode.label())
            .unwrap_or("unknown");
        let mut children: Vec<AnyElement> = Vec::new();
        let mut first = true;
        if let Some(notice) = status.notice.clone() {
            children.push(note(notice));
            first = false;
        }
        if passphrase_mode {
            let input = self.vault_field("vault-unlock-passphrase", cx);
            children.push(self.row(
                None,
                first,
                "Master passphrase",
                Some("The vault is protected with a master passphrase.".into()),
                vec![input.into_any_element()],
            ));
            first = false;
        }
        let unlock = primary_button("vault-unlock-button", "Unlock", busy)
            .child("Unlock")
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.vault_unlock(cx)))
            });
        children.push(
            self.row(
                None,
                first,
                "Unlock",
                Some(
                    if passphrase_mode {
                        "Enter the master passphrase to decrypt the vault."
                    } else {
                        "Windows DPAPI unlocks the vault with your sign-in; no passphrase needed."
                    }
                    .into(),
                ),
                vec![unlock.into_any_element()],
            ),
        );
        children.push(note(format!("Vault file: {}", status.file)));
        self.group(
            Some("vault-unlock"),
            false,
            "The vault is locked",
            Some(format!("Protected with {mode_label}.").into()),
            None,
            children,
        )
    }

    fn vault_status_group(
        &mut self,
        status: &VaultStatusView,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.vault.busy.is_some();
        let mode_label = status
            .key_mode
            .map(|mode| mode.label())
            .unwrap_or("unknown");
        let mut children: Vec<AnyElement> = Vec::new();
        let mut first = true;
        if let Some(notice) = status.notice.clone() {
            children.push(note(notice));
            first = false;
        }
        children.push(self.row(
            Some("vault-status"),
            first,
            "Status",
            Some(format!("{mode_label} · {}", status.file).into()),
            vec![status_badge("Unlocked", status_ok(), true)],
        ));
        children.push(
            self.row(
                None,
                false,
                "Entries",
                Some(
                    format!(
                        "{} stored · {} active agent handles · {} pending requests",
                        status.entries, status.handles, status.pending_requests
                    )
                    .into(),
                ),
                Vec::new(),
            ),
        );
        let auto_lock = status.auto_lock_minutes.to_string();
        children.push(self.row(
            None,
            false,
            "Auto-lock",
            Some("Lock the vault after inactivity; Off keeps it unlocked.".into()),
            vec![self.segmented(
                "vault-auto-lock",
                "Auto-lock",
                &auto_lock,
                &[
                    ("0", "Off"),
                    ("1", "1 min"),
                    ("5", "5 min"),
                    ("15", "15 min"),
                    ("30", "30 min"),
                ],
                cx,
                |this, value, cx| this.vault_set_auto_lock(value, cx),
            )],
        ));
        let lock = secondary_button("vault-lock-button", "Lock now", true, busy)
            .child("Lock now")
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.vault_lock(cx)))
            });
        children.push(self.row(
            None,
            false,
            "Lock",
            Some("Drop the master key and wipe every secret value from memory.".into()),
            vec![lock.into_any_element()],
        ));
        self.group(
            Some("vault-status"),
            false,
            "Vault status",
            Some("The vault is unlocked; secret values are in memory only.".into()),
            None,
            children,
        )
    }

    fn vault_add_form(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let busy = self.vault.busy.is_some();
        let mut rows: Vec<AnyElement> = Vec::new();
        let name = self.vault_field("vault-add-name", cx);
        rows.push(self.row(None, false, "Name", None, vec![name.into_any_element()]));
        let kind = self.select(
            "vault-add-kind",
            "Kind",
            self.vault.add_kind.id(),
            vault_kind_options(),
            None,
            cx,
            |this, value, cx| {
                if let Some(kind) = EntryKind::from_id(&value) {
                    this.vault.add_kind = kind;
                }
                cx.notify();
            },
        );
        rows.push(self.row(None, false, "Kind", None, vec![kind]));
        let value = self.vault_field("vault-add-value", cx);
        rows.push(self.row(
            None,
            false,
            "Value",
            Some("Stored encrypted; shown again only behind your confirmation.".into()),
            vec![value.into_any_element()],
        ));
        let notes = self.vault_field("vault-add-notes", cx);
        rows.push(self.row(None, false, "Notes", None, vec![notes.into_any_element()]));
        let tags = self.vault_field("vault-add-tags", cx);
        rows.push(self.row(
            None,
            false,
            "Tags",
            Some("Comma-separated.".into()),
            vec![tags.into_any_element()],
        ));
        let scope = self.vault.add_scope.clone();
        let scope_select = self.select(
            "vault-add-scope",
            "Scope",
            &scope,
            self.vault_scope_options(&scope),
            None,
            cx,
            |this, value, cx| {
                this.vault.add_scope = value;
                cx.notify();
            },
        );
        rows.push(self.row(
            None,
            false,
            "Scope",
            Some("Global, or one project.".into()),
            vec![scope_select],
        ));
        let save = primary_button("vault-add-save", "Save entry", busy)
            .child("Save entry")
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.vault_add_entry(cx)))
            });
        let cancel = secondary_button("vault-add-cancel", "Cancel", false, busy)
            .child("Cancel")
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, _, cx| {
                    this.vault.add_open = false;
                    cx.notify();
                }))
            });
        rows.push(self.row(
            None,
            false,
            "",
            None,
            vec![save.into_any_element(), cancel.into_any_element()],
        ));
        rows
    }

    fn vault_edit_form(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let busy = self.vault.busy.is_some();
        let mut rows: Vec<AnyElement> = Vec::new();
        let name = self.vault_field("vault-edit-name", cx);
        rows.push(self.row(None, false, "Name", None, vec![name.into_any_element()]));
        let kind = self.select(
            "vault-edit-kind",
            "Kind",
            self.vault.edit_kind.id(),
            vault_kind_options(),
            None,
            cx,
            |this, value, cx| {
                if let Some(kind) = EntryKind::from_id(&value) {
                    this.vault.edit_kind = kind;
                }
                cx.notify();
            },
        );
        rows.push(self.row(None, false, "Kind", None, vec![kind]));
        let value = self.vault_field("vault-edit-value", cx);
        rows.push(self.row(
            None,
            false,
            "New value",
            Some("Leave empty to keep the stored secret.".into()),
            vec![value.into_any_element()],
        ));
        let notes = self.vault_field("vault-edit-notes", cx);
        rows.push(self.row(None, false, "Notes", None, vec![notes.into_any_element()]));
        let tags = self.vault_field("vault-edit-tags", cx);
        rows.push(self.row(
            None,
            false,
            "Tags",
            Some("Comma-separated.".into()),
            vec![tags.into_any_element()],
        ));
        let scope = self.vault.edit_scope.clone();
        let scope_select = self.select(
            "vault-edit-scope",
            "Scope",
            &scope,
            self.vault_scope_options(&scope),
            None,
            cx,
            |this, value, cx| {
                this.vault.edit_scope = value;
                cx.notify();
            },
        );
        rows.push(self.row(None, false, "Scope", None, vec![scope_select]));
        let save = primary_button("vault-edit-save", "Save changes", busy)
            .child("Save changes")
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.vault_save_edit(cx)))
            });
        let cancel = secondary_button("vault-edit-cancel", "Cancel", false, busy)
            .child("Cancel")
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, _, cx| {
                    this.vault.editing = None;
                    cx.notify();
                }))
            });
        rows.push(self.row(
            None,
            false,
            "",
            None,
            vec![save.into_any_element(), cancel.into_any_element()],
        ));
        rows
    }

    fn vault_entry_row(&self, entry: &EntryView, cx: &mut Context<Self>) -> AnyElement {
        let id = entry.id.clone();
        let name = entry.name.clone();
        let busy = self.vault.busy.is_some();
        let detail: SharedString = {
            let used = match entry.last_used_ms {
                Some(ms) => format!(
                    "used {}",
                    native_code_core::time::relative(
                        u64::try_from(ms).unwrap_or(0),
                        native_code_core::time::now_ms()
                    )
                ),
                None => "never used".to_owned(),
            };
            format!(
                "{} · {} · {} · {} chars",
                entry.kind.label(),
                vault_scope_label(&entry.scope),
                used,
                entry.length
            )
            .into()
        };
        let reveal_id = id.clone();
        let reveal_name = name.clone();
        let reveal = secondary_button(
            SharedString::from(format!("vault-reveal-{id}")),
            "Reveal",
            false,
            busy,
        )
        .child("Reveal")
        .when(!busy, |d| {
            d.on_click(cx.listener(move |_, _, window, cx| {
                let prompt = window.prompt(
                    gpui::PromptLevel::Warning,
                    "Reveal this value?",
                    Some(&format!(
                        "“{reveal_name}” is shown once, on screen only; it is never logged or stored."
                    )),
                    &["Reveal", "Cancel"],
                    cx,
                );
                let id = reveal_id.clone();
                let name = reveal_name.clone();
                cx.spawn(async move |this, cx| {
                    if prompt.await == Ok(0) {
                        let _ = this.update(cx, |this, cx| {
                            this.vault_reveal_entry(id, name, cx)
                        });
                    }
                })
                .detach();
            }))
        })
        .into_any_element();
        let edit_entry = entry.clone();
        let edit = secondary_button(
            SharedString::from(format!("vault-edit-{id}")),
            "Edit",
            false,
            busy,
        )
        .child("Edit")
        .when(!busy, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| {
                this.vault.editing = Some(edit_entry.id.clone());
                this.vault.edit_kind = edit_entry.kind;
                this.vault.edit_scope = vault_scope_value(&edit_entry.scope);
                this.vault_set_field("vault-edit-name", &edit_entry.name, cx);
                this.vault_set_field("vault-edit-notes", &edit_entry.notes, cx);
                this.vault_set_field("vault-edit-tags", &edit_entry.tags.join(", "), cx);
                this.vault_set_field("vault-edit-value", "", cx);
                cx.notify();
            }))
        })
        .into_any_element();
        let delete_id = id.clone();
        let delete_name = name.clone();
        let delete = secondary_button(
            SharedString::from(format!("vault-delete-{id}")),
            "Delete",
            true,
            busy,
        )
        .child("Delete")
        .when(!busy, |d| {
            d.on_click(cx.listener(move |_, _, window, cx| {
                let prompt = window.prompt(
                    gpui::PromptLevel::Warning,
                    "Delete this entry?",
                    Some(&format!(
                        "“{delete_name}” and its secret value will be removed from the vault."
                    )),
                    &["Delete", "Cancel"],
                    cx,
                );
                let id = delete_id.clone();
                cx.spawn(async move |this, cx| {
                    if prompt.await == Ok(0) {
                        let _ = this.update(cx, |this, cx| this.vault_delete_entry(id, cx));
                    }
                })
                .detach();
            }))
        })
        .into_any_element();
        let selector = format!("settings-vault-row-{id}");
        div()
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py(px(10.))
            .border_t_1()
            .border_color(content(0.05))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.95))
                            .child(name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(content(0.45))
                            .child(detail),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(vec![reveal, edit, delete]),
            )
            .into_any_element()
    }

    fn vault_entries_group(
        &mut self,
        status: &VaultStatusView,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
        let mut children: Vec<AnyElement> = Vec::new();
        let search = self.vault_field("vault-search", cx);
        children.push(self.row(
            None,
            true,
            "Search",
            Some("Filters name, notes and tags.".into()),
            vec![search.into_any_element()],
        ));
        if self.vault.add_open {
            children.extend(self.vault_add_form(cx));
        }
        if entries.is_empty() {
            children.push(note(if self.vault.entries.is_empty() {
                "No entries yet. Use Add entry to store the first secret."
            } else {
                "No entries match the filter."
            }));
        }
        let editing = self.vault.editing.clone();
        for entry in &entries {
            children.push(self.vault_entry_row(entry, cx));
            if editing.as_deref() == Some(entry.id.as_str()) {
                children.extend(self.vault_edit_form(cx));
            }
        }
        let add = primary_button("vault-add-toggle", "Add entry", busy)
            .child(if self.vault.add_open {
                "Close form"
            } else {
                "Add entry"
            })
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, _, cx| {
                    this.vault.add_open = !this.vault.add_open;
                    cx.notify();
                }))
            });
        self.group(
            Some("vault-entries"),
            false,
            "Entries",
            Some(format!("{} stored · values stay encrypted", status.entries).into()),
            Some(add.into_any_element()),
            children,
        )
    }

    fn vault_generator_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.vault.busy.is_some();
        let generator = self.vault.generator.clone();
        let mut children: Vec<AnyElement> = Vec::new();
        let length = self.vault_field("vault-gen-length", cx);
        children.push(self.row(
            None,
            true,
            "Length",
            Some("8 to 128 characters.".into()),
            vec![length.into_any_element()],
        ));
        children.push(self.row(
            None,
            false,
            "Uppercase letters",
            None,
            vec![self.toggle(
                "vault-gen-upper",
                "Uppercase letters",
                generator.upper,
                false,
                cx,
                |this, on, cx| {
                    this.vault.generator.upper = on;
                    cx.notify();
                },
            )],
        ));
        children.push(self.row(
            None,
            false,
            "Lowercase letters",
            None,
            vec![self.toggle(
                "vault-gen-lower",
                "Lowercase letters",
                generator.lower,
                false,
                cx,
                |this, on, cx| {
                    this.vault.generator.lower = on;
                    cx.notify();
                },
            )],
        ));
        children.push(self.row(
            None,
            false,
            "Digits",
            None,
            vec![self.toggle(
                "vault-gen-digits",
                "Digits",
                generator.digits,
                false,
                cx,
                |this, on, cx| {
                    this.vault.generator.digits = on;
                    cx.notify();
                },
            )],
        ));
        children.push(self.row(
            None,
            false,
            "Symbols",
            None,
            vec![self.toggle(
                "vault-gen-symbols",
                "Symbols",
                generator.symbols,
                false,
                cx,
                |this, on, cx| {
                    this.vault.generator.symbols = on;
                    cx.notify();
                },
            )],
        ));
        children.push(self.row(
            None,
            false,
            "Avoid ambiguous characters",
            Some("Drops i, l, 1, L, o, 0, O and similar.".into()),
            vec![self.toggle(
                "vault-gen-ambiguous",
                "Avoid ambiguous characters",
                generator.avoid_ambiguous,
                false,
                cx,
                |this, on, cx| {
                    this.vault.generator.avoid_ambiguous = on;
                    cx.notify();
                },
            )],
        ));
        if let Some(SecretText(password)) = self.vault.generated.as_ref() {
            children.push(
                div()
                    .px_4()
                    .py(px(10.))
                    .border_t_1()
                    .border_color(content(0.05))
                    .text_size(px(13.))
                    .line_height(px(19.))
                    .text_color(content(0.95))
                    .child(password.clone())
                    .into_any_element(),
            );
        }
        let generate = primary_button("vault-generate", "Generate", busy)
            .child("Generate")
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.vault_generate(cx)))
            });
        let use_it = secondary_button(
            "vault-use-generated",
            "Use in form",
            false,
            busy || self.vault.generated.is_none(),
        )
        .child("Use in form")
        .when(!busy && self.vault.generated.is_some(), |d| {
            d.on_click(cx.listener(|this, _, _, cx| this.vault_use_generated(cx)))
        });
        children.push(self.row(
            None,
            false,
            "Generator",
            Some("Generate a password and put it in the add-entry form.".into()),
            vec![generate.into_any_element(), use_it.into_any_element()],
        ));
        self.group(
            Some("vault-generator"),
            false,
            "Password generator",
            Some(
                "Runs locally; the password is never stored unless you save it as an entry.".into(),
            ),
            None,
            children,
        )
    }

    fn vault_backup_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.vault.busy.is_some();
        let mut children: Vec<AnyElement> = Vec::new();
        let export_passphrase = self.vault_field("vault-export-passphrase", cx);
        let export = secondary_button("vault-export", "Export…", false, busy)
            .child("Export…")
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.vault_export(cx)))
            });
        children.push(self.row(
            None,
            true,
            "Export",
            Some(
                "Write every entry to an encrypted file. A passphrase makes the export portable; without one it stays tied to this Windows user."
                    .into(),
            ),
            vec![
                export_passphrase.into_any_element(),
                export.into_any_element(),
            ],
        ));
        let import_passphrase = self.vault_field("vault-import-passphrase", cx);
        let import = secondary_button("vault-import", "Import…", false, busy)
            .child("Import…")
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.vault_import(cx)))
            });
        children.push(self.row(
            None,
            false,
            "Import",
            Some("Merge entries from an encrypted export; existing ids are skipped.".into()),
            vec![
                import_passphrase.into_any_element(),
                import.into_any_element(),
            ],
        ));
        self.group(
            Some("vault-backup"),
            false,
            "Backup",
            Some("Encrypted exports only, in the vault envelope format.".into()),
            None,
            children,
        )
    }

    fn vault_passphrase_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.vault.busy.is_some();
        let mut children: Vec<AnyElement> = Vec::new();
        let current = self.vault_field("vault-change-current", cx);
        children.push(self.row(
            None,
            true,
            "Current passphrase",
            None,
            vec![current.into_any_element()],
        ));
        let next = self.vault_field("vault-change-next", cx);
        children.push(self.row(
            None,
            false,
            "New passphrase",
            None,
            vec![next.into_any_element()],
        ));
        let change = primary_button("vault-change-passphrase", "Change passphrase", busy)
            .child("Change passphrase")
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.vault_change_passphrase(cx)))
            });
        children.push(self.row(None, false, "", None, vec![change.into_any_element()]));
        self.group(
            Some("vault-passphrase"),
            false,
            "Change passphrase",
            Some("Re-wraps the master key with the new passphrase; entries are untouched.".into()),
            None,
            children,
        )
    }

    /// The revealed value, shown once over the window; Copy puts it on the
    /// clipboard only because the user asked.
    fn vault_reveal_overlay(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (name, SecretText(value)) = self.vault.revealed.as_ref()?;
        let name = name.clone();
        let value = value.clone();
        let copy_value = value.clone();
        let overlay = div()
            .absolute()
            .inset_0()
            .occlude()
            .child(crate::modal::scrim("settings-vault-reveal-scrim"))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.vault.revealed = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("settings-vault-reveal-dialog")
                    .debug_selector(|| "settings-vault-reveal-dialog".into())
                    .role(Role::Dialog)
                    .aria_label("Revealed value")
                    .w(px(448.))
                    .max_w_full()
                    .relative()
                    .rounded(px(crate::modal::RADIUS))
                    .border_1()
                    .border_color(content(crate::modal::BORDER))
                    .child(crate::modal::surface(crate::modal::RADIUS - 1.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(1.))
                                    .child(format!("Revealed: {name}")),
                            )
                            .child(
                                div()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(content(0.1))
                                    .bg(content(0.05))
                                    .px_3()
                                    .py_2()
                                    .text_size(px(13.))
                                    .line_height(px(19.))
                                    .text_color(content(0.95))
                                    .child(value),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(17.))
                                    .text_color(content(0.45))
                                    .child(
                                        "Shown once, on screen only; never logged or stored. Copy it now, then close this dialog.",
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        secondary_button("vault-reveal-copy", "Copy", false, false)
                                            .child("Copy")
                                            .on_click(move |_, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    copy_value.clone(),
                                                ));
                                            }),
                                    )
                                    .child(
                                        primary_button("vault-reveal-close", "Close", false)
                                            .child("Close")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.vault.revealed = None;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            );
        Some(crate::modal::window_overlay(window, overlay).into_any_element())
    }

    pub(in crate::settings) fn vault_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut page: Vec<AnyElement> = Vec::new();
        page.push(self.group(
            Some("vault-enabled"),
            true,
            "Vault tools",
            Some("Offer the vault tools to threads and Bots. The vault itself is managed below."
                .into()),
            None,
            vec![self.row(
                Some("vault-enabled"),
                true,
                "Offer vault tools to agents",
                Some(
                    "Agents can list entry metadata and ask you for a secret; values are never returned to the model."
                        .into(),
                ),
                vec![self.toggle(
                    "vault-tools",
                    "Vault tools",
                    self.prefs.vault_enabled,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.vault_enabled = on),
                )],
            )],
        ));
        if let Some((message, error)) = self.vault.notice.clone() {
            page.push(
                div()
                    .mb_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(if error {
                        rgb(0xf87171).opacity(0.4)
                    } else {
                        rgb(0x34d399).opacity(0.35)
                    })
                    .bg(if error {
                        rgb(0xf87171).opacity(0.08)
                    } else {
                        rgb(0x34d399).opacity(0.08)
                    })
                    .px_3()
                    .py_2()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(if error {
                        rgb(0xf87171).into()
                    } else {
                        content(0.8)
                    })
                    .child(message)
                    .into_any_element(),
            );
        }
        if let Some(busy) = self.vault.busy.clone() {
            page.push(
                div()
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
        } else if self.vault.loading {
            page.push(
                div()
                    .mb_4()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(content(0.6))
                    .child(icon("loader", 13.))
                    .child("Refreshing the vault…")
                    .into_any_element(),
            );
        }
        if service().is_none() {
            page.push(note("The vault service is unavailable on this machine."));
            return page;
        }
        let Some(status) = self.vault.status.clone() else {
            page.push(note("Reading the vault status…"));
            return page;
        };
        if !status.initialized {
            page.push(self.vault_create_card(&status, cx));
        } else if status.locked {
            page.push(self.vault_unlock_card(&status, cx));
        } else {
            page.push(self.vault_status_group(&status, cx));
            page.push(self.vault_entries_group(&status, cx));
            page.push(self.vault_generator_group(cx));
            page.push(self.vault_backup_group(cx));
            if status.key_mode == Some(KeyMode::Passphrase) {
                page.push(self.vault_passphrase_group(cx));
            }
        }
        page.push(
            div()
                .pt_6()
                .text_size(px(11.5))
                .line_height(px(17.))
                .text_color(content(0.4))
                .child(
                    "Agents reach the vault through the vault_status, vault_list, vault_request and vault_exec tools; secret values are never returned to the model.",
                )
                .into_any_element(),
        );
        if let Some(overlay) = self.vault_reveal_overlay(window, cx) {
            page.push(overlay);
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_specs_flag_secrets_and_stay_unique() {
        let mut keys = std::collections::HashSet::new();
        for key in [
            "vault-create-passphrase",
            "vault-unlock-passphrase",
            "vault-search",
            "vault-add-name",
            "vault-add-value",
            "vault-add-notes",
            "vault-add-tags",
            "vault-edit-name",
            "vault-edit-value",
            "vault-edit-notes",
            "vault-edit-tags",
            "vault-gen-length",
            "vault-export-passphrase",
            "vault-import-passphrase",
            "vault-change-current",
            "vault-change-next",
        ] {
            assert!(keys.insert(key), "duplicate field key {key}");
        }
        for key in [
            "vault-create-passphrase",
            "vault-unlock-passphrase",
            "vault-add-value",
            "vault-edit-value",
            "vault-export-passphrase",
            "vault-import-passphrase",
            "vault-change-current",
            "vault-change-next",
        ] {
            assert!(vault_field_spec(key).2, "{key} must be a secret field");
        }
        assert!(!vault_field_spec("vault-add-name").2);
        assert!(!vault_field_spec("vault-search").2);
    }

    #[test]
    fn tags_split_on_commas_and_scopes_round_trip() {
        assert_eq!(vault_tags("a, b ,,c"), vec!["a", "b", "c"]);
        assert!(vault_tags("  ").is_empty());
        assert_eq!(vault_scope_value(&vault_scope("global")), "global");
        let project = vault_scope("C:/work/app");
        assert_eq!(vault_scope_value(&project), "C:/work/app");
        assert_eq!(vault_scope_label(&Scope::Global), "Global");
        assert_eq!(
            vault_scope_label(&Scope::Project("C:/work/app".into())),
            "Project: C:/work/app"
        );
    }

    #[test]
    fn secret_text_debug_never_prints_the_value() {
        let text = format!("{:?}", SecretText("sk-test-123".into()));
        assert!(!text.contains("sk-test-123"));
    }
}
