//! Settings -> Vault: the encrypted secrets vault in its frictionless form.
//!
//! The vault is ready when Native Code opens (AES-256-GCM at rest, master key
//! protected by the signed-in Windows user with DPAPI). This page keeps only
//! the essentials: status, simple search, add entry (name, kind, masked value)
//! and delete with an inline confirmation. A legacy passphrase vault shows a
//! single non-destructive migration card to move it to DPAPI.
//!
//! All vault work runs on the background executor; the page keeps only entry
//! metadata (never values) plus the inputs the user is typing. Secret inputs
//! are masked and wiped when the form closes or the page is left.
use super::super::widgets::{note, primary_button, secondary_button, status_badge};
use super::super::{Section, SettingsView};
use crate::input::Input;
use crate::theme::*;
use gpui::{
    AnyElement, Context, Div, Entity, FontWeight, Role, SharedString, Task, Window, div,
    prelude::*, px,
};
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

/// The status and entry metadata read on a background thread. A DPAPI vault
/// is normally already unlocked by the service at startup; if a transient
/// unlock error left it closed, retry the DPAPI unwrap here without any UI
/// friction. Legacy passphrase vaults remain for the one-time migration card.
fn vault_snapshot(service: &VaultService) -> (VaultStatusView, Vec<EntryView>) {
    let _ = service.ensure_ready();
    let mut status = service.status();
    if status.initialized
        && status.locked
        && !status.migration_required
        && status.key_mode == Some(KeyMode::Dpapi)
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

fn vault_tags(text: &str) -> Vec<String> {
    text.split(',')
        .map(|tag| tag.trim().to_owned())
        .filter(|tag| !tag.is_empty())
        .collect()
}

/// The cached inputs of the page: key -> (label, placeholder, secret).
fn vault_field_spec(key: &str) -> (&'static str, &'static str, bool) {
    match key {
        "vault-search" => ("Search entries", "Search by name, notes or tag", false),
        "vault-add-name" => ("Name", "e.g. OpenAI production", false),
        "vault-add-value" => ("Value", "Paste the secret value", true),
        "vault-add-notes" => ("Notes", "Optional notes", false),
        "vault-add-tags" => ("Tags", "tag1, tag2", false),
        "vault-migrate-passphrase" => (
            "Current master passphrase",
            "Only used once to migrate to DPAPI",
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

    fn vault_field(&mut self, key: &'static str, cx: &mut Context<Self>) -> Div {
        let input = self.vault_input(key, cx);
        let selector = format!("settings-{key}");
        div()
            .debug_selector(move || selector.clone())
            .w(px(280.))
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
            self.vault.notice = Some((
                "Enter the legacy master passphrase once to migrate the vault to DPAPI.".into(),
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
        self.vault.busy = Some("Migrating the vault to Windows DPAPI…".into());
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
                        this.vault.notice = Some((
                            "Vault migrated to Windows DPAPI protection. Entries were preserved."
                                .into(),
                            false,
                        ));
                        this.refresh_vault(cx);
                    }
                    Err(error) => this.vault.notice = Some((error, true)),
                }
                cx.notify();
            });
        }));
    }

    fn vault_add_form(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let busy = self.vault.busy.is_some();
        let mut children: Vec<AnyElement> = Vec::new();
        children.push(
            div()
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(content(0.06))
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(content(0.5))
                                .child("Name"),
                        )
                        .child(self.vault_field("vault-add-name", cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(content(0.5))
                                .child("Kind"),
                        )
                        .child(
                            div()
                                .id("vault-add-kind")
                                .role(Role::RadioGroup)
                                .aria_label("Entry kind")
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .children(EntryKind::ALL.into_iter().map(|kind| {
                                    let selected = self.vault.add_kind == kind;
                                    let label = kind.label();
                                    div()
                                        .id(SharedString::from(format!("vault-kind-{}", kind.id())))
                                        .debug_selector(move || format!("vault-kind-{}", kind.id()))
                                        .role(Role::RadioButton)
                                        .aria_label(label)
                                        .aria_selected(selected)
                                        .tab_index(0)
                                        .focus(crate::primitives::focus_ring)
                                        .cursor_pointer()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(content(if selected { 0.32 } else { 0.1 }))
                                        .bg(content(if selected { 0.1 } else { 0.02 }))
                                        .px(px(9.))
                                        .py(px(5.))
                                        .text_size(px(12.))
                                        .text_color(content(if selected { 1. } else { 0.62 }))
                                        .hover(|s| s.bg(content(0.08)))
                                        .child(label)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.vault.add_kind = kind;
                                            cx.notify();
                                        }))
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(content(0.5))
                                .child("Value"),
                        )
                        .child(self.vault_field("vault-add-value", cx))
                        .child(div().text_size(px(11.)).text_color(content(0.4)).child(
                            "Encrypted before it reaches disk. The value is never shown again.",
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(content(0.5))
                                .child("Notes (optional)"),
                        )
                        .child(self.vault_field("vault-add-notes", cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(content(0.5))
                                .child("Tags (optional)"),
                        )
                        .child(self.vault_field("vault-add-tags", cx)),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            secondary_button("vault-add-cancel", "Cancel", false, busy)
                                .on_click(cx.listener(|this, _, _, cx| this.vault_toggle_add(cx))),
                        )
                        .child(
                            primary_button("vault-add-save", "Save to vault", busy)
                                .on_click(cx.listener(|this, _, _, cx| this.vault_add_entry(cx))),
                        ),
                )
                .into_any_element(),
        );
        children
    }

    fn vault_entry_row(
        &mut self,
        entry: &EntryView,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = entry.id.clone();
        let name = entry.name.clone();
        let confirming = self.vault.confirm_delete.as_deref() == Some(entry.id.as_str());
        let meta = if entry.notes.trim().is_empty() {
            format!("{} · {} chars", entry.kind.label(), entry.length)
        } else {
            format!(
                "{} · {} · {} chars",
                entry.kind.label(),
                entry.notes.trim(),
                entry.length
            )
        };
        let row = div()
            .id(SharedString::from(format!("vault-row-{}", entry.id)))
            .debug_selector({
                let id = entry.id.clone();
                move || format!("settings-vault-row-{id}")
            })
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_2p5()
            .border_t_1()
            .border_color(content(0.05))
            .child(
                div()
                    .size(px(28.))
                    .flex_shrink_0()
                    .rounded_md()
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.04))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(kind_icon(entry.kind), 14.).text_color(content(0.65))),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(1.))
                            .truncate()
                            .child(entry.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(content(0.45))
                            .truncate()
                            .child(meta),
                    ),
            );
        if confirming {
            row.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(content(0.62))
                            .child("Delete this entry?"),
                    )
                    .child(
                        secondary_button(
                            SharedString::from(format!("vault-cancel-delete-{}", entry.id)),
                            "Cancel",
                            false,
                            busy,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.vault.confirm_delete = None;
                            cx.notify();
                        })),
                    )
                    .child(
                        crate::settings::widgets::secondary_button(
                            SharedString::from(format!("vault-confirm-delete-{}", entry.id)),
                            "Delete",
                            true,
                            busy,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.vault_delete_entry(id.clone(), name.clone(), cx);
                        })),
                    ),
            )
        } else {
            row.child(
                div()
                    .id(SharedString::from(format!("vault-delete-{}", entry.id)))
                    .debug_selector({
                        let id = entry.id.clone();
                        move || format!("vault-delete-{id}")
                    })
                    .role(Role::Button)
                    .aria_label(SharedString::from(format!("Delete {}", entry.name)))
                    .tab_index(0)
                    .focus(crate::primitives::focus_ring)
                    .size(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .text_color(content(0.45))
                    .when(!busy, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(content(0.08)).text_color(status_fail()))
                            .on_click(cx.listener({
                                let id = entry.id.clone();
                                move |this, _, _, cx| {
                                    this.vault.confirm_delete = Some(id.clone());
                                    this.vault.add_open = false;
                                    cx.notify();
                                }
                            }))
                    })
                    .child(icon("trash", 14.)),
            )
        }
        .into_any_element()
    }

    fn vault_entries_group(
        &mut self,
        _status: &VaultStatusView,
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
        let total = self.vault.entries.len();
        let mut children: Vec<AnyElement> = Vec::new();
        children.push(
            div()
                .px_4()
                .py_3()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(self.vault_field("vault-search", cx)),
                )
                .child(
                    primary_button(
                        "vault-add-toggle",
                        if self.vault.add_open {
                            "Close"
                        } else {
                            "Add entry"
                        },
                        busy,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.vault_toggle_add(cx))),
                )
                .into_any_element(),
        );
        if self.vault.add_open {
            children.extend(self.vault_add_form(cx));
        }
        if entries.is_empty() {
            children.push(
                div()
                    .px_4()
                    .py_5()
                    .border_t_1()
                    .border_color(content(0.06))
                    .text_size(px(12.))
                    .text_color(content(0.45))
                    .child(if total == 0 {
                        "No secrets yet. Add an API key, password or token; agents can also request one in chat."
                    } else {
                        "No entries match this search."
                    })
                    .into_any_element(),
            );
        } else {
            children.extend(
                entries
                    .iter()
                    .map(|entry| self.vault_entry_row(entry, busy, cx)),
            );
        }
        self.group(
            Some("vault-entries"),
            false,
            "Entries",
            Some(SharedString::from(format!(
                "{total} saved secret{}. Values stay masked and encrypted; agents never see them.",
                if total == 1 { "" } else { "s" }
            ))),
            None,
            children,
        )
    }

    fn vault_status_group(
        &mut self,
        status: &VaultStatusView,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let protected = match status.key_mode {
            Some(KeyMode::Dpapi) => status_badge("Ready · DPAPI", status_ok(), true),
            Some(KeyMode::Passphrase) => status_badge("Legacy passphrase", status_warn(), true),
            None => status_badge("Unavailable", status_fail(), true),
        };
        let detail = format!(
            "Unlocked automatically when Native Code opens. AES-256-GCM at rest · {} entr{} · {}",
            status.entries,
            if status.entries == 1 { "y" } else { "ies" },
            status.file
        );
        self.group(
            None,
            false,
            "Vault",
            Some(SharedString::from(detail)),
            Some(protected),
            vec![
                self.row(
                    None,
                    true,
                    "Offer vault tools to agents",
                    Some(
                        "Agents can request secrets inline in chat; values never reach the model."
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
                ),
            ],
        )
    }

    fn vault_migration_group(
        &mut self,
        _status: &VaultStatusView,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.vault.busy.is_some();
        let passphrase = self
            .vault_field("vault-migrate-passphrase", cx)
            .into_any_element();
        self.group(
            None,
            true,
            "Migrate legacy vault",
            Some(SharedString::from(
                "This vault uses an older master passphrase. Enter it once to re-wrap the same encryption key with Windows DPAPI. Entries stay intact, and an encrypted backup is kept; the passphrase is never stored or sent to an agent.",
            )),
            Some(status_badge("Migration needed", status_warn(), true)),
            vec![self.row(
                None,
                true,
                "Master passphrase",
                Some("Used only for this one-time migration.".into()),
                vec![
                    passphrase,
                    primary_button(
                        "vault-migrate-submit",
                        "Migrate to DPAPI",
                        busy,
                    )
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
            page.push(
                div()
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
                    .child("Reading the vault…")
                    .into_any_element(),
            );
        }
        if service().is_none() {
            page.push(self.group(
                None,
                true,
                "Vault",
                None,
                None,
                vec![note("The vault service is unavailable on this machine.")],
            ));
            return page;
        }
        let Some(status) = self.vault.status.clone() else {
            page.push(note("Reading the vault status…"));
            return page;
        };
        if status.migration_required {
            page.push(self.vault_migration_group(&status, cx));
            page.push(self.vault_status_group(&status, cx));
        } else if status.locked || !status.initialized {
            let message = status.notice.clone().unwrap_or_else(|| {
                if status.locked {
                    "The vault could not be unlocked with Windows DPAPI for this user.".into()
                } else {
                    "Vault protection uses Windows DPAPI and is available on Windows.".into()
                }
            });
            page.push(self.group(
                None,
                true,
                "Vault",
                None,
                Some(status_badge("Unavailable", status_fail(), true)),
                vec![note(message)],
            ));
        } else {
            page.push(self.vault_status_group(&status, cx));
            page.push(self.vault_entries_group(&status, cx));
        }
        page.push(
            div()
                .pt_5()
                .text_size(px(11.))
                .line_height(px(16.))
                .text_color(content(0.38))
                .child("Secret values never reach the model, logs, prompts or transcripts.")
                .into_any_element(),
        );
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
        ] {
            assert!(keys.insert(key), "duplicate field key {key}");
        }
        assert!(vault_field_spec("vault-add-value").2);
        assert!(vault_field_spec("vault-migrate-passphrase").2);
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
