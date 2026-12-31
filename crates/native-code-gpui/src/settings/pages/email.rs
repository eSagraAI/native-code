//! Settings → Email: the mail accounts, the account form (with provider
//! presets detected from the address) and the filter rules. Every service
//! call is blocking, so all of them run on the background executor and
//! apply their result with a generation counter.
//!
//! `SettingsView` has no field for this page, so the page state lives in a
//! registry keyed by the view's entity id; the text inputs live in the
//! view's shared `fields` map, like the Vault page's do.
use super::super::SettingsView;
use super::super::widgets::{
    Choice, Tone, empty, field, form, form_actions, labelled, loading, mark, notice,
    primary_button, secondary_button, status_badge, titled,
};
use crate::input::Input;
use crate::theme::*;
use gpui::{AnyElement, Context, Entity, EntityId, FontWeight, SharedString, div, prelude::*, px};
use native_code_core::email::{
    self, AccountInput, AccountStatus, EmailService, Rule, RuleActions, RuleInput, ServerConfig,
    TestReport, TlsMode,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// The page state of one Settings view.
struct EmailState {
    accounts: Vec<AccountStatus>,
    rules: Vec<Rule>,
    loaded: bool,
    loading: bool,
    error: Option<String>,
    notice: Option<String>,
    generation: u64,
    /// The account form; `form_id` is `Some` when editing.
    form_open: bool,
    form_id: Option<String>,
    form_error: Option<String>,
    testing: bool,
    test_report: Option<TestReport>,
    preset_note: Option<String>,
    /// The last preset the address field applied, so a manual edit of a
    /// server field is not overwritten by the next keystroke.
    preset: Option<(String, u16, String, u16)>,
    imap_tls: TlsMode,
    smtp_tls: TlsMode,
    /// "Always show remote images" preference for the account being edited.
    form_images: bool,
    busy: Option<String>,
    /// The rule form; `rule_id` is `Some` when editing.
    rule_open: bool,
    rule_id: Option<String>,
    rule_error: Option<String>,
    rule_mark_read: bool,
    rule_star: bool,
    rule_archive: bool,
    rule_trash: bool,
}

impl Default for EmailState {
    fn default() -> Self {
        Self {
            accounts: Vec::new(),
            rules: Vec::new(),
            loaded: false,
            loading: false,
            error: None,
            notice: None,
            generation: 0,
            form_open: false,
            form_id: None,
            form_error: None,
            testing: false,
            test_report: None,
            preset_note: None,
            preset: None,
            imap_tls: TlsMode::Tls,
            smtp_tls: TlsMode::Tls,
            form_images: false,
            busy: None,
            rule_open: false,
            rule_id: None,
            rule_error: None,
            rule_mark_read: false,
            rule_star: false,
            rule_archive: false,
            rule_trash: false,
        }
    }
}

fn registry() -> &'static Mutex<HashMap<EntityId, EmailState>> {
    static REGISTRY: OnceLock<Mutex<HashMap<EntityId, EmailState>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn with_state<R>(cx: &Context<SettingsView>, f: impl FnOnce(&mut EmailState) -> R) -> R {
    let id = cx.entity_id();
    let mut map = registry().lock().unwrap_or_else(|e| e.into_inner());
    f(map.entry(id).or_default())
}

fn service() -> Option<Arc<EmailService>> {
    email::global()
}

/// The cached inputs of the page: key -> (label, placeholder, secret).
fn field_spec(key: &str) -> (&'static str, &'static str, bool) {
    match key {
        "email-form-name" => ("Name", "Work", false),
        "email-form-address" => ("Address", "you@example.com", false),
        "email-form-username" => ("Username", "Same as the address", false),
        "email-form-password" => ("Password", "App password when required", true),
        "email-form-imap-host" => ("IMAP host", "imap.example.com", false),
        "email-form-imap-port" => ("IMAP port", "993", false),
        "email-form-smtp-host" => ("SMTP host", "smtp.example.com", false),
        "email-form-smtp-port" => ("SMTP port", "465", false),
        "email-rule-name" => ("Rule name", "Newsletters", false),
        "email-rule-from" => ("From contains", "sender@example.com", false),
        "email-rule-subject" => ("Subject contains", "invoice", false),
        "email-rule-folder" => ("Folder contains", "Optional", false),
        "email-rule-move-to" => ("Move to folder", "Optional", false),
        _ => ("Value", "Value", false),
    }
}

impl SettingsView {
    /// The cached input for a key, created on first use like vault.rs does.
    fn email_input(&mut self, key: &'static str, cx: &mut Context<Self>) -> Entity<Input> {
        match self.fields.get(key) {
            Some(input) => input.clone(),
            None => {
                let (label, placeholder, secret) = field_spec(key);
                let input = cx.new(|cx| {
                    let mut input = Input::field(label, placeholder, content(0.35), cx);
                    input.set_font_size(12.);
                    input.set_secret(secret);
                    input
                });
                if key == "email-form-address" {
                    // Detect the provider preset as the address is typed and
                    // fill the server fields it implies.
                    self._subscriptions.push(cx.subscribe(
                        &input,
                        |this, input, _: &crate::input::Changed, cx| {
                            this.email_address_changed(input.read(cx).content.to_string(), cx);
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

    fn email_field(&mut self, key: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let input = self.email_input(key, cx);
        let selector = format!("settings-{key}");
        field(input)
            .debug_selector(move || selector.clone())
            .into_any_element()
    }

    /// One of the page's fields under its label.
    fn email_labelled(&mut self, key: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let field = self.email_field(key, cx);
        labelled(field_spec(key).0, field).into_any_element()
    }

    /// A server's host, port and security, on one line.
    fn email_server(
        &mut self,
        label: &'static str,
        host: &'static str,
        port: &'static str,
        security: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let host = self.email_field(host, cx);
        let port = self.email_field(port, cx);
        labelled(
            label,
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().min_w_0().flex_1().child(host))
                .child(div().w(px(72.)).flex_shrink_0().child(port))
                .child(security),
        )
        .into_any_element()
    }

    fn email_value(&self, key: &str, cx: &Context<Self>) -> String {
        self.fields
            .get(key)
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_default()
    }

    fn email_set_field(&mut self, key: &'static str, text: &str, cx: &mut Context<Self>) {
        if self.email_value(key, cx) == text {
            return;
        }
        let input = self.email_input(key, cx);
        input.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
    }

    /// Applies the detected preset to the server fields, without
    /// overwriting values the user typed themselves.
    fn email_address_changed(&mut self, address: String, cx: &mut Context<Self>) {
        let preset = email::detect_preset(&address).or_else(|| email::generic_preset(&address));
        let Some(preset) = preset else {
            return;
        };
        let previous = with_state(cx, |state| {
            state.preset_note = Some(if preset.hint.is_empty() {
                preset.label.to_owned()
            } else {
                format!("{}: {}", preset.label, preset.hint)
            });
            state.preset.replace((
                preset.imap.host.clone(),
                preset.imap.port,
                preset.smtp.host.clone(),
                preset.smtp.port,
            ))
        });
        // Fill a server field only while it is empty or still holds the
        // previous preset's value; a manual edit always wins.
        let fill =
            |key: &str, old: Option<&String>, new: &str, cx: &Context<Self>| -> Option<String> {
                let current = self.email_value(key, cx);
                (current.is_empty() || old.is_some_and(|old| old == &current))
                    .then(|| new.to_owned())
            };
        let imap_host = fill(
            "email-form-imap-host",
            previous.as_ref().map(|p| &p.0),
            &preset.imap.host,
            cx,
        );
        let smtp_host = fill(
            "email-form-smtp-host",
            previous.as_ref().map(|p| &p.2),
            &preset.smtp.host,
            cx,
        );
        if let Some(host) = imap_host {
            self.email_set_field("email-form-imap-host", &host, cx);
            self.email_set_field("email-form-imap-port", &preset.imap.port.to_string(), cx);
            with_state(cx, |state| state.imap_tls = preset.imap.tls);
        }
        if let Some(host) = smtp_host {
            self.email_set_field("email-form-smtp-host", &host, cx);
            self.email_set_field("email-form-smtp-port", &preset.smtp.port.to_string(), cx);
            with_state(cx, |state| state.smtp_tls = preset.smtp.tls);
        }
        cx.notify();
    }

    /// Reads accounts and rules once the page exists.
    fn refresh_email(&mut self, cx: &mut Context<Self>) {
        let Some(service) = service() else {
            with_state(cx, |state| {
                state.loaded = true;
                state.error = Some("The email service is not available.".into());
            });
            cx.notify();
            return;
        };
        let generation = with_state(cx, |state| {
            state.generation += 1;
            state.loading = true;
            state.error = None;
            state.generation
        });
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            let accounts = service.list_accounts()?;
            let rules = service.list_rules(None)?;
            Ok::<_, String>((accounts, rules))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |_this, cx| {
                let stale = with_state(cx, |state| {
                    if state.generation != generation {
                        return true;
                    }
                    state.loading = false;
                    state.loaded = true;
                    false
                });
                if stale {
                    return;
                }
                match result {
                    Ok((accounts, rules)) => with_state(cx, |state| {
                        state.accounts = accounts;
                        state.rules = rules;
                    }),
                    Err(error) => with_state(cx, |state| state.error = Some(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The form's current input, ports parsed and validated.
    fn email_form_input(&mut self, cx: &mut Context<Self>) -> Result<AccountInput, String> {
        let imap_port = self
            .email_value("email-form-imap-port", cx)
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port > 0)
            .ok_or_else(|| "Provide a valid IMAP port.".to_owned())?;
        let smtp_port = self
            .email_value("email-form-smtp-port", cx)
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port > 0)
            .ok_or_else(|| "Provide a valid SMTP port.".to_owned())?;
        let (id, imap_tls, smtp_tls) = with_state(cx, |state| {
            (state.form_id.clone(), state.imap_tls, state.smtp_tls)
        });
        let password = {
            let value = self.email_value("email-form-password", cx);
            (!value.is_empty()).then_some(value)
        };
        Ok(AccountInput {
            id,
            name: self.email_value("email-form-name", cx),
            address: self.email_value("email-form-address", cx),
            username: self.email_value("email-form-username", cx),
            password,
            imap: ServerConfig {
                host: self.email_value("email-form-imap-host", cx),
                port: imap_port,
                tls: imap_tls,
            },
            smtp: ServerConfig {
                host: self.email_value("email-form-smtp-host", cx),
                port: smtp_port,
                tls: smtp_tls,
            },
        })
    }

    fn email_open_form(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let account = id.as_ref().and_then(|id| {
            with_state(cx, |state| {
                state
                    .accounts
                    .iter()
                    .find(|status| status.account.id == *id)
                    .map(|status| status.account.clone())
            })
        });
        let images_allowed = account.as_ref().is_some_and(|account| {
            service().is_some_and(|service| service.images_allowed_for_account(&account.id))
        });
        with_state(cx, |state| {
            state.form_open = true;
            state.form_id = id;
            state.form_error = None;
            state.test_report = None;
            state.preset_note = None;
            state.preset = None;
            state.form_images = images_allowed;
            match &account {
                Some(account) => {
                    state.imap_tls = account.imap.tls;
                    state.smtp_tls = account.smtp.tls;
                }
                None => {
                    state.imap_tls = TlsMode::Tls;
                    state.smtp_tls = TlsMode::Tls;
                }
            }
        });
        let (name, address, username, imap_host, imap_port, smtp_host, smtp_port) = match &account {
            Some(account) => (
                account.name.clone(),
                account.address.clone(),
                account.username.clone(),
                account.imap.host.clone(),
                account.imap.port.to_string(),
                account.smtp.host.clone(),
                account.smtp.port.to_string(),
            ),
            None => (
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                "993".into(),
                String::new(),
                "465".into(),
            ),
        };
        self.email_set_field("email-form-name", &name, cx);
        self.email_set_field("email-form-address", &address, cx);
        self.email_set_field("email-form-username", &username, cx);
        self.email_set_field("email-form-password", "", cx);
        self.email_set_field("email-form-imap-host", &imap_host, cx);
        self.email_set_field("email-form-imap-port", &imap_port, cx);
        self.email_set_field("email-form-smtp-host", &smtp_host, cx);
        self.email_set_field("email-form-smtp-port", &smtp_port, cx);
        cx.notify();
    }

    fn email_close_form(&mut self, cx: &mut Context<Self>) {
        with_state(cx, |state| {
            state.form_open = false;
            state.form_id = None;
            state.form_error = None;
            state.test_report = None;
            state.preset_note = None;
        });
        cx.notify();
    }

    /// Saves the form: creates the account or updates the edited one.
    fn email_save_account(&mut self, cx: &mut Context<Self>) {
        let busy = with_state(cx, |state| state.busy.is_some());
        if busy {
            return;
        }
        let input = match self.email_form_input(cx) {
            Ok(input) => input,
            Err(error) => {
                with_state(cx, |state| state.form_error = Some(error));
                cx.notify();
                return;
            }
        };
        let Some(service) = service() else {
            return;
        };
        let editing = input.id.is_some();
        let images_allowed = with_state(cx, |state| state.form_images);
        with_state(cx, |state| {
            state.busy = Some("Saving the account…".into());
            state.form_error = None;
        });
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            let account = if editing {
                service.update_account(input)?
            } else {
                service.add_account(input)?
            };
            service.set_images_allowed_for_account(&account.id, images_allowed)?;
            Ok::<_, String>(account)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                with_state(cx, |state| state.busy = None);
                match result {
                    Ok(_) => {
                        with_state(cx, |state| {
                            state.form_open = false;
                            state.form_id = None;
                            state.notice = Some(if editing {
                                "Account updated.".into()
                            } else {
                                "Account added.".into()
                            });
                        });
                        this.refresh_email(cx);
                    }
                    Err(error) => with_state(cx, |state| state.form_error = Some(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Tests the form's connection without saving anything.
    fn email_test_form(&mut self, cx: &mut Context<Self>) {
        let busy = with_state(cx, |state| state.busy.is_some() || state.testing);
        if busy {
            return;
        }
        let input = match self.email_form_input(cx) {
            Ok(input) => input,
            Err(error) => {
                with_state(cx, |state| state.form_error = Some(error));
                cx.notify();
                return;
            }
        };
        let Some(service) = service() else {
            return;
        };
        with_state(cx, |state| {
            state.testing = true;
            state.test_report = None;
            state.form_error = None;
        });
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.test_connection_input(&input) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |_this, cx| {
                with_state(cx, |state| {
                    state.testing = false;
                    match result {
                        Ok(report) => state.test_report = Some(report),
                        Err(error) => state.form_error = Some(error),
                    }
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Tests a stored account's credentials.
    fn email_test_account(&mut self, id: String, cx: &mut Context<Self>) {
        let busy = with_state(cx, |state| state.busy.is_some());
        if busy {
            return;
        }
        let Some(service) = service() else {
            return;
        };
        with_state(cx, |state| {
            state.busy = Some("Testing the connection…".into())
        });
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.test_account(&id) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |_this, cx| {
                with_state(cx, |state| {
                    state.busy = None;
                    match result {
                        Ok(report) => {
                            state.notice = Some(if report.ok() {
                                "Connection OK (IMAP and SMTP).".into()
                            } else {
                                let imap = report.imap_error.as_deref().unwrap_or("OK");
                                let smtp = report.smtp_error.as_deref().unwrap_or("OK");
                                format!("Connection test failed: IMAP {imap}, SMTP {smtp}")
                            });
                        }
                        Err(error) => state.error = Some(error),
                    }
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Removes an account after the native confirmation.
    fn email_remove_account(
        &mut self,
        id: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = service() else {
            return;
        };
        let address = with_state(cx, |state| {
            state
                .accounts
                .iter()
                .find(|status| status.account.id == id)
                .map(|status| status.account.address.clone())
                .unwrap_or_default()
        });
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &format!("Remove {address}?"),
            Some("The account, its local messages and its vault credentials are deleted."),
            &["Remove account", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if !matches!(answer.await, Ok(0)) {
                return;
            }
            let work = cx
                .background_executor()
                .spawn(async move { service.remove_account(&id) });
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => with_state(cx, |state| {
                        state.notice = Some("Account removed.".into());
                    }),
                    Err(error) => with_state(cx, |state| state.error = Some(error)),
                }
                this.refresh_email(cx);
            });
        })
        .detach();
    }

    fn email_open_rule(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let rule = id.as_ref().and_then(|id| {
            with_state(cx, |state| {
                state.rules.iter().find(|rule| rule.id == *id).cloned()
            })
        });
        with_state(cx, |state| {
            state.rule_open = true;
            state.rule_id = id;
            state.rule_error = None;
            state.rule_mark_read = rule.as_ref().is_some_and(|rule| rule.actions.mark_read);
            state.rule_star = rule.as_ref().is_some_and(|rule| rule.actions.star);
            state.rule_archive = rule.as_ref().is_some_and(|rule| rule.actions.archive);
            state.rule_trash = rule.as_ref().is_some_and(|rule| rule.actions.trash);
        });
        let (name, from, subject, folder, move_to) = match &rule {
            Some(rule) => (
                rule.name.clone(),
                rule.match_from.clone(),
                rule.match_subject.clone(),
                rule.match_folder.clone(),
                rule.actions.move_to.clone().unwrap_or_default(),
            ),
            None => Default::default(),
        };
        self.email_set_field("email-rule-name", &name, cx);
        self.email_set_field("email-rule-from", &from, cx);
        self.email_set_field("email-rule-subject", &subject, cx);
        self.email_set_field("email-rule-folder", &folder, cx);
        self.email_set_field("email-rule-move-to", &move_to, cx);
        cx.notify();
    }

    fn email_save_rule(&mut self, cx: &mut Context<Self>) {
        let busy = with_state(cx, |state| state.busy.is_some());
        if busy {
            return;
        }
        let (id, mark_read, star, archive, trash) = with_state(cx, |state| {
            (
                state.rule_id.clone(),
                state.rule_mark_read,
                state.rule_star,
                state.rule_archive,
                state.rule_trash,
            )
        });
        let move_to = self.email_value("email-rule-move-to", cx);
        let input = RuleInput {
            id,
            account_id: None,
            name: self.email_value("email-rule-name", cx),
            enabled: true,
            match_from: self.email_value("email-rule-from", cx),
            match_subject: self.email_value("email-rule-subject", cx),
            match_folder: self.email_value("email-rule-folder", cx),
            actions: RuleActions {
                mark_read,
                star,
                archive,
                trash,
                move_to: (!move_to.trim().is_empty()).then_some(move_to),
                add_label: None,
            },
        };
        let Some(service) = service() else {
            return;
        };
        with_state(cx, |state| {
            state.busy = Some("Saving the rule…".into());
            state.rule_error = None;
        });
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.save_rule(input) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                with_state(cx, |state| state.busy = None);
                match result {
                    Ok(_) => {
                        with_state(cx, |state| {
                            state.rule_open = false;
                            state.rule_id = None;
                            state.notice = Some("Rule saved.".into());
                        });
                        this.refresh_email(cx);
                    }
                    Err(error) => with_state(cx, |state| state.rule_error = Some(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn email_delete_rule(&mut self, id: String, cx: &mut Context<Self>) {
        let busy = with_state(cx, |state| state.busy.is_some());
        if busy {
            return;
        }
        let Some(service) = service() else {
            return;
        };
        with_state(cx, |state| state.busy = Some("Deleting the rule…".into()));
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { service.delete_rule(&id) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                with_state(cx, |state| state.busy = None);
                match result {
                    Ok(_) => this.refresh_email(cx),
                    Err(error) => with_state(cx, |state| state.error = Some(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Settings → Email: accounts, the account form and the rules.
    pub(super) fn email_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let should_load = with_state(cx, |state| !state.loaded && !state.loading);
        if should_load {
            self.refresh_email(cx);
        }
        let mut page = Vec::new();
        let (error, said, busy) = with_state(cx, |state| {
            (
                state.error.clone(),
                state.notice.clone(),
                state.busy.clone(),
            )
        });
        if let Some(error) = error {
            page.push(notice("email-error", Tone::Bad, error, None));
        }
        if let Some(text) = said {
            page.push(notice("email-notice", Tone::Good, text, None));
        }
        if let Some(busy) = busy {
            page.push(notice("email-busy", Tone::Info, busy, None));
        }
        if with_state(cx, |state| state.form_open) {
            page.push(self.email_form_group(cx));
        }
        page.push(self.email_accounts_group(cx));
        page.push(self.email_rules_group(cx));
        let tools = self.toggle_row(
            "email-enabled",
            true,
            "Let agents use your mail",
            Some("They read it and save drafts. Only you can send."),
            self.prefs.email_enabled,
            cx,
            |p, on| p.email_enabled = on,
        );
        page.push(self.group(
            Some("email-tools-group"),
            false,
            "Agents",
            None,
            None,
            vec![tools],
        ));
        page
    }

    fn email_accounts_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (accounts, loaded, reading) = with_state(cx, |state| {
            (state.accounts.clone(), state.loaded, state.loading)
        });
        let mut rows: Vec<AnyElement> = Vec::new();
        if reading && accounts.is_empty() {
            rows.push(loading("Loading accounts…"));
        } else if accounts.is_empty() && loaded {
            rows.push(empty("mail", "No accounts yet", None, None).into_any_element());
        }
        for status in &accounts {
            let account = &status.account;
            let id = account.id.clone();
            let badge = if status.last_error.is_some() {
                status_badge("Error", status_fail(), false)
            } else if status.syncing {
                status_badge("Syncing…", status_warn(), false)
            } else {
                status_badge("Ready", status_ok(), false)
            };
            // What went wrong is worth more than the counters.
            let detail = match &status.last_error {
                Some(error) => error.clone(),
                None if status.unread_total > 0 => {
                    format!("{} · {} unread", account.address, status.unread_total)
                }
                None => account.address.clone(),
            };
            let (test_id, edit_id, remove_id) = (id.clone(), id.clone(), id.clone());
            let menu = self.more_menu(
                SharedString::from(format!("email-more-{id}")),
                format!("More for {}", account.name),
                false,
                vec![
                    Choice::new(
                        format!("email-test-{id}"),
                        "Test connection",
                        "refresh-cw",
                        move |this, _, cx| this.email_test_account(test_id.clone(), cx),
                    ),
                    Choice::new(
                        format!("email-edit-{id}"),
                        "Edit…",
                        "pencil",
                        move |this, _, cx| this.email_open_form(Some(edit_id.clone()), cx),
                    ),
                    Choice::new(
                        format!("email-remove-{id}"),
                        "Remove…",
                        "trash",
                        move |this, window, cx| {
                            this.email_remove_account(remove_id.clone(), window, cx)
                        },
                    )
                    .danger(),
                ],
                cx,
            );
            let first = rows.is_empty();
            rows.push(self.row_with(
                None,
                first,
                Some(mark(icon("mail", 16.).text_color(content(0.7))).into_any_element()),
                account.name.clone(),
                Some(detail.into()),
                vec![badge, menu],
            ));
        }
        let add = secondary_button("email-add-account", "Add account", false, false)
            .on_click(cx.listener(|this, _, _, cx| this.email_open_form(None, cx)))
            .into_any_element();
        self.group(
            Some("email-accounts"),
            true,
            titled("Accounts", "Passwords are kept in the encrypted Vault."),
            None,
            Some(add),
            rows,
        )
    }

    fn email_form_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (
            editing,
            form_error,
            testing,
            test_report,
            preset_note,
            imap_tls,
            smtp_tls,
            form_images,
        ) = with_state(cx, |state| {
            (
                state.form_id.is_some(),
                state.form_error.clone(),
                state.testing,
                state.test_report.clone(),
                state.preset_note.clone(),
                state.imap_tls,
                state.smtp_tls,
                state.form_images,
            )
        });
        let mut rows: Vec<AnyElement> = vec![
            self.email_labelled("email-form-name", cx),
            self.email_labelled("email-form-address", cx),
            self.email_labelled("email-form-username", cx),
        ];
        let secret_box = self.email_field("email-form-password", cx);
        rows.push(
            labelled(
                if editing {
                    titled("New password", "Leave it empty to keep the saved one.")
                } else {
                    titled("Password", "Many providers need an app password.")
                },
                secret_box,
            )
            .into_any_element(),
        );
        if let Some(preset_note) = preset_note {
            rows.push(
                div()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(content(0.55))
                    .child(preset_note)
                    .into_any_element(),
            );
        }
        let imap_tls_select = self.select(
            "email-imap-tls",
            "IMAP security",
            imap_tls.id(),
            vec![
                ("tls".to_owned(), "TLS".into(), None),
                ("starttls".to_owned(), "STARTTLS".into(), None),
                ("none".to_owned(), "None".into(), None),
            ],
            Some(116.),
            cx,
            |_, value, cx| {
                with_state(cx, |state| {
                    state.imap_tls = TlsMode::from_id(&value).unwrap_or(TlsMode::Tls)
                });
                cx.notify();
            },
        );
        rows.push(self.email_server(
            "Incoming (IMAP)",
            "email-form-imap-host",
            "email-form-imap-port",
            imap_tls_select,
            cx,
        ));
        let smtp_tls_select = self.select(
            "email-smtp-tls",
            "SMTP security",
            smtp_tls.id(),
            vec![
                ("tls".to_owned(), "TLS".into(), None),
                ("starttls".to_owned(), "STARTTLS".into(), None),
                ("none".to_owned(), "None".into(), None),
            ],
            Some(116.),
            cx,
            |_, value, cx| {
                with_state(cx, |state| {
                    state.smtp_tls = TlsMode::from_id(&value).unwrap_or(TlsMode::Tls)
                });
                cx.notify();
            },
        );
        rows.push(self.email_server(
            "Outgoing (SMTP)",
            "email-form-smtp-host",
            "email-form-smtp-port",
            smtp_tls_select,
            cx,
        ));
        let images_toggle = self.toggle(
            "email-form-images",
            "Always show remote images",
            form_images,
            false,
            cx,
            |_this, on, cx| {
                with_state(cx, |state| state.form_images = on);
                cx.notify();
            },
        );
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(10.))
                .border_b_1()
                .border_color(content(0.06))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(content(0.92))
                                .child("Remote images"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(content(0.45))
                                .child("Load images automatically when opening mail. Off blocks them per message."),
                        ),
                )
                .child(images_toggle)
                .into_any_element(),
        );
        let mut said: Vec<(String, gpui::Hsla)> = Vec::new();
        if let Some(report) = test_report {
            for (name, ok, error) in [
                ("IMAP", report.imap_ok, report.imap_error),
                ("SMTP", report.smtp_ok, report.smtp_error),
            ] {
                said.push(if ok {
                    (format!("{name} works"), status_ok())
                } else {
                    (
                        format!("{name}: {}", error.unwrap_or_else(|| "failed".into())),
                        status_fail(),
                    )
                });
            }
        }
        if let Some(error) = form_error {
            said.push((error, status_fail()));
        }
        rows.extend(said.into_iter().map(|(text, tint)| {
            div()
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(tint)
                .child(text)
                .into_any_element()
        }));
        let test = secondary_button(
            "email-test-form",
            if testing { "Testing…" } else { "Test" },
            false,
            testing,
        )
        .on_click(cx.listener(|this, _, _, cx| this.email_test_form(cx)))
        .into_any_element();
        let cancel = secondary_button("email-cancel-form", "Cancel", false, false)
            .on_click(cx.listener(|this, _, _, cx| this.email_close_form(cx)))
            .into_any_element();
        let save = primary_button(
            "email-save-account",
            if editing { "Save" } else { "Add account" },
            false,
        )
        .on_click(cx.listener(|this, _, _, cx| this.email_save_account(cx)))
        .into_any_element();
        rows.push(form_actions(vec![cancel, test, save]));
        div()
            .pb(px(30.))
            .child(self.group(
                Some("email-form"),
                true,
                if editing {
                    "Edit account"
                } else {
                    "New account"
                },
                None,
                None,
                vec![form(rows)],
            ))
            .into_any_element()
    }

    fn email_rules_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (rules, rule_open, rule_error, mark_read, star, archive, trash) =
            with_state(cx, |state| {
                (
                    state.rules.clone(),
                    state.rule_open,
                    state.rule_error.clone(),
                    state.rule_mark_read,
                    state.rule_star,
                    state.rule_archive,
                    state.rule_trash,
                )
            });
        let mut rows: Vec<AnyElement> = Vec::new();
        if rules.is_empty() && !rule_open {
            rows.push(
                empty(
                    "filter",
                    "No rules yet",
                    Some("Sort incoming mail by itself.".into()),
                    None,
                )
                .into_any_element(),
            );
        }
        for rule in &rules {
            let id = rule.id.clone();
            let delete_id = id.clone();
            let edit_id = id.clone();
            let mut actions: Vec<String> = Vec::new();
            if rule.actions.mark_read {
                actions.push("mark read".into());
            }
            if rule.actions.star {
                actions.push("star".into());
            }
            if rule.actions.archive {
                actions.push("archive".into());
            }
            if rule.actions.trash {
                actions.push("trash".into());
            }
            if let Some(folder) = &rule.actions.move_to {
                actions.push(format!("move to {folder}"));
            }
            let mut matches: Vec<String> = Vec::new();
            if !rule.match_from.is_empty() {
                matches.push(format!("from {}", rule.match_from));
            }
            if !rule.match_subject.is_empty() {
                matches.push(format!("subject {}", rule.match_subject));
            }
            if !rule.match_folder.is_empty() {
                matches.push(format!("folder {}", rule.match_folder));
            }
            let first = rows.is_empty();
            rows.push(
                self.row(
                    None,
                    first,
                    rule.name.clone(),
                    Some(
                        format!(
                            "{} → {}{}",
                            if matches.is_empty() {
                                "Every message".to_owned()
                            } else {
                                matches.join(" · ")
                            },
                            actions.join(", "),
                            if rule.enabled { "" } else { " · off" }
                        )
                        .into(),
                    ),
                    vec![self.more_menu(
                        SharedString::from(format!("email-rule-more-{id}")),
                        format!("More for {}", rule.name),
                        false,
                        vec![
                            Choice::new(
                                format!("email-rule-edit-{id}"),
                                "Edit…",
                                "pencil",
                                move |this, _, cx| this.email_open_rule(Some(edit_id.clone()), cx),
                            ),
                            Choice::new(
                                format!("email-rule-delete-{id}"),
                                "Delete",
                                "trash",
                                move |this, _, cx| this.email_delete_rule(delete_id.clone(), cx),
                            )
                            .danger(),
                        ],
                        cx,
                    )],
                ),
            );
        }
        if rule_open {
            let mut fields: Vec<AnyElement> = vec![
                self.email_labelled("email-rule-name", cx),
                self.email_labelled("email-rule-from", cx),
                self.email_labelled("email-rule-subject", cx),
                self.email_labelled("email-rule-folder", cx),
                self.email_labelled("email-rule-move-to", cx),
            ];
            let mut actions: Vec<AnyElement> = Vec::new();
            for (id, label, on) in [
                ("email-rule-mark-read", "Mark as read", mark_read),
                ("email-rule-star", "Star", star),
                ("email-rule-archive", "Archive", archive),
                ("email-rule-trash", "Move to trash", trash),
            ] {
                let toggle = self.toggle(id, label, on, false, cx, move |_, value, cx| {
                    with_state(cx, |state| match id {
                        "email-rule-mark-read" => state.rule_mark_read = value,
                        "email-rule-star" => state.rule_star = value,
                        "email-rule-archive" => state.rule_archive = value,
                        _ => state.rule_trash = value,
                    });
                    cx.notify();
                });
                actions.push(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(12.5))
                        .child(toggle)
                        .child(label)
                        .into_any_element(),
                );
            }
            fields.push(
                labelled(
                    "Then",
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x_5()
                        .gap_y_2()
                        .children(actions),
                )
                .into_any_element(),
            );
            if let Some(error) = rule_error {
                fields.push(
                    div()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(status_fail())
                        .child(error)
                        .into_any_element(),
                );
            }
            let cancel = secondary_button("email-rule-cancel", "Cancel", false, false)
                .on_click(cx.listener(|this, _, _, cx| {
                    let _ = this;
                    with_state(cx, |state| {
                        state.rule_open = false;
                        state.rule_id = None;
                    });
                    cx.notify();
                }))
                .into_any_element();
            let save = primary_button("email-rule-save", "Save rule", false)
                .on_click(cx.listener(|this, _, _, cx| this.email_save_rule(cx)))
                .into_any_element();
            fields.push(form_actions(vec![cancel, save]));
            let first = rows.is_empty();
            rows.push(
                div()
                    .when(!first, |d| d.border_t_1().border_color(content(0.05)))
                    .child(form(fields))
                    .into_any_element(),
            );
        }
        let add = secondary_button("email-add-rule", "New rule", false, false)
            .on_click(cx.listener(|this, _, _, cx| this.email_open_rule(None, cx)))
            .into_any_element();
        self.group(
            Some("email-rules"),
            false,
            titled(
                "Rules",
                "Rules run as mail arrives. A field left empty matches every message.",
            ),
            None,
            Some(add),
            rows,
        )
    }
}
