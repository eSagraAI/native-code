//! Settings -> Vault: the encrypted secrets vault in its frictionless form.
//!
//! The vault is ready when Native Code opens (AES-256-GCM at rest, master key
//! protected by the signed-in Windows user with DPAPI, by the desktop keyring
//! on Linux or by the macOS Keychain). Without a keyring the page asks for a
//! master passphrase
//! instead. It keeps only the essentials: status, simple search, add entry (name, kind, masked value)
//! and delete with an inline confirmation. On Windows a legacy passphrase vault shows a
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
use gpui::{AnyElement, Context, Entity, Role, SharedString, Task, Window, div, prelude::*, px};
use native_code_core::vault::{
    EntryInput, EntryKind, EntryView, KeyMode, Scope, VaultService, VaultStatusView,
};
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
        }
    }
}

fn service() -> Option<Arc<VaultService>> {
    native_code_core::vault::global()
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
        let Some(service) = service() else {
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
        let Some(service) = service() else {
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
        let Some(service) = service() else {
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
        if service().is_none() {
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
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        ] {
            assert!(keys.insert(key), "duplicate field key {key}");
        }
        assert!(vault_field_spec("vault-add-value").2);
        assert!(vault_field_spec("vault-migrate-passphrase").2);
        assert!(vault_field_spec("vault-passphrase").2);
        assert!(vault_field_spec("vault-passphrase-confirm").2);
        assert!(!vault_field_spec("vault-add-name").2);
        assert!(!vault_field_spec("vault-search").2);
        // The old passphrase/auto-lock/export controls are gone from the page.
        assert!(!keys.contains("vault-unlock-passphrase"));
        assert!(!keys.contains("vault-export-passphrase"));
        assert!(!keys.contains("vault-change-current"));
    }

    #[test]
    fn tags_split_on_commas() {
        assert_eq!(vault_tags("a, b ,,c"), vec!["a", "b", "c"]);
        assert!(vault_tags("  ").is_empty());
    }
}
