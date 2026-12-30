//! Shared Malibu free-preset controller and card used by first-run onboarding
//! and Settings → Providers.
//! Network work (device sign-in polling, model discovery, harness config) runs
//! on worker threads; the UI only receives coarse state updates.
use crate::{
    primitives::focus_ring, provider_runtimes::RuntimePhase, settings::widgets::status_badge,
    theme::*,
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, FontWeight, Hsla, Role, SharedString,
    Stateful, Task, Window, div, prelude::*, px, rgb,
};
use native_code_core::{
    malibu::{self, AccountStatus, Catalog, DeviceAuth, LoginOutcome, Model, Tier},
    provider::{self, Kind},
    runtimes::{self as cli_runtimes, Entry},
    vault,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

pub(crate) trait MalibuHost: Sized + 'static {
    fn malibu_ui(&self) -> &MalibuUi;
    fn malibu_ui_mut(&mut self) -> &mut MalibuUi;
    /// Make the chosen Malibu model the default (`pi` + `malibu/<id>`).
    fn malibu_apply_model(&mut self, model_id: String, cx: &mut Context<Self>);
    /// Clean defaults that pointed at Malibu after a disconnect.
    fn malibu_cleared(&mut self, cx: &mut Context<Self>);
    /// Start the verified Pi download when it is missing and pinned.
    fn malibu_install_harness(&mut self, cx: &mut Context<Self>);
    fn malibu_harness(&self) -> HarnessInfo;
}

#[derive(Clone, Debug, Default)]
pub(crate) struct HarnessInfo {
    pub installed: bool,
    pub version: Option<String>,
    pub phase: Option<RuntimePhase>,
    pub entry: Option<Entry>,
}

impl HarnessInfo {
    pub(crate) fn new(
        status_known: bool,
        status_installed: bool,
        managed_version: Option<String>,
        phase: Option<RuntimePhase>,
    ) -> Self {
        Self {
            installed: if status_known {
                status_installed
            } else {
                provider::resolve(Kind::Pi).is_some()
            },
            version: managed_version,
            phase,
            entry: cli_runtimes::entry(Kind::Pi),
        }
    }
    fn ready(&self) -> bool {
        self.installed || matches!(self.phase, Some(RuntimePhase::Installed { .. }))
    }
    fn shown_version(&self) -> Option<String> {
        self.version.clone().or_else(|| match &self.phase {
            Some(RuntimePhase::Installed { version }) => Some(version.clone()),
            _ => None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LoginUi {
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_in: u64,
    pub started: Instant,
    pub transient: Option<String>,
}

impl LoginUi {
    fn from_auth(auth: DeviceAuth) -> Self {
        Self {
            user_code: auth.user_code,
            verification_uri: auth.verification_uri,
            verification_uri_complete: auth.verification_uri_complete,
            expires_in: auth.expires_in,
            started: Instant::now(),
            transient: None,
        }
    }
    fn open_url(&self) -> &str {
        if self.verification_uri_complete.trim().is_empty() {
            &self.verification_uri
        } else {
            &self.verification_uri_complete
        }
    }
}

pub(crate) struct MalibuUi {
    data_dir: Option<PathBuf>,
    pub connected: bool,
    vault_entry_id: Option<String>,
    pub account: Option<AccountStatus>,
    pub catalog: Option<Catalog>,
    pub selected_model: Option<String>,
    pi_config_initialized: bool,
    pi_provider_preexisting: bool,
    pub load_error: Option<String>,
    pub state_error: Option<String>,
    pub vault_error: Option<String>,
    pub refreshing: bool,
    pub refresh_error: Option<String>,
    pub harness_error: Option<String>,
    pub login: Option<LoginUi>,
    pub login_error: Option<String>,
    pub disconnect_confirm: bool,
    login_generation: u64,
    models_generation: u64,
    cancel: Option<Arc<AtomicBool>>,
    _login_task: Option<Task<()>>,
    _models_task: Option<Task<()>>,
}

impl Drop for MalibuUi {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
    }
}

impl MalibuUi {
    pub(crate) fn new(data_dir: Option<PathBuf>) -> Self {
        let mut ui = Self {
            data_dir,
            connected: false,
            vault_entry_id: None,
            account: None,
            catalog: None,
            selected_model: None,
            pi_config_initialized: false,
            pi_provider_preexisting: false,
            load_error: None,
            state_error: None,
            vault_error: None,
            refreshing: false,
            refresh_error: None,
            harness_error: None,
            login: None,
            login_error: None,
            disconnect_confirm: false,
            login_generation: 0,
            models_generation: 0,
            cancel: None,
            _login_task: None,
            _models_task: None,
        };
        if let Some(dir) = ui.data_dir.clone() {
            match malibu::load_state(&dir) {
                Ok(state) => {
                    ui.vault_entry_id = state.vault_entry_id;
                    ui.account = state.account_status;
                    ui.catalog = state.catalog;
                    ui.selected_model = state.selected_model;
                    ui.pi_config_initialized = state.pi_config_initialized;
                    ui.pi_provider_preexisting = state.pi_provider_preexisting;
                    ui.connected = ui.vault_entry_id.is_some();
                }
                Err(error) => ui.load_error = Some(error),
            }
        }
        if let Some(service) = vault::global() {
            match malibu::find_vault_entry(&service) {
                Ok(Some(entry)) => {
                    ui.connected = true;
                    ui.vault_entry_id = Some(entry.id);
                }
                Ok(None) => {
                    ui.connected = false;
                    ui.vault_entry_id = None;
                }
                Err(error) => ui.vault_error = Some(error),
            }
        }
        ui
    }

    #[cfg(test)]
    pub(crate) fn seed_for_test(
        &mut self,
        connected: bool,
        account: Option<AccountStatus>,
        catalog: Option<Catalog>,
        selected_model: Option<String>,
    ) {
        self.connected = connected;
        self.vault_entry_id = connected.then(|| "ent_test_malibu".to_owned());
        self.account = account;
        self.catalog = catalog;
        self.selected_model = selected_model;
        self.pi_config_initialized = false;
        self.pi_provider_preexisting = false;
        self.load_error = None;
        self.state_error = None;
        self.vault_error = None;
        self.refresh_error = None;
        self.harness_error = None;
        self.login_error = None;
        self.login = None;
        self.disconnect_confirm = false;
        self.refreshing = false;
    }

    #[cfg(test)]
    pub(crate) fn seed_login_for_test(&mut self, auth: DeviceAuth) {
        self.login = Some(LoginUi::from_auth(auth));
    }

    fn persist(&mut self) {
        let Some(dir) = self.data_dir.clone() else {
            return;
        };
        let state = malibu::ConnectionState {
            vault_entry_id: self.vault_entry_id.clone(),
            selected_model: self.selected_model.clone(),
            account_status: self.account.clone(),
            catalog: self.catalog.clone(),
            pi_config_initialized: self.pi_config_initialized,
            pi_provider_preexisting: self.pi_provider_preexisting,
            ..Default::default()
        };
        match malibu::save_state(&dir, &state) {
            Ok(()) => self.state_error = None,
            Err(error) => self.state_error = Some(error),
        }
    }
}

enum LoginMessage {
    Auth(DeviceAuth),
    Transient(String),
    Done(Result<LoginOutcome, String>),
}

pub(crate) fn maybe_refresh_on_open<T: MalibuHost>(this: &mut T, cx: &mut Context<T>) {
    if cx.is_test() {
        return;
    }
    let now = native_code_core::time::now_ms() as i64;
    let stale = {
        let state = this.malibu_ui();
        state.connected
            && !state.refreshing
            && state
                .catalog
                .as_ref()
                .is_none_or(|catalog| now.saturating_sub(catalog.fetched_ms) > 15 * 60 * 1000)
    };
    if stale {
        refresh_models(this, cx, false);
    }
}

pub(crate) fn start_login<T: MalibuHost>(this: &mut T, cx: &mut Context<T>) {
    {
        let state = this.malibu_ui_mut();
        if let Some(cancel) = state.cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        state._login_task = None;
        state.login = None;
        state.login_error = None;
        state.disconnect_confirm = false;
        state.login_generation = state.login_generation.wrapping_add(1);
    }
    let Some(service) = vault::global() else {
        this.malibu_ui_mut().login_error =
            Some("The Vault is unavailable. Restart Native Code before connecting Malibu.".into());
        cx.notify();
        return;
    };
    let status = service.status();
    if status.locked || !status.initialized {
        let message = if status.needs_passphrase() {
            "Unlock the Vault in Settings → Vault, then connect Malibu.".to_owned()
        } else {
            status.locked_message().to_owned()
        };
        this.malibu_ui_mut().login_error = Some(message);
        cx.notify();
        return;
    }
    let generation = this.malibu_ui().login_generation;
    let cancel = Arc::new(AtomicBool::new(false));
    this.malibu_ui_mut().cancel = Some(cancel.clone());
    let (sender, receiver) = async_channel::unbounded::<LoginMessage>();
    let worker_cancel = cancel.clone();
    let base = malibu::BASE_URL.to_string();
    std::thread::spawn(move || {
        let options = malibu::DeviceFlowOptions::default();
        let progress = sender.clone();
        let result = malibu::run_device_login(&base, &service, &worker_cancel, &options, |event| {
            let message = match event {
                malibu::DeviceEvent::Auth(auth) => LoginMessage::Auth(auth),
                malibu::DeviceEvent::Transient(error) => LoginMessage::Transient(error),
            };
            let _ = progress.send_blocking(message);
        });
        let _ = sender.send_blocking(LoginMessage::Done(result));
    });
    let task = cx.spawn(async move |weak, cx| {
        while let Ok(message) = receiver.recv().await {
            let done = matches!(message, LoginMessage::Done(_));
            let connected = weak
                .update(cx, |this, cx| {
                    let state = this.malibu_ui_mut();
                    if state.login_generation != generation {
                        return false;
                    }
                    match message {
                        LoginMessage::Auth(auth) => {
                            let url = auth.open_url().to_owned();
                            state.login = Some(LoginUi::from_auth(auth));
                            cx.open_url(&url);
                            cx.notify();
                            false
                        }
                        LoginMessage::Transient(error) => {
                            if let Some(login) = state.login.as_mut() {
                                login.transient = Some(error);
                                cx.notify();
                            }
                            false
                        }
                        LoginMessage::Done(Ok(LoginOutcome::Connected {
                            entry_id,
                            account_status,
                        })) => {
                            state.connected = true;
                            state.vault_entry_id = Some(entry_id);
                            state.account = account_status;
                            state.login = None;
                            state.login_error = None;
                            state.vault_error = None;
                            state.refresh_error = None;
                            state.cancel = None;
                            state.persist();
                            true
                        }
                        LoginMessage::Done(Ok(LoginOutcome::Denied)) => {
                            state.login = None;
                            state.cancel = None;
                            state.login_error =
                                Some("Malibu sign-in was denied. Try again when you're ready.".into());
                            cx.notify();
                            false
                        }
                        LoginMessage::Done(Ok(LoginOutcome::Expired)) => {
                            state.login = None;
                            state.cancel = None;
                            state.login_error =
                                Some("The sign-in code expired. Start again to get a new code.".into());
                            cx.notify();
                            false
                        }
                        LoginMessage::Done(Ok(LoginOutcome::InvalidGrant)) => {
                            state.login = None;
                            state.cancel = None;
                            state.login_error = Some(
                                "That sign-in code is no longer valid. Start again with Connect with browser."
                                    .into(),
                            );
                            cx.notify();
                            false
                        }
                        LoginMessage::Done(Ok(LoginOutcome::Cancelled)) => {
                            state.login = None;
                            state.cancel = None;
                            cx.notify();
                            false
                        }
                        LoginMessage::Done(Err(error)) => {
                            state.login = None;
                            state.cancel = None;
                            state.login_error = Some(error);
                            cx.notify();
                            false
                        }
                    }
                })
                .unwrap_or(false);
            if connected {
                let _ = weak.update(cx, |this, cx| {
                    if this.malibu_ui().login_generation == generation {
                        refresh_models(this, cx, true);
                    }
                });
                break;
            }
            if done {
                break;
            }
        }
    });
    this.malibu_ui_mut()._login_task = Some(task);
    cx.notify();
}

pub(crate) fn cancel_login<T: MalibuHost>(this: &mut T, cx: &mut Context<T>) {
    let state = this.malibu_ui_mut();
    if let Some(cancel) = state.cancel.take() {
        cancel.store(true, Ordering::SeqCst);
    }
    state._login_task = None;
    state.login = None;
    state.login_error = None;
    state.login_generation = state.login_generation.wrapping_add(1);
    cx.notify();
}

pub(crate) fn refresh_models<T: MalibuHost>(this: &mut T, cx: &mut Context<T>, force_apply: bool) {
    let Some(service) = vault::global() else {
        let state = this.malibu_ui_mut();
        state.refreshing = false;
        state.refresh_error =
            Some("The Vault is unavailable. Restart Native Code before refreshing Malibu.".into());
        cx.notify();
        return;
    };
    let (entry_id, account, selected, first_write) = {
        let state = this.malibu_ui_mut();
        (
            state.vault_entry_id.clone(),
            state.account.clone(),
            state.selected_model.clone(),
            !state.pi_config_initialized,
        )
    };
    let key = match malibu::read_api_key(&service, entry_id.as_deref()) {
        Ok(Some(key)) => key,
        Ok(None) => {
            let state = this.malibu_ui_mut();
            state.refreshing = false;
            state.connected = false;
            state.refresh_error =
                Some("Malibu isn't connected. Choose Connect with browser to sign in.".into());
            cx.notify();
            return;
        }
        Err(error) => {
            let state = this.malibu_ui_mut();
            state.refreshing = false;
            state.refresh_error = Some(error);
            cx.notify();
            return;
        }
    };
    let generation = {
        let state = this.malibu_ui_mut();
        state.models_generation = state.models_generation.wrapping_add(1);
        state.refreshing = true;
        state.refresh_error = None;
        state.models_generation
    };
    let account_bg = account.clone();
    let selected_bg = selected.clone();
    let work = cx.background_executor().spawn(async move {
        let catalog = malibu::fetch_catalog(Some(key.as_str()))?;
        let selected = selected_bg
            .filter(|id| catalog.is_usable(id, account_bg.as_ref()))
            .or_else(|| catalog.default_model(account_bg.as_ref()));
        let harness = match malibu::pi_models_path() {
            Ok(path) => malibu::write_pi_config(&path, &catalog),
            Err(error) => Err(error),
        };
        Ok::<_, String>((catalog, selected, harness))
    });
    let task = cx.spawn(async move |weak, cx| {
        let result = work.await;
        let (apply_model, install) = weak
            .update(cx, |this, cx| {
                let state = this.malibu_ui_mut();
                if state.models_generation != generation {
                    return (None, false);
                }
                state.refreshing = false;
                match result {
                    Err(error) => {
                        state.refresh_error = Some(error);
                        cx.notify();
                        (None, false)
                    }
                    Ok((catalog, selected, harness)) => {
                        let previous = state.selected_model.clone();
                        state.catalog = Some(catalog);
                        state.selected_model = selected.clone();
                        state.refresh_error = None;
                        match harness {
                            Ok(write) => {
                                state.harness_error = None;
                                if first_write {
                                    state.pi_provider_preexisting = write.pre_existing_provider;
                                }
                                state.pi_config_initialized = true;
                            }
                            Err(error) => {
                                state.harness_error = Some(error);
                            }
                        }
                        state.persist();
                        let apply = selected.filter(|model| {
                            force_apply || previous.as_deref() != Some(model.as_str())
                        });
                        cx.notify();
                        (apply, force_apply)
                    }
                }
            })
            .unwrap_or((None, false));
        if let Some(model) = apply_model {
            let _ = weak.update(cx, |this, cx| this.malibu_apply_model(model, cx));
        }
        if install {
            let _ = weak.update(cx, |this, cx| this.malibu_install_harness(cx));
        }
    });
    this.malibu_ui_mut()._models_task = Some(task);
    cx.notify();
}

pub(crate) fn disconnect<T: MalibuHost>(this: &mut T, cx: &mut Context<T>) {
    {
        let state = this.malibu_ui_mut();
        if let Some(cancel) = state.cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        state._login_task = None;
        state._models_task = None;
        state.login = None;
        state.login_error = None;
        state.disconnect_confirm = false;
        state.login_generation = state.login_generation.wrapping_add(1);
        state.models_generation = state.models_generation.wrapping_add(1);
        state.refreshing = false;
    }
    let (entry_id, pi_initialized, pi_preexisting) = {
        let state = this.malibu_ui();
        (
            state.vault_entry_id.clone(),
            state.pi_config_initialized,
            state.pi_provider_preexisting,
        )
    };
    if let Some(service) = vault::global()
        && let Err(error) = malibu::delete_api_key(&service, entry_id.as_deref())
    {
        let state = this.malibu_ui_mut();
        state.vault_error = Some(error);
        cx.notify();
        return;
    }
    let harness_error = if pi_initialized && !pi_preexisting {
        malibu::pi_models_path()
            .and_then(|path| malibu::remove_pi_provider(&path))
            .err()
    } else {
        None
    };
    {
        let state = this.malibu_ui_mut();
        state.connected = false;
        state.vault_entry_id = None;
        state.account = None;
        state.catalog = None;
        state.selected_model = None;
        state.pi_config_initialized = false;
        state.pi_provider_preexisting = false;
        state.refresh_error = None;
        state.harness_error = harness_error;
        state.vault_error = None;
        state.persist();
    }
    this.malibu_cleared(cx);
    cx.notify();
}

pub(crate) fn choose_model<T: MalibuHost>(this: &mut T, model_id: String, cx: &mut Context<T>) {
    let usable = {
        let state = this.malibu_ui();
        state
            .catalog
            .as_ref()
            .is_some_and(|catalog| catalog.is_usable(&model_id, state.account.as_ref()))
    };
    if !usable {
        return;
    }
    {
        let state = this.malibu_ui_mut();
        state.selected_model = Some(model_id.clone());
        state.persist();
    }
    this.malibu_apply_model(model_id, cx);
    cx.notify();
}

#[derive(Clone, Copy)]
pub(crate) struct CardStyle {
    pub framed: bool,
    pub heading: bool,
}

impl CardStyle {
    pub(crate) fn onboarding() -> Self {
        Self {
            framed: true,
            heading: true,
        }
    }
    pub(crate) fn settings() -> Self {
        Self {
            framed: false,
            heading: false,
        }
    }
}

fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    danger: bool,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    let (bg, ink) = primary_action(true);
    let base = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .h(px(28.))
        .px(px(10.))
        .flex_shrink_0()
        .rounded(px(8.))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .text_size(px(11.5))
        .line_height(px(15.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label);
    let base = if primary {
        base.bg(bg)
            .text_color(ink)
            .border_color(gpui::transparent_black())
    } else if danger {
        base.bg(content(0.04))
            .text_color(status_fail())
            .border_color(content(0.1))
    } else {
        base.bg(content(0.05))
            .text_color(content(0.78))
            .border_color(content(0.1))
    };
    if disabled {
        base.opacity(0.42)
    } else {
        base.tab_index(0)
            .focus(focus_ring)
            .cursor_pointer()
            .hover(move |style| {
                if primary {
                    style.bg(bg.opacity(0.88))
                } else if danger {
                    style
                        .bg(status_fail().opacity(0.1))
                        .text_color(status_fail())
                } else {
                    style.bg(content(0.1)).text_color(content(1.))
                }
            })
            .on_click(on_click)
    }
}

fn link_button(id: &'static str, label: &'static str, url: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .focus(focus_ring)
        .cursor_pointer()
        .rounded(px(6.))
        .px(px(4.))
        .py(px(2.))
        .text_size(px(11.))
        .line_height(px(15.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(accent_color())
        .hover(|style| style.bg(accent_color().opacity(0.1)))
        .child(label)
        .on_click(move |_, _, cx| cx.open_url(url))
}

fn error_row(selector: &'static str, text: String, tint: Hsla) -> AnyElement {
    div()
        .debug_selector(move || selector.to_string())
        .flex()
        .items_start()
        .gap(px(6.))
        .rounded(px(8.))
        .bg(tint.opacity(0.08))
        .px(px(9.))
        .py(px(6.))
        .child(icon("alert-circle", 13.).text_color(tint))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(11.5))
                .line_height(px(16.))
                .text_color(tint)
                .child(text),
        )
        .into_any_element()
}

fn format_tokens(tokens: Option<u64>) -> String {
    match tokens {
        Some(n) if n >= 1_000_000 => {
            let value = (n as f64 / 1_000_000.0 * 10.0).round() / 10.0;
            if (value - value.round()).abs() < 0.05 {
                format!("{}M", value.round() as u64)
            } else {
                format!("{value:.1}M")
            }
        }
        Some(n) if n >= 1_000 => format!("{}K", (n as f64 / 1_000.0).round() as u64),
        Some(n) => format!("{n}"),
        None => "context unknown".into(),
    }
}

pub(crate) fn render_card<T: MalibuHost>(
    this: &T,
    cx: &mut Context<T>,
    style: CardStyle,
) -> AnyElement {
    let state = this.malibu_ui();
    let connected = state.connected;
    let account = state.account.clone();
    let catalog = state.catalog.clone();
    let selected = state.selected_model.clone();
    let login = state.login.clone();
    let login_error = state.login_error.clone();
    let refresh_error = state.refresh_error.clone();
    let vault_error = state.vault_error.clone();
    let load_error = state.load_error.clone();
    let state_error = state.state_error.clone();
    let harness_error = state.harness_error.clone();
    let refreshing = state.refreshing;
    let disconnect_confirm = state.disconnect_confirm;
    let harness = this.malibu_harness();
    let tier = account
        .as_ref()
        .map(AccountStatus::tier)
        .unwrap_or(Tier::TestDrive);

    let tile = div()
        .size(px(38.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(11.))
        .border_1()
        .border_color(content(0.12))
        .bg(gpui::linear_gradient(
            135.,
            gpui::linear_color_stop(rgb(0xF76B57), 0.),
            gpui::linear_color_stop(rgb(0x143A45), 1.),
        ))
        .child(icon("sparkles", 18.).text_color(gpui::white()));

    let mut controls = div().flex().items_center().flex_wrap().gap(px(6.));
    if !connected {
        if login.is_none() {
            controls = controls.child(
                button(
                    "malibu-connect",
                    "Connect with browser",
                    true,
                    false,
                    false,
                    cx.listener(|this, _, _, cx| start_login(this, cx)),
                )
                .debug_selector(|| "malibu-connect".into()),
            );
        }
    } else {
        let refresh_label = if refreshing {
            "Refreshing…"
        } else {
            "Refresh"
        };
        controls = controls
            .child(
                button(
                    "malibu-refresh",
                    refresh_label,
                    false,
                    false,
                    refreshing || login.is_some(),
                    cx.listener(|this, _, _, cx| refresh_models(this, cx, false)),
                )
                .debug_selector(|| "malibu-refresh".into()),
            )
            .child(
                button(
                    "malibu-reconnect",
                    "Reconnect",
                    false,
                    false,
                    login.is_some(),
                    cx.listener(|this, _, _, cx| start_login(this, cx)),
                )
                .debug_selector(|| "malibu-reconnect".into()),
            )
            .child(
                button(
                    "malibu-disconnect",
                    "Disconnect",
                    false,
                    true,
                    login.is_some(),
                    cx.listener(|this, _, _, cx| {
                        this.malibu_ui_mut().disconnect_confirm = true;
                        cx.notify();
                    }),
                )
                .debug_selector(|| "malibu-disconnect".into()),
            );
    }

    let mut heading = div().min_w(px(160.)).flex_1().flex().flex_col().gap(px(2.));
    if style.heading {
        heading = heading.child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(7.))
                .child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.96))
                        .child("Start free with Malibu"),
                )
                .when(connected, |d| {
                    d.child(status_badge("Connected", status_ok(), true))
                }),
        );
    } else if connected {
        heading = heading.child(div().flex().items_center().gap(px(6.)).child(status_badge(
            "Connected",
            status_ok(),
            true,
        )));
    }
    heading = heading.child(
        div()
            .text_size(px(11.5))
            .line_height(px(16.))
            .text_color(content(0.52))
            .child(if connected {
                "Free daily quota is ready. Pick a free model; tools and Bots run through the managed Pi harness."
            } else {
                "Free daily quota on Malibu's coding models · no card needed · full coding tools through Pi"
            }),
    );

    let header = div()
        .flex()
        .items_start()
        .gap(px(11.))
        .child(tile)
        .child(heading)
        .child(div().flex_shrink_0().child(controls));

    let mut card = div()
        .debug_selector(|| "malibu-card".into())
        .flex()
        .flex_col()
        .gap(px(10.));
    if style.framed {
        card = card
            .rounded(px(12.))
            .border_1()
            .border_color(accent_color().opacity(if connected { 0.32 } else { 0.22 }))
            .bg(content(0.028))
            .px(px(12.))
            .py(px(11.));
    } else {
        card = card.px_4().py_3();
    }
    card = card.child(header);

    if disconnect_confirm && connected {
        card = card.child(
            div()
                .debug_selector(|| "malibu-disconnect-panel".into())
                .rounded(px(9.))
                .border_1()
                .border_color(status_fail().opacity(0.3))
                .bg(status_fail().opacity(0.06))
                .px(px(10.))
                .py(px(8.))
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(8.))
                .child(
                    div()
                        .min_w(px(140.))
                        .flex_1()
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .text_color(content(0.72))
                        .child("Disconnect Malibu? The Vault key is removed and, if Native Code created the Pi provider block, it is removed too. Your other Pi providers stay."),
                )
                .child(
                    button(
                        "malibu-disconnect-cancel",
                        "Cancel",
                        false,
                        false,
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.malibu_ui_mut().disconnect_confirm = false;
                            cx.notify();
                        }),
                    )
                    .debug_selector(|| "malibu-disconnect-cancel".into()),
                )
                .child(
                    button(
                        "malibu-disconnect-confirm",
                        "Disconnect",
                        false,
                        true,
                        false,
                        cx.listener(|this, _, _, cx| disconnect(this, cx)),
                    )
                    .debug_selector(|| "malibu-disconnect-confirm".into()),
                ),
        );
    }

    if let Some(login) = &login {
        let open_url = login.open_url().to_owned();
        let minutes = (login.expires_in / 60).max(1);
        let mut panel = div()
            .debug_selector(|| "malibu-login-panel".into())
            .rounded(px(10.))
            .border_1()
            .border_color(accent_color().opacity(0.35))
            .bg(content(0.035))
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(icon("globe", 14.).text_color(accent_color()))
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.9))
                            .child("Approve sign-in in your browser"),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(content(0.52))
                    .child(format!(
                        "Check that the page shows this code and approve it within {minutes} minutes. Keep this window open."
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        div()
                            .debug_selector(|| "malibu-login-code".into())
                            .rounded(px(8.))
                            .border_1()
                            .border_color(content(0.12))
                            .bg(content(0.05))
                            .px(px(12.))
                            .py(px(6.))
                            .font_family("monospace")
                            .text_size(px(17.))
                            .line_height(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.95))
                            .child(login.user_code.clone()),
                    )
                    .child(
                        button(
                            "malibu-login-open",
                            "Open browser again",
                            false,
                            false,
                            false,
                            move |_, _, cx| cx.open_url(&open_url),
                        )
                        .debug_selector(|| "malibu-login-open".into()),
                    )
                    .child(
                        button(
                            "malibu-login-cancel",
                            "Cancel",
                            false,
                            false,
                            false,
                            cx.listener(|this, _, _, cx| cancel_login(this, cx)),
                        )
                        .debug_selector(|| "malibu-login-cancel".into()),
                    ),
            );
        if let Some(transient) = &login.transient {
            panel = panel.child(
                div()
                    .debug_selector(|| "malibu-login-transient".into())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon("loader", 12.).text_color(status_warn()))
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(status_warn())
                            .child(format!("{transient} Retrying…")),
                    ),
            );
        }
        card = card.child(panel);
    }

    if let Some(error) = login_error {
        card = card.child(error_row("malibu-login-error", error, status_fail()));
    }
    if let Some(error) = load_error {
        card = card.child(error_row(
            "malibu-state-error",
            format!("Malibu state could not be read: {error}"),
            status_warn(),
        ));
    }
    if let Some(error) = state_error {
        card = card.child(error_row(
            "malibu-state-error",
            format!("Couldn't save Malibu state: {error}"),
            status_warn(),
        ));
    }

    if connected {
        let tier_text = match &account {
            Some(_) => format!("{} · {} free requests/day", tier.label(), tier.allowance()),
            None => "Free tier · Test Drive defaults".to_owned(),
        };
        card = card.child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(8.))
                .child(
                    div()
                        .debug_selector(|| "malibu-tier".into())
                        .child(status_badge(tier_text, status_ok(), true)),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .line_height(px(15.))
                        .text_color(content(0.42))
                        .child(
                            "Resets 00:00 UTC · Pay-as-you-go and Unlimited work on the same key",
                        ),
                )
                .child(link_button(
                    "malibu-console",
                    "Malibu Console ↗",
                    malibu::CONSOLE_URL,
                )),
        );

        let free_models: Vec<Model> = catalog
            .as_ref()
            .map(|catalog| catalog.free_models().into_iter().cloned().collect())
            .unwrap_or_default();
        if catalog.is_none() {
            card = card.child(
                div()
                    .debug_selector(|| "malibu-models-empty".into())
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(content(0.5))
                    .child("No model catalog loaded yet. Refresh models to fetch Malibu's free routes."),
            );
        } else if free_models.is_empty() {
            let text = match &selected {
                Some(model) => format!(
                    "Malibu didn't advertise free routes right now. Paid models still work on this key · default malibu/{model}."
                ),
                None => "Malibu didn't advertise free routes right now. Paid models still work on this key."
                    .into(),
            };
            card = card.child(
                div()
                    .debug_selector(|| "malibu-models-empty".into())
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(content(0.5))
                    .child(text),
            );
        } else {
            let mut list = div()
                .debug_selector(|| "malibu-models".into())
                .flex()
                .flex_col()
                .gap(px(5.));
            for model in free_models {
                let Some(free) = model.free.clone() else {
                    continue;
                };
                let locked = !free.is_available(tier);
                let selected_here = selected.as_deref() == Some(model.id.as_str());
                let context = format_tokens(model.context_window);
                let lock_hint = free.unlock_hint();
                let id_for_debug = model.id.clone();
                let id_for_click = model.id.clone();
                let id_for_lock = model.id.clone();
                let mut row = div()
                    .id(SharedString::from(format!("malibu-model-{}", model.id)))
                    .debug_selector(move || format!("malibu-model-{}", id_for_debug))
                    .role(Role::RadioButton)
                    .aria_label(SharedString::from(model.name.clone()))
                    .aria_selected(selected_here)
                    .min_h(px(40.))
                    .py(px(6.))
                    .px(px(9.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if selected_here {
                        accent_color().opacity(0.65)
                    } else {
                        content(0.08)
                    })
                    .bg(if selected_here {
                        content(0.085)
                    } else {
                        content(0.022)
                    })
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        icon(
                            if selected_here {
                                "check-circle"
                            } else {
                                "sparkles"
                            },
                            14.,
                        )
                        .text_color(if locked {
                            content(0.32)
                        } else if selected_here {
                            accent_color()
                        } else {
                            content(0.48)
                        }),
                    )
                    .child(
                        div()
                            .min_w(px(120.))
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if locked { content(0.5) } else { content(0.92) })
                                    .child(model.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .line_height(px(14.))
                                    .text_color(content(0.4))
                                    .child(format!("{} · {} context", model.id, context)),
                            ),
                    );
                if locked {
                    row = row.opacity(0.72).child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(icon("square-lock", 12.).text_color(status_warn()))
                            .child(
                                div()
                                    .debug_selector(move || format!("malibu-lock-{id_for_lock}"))
                                    .max_w(px(190.))
                                    .text_size(px(10.5))
                                    .line_height(px(14.))
                                    .text_color(status_warn())
                                    .child(format!("Locked · {lock_hint}")),
                            ),
                    );
                } else {
                    row = row
                        .tab_index(0)
                        .focus(focus_ring)
                        .cursor_pointer()
                        .hover(|style| {
                            style
                                .bg(content(0.07))
                                .border_color(accent_color().opacity(0.35))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            choose_model(this, id_for_click.clone(), cx)
                        }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .rounded_full()
                                .px(px(7.))
                                .py(px(2.))
                                .bg(status_ok().opacity(0.12))
                                .text_size(px(10.))
                                .line_height(px(13.))
                                .text_color(status_ok())
                                .child("Free"),
                        );
                }
                list = list.child(row);
            }
            card = card.child(list);
            if let Some(selected) = &selected {
                card = card.child(
                    div()
                        .debug_selector(|| "malibu-selected".into())
                        .text_size(px(10.5))
                        .line_height(px(15.))
                        .text_color(content(0.42))
                        .child(format!(
                            "Default for new threads and Bots: Pi · malibu/{selected}"
                        )),
                );
            }
        }

        if let Some(error) = &refresh_error {
            card = card.child(error_row(
                "malibu-refresh-error",
                error.clone(),
                status_warn(),
            ));
        }
        if let Some(error) = &vault_error {
            card = card.child(error_row(
                "malibu-vault-error",
                error.clone(),
                status_warn(),
            ));
        }

        let mut harness_box = div()
            .debug_selector(|| "malibu-harness".into())
            .rounded(px(9.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.02))
            .px(px(10.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(6.));
        let mut row = div().flex().items_center().gap(px(8.));
        if harness.ready() {
            let version = harness
                .shown_version()
                .map(|version| format!(" v{version}"))
                .unwrap_or_default();
            row = row
                .child(icon("check-circle", 14.).text_color(status_ok()))
                .child(
                    div()
                        .min_w(px(140.))
                        .flex_1()
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(content(0.72))
                        .child(format!(
                            "Pi harness{version} ready · tool-calling threads and Bots"
                        )),
                )
                .child(
                    div()
                        .debug_selector(|| "malibu-harness-ready".into())
                        .rounded_full()
                        .px(px(7.))
                        .py(px(2.))
                        .bg(status_ok().opacity(0.12))
                        .text_size(px(10.))
                        .text_color(status_ok())
                        .child("Tools on"),
                );
        } else {
            let busy = harness.phase.as_ref().is_some_and(RuntimePhase::busy);
            let detail = match &harness.entry {
                Some(entry) => format!(
                    "Verified download v{} · {:.0} MB · Native Code keeps it updated",
                    entry.version,
                    entry.size as f64 / (1024.0 * 1024.0)
                ),
                None => format!("Install the Pi CLI first: `{}`", malibu::PI_INSTALL_COMMAND),
            };
            row = row
                .child(icon("terminal", 14.).text_color(content(0.55)))
                .child(
                    div()
                        .min_w(px(140.))
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(content(0.78))
                                .child("Pi harness not installed · install it once to run tool-calling threads and Bots"),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .line_height(px(14.))
                                .text_color(content(0.42))
                                .child(detail),
                        ),
                );
            if harness.entry.is_some() {
                let label = if busy {
                    "Installing…"
                } else if matches!(&harness.phase, Some(RuntimePhase::Failed { .. })) {
                    "Retry install"
                } else {
                    "Install Pi"
                };
                row = row.child(
                    button(
                        "malibu-harness-install",
                        label,
                        true,
                        false,
                        busy,
                        cx.listener(|this, _, _, cx| this.malibu_install_harness(cx)),
                    )
                    .debug_selector(|| "malibu-harness-install".into()),
                );
            } else {
                row = row.child(
                    button(
                        "malibu-harness-docs",
                        "Pi docs",
                        false,
                        false,
                        false,
                        |_, _, cx| cx.open_url(malibu::PI_DOCS_URL),
                    )
                    .debug_selector(|| "malibu-harness-docs".into()),
                );
            }
        }
        harness_box = harness_box.child(row);
        if let Some(phase) = &harness.phase {
            match phase {
                RuntimePhase::Downloading { .. }
                | RuntimePhase::Verifying
                | RuntimePhase::Extracting => {
                    let label = phase.label();
                    let width = phase
                        .percent()
                        .map(|pct| (pct / 100.0).clamp(0.02, 1.0))
                        .unwrap_or(0.35);
                    harness_box = harness_box.child(
                        div()
                            .debug_selector(|| "malibu-harness-progress".into())
                            .flex()
                            .flex_col()
                            .gap_1()
                            .w_full()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(icon("loader", 12.).text_color(content(0.55)))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .line_height(px(14.))
                                            .text_color(content(0.55))
                                            .child(label),
                                    ),
                            )
                            .child(
                                div()
                                    .h(px(3.))
                                    .w_full()
                                    .rounded_full()
                                    .bg(content(0.08))
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .bg(content(0.6))
                                            .w(gpui::relative(width)),
                                    ),
                            ),
                    );
                }
                RuntimePhase::Failed { error } => {
                    harness_box = harness_box.child(
                        div()
                            .debug_selector(|| "malibu-harness-error".into())
                            .text_size(px(10.5))
                            .line_height(px(15.))
                            .text_color(status_fail())
                            .child(format!("Couldn't install Pi: {error}")),
                    );
                }
                RuntimePhase::Installed { .. } => {}
            }
        }
        if let Some(error) = &harness_error {
            harness_box = harness_box.child(
                div()
                    .debug_selector(|| "malibu-harness-error".into())
                    .text_size(px(10.5))
                    .line_height(px(15.))
                    .text_color(status_fail())
                    .child(format!("Couldn't update Pi config: {error}")),
            );
        }
        card = card.child(harness_box);
        card = card.child(
            div()
                .text_size(px(10.))
                .line_height(px(14.))
                .text_color(content(0.38))
                .child("Your key stays in the encrypted Vault; Pi reads it from MALIBU_API_KEY at launch. Other providers in ~/.pi/agent/models.json stay untouched."),
        );
    } else {
        if let Some(error) = vault_error {
            card = card.child(error_row("malibu-vault-error", error, status_warn()));
        }
        if let Some(error) = refresh_error {
            card = card.child(error_row("malibu-refresh-error", error, status_warn()));
        }
    }

    card.into_any_element()
}

#[cfg(test)]
pub(crate) fn test_catalog() -> Catalog {
    malibu::parse_catalog(
        br#"{
            "object": "list",
            "data": [
                {
                    "id": "glm-5.3-flash-free",
                    "modality": "chat",
                    "capabilities": {"tools": true, "reasoning": true, "vision": false, "context_length": 131072, "max_output_tokens": 16384},
                    "max_context_tokens": 131072,
                    "free_access": {"min_tier": "test_drive", "requires": "verified_account", "paid_alternative": "glm-5.3-flash"}
                },
                {
                    "id": "deepseek-v4.1-flash-1214-free",
                    "modality": "chat",
                    "capabilities": {"tools": true, "reasoning": true, "vision": true, "context_length": 1048576, "max_output_tokens": 131072},
                    "max_context_tokens": 1048576,
                    "free_access": {"min_tier": "entry_paid", "requires": "active_paid_subscription_or_deposit", "paid_alternative": "deepseek-v4.1-flash-1214"}
                },
                {
                    "id": "deepseek-v4.1-flash-1214-uncensored-free",
                    "modality": "chat",
                    "capabilities": {"tools": true, "reasoning": true, "vision": true, "context_length": 131072, "max_output_tokens": 65536},
                    "free_access": {"min_tier": "pro_plus", "requires": "pro_max_or_unlimited_subscription", "paid_alternative": "deepseek-v4.1-flash-1214-uncensored"}
                },
                {
                    "id": "gpt-6-luna-free",
                    "modality": "chat",
                    "capabilities": {"tools": true, "reasoning": true, "vision": false, "context_length": 131072, "max_output_tokens": 32768},
                    "free_access": {"min_tier": "pro_plus", "requires": "pro_max_or_unlimited_subscription", "paid_alternative": "gpt-6-luna"}
                },
                {
                    "id": "deepseek-v4.1-flash-1214",
                    "modality": "chat",
                    "capabilities": {"tools": true, "reasoning": true, "vision": true, "context_length": 1048576, "max_output_tokens": 131072}
                }
            ]
        }"#,
    )
    .unwrap()
}

#[cfg(test)]
pub(crate) fn test_account(tier: Tier) -> AccountStatus {
    match tier {
        Tier::TestDrive => AccountStatus::default(),
        Tier::EntryPaid => AccountStatus {
            funded: true,
            ..Default::default()
        },
        Tier::ProPlus => AccountStatus {
            plan_tier: "pro".into(),
            ..Default::default()
        },
    }
}

#[cfg(test)]
pub(crate) fn test_auth() -> DeviceAuth {
    DeviceAuth {
        user_code: "BCDF-GHJK".into(),
        verification_uri: malibu::CONNECT_URL.into(),
        verification_uri_complete: format!("{}?code=BCDF-GHJK", malibu::CONNECT_URL),
        expires_in: 600,
        interval: 5,
    }
}
