//! Settings → Connectors: connected apps (Composio + direct MCP), the
//! Vault-backed Composio API key, direct-MCP detection and per-app backend
//! choice. All network/Vault work runs on the background executor; the page
//! keeps a snapshot of app statuses and never holds the key beyond the input.
use super::super::widgets::{note, primary_button, secondary_button, status_badge};
use super::super::{Section, SettingsView};
use crate::input::Input;
use crate::theme::*;
use gpui::{AnyElement, Context, Entity, FontWeight, SharedString, Task, div, prelude::*, px, rgb};
use native_code_core::connectors::{
    self, AppView, Backend, BackendPreference, CATEGORIES, ConnectOutcome, ConnectorsService,
    Snapshot,
};

#[derive(Default)]
pub(crate) struct ConnectorsState {
    pub snapshot: Option<Snapshot>,
    pub loading: bool,
    pub loaded: bool,
    pub busy: Option<String>,
    pub notice: Option<(String, bool)>,
    pub error: Option<String>,
    pub query: String,
    pub category: String,
    pub generation: u64,
    pub task: Option<Task<()>>,
    pub oauth_url: Option<String>,
}

fn service() -> Option<std::sync::Arc<ConnectorsService>> {
    connectors::global()
}

fn field_spec(key: &str) -> (&'static str, &'static str, bool) {
    match key {
        "connectors-filter" => ("Filter apps", "Search apps", false),
        "connectors-composio-key" => ("Composio API key", "Paste Composio API key", true),
        _ => ("Value", "Value", false),
    }
}

fn monogram_tile(app: &AppView) -> AnyElement {
    let tint: gpui::Hsla = rgb(app.accent).into();
    div()
        .size(px(32.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .border_1()
        .border_color(tint.opacity(0.35))
        .bg(tint.opacity(if is_light() { 0.14 } else { 0.18 }))
        .text_size(px(if app.monogram.len() > 1 { 10. } else { 13. }))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tint)
        .child(app.monogram.clone())
        .into_any_element()
}

impl SettingsView {
    pub(in crate::settings) fn watch_connectors(&mut self, cx: &mut Context<Self>) {
        if self.section == Section::Connectors {
            self.refresh_connectors(cx);
        }
    }

    pub(in crate::settings) fn leave_connectors(&mut self, cx: &mut Context<Self>) {
        self.connectors.generation += 1;
        self.connectors.task = None;
        self.connectors.loading = false;
        self.connectors.busy = None;
        if let Some(input) = self.fields.get("connectors-composio-key") {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
    }

    fn refresh_connectors(&mut self, cx: &mut Context<Self>) {
        let generation = self.connectors.generation.wrapping_add(1);
        self.connectors.generation = generation;
        self.connectors.loading = true;
        self.connectors.error = None;
        cx.notify();
        let Some(service) = service() else {
            self.connectors.snapshot = Some(ConnectorsService::default_snapshot());
            self.connectors.loading = false;
            self.connectors.loaded = true;
            cx.notify();
            return;
        };
        let work = cx
            .background_executor()
            .spawn(async move { service.snapshot() });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let snapshot = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.snapshot = Some(snapshot);
                this.connectors.loading = false;
                this.connectors.loaded = true;
                cx.notify();
            });
        }));
    }

    fn connectors_input(&mut self, key: &'static str, cx: &mut Context<Self>) -> Entity<Input> {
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
                if key == "connectors-filter" {
                    self._subscriptions.push(cx.subscribe(
                        &input,
                        |this, input, _: &crate::input::Changed, cx| {
                            this.connectors.query = input.read(cx).content.to_string();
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

    fn connectors_field(&mut self, key: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let input = self.connectors_input(key, cx);
        let selector = format!("settings-{key}");
        div()
            .debug_selector(move || selector.clone())
            .w(px(260.))
            .max_w_full()
            .h(px(30.))
            .flex()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(content(0.12))
            .bg(content(0.03))
            .px(px(8.))
            .child(input)
            .into_any_element()
    }

    fn connectors_value(&self, key: &str, cx: &Context<Self>) -> String {
        self.fields
            .get(key)
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_default()
    }

    fn connectors_clear_key(&mut self, cx: &mut Context<Self>) {
        if let Some(input) = self.fields.get("connectors-composio-key") {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
    }

    fn connectors_set_notice(&mut self, message: impl Into<String>, error: bool) {
        self.connectors.notice = Some((message.into(), error));
    }

    fn save_composio_key(&mut self, cx: &mut Context<Self>) {
        if self.connectors.busy.is_some() {
            return;
        }
        let key = self.connectors_value("connectors-composio-key", cx);
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        if key.trim().is_empty() {
            self.connectors_set_notice("Paste a Composio API key first.", true);
            cx.notify();
            return;
        }
        self.connectors.busy = Some("Saving Composio API key in the Vault…".into());
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.save_composio_key(&key) });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                match result {
                    Ok(()) => {
                        this.connectors_clear_key(cx);
                        this.connectors_set_notice("Composio API key saved in the Vault.", false);
                        this.refresh_connectors(cx);
                    }
                    Err(error) => this.connectors_set_notice(error, true),
                }
                cx.notify();
            });
        }));
    }

    fn test_composio_key(&mut self, cx: &mut Context<Self>) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        self.connectors.busy = Some("Testing the Composio API key…".into());
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.composio_test() });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                match result {
                    Ok(message) => this.connectors_set_notice(message, false),
                    Err(error) => this.connectors_set_notice(error, true),
                }
                cx.notify();
            });
        }));
    }

    fn connectors_connect(&mut self, app_id: String, cx: &mut Context<Self>) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        self.connectors.busy = Some(format!("Starting the connection for {app_id}…"));
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.connect(&app_id) });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                match result {
                    Ok(ConnectOutcome::Direct { detail, .. }) => {
                        this.connectors_set_notice(detail, false);
                        this.refresh_connectors(cx);
                    }
                    Ok(ConnectOutcome::OAuth {
                        app, redirect_url, ..
                    }) => {
                        this.connectors.oauth_url = Some(redirect_url.clone());
                        cx.open_url(&redirect_url);
                        this.connectors_set_notice(
                            format!(
                                "Complete the sign-in for {app} in your browser, then press Test."
                            ),
                            false,
                        );
                        this.refresh_connectors(cx);
                    }
                    Err(error) => this.connectors_set_notice(error, true),
                }
                cx.notify();
            });
        }));
    }

    fn connectors_disconnect(&mut self, app_id: String, cx: &mut Context<Self>) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        self.connectors.busy = Some(format!("Disconnecting {app_id} from Composio…"));
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.disconnect(&app_id) });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                match result {
                    Ok(0) => this.connectors_set_notice(
                        "No active Composio connection to remove for this app.",
                        false,
                    ),
                    Ok(_) => {
                        this.connectors.oauth_url = None;
                        this.connectors_set_notice("Disconnected from Composio.", false);
                        this.refresh_connectors(cx);
                    }
                    Err(error) => this.connectors_set_notice(error, true),
                }
                cx.notify();
            });
        }));
    }

    fn connectors_test_app(&mut self, app_id: String, cx: &mut Context<Self>) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        self.connectors.busy = Some(format!("Testing {app_id}…"));
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.test(&app_id) });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                match result {
                    Ok(message) => this.connectors_set_notice(message, false),
                    Err(error) => this.connectors_set_notice(error, true),
                }
                cx.notify();
            });
        }));
    }

    fn connectors_set_backend(
        &mut self,
        app_id: String,
        preference: BackendPreference,
        cx: &mut Context<Self>,
    ) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        self.connectors.notice = None;
        let generation = self.connectors.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.set_preference(&app_id, preference) });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.connectors_set_notice(
                            format!("Backend preference set to {}.", preference.label()),
                            false,
                        );
                        this.refresh_connectors(cx);
                    }
                    Err(error) => this.connectors_set_notice(error, true),
                }
                cx.notify();
            });
        }));
    }

    fn connectors_notice_banner(&self) -> Option<AnyElement> {
        let (message, error) = self.connectors.notice.clone()?;
        Some(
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
        )
    }

    fn connectors_composio_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self
            .connectors
            .snapshot
            .clone()
            .unwrap_or_else(ConnectorsService::default_snapshot);
        let key_saved = snapshot.composio_key_saved;
        let busy = self.connectors.busy.is_some();
        let key_field = self.connectors_field("connectors-composio-key", cx);
        let save = primary_button("connectors-composio-save", "Save key", busy)
            .debug_selector(|| "settings-connectors-save".into())
            .child("Save key")
            .when(!busy, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.save_composio_key(cx)))
            })
            .into_any_element();
        let test = secondary_button("connectors-composio-test", "Test", false, busy)
            .debug_selector(|| "settings-connectors-test".into())
            .child("Test")
            .when(!busy, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.test_composio_key(cx)))
            })
            .into_any_element();
        let badge = if key_saved {
            status_badge("Saved in Vault", status_ok(), true)
        } else {
            status_badge("Not configured", content(0.5), false)
        };
        let mut children = vec![self.row(
            Some("connectors-composio-key"),
            true,
            "Composio API key",
            Some(
                "Stored in the encrypted Vault as \"Composio API key\" and never shown in clear. Unlock Settings → Vault to use it after a restart."
                    .into(),
            ),
            vec![badge, key_field, save, test],
        )];
        if let Some(error) = snapshot.composio_error.clone() {
            children.push(
                div()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(content(0.05))
                    .text_size(px(12.))
                    .text_color(rgb(0xf87171))
                    .child(error)
                    .into_any_element(),
            );
        }
        children.push(note(
            "Composio is the default aggregator for most apps. Get an API key at dashboard.composio.dev and paste it above; it is sent only to backend.composio.dev.",
        ));
        self.group(
            Some("connectors-composio"),
            false,
            "Composio",
            Some(
                "Default backend for most apps, with managed OAuth and a bounded action catalog."
                    .into(),
            ),
            None,
            children,
        )
    }

    fn connectors_direct_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self
            .connectors
            .snapshot
            .clone()
            .unwrap_or_else(ConnectorsService::default_snapshot);
        let direct = snapshot.direct;
        let busy = self.connectors.busy.is_some();
        let github_badge = if direct.github_ready {
            status_badge("Detected", status_ok(), true)
        } else {
            status_badge("Not detected", content(0.5), false)
        };
        let google_badge = if direct.google_ready {
            status_badge("Detected", status_ok(), true)
        } else {
            status_badge("Not detected", content(0.5), false)
        };
        let github_detail = if let Some(source) = &direct.github_source {
            format!("{} ({source})", direct.github_hint)
        } else {
            direct.github_hint.clone()
        };
        let mut google_detail = direct.google_hint.clone();
        if let Some(adc) = &direct.google_adc {
            google_detail.push_str(&format!(" ADC: {adc}."));
        }
        if direct.google_gcloud {
            google_detail.push_str(" gcloud CLI detected.");
        }
        let refresh = secondary_button("connectors-redetect", "Re-detect", false, busy)
            .debug_selector(|| "settings-connectors-redetect".into())
            .child(icon("refresh-cw", 14.))
            .child("Re-detect")
            .when(!busy, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.refresh_connectors(cx)))
            })
            .into_any_element();
        self.group(
            Some("connectors-direct"),
            false,
            "Direct MCP detection",
            Some("Local credentials Native Code can use without Composio. When missing, apps fall back to Composio.".into()),
            Some(refresh),
            vec![
                div()
                    .debug_selector(|| "settings-connectors-direct-github".into())
                    .child(self.row(
                        Some("connectors-direct-github"),
                        true,
                        "GitHub",
                        Some(github_detail.into()),
                        vec![github_badge],
                    ))
                    .into_any_element(),
                div()
                    .debug_selector(|| "settings-connectors-direct-google".into())
                    .child(self.row(
                        Some("connectors-direct-google"),
                        false,
                        "Google Cloud / Workspace",
                        Some(google_detail.into()),
                        vec![google_badge],
                    ))
                    .into_any_element(),
                note(
                    "GitHub direct uses `gh auth token` or GITHUB_PERSONAL_ACCESS_TOKEN / GITHUB_TOKEN / GH_TOKEN with the official remote GitHub MCP server. Google Workspace direct uses workspace-mcp (`uvx workspace-mcp`) with GOOGLE_OAUTH_CLIENT_ID + GOOGLE_OAUTH_CLIENT_SECRET or ~/.config/workspace-mcp/client_secret.json.",
                ),
            ],
        )
    }

    fn connectors_app_card(
        &mut self,
        app: &AppView,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = app.id.clone();
        let badge = if app.connected {
            status_badge(app.status_label(), status_ok(), true)
        } else {
            status_badge(app.status_label(), content(0.5), false)
        };
        let status_selector = format!("settings-connectors-status-{}", app.id);
        let mut header = div()
            .flex()
            .items_center()
            .gap_3()
            .child(monogram_tile(app))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(1.))
                            .child(app.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(content(0.45))
                            .child(app.category_label.clone()),
                    ),
            );
        header = header.child(
            div()
                .debug_selector(move || status_selector.clone())
                .child(badge),
        );

        let mut card = div()
            .id(SharedString::from(format!("connectors-app-{}", app.id)))
            .debug_selector({
                let id = app.id.clone();
                move || format!("settings-connectors-app-{id}")
            })
            .w(px(300.))
            .min_w(px(250.))
            .max_w_full()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_xl()
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.03))
            .p_4()
            .child(header)
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.55))
                    .child(app.description.clone()),
            );

        let backend_line = match (app.effective_backend, app.fallback) {
            (Some(Backend::Direct), _) => "Backend: Direct MCP".to_owned(),
            (Some(Backend::Composio), true) => {
                "Backend: Composio (automatic fallback; direct MCP unavailable)".to_owned()
            }
            (Some(Backend::Composio), false) => "Backend: Composio".to_owned(),
            (None, _) => "Backend: not available yet".to_owned(),
        };
        card = card.child(
            div()
                .text_size(px(11.))
                .text_color(content(0.5))
                .child(backend_line),
        );
        if let Some(account) = app
            .composio_account
            .as_ref()
            .filter(|_| app.composio_connected)
        {
            card = card.child(
                div()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(content(0.45))
                    .child(format!("Composio account: {account}")),
            );
        }

        if app.direct_supported {
            let mut choices = Vec::new();
            for preference in BackendPreference::ALL {
                let selected = app.preference == preference;
                let app_id = app.id.clone();
                choices.push(
                    div()
                        .id(SharedString::from(format!(
                            "connectors-backend-{}-{}",
                            app.id,
                            preference.id()
                        )))
                        .debug_selector({
                            let id = app.id.clone();
                            let pref = preference.id();
                            move || format!("settings-connectors-backend-{id}-{pref}")
                        })
                        .role(gpui::Role::Button)
                        .aria_label(format!("{} backend: {}", app.name, preference.label()))
                        .aria_selected(selected)
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .border_1()
                        .border_color(content(if selected { 0.2 } else { 0.06 }))
                        .when(selected, |d| d.bg(content(0.08)).text_color(content(1.)))
                        .when(!selected, |d| d.text_color(content(0.55)))
                        .when(!busy, |d| d.cursor_pointer().hover(|s| s.bg(content(0.05))))
                        .text_size(px(11.))
                        .child(preference.label())
                        .when(!busy, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                this.connectors_set_backend(app_id.clone(), preference, cx)
                            }))
                        }),
                );
            }
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(content(0.45))
                            .child("Backend"),
                    )
                    .child(div().flex().gap_1().children(choices)),
            );
        }

        let mut actions = Vec::new();
        if app.connected && app.effective_backend == Some(Backend::Composio) {
            let disconnect_id = id.clone();
            actions.push(
                secondary_button(
                    SharedString::from(format!("connectors-disconnect-{}", app.id)),
                    "Disconnect",
                    true,
                    busy,
                )
                .debug_selector({
                    let id = app.id.clone();
                    move || format!("settings-connectors-disconnect-{id}")
                })
                .child("Disconnect")
                .when(!busy, |button| {
                    button.on_click(cx.listener(move |this, _, _, cx| {
                        this.connectors_disconnect(disconnect_id.clone(), cx)
                    }))
                })
                .into_any_element(),
            );
        } else if app.connected && app.composio_connected {
            let disconnect_id = id.clone();
            actions.push(
                secondary_button(
                    SharedString::from(format!("connectors-disconnect-{}", app.id)),
                    "Disconnect Composio",
                    true,
                    busy,
                )
                .debug_selector({
                    let id = app.id.clone();
                    move || format!("settings-connectors-disconnect-{id}")
                })
                .child("Disconnect Composio")
                .when(!busy, |button| {
                    button.on_click(cx.listener(move |this, _, _, cx| {
                        this.connectors_disconnect(disconnect_id.clone(), cx)
                    }))
                })
                .into_any_element(),
            );
        }
        if !app.connected {
            let connect_id = id.clone();
            actions.push(
                primary_button(
                    SharedString::from(format!("connectors-connect-{}", app.id)),
                    "Connect",
                    busy,
                )
                .debug_selector({
                    let id = app.id.clone();
                    move || format!("settings-connectors-connect-{id}")
                })
                .child("Connect")
                .when(!busy, |button| {
                    button.on_click(cx.listener(move |this, _, _, cx| {
                        this.connectors_connect(connect_id.clone(), cx)
                    }))
                })
                .into_any_element(),
            );
        }
        let test_id = id.clone();
        actions.push(
            secondary_button(
                SharedString::from(format!("connectors-test-{}", app.id)),
                "Test",
                false,
                busy,
            )
            .debug_selector({
                let id = app.id.clone();
                move || format!("settings-connectors-test-{id}")
            })
            .child("Test")
            .when(!busy, |button| {
                button.on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.connectors_test_app(test_id.clone(), cx)
                    }),
                )
            })
            .into_any_element(),
        );
        card = card.child(
            div()
                .mt_1()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .children(actions),
        );
        card.into_any_element()
    }

    pub(in crate::settings) fn connectors_page(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut page: Vec<AnyElement> = Vec::new();
        page.push(self.group(
            Some("connectors-enabled"),
            true,
            "Connector tools for agents",
            Some("Opt-in. Offer the connected-app tools to threads and Bots. Thread and Bot overrides live in Computer Use.".into()),
            None,
            vec![self.row(
                Some("connectors-enabled"),
                true,
                "Offer connectors tools to agents",
                Some("Agents can list apps, search actions and execute them after your confirmation for writes, sends and deletes.".into()),
                vec![self.toggle(
                    "connectors-tools",
                    "Connectors tools",
                    self.prefs.connectors_enabled,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.connectors_enabled = on),
                )],
            )],
        ));
        if let Some(banner) = self.connectors_notice_banner() {
            page.push(banner);
        }
        if let Some(busy) = self.connectors.busy.clone() {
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
        } else if self.connectors.loading && self.connectors.snapshot.is_none() {
            page.push(note("Checking apps and connections…"));
        }
        if let Some(error) = self.connectors.error.clone() {
            page.push(note(error));
        }
        if let Some(url) = self.connectors.oauth_url.clone() {
            page.push(
                div()
                    .mb_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.03))
                    .px_3()
                    .py_2()
                    .text_size(px(12.))
                    .text_color(content(0.65))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(format!("OAuth link: {url}")),
                    )
                    .child(
                        secondary_button("connectors-open-oauth", "Open in browser", false, false)
                            .debug_selector(|| "settings-connectors-open-oauth".into())
                            .child("Open in browser")
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    )
                    .into_any_element(),
            );
        }
        page.push(self.connectors_composio_group(cx));
        page.push(self.connectors_direct_group(cx));

        let snapshot = self
            .connectors
            .snapshot
            .clone()
            .unwrap_or_else(ConnectorsService::default_snapshot);
        let busy = self.connectors.busy.is_some();
        let query = self.connectors.query.trim().to_lowercase();
        let category = if self.connectors.category.is_empty() {
            "all".to_owned()
        } else {
            self.connectors.category.clone()
        };
        let apps: Vec<AppView> = snapshot
            .apps
            .iter()
            .filter(|app| category == "all" || app.category == category)
            .filter(|app| {
                query.is_empty()
                    || app.id.to_lowercase().contains(&query)
                    || app.name.to_lowercase().contains(&query)
                    || app.description.to_lowercase().contains(&query)
                    || app.category_label.to_lowercase().contains(&query)
            })
            .cloned()
            .collect();
        let filter_input = self.connectors_field("connectors-filter", cx);
        let category_options: Vec<(String, SharedString, Option<AnyElement>)> = CATEGORIES
            .iter()
            .map(|(id, label)| ((*id).to_owned(), SharedString::from(*label), None))
            .collect();
        let category_select = self.select(
            "connectors-category",
            "Category",
            &category,
            category_options,
            Some(180.),
            cx,
            |this, value, cx| {
                this.connectors.category = value;
                cx.notify();
            },
        );
        let controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(content(0.05))
            .child(filter_input)
            .child(category_select)
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(content(0.45))
                    .child(format!("{} apps", apps.len())),
            )
            .into_any_element();
        let cards: Vec<AnyElement> = if apps.is_empty() {
            vec![note("No apps match this filter.")]
        } else {
            apps.iter()
                .map(|app| self.connectors_app_card(app, busy, cx))
                .collect()
        };
        let grid = div()
            .flex()
            .flex_wrap()
            .gap_3()
            .p_4()
            .children(cards)
            .into_any_element();
        page.push(self.group(
            Some("connectors-apps"),
            false,
            "Apps",
            Some("Connect apps for threads and Bots. Each card shows its backend and status: Connected via Composio, Connected (MCP direct) or Not connected.".into()),
            None,
            vec![controls, grid],
        ));
        page.push(
            div()
                .pt_6()
                .text_size(px(11.5))
                .line_height(px(17.))
                .text_color(content(0.4))
                .child("Agents reach connected apps through the native_code_connectors tools and the `native-code connectors` CLI. Direct MCP apps (GitHub, Google Workspace) are injected as `github` / `google_workspace` in providers with per-turn MCP. App content is untrusted and write/send/delete actions require confirmation.")
                .into_any_element(),
        );
        page
    }
}
