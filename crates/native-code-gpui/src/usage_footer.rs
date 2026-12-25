use crate::{
    budget_ui::{progress_bar, status_summary, warning_banner},
    popover::{Anchor, AnchorSlot, Side, popover},
    runtime::{Database, locked},
    theme::*,
};
use gpui::{
    App, Context, FocusHandle, FontWeight, KeyBinding, Role, SharedString, Window, actions, div,
    prelude::*, px, rgb,
};
#[cfg(test)]
use native_code_core::usage::{FetchError, Snapshot};
use native_code_core::{
    provider::Kind,
    usage,
    usage_ledger::{BudgetStatus, BudgetTarget},
};
use std::time::{Duration, Instant};

mod resets;

actions!(usage_footer, [DismissUsage, ToggleUsage, RefreshUsage]);
pub(crate) fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", DismissUsage, Some("UsageDetails")),
        KeyBinding::new("enter", ToggleUsage, Some("UsageChip")),
        KeyBinding::new("space", ToggleUsage, Some("UsageChip")),
        KeyBinding::new("enter", RefreshUsage, Some("UsageRefresh")),
        KeyBinding::new("space", RefreshUsage, Some("UsageRefresh")),
    ]);
}

use crate::accounts::{Cached as CachedUsage, Key};

fn index(kind: Kind) -> usize {
    match kind {
        Kind::Codex => 0,
        Kind::Claude => 1,
        _ => {
            2 + Kind::ALL
                .iter()
                .filter(|k| !matches!(k, Kind::Codex | Kind::Claude))
                .position(|k| *k == kind)
                .unwrap()
        }
    }
}

/// Its own cached surface: clock ticks and probe completions don't rebuild chat.
pub(crate) struct UsageFooter {
    kind: Kind,
    key: Key,
    project: String,
    session: Option<i64>,
    show_accounts: bool,
    confirm_reset: Option<String>,
    _accounts_observation: Option<gpui::Subscription>,
    _account_events: Option<gpui::Subscription>,
    cache: [CachedUsage; Kind::ALL.len()],
    anchor: AnchorSlot,
    trigger: FocusHandle,
    refresh_focus: FocusHandle,
    details: FocusHandle,
    previous_focus: Option<FocusHandle>,
    open: bool,
    /// UsageFooter's `footer` variant: the classic layout's bordered strip.
    classic: bool,
    show_remaining: bool,
    store: Database,
    budget: Option<BudgetStatus>,
    budget_loaded: bool,
    _clock: gpui::Task<()>,
}
impl UsageFooter {
    pub(crate) fn context(
        &mut self,
        kind: Kind,
        profile: native_code_core::accounts::Profile,
        model: Option<&str>,
        project: String,
        session: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        let key = Key::new(kind, profile, model);
        self.project = project;
        self.session = session;
        if self.key != key {
            self.kind = kind;
            self.key = key;
            self.open = false;
            self.show_accounts = false;
            self.confirm_reset = None;
            self.cache[index(kind)] = Default::default();
            self.refresh(false, cx);
            cx.notify();
        }
    }
    pub(crate) fn new(kind: Kind, store: Database, cx: &mut Context<Self>) -> Self {
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        this.refresh(false, cx);
                        this.refresh_budget(cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let observation = crate::accounts::get(cx).map(|center| {
            cx.observe(&center, |this, center, cx| {
                if let Some(state) = center.read(cx).usage.get(&this.key).cloned() {
                    this.cache[index(this.kind)] = state;
                }
                cx.notify();
            })
        });
        let mut this = Self {
            _account_events: crate::accounts::get(cx).map(|center| {
                cx.subscribe(
                    &center,
                    |_this, center, event: &crate::accounts::AccountEvent, cx| {
                        let modal_auth =
                            matches!(event, crate::accounts::AccountEvent::AuthStarted)
                                && center.read(cx).has_modal_auth();
                        if modal_auth
                            || matches!(
                                event,
                                crate::accounts::AccountEvent::Select { .. }
                                    | crate::accounts::AccountEvent::PickerDismiss
                                    | crate::accounts::AccountEvent::Manage
                            )
                        {
                            cx.spawn(async move |this, cx| {
                                let _ =
                                    this.update_in(cx, |this, window, cx| this.dismiss(window, cx));
                            })
                            .detach();
                        }
                    },
                )
            }),
            kind,
            key: Key::new(kind, Default::default(), None),
            project: String::new(),
            session: None,
            show_accounts: false,
            confirm_reset: None,
            _accounts_observation: observation,
            cache: Default::default(),
            anchor: AnchorSlot::default(),
            trigger: cx.focus_handle(),
            refresh_focus: cx.focus_handle(),
            details: cx.focus_handle(),
            previous_focus: None,
            open: false,
            classic: false,
            show_remaining: false,
            store,
            budget: None,
            budget_loaded: false,
            _clock: clock,
        };
        this.refresh(false, cx);
        this.refresh_budget(cx);
        this
    }
    pub(crate) fn set_remaining(&mut self, remaining: bool, cx: &mut Context<Self>) {
        if self.show_remaining != remaining {
            self.show_remaining = remaining;
            cx.notify();
        }
    }
    pub(crate) fn set_classic(&mut self, classic: bool, cx: &mut Context<Self>) {
        if self.classic != classic {
            self.classic = classic;
            cx.notify();
        }
    }
    #[cfg(test)]
    pub(crate) fn provider(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if self.kind != kind {
            self.kind = kind;
            self.key = Key::new(kind, Default::default(), None);
            self.open = false;
            self.refresh(false, cx);
            cx.notify();
        }
    }
    fn refresh(&mut self, force: bool, cx: &mut Context<Self>) {
        if let Some(center) = crate::accounts::get(cx) {
            let key = self.key.clone();
            center.update(cx, |center, cx| center.refresh(key.clone(), force, cx));
            if let Some(state) = center.read(cx).usage.get(&key).cloned() {
                self.cache[index(self.kind)] = state;
            }
            cx.notify();
            return;
        }
        if cfg!(test) {
            return;
        }
        let slot = index(self.kind);
        let state = &mut self.cache[slot];
        let reset = state.snapshot.as_ref().is_some_and(|s| {
            s.windows.iter().any(|w| {
                w.resets_at
                    .is_some_and(|at| at > s.updated_at && at <= usage::now_ms())
            })
        });
        let interval = if reset { 300 } else { 900 };
        if state.fetching
            || (!force
                && state
                    .attempted
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(interval)))
        {
            return;
        }
        state.fetching = true;
        state.attempted = Some(Instant::now());
        let kind = self.kind;
        let work = cx
            .background_executor()
            .spawn(async move { usage::fetch(kind) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                // Store by the requested provider, even if the user changed tabs.
                this.cache[slot].complete(result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    #[cfg(test)]
    pub(crate) fn kind(&self) -> Kind {
        self.kind
    }
    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.dismiss(window, cx);
        } else {
            self.previous_focus = window.focused(cx).filter(|f| *f != self.trigger);
            self.open = true;
            self.show_accounts = false;
            self.refresh_budget(cx);
            if let Some(center) = crate::accounts::get(cx) {
                let kind = self.kind;
                let key = self.key.clone();
                center.update(cx, |center, cx| {
                    if center
                        .reset_actions
                        .get(&key)
                        .is_some_and(|a| !a.applying() && a.row.is_none())
                    {
                        center.reset_actions.remove(&key);
                    }
                    center.hide_emails();
                    center.load_provider(kind, false, cx);
                });
            }
            window.focus(&self.details, cx);
            cx.notify();
        }
    }
    /// Reloads the global spending budget for the usage popover.
    pub(crate) fn refresh_budget(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
            db.usage_budget_status(&BudgetTarget::Global, now)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.budget_loaded = true;
                if let Ok(status) = result
                    && this.budget != status
                {
                    this.budget = status;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn budget_section(&self) -> gpui::AnyElement {
        let mut section = div()
            .id("usage-budget")
            .debug_selector(|| "usage-budget".into())
            .flex()
            .flex_col()
            .gap(px(6.))
            .mb(px(10.));
        if !self.budget_loaded {
            return section.into_any_element();
        }
        match &self.budget {
            Some(status) => {
                section = section
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(content(0.82))
                                    .child(status.target.scope_label(status.period)),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.))
                                    .text_color(content(0.55))
                                    .child(status_summary(status)),
                            ),
                    )
                    .child(progress_bar("usage-budget-bar", status, 7.));
                if status.warning || status.paused {
                    section = section.child(warning_banner("usage-budget-banner", status));
                }
                if status.unpriced_turns > 0 {
                    section = section.child(
                        div()
                            .text_size(px(10.5))
                            .line_height(px(15.))
                            .text_color(content(0.45))
                            .child(format!(
                                "{} turn(s) had no known price and are excluded from spend.",
                                status.unpriced_turns
                            )),
                    );
                }
            }
            None => {
                section = section.child(
                    div()
                        .debug_selector(|| "usage-budget-empty".into())
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .text_color(content(0.45))
                        .child("No spending budget set. Add one in Settings → Usage."),
                );
            }
        }
        section.into_any_element()
    }
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.confirm_reset = None;
        window.focus(self.previous_focus.as_ref().unwrap_or(&self.trigger), cx);
        cx.notify();
    }
    fn chip_text(&self, state: &CachedUsage, now: i64) -> String {
        chip_text_for(self.kind, state, self.show_remaining, now)
    }
    fn chip_description(&self, state: &CachedUsage, now: i64) -> String {
        chip_description_for(state, now)
    }
    fn connect_provider(&mut self, cx: &mut Context<Self>) {
        let kind = self.kind;
        let id = self.key.profile.id.clone();
        if let Some(center) = crate::accounts::get(cx) {
            center.update(cx, |center, cx| center.begin_footer_auth(kind, &id, cx));
        }
        cx.notify();
    }
    fn open_dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(window, cx);
        if let Some(dashboard) = crate::usage_dashboard::get(cx) {
            dashboard.update(cx, |dashboard, cx| dashboard.open(cx));
        }
    }
    fn connect_view(
        &self,
        error: Option<&usage::FetchError>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let kind = self.kind;
        let has_probe =
            kind.subscription_usage() || matches!(kind, Kind::OpenCode | Kind::Pi | Kind::Devin);
        let login = native_code_core::accounts::login_arguments(
            kind,
            native_code_core::accounts::AuthAction::SignIn,
        )
        .is_some();
        let can_connect = has_probe && login;
        let (title, body) = connect_copy(kind, has_probe);
        let detail = error
            .map(|error| error.message.trim().to_owned())
            .filter(|message| !message.is_empty() && !body.contains(message));
        let (primary_label, primary_action) = if can_connect {
            (format!("Connect {}", kind.label()), ConnectAction::Connect)
        } else if has_probe {
            ("Refresh".into(), ConnectAction::Refresh)
        } else {
            ("Open dashboard".into(), ConnectAction::Dashboard)
        };
        div()
            .id("usage-connect-state")
            .debug_selector(|| "usage-connect-state".into())
            .role(Role::Status)
            .aria_label(title.clone())
            .rounded_lg()
            .bg(content(0.045))
            .border_1()
            .border_color(content(0.07))
            .px(px(14.))
            .py(px(14.))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon("alert-circle", 14.).text_color(content(0.5)))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(17.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.92))
                            .child(title),
                    ),
            )
            .child(
                div()
                    .mt_2()
                    .text_size(px(11.))
                    .line_height(px(17.))
                    .text_color(content(0.62))
                    .child(body),
            )
            .when_some(detail, |d, detail| {
                d.child(
                    div()
                        .mt_2()
                        .text_size(px(10.5))
                        .line_height(px(16.))
                        .text_color(content(0.45))
                        .child(detail),
                )
            })
            .child(
                div()
                    .mt_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.connect_button(
                        "usage-connect-primary",
                        &primary_label,
                        true,
                        primary_action,
                        cx,
                    ))
                    .child(match primary_action {
                        ConnectAction::Dashboard => self.connect_button(
                            "usage-connect-secondary",
                            "Refresh",
                            false,
                            ConnectAction::Refresh,
                            cx,
                        ),
                        _ => self.connect_button(
                            "usage-connect-secondary",
                            "Open dashboard",
                            false,
                            ConnectAction::Dashboard,
                            cx,
                        ),
                    }),
            )
            .into_any_element()
    }
    fn connect_button(
        &self,
        id: &'static str,
        label: &str,
        primary: bool,
        action: ConnectAction,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let selector = id;
        let button = if primary {
            crate::settings::widgets::primary_button(id, label.to_owned(), false)
        } else {
            crate::settings::widgets::secondary_button(id, label.to_owned(), false, false)
        };
        button
            .debug_selector(move || selector.to_owned())
            .h(px(28.))
            .py_0()
            .px(px(12.))
            .text_size(px(11.))
            .focusable()
            .tab_index(0)
            .on_click(cx.listener(move |this, _, window, cx| match action {
                ConnectAction::Connect => this.connect_provider(cx),
                ConnectAction::Refresh => this.refresh(true, cx),
                ConnectAction::Dashboard => this.open_dashboard(window, cx),
            }))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        match action {
                            ConnectAction::Connect => this.connect_provider(cx),
                            ConnectAction::Refresh => this.refresh(true, cx),
                            ConnectAction::Dashboard => this.open_dashboard(window, cx),
                        }
                    }
                }),
            )
            .into_any_element()
    }
    fn error_view(&self, error: &usage::FetchError, cx: &mut Context<Self>) -> gpui::AnyElement {
        let kind = self.kind;
        div()
            .id("usage-error-state")
            .debug_selector(|| "usage-error-state".into())
            .role(Role::Alert)
            .aria_label(format!("Couldn’t load {} usage", kind.label()))
            .rounded_lg()
            .bg(content(0.045))
            .border_1()
            .border_color(content(0.07))
            .px(px(14.))
            .py(px(14.))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon("alert-circle", 14.).text_color(gpui::rgb(0xf87171)))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(17.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("Couldn’t load {} usage", kind.label())),
                    ),
            )
            .child(
                div()
                    .mt_2()
                    .text_size(px(11.))
                    .line_height(px(17.))
                    .text_color(content(0.6))
                    .child(error.message.clone()),
            )
            .child(
                div()
                    .mt_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.connect_button(
                        "usage-error-retry",
                        "Try again",
                        true,
                        ConnectAction::Refresh,
                        cx,
                    ))
                    .child(self.connect_button(
                        "usage-error-dashboard",
                        "Open dashboard",
                        false,
                        ConnectAction::Dashboard,
                        cx,
                    )),
            )
            .into_any_element()
    }
    fn loading_view(&self) -> gpui::AnyElement {
        let kind = self.kind;
        div()
            .id("usage-loading-state")
            .debug_selector(|| "usage-loading-state".into())
            .role(Role::Status)
            .aria_label(format!("Loading {} usage", kind.label()))
            .rounded_lg()
            .bg(content(0.04))
            .border_1()
            .border_color(content(0.06))
            .px(px(14.))
            .py(px(18.))
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .child(crate::pulse::looping(
                "usage-loading-spinner",
                std::time::Duration::from_secs(1),
                crate::pulse::Rate::Smooth,
                |delta| {
                    icon("refresh-cw", 18.)
                        .text_color(content(0.55))
                        .with_transformation(gpui::Transformation::rotate(gpui::percentage(delta)))
                },
            ))
            .child(
                div()
                    .mt_2()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.75))
                    .child(format!("Checking {} usage…", kind.label())),
            )
            .child(
                div()
                    .mt_1()
                    .text_size(px(10.5))
                    .line_height(px(16.))
                    .text_color(content(0.45))
                    .child("Reading your subscription windows."),
            )
            .into_any_element()
    }
    /// React's AccountSwitchRow, above the sign-in panel.
    fn account_row(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let label = crate::accounts::get(cx)
            .and_then(|center| {
                center
                    .read(cx)
                    .book
                    .list(self.kind)
                    .into_iter()
                    .find(|a| a.id == self.key.profile.id)
            })
            .map(|a| a.label)
            .unwrap_or_else(|| "Removed account".into());
        div()
            .id("usage-switch-account")
            .role(Role::Button)
            .aria_label(format!("Switch account from {label}"))
            .h_8()
            .px(px(10.))
            .rounded_lg()
            .bg(content(0.045))
            .border_1()
            .border_color(content(0.06))
            .hover(|s| s.bg(content(0.08)))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(11.))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(content(0.4))
                    .child("Switch"),
            )
            .child(icon("chevron-right", 12.).text_color(content(0.35)))
            .on_click(cx.listener(|this, _, window, cx| this.open_accounts(window, cx)))
            .into_any_element()
    }
    fn header(
        &self,
        state: &CachedUsage,
        updated: String,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let fetching = state.fetching;
        let refresh_icon: gpui::AnyElement = if fetching {
            crate::pulse::looping(
                "usage-header-refresh-spinner",
                std::time::Duration::from_secs(1),
                crate::pulse::Rate::Smooth,
                |delta| {
                    icon("refresh-cw", 14.)
                        .text_color(content(0.6))
                        .with_transformation(gpui::Transformation::rotate(gpui::percentage(delta)))
                },
            )
            .into_any_element()
        } else {
            icon("refresh", 14.)
                .text_color(content(0.6))
                .into_any_element()
        };
        let refresh_label = format!("Refresh {} usage", self.kind.label());
        div()
            .flex()
            .items_start()
            .gap(px(10.))
            .px_1()
            .pt(px(2.))
            .pb(px(12.))
            .child(
                div()
                    .size(px(36.))
                    .flex_shrink_0()
                    .rounded(px(10.))
                    .bg(content(0.06))
                    .border_1()
                    .border_color(content(0.07))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(provider_icon(self.kind.id(), 18.)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.96))
                            .child(self.kind.label()),
                    )
                    .child(
                        div()
                            .mt(px(1.))
                            .text_size(px(10.5))
                            .line_height(px(15.))
                            .text_color(content(0.5))
                            .child(updated),
                    )
                    .when(
                        native_code_core::accounts::supports_accounts(self.kind),
                        |d| d.child(self.account_line(cx)),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        div()
                            .id("usage-header-refresh")
                            .debug_selector(|| "usage-header-refresh".into())
                            .role(Role::Button)
                            .aria_label(refresh_label.clone())
                            .focusable()
                            .tab_index(0)
                            .size(px(26.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(if fetching { 0.55 } else { 1. })
                            .when(!fetching, |d| {
                                d.cursor_pointer().hover(|s| s.bg(content(0.08)))
                            })
                            .child(refresh_icon)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(true, cx)))
                            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    cx.stop_propagation();
                                    this.refresh(true, cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .id("usage-dashboard-button")
                            .debug_selector(|| "usage-dashboard-button".into())
                            .role(Role::Button)
                            .aria_label("Open usage dashboard")
                            .focusable()
                            .tab_index(0)
                            .size(px(26.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_color(content(0.6))
                            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                            .child(icon("chart-square", 15.).text_color(content(0.65)))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_dashboard(window, cx)),
                            )
                            .on_key_down(cx.listener(
                                |this, event: &gpui::KeyDownEvent, window, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        cx.stop_propagation();
                                        this.open_dashboard(window, cx);
                                    }
                                },
                            )),
                    ),
            )
            .into_any_element()
    }

    fn details(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        if self.show_accounts
            && let Some(center) = crate::accounts::get(cx)
        {
            let kind = self.kind;
            let selected = self.key.profile.id.clone();
            let project = self.project.clone();
            let session = self.session;
            let weak = cx.weak_entity();
            let picker = center.update(cx, |center, cx| {
                center.picker(
                    kind,
                    &selected,
                    &project,
                    session,
                    move |window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.show_accounts = false;
                            window.focus(&this.details, cx);
                            cx.notify();
                        });
                    },
                    cx,
                )
            });
            return div()
                .id("footer-account-picker")
                .role(Role::Dialog)
                .aria_label("Choose account")
                .track_focus(&self.details)
                .key_context("UsageDetails")
                .on_action(
                    cx.listener(|this, _: &DismissUsage, window, cx| this.dismiss(window, cx)),
                )
                .child(picker)
                .into_any_element();
        }

        let state = &self.cache[index(self.kind)];
        let now = usage::now_ms();
        let updated = updated_label(state.snapshot.as_ref(), now);
        let has_windows = state
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| !snapshot.windows.is_empty());
        let has_banked = self.has_banked_resets();
        let loading = state.fetching || (state.snapshot.is_none() && state.error.is_none());
        let auth_active = crate::accounts::get(cx).is_some_and(|center| {
            center
                .read(cx)
                .has_footer_auth(self.kind, &self.key.profile.id)
        });
        let body: gpui::AnyElement = if auth_active {
            let panel = crate::accounts::get(cx)
                .map(|center| {
                    center.update(cx, |center, cx| {
                        center.footer_auth_panel(self.kind, &self.key.profile.id, cx)
                    })
                })
                .unwrap_or_else(|| div().into_any_element());
            div()
                .flex()
                .flex_col()
                .when(
                    native_code_core::accounts::supports_accounts(self.kind),
                    |d| {
                        d.child(
                            div()
                                .px(px(10.))
                                .pt(px(2.))
                                .pb(px(8.))
                                .child(self.account_row(cx)),
                        )
                    },
                )
                .child(panel)
                .into_any_element()
        } else if has_windows {
            let snapshot = state.snapshot.as_ref().unwrap();
            let mut windows: Vec<&usage::Window> = snapshot.windows.iter().collect();
            windows.sort_by_key(|window| window.minutes);
            let mut column = div().flex().flex_col();
            if state.error.is_some() {
                column = column.child(
                    div()
                        .mb_2()
                        .rounded_lg()
                        .px(px(10.))
                        .py_2()
                        .bg(gpui::rgba(0xfbbf241a))
                        .text_size(px(10.))
                        .line_height(px(16.))
                        .text_color(rgb(0xfcd34d))
                        .child("Couldn’t refresh. Showing the last available snapshot."),
                );
            }
            column = column.child(
                div().flex().flex_col().gap(px(8.)).children(
                    windows
                        .into_iter()
                        .map(|window| self.window_card(window, now)),
                ),
            );
            if let Some(balance) = snapshot.extra_usage_balance {
                column = column.child(
                    div()
                        .mt(px(8.))
                        .rounded_lg()
                        .bg(content(0.045))
                        .border_1()
                        .border_color(content(0.06))
                        .px(px(12.))
                        .py(px(10.))
                        .flex()
                        .justify_between()
                        .items_baseline()
                        .gap_3()
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(content(0.65))
                                .child("Extra usage balance"),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(format!("${balance:.2}")),
                        ),
                );
            }
            column
                .children(self.suggestion(cx))
                .children(self.banked_resets(cx))
                .into_any_element()
        } else if has_banked {
            div()
                .flex()
                .flex_col()
                .children(self.suggestion(cx))
                .children(self.banked_resets(cx))
                .into_any_element()
        } else if loading {
            self.loading_view()
        } else if let Some(error) = &state.error {
            if error.unavailable {
                self.connect_view(Some(error), cx)
            } else {
                self.error_view(error, cx)
            }
        } else {
            self.loading_view()
        };
        div()
            .id("usage-details-content")
            .debug_selector(|| "usage-details-content".into())
            .role(Role::Dialog)
            .aria_label(format!("{} usage details", self.kind.label()))
            .track_focus(&self.details)
            .key_context("UsageDetails")
            .on_action(cx.listener(|this, _: &DismissUsage, window, cx| {
                this.dismiss(window, cx);
            }))
            .flex()
            .flex_col()
            .text_size(px(11.))
            .text_color(content(1.))
            .child(self.header(state, updated, cx))
            .child(self.budget_section())
            .child(body)
            .into_any_element()
    }
    /// The active account under the title: "Default account Pro · email ›".
    fn account_line(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let kind = self.kind;
        let id = self.key.profile.id.clone();
        let center = crate::accounts::get(cx);
        let label = center
            .as_ref()
            .and_then(|center| {
                center
                    .read(cx)
                    .book
                    .list(kind)
                    .into_iter()
                    .find(|a| a.id == id)
            })
            .map(|a| a.label)
            .unwrap_or_else(|| "Removed account".into());
        let subtitle = center
            .and_then(|center| center.update(cx, |center, cx| center.subtitle(kind, &id, cx)));
        div()
            .id("usage-switch-account")
            .role(Role::Button)
            .aria_label(format!("Switch {} account", kind.label()))
            .mt_1()
            .ml(px(-4.))
            .max_w_full()
            .px_1()
            .py(px(2.))
            .rounded_sm()
            .flex()
            .items_center()
            .gap_1()
            .text_size(px(10.))
            .text_color(content(0.55))
            .cursor_pointer()
            .hover(|s| s.bg(content(0.1)))
            .child(
                div()
                    .max_w(gpui::relative(0.6))
                    .flex_shrink_0()
                    .truncate()
                    .child(label),
            )
            .children(subtitle.map(|d| d.text_color(content(0.35))))
            .child(icon("chevron-right", 10.).text_color(content(0.55)))
            .on_click(cx.listener(|this, _, window, cx| this.open_accounts(window, cx)))
            .into_any_element()
    }
    fn open_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_reset = None;
        self.show_accounts = true;
        if let Some(center) = crate::accounts::get(cx) {
            center.update(cx, |center, cx| {
                center.open_picker(
                    self.kind,
                    &self.key.profile.id,
                    &self.project,
                    self.session,
                    window,
                    cx,
                )
            });
        }
        cx.notify();
    }
    fn window_card(&self, w: &usage::Window, now: i64) -> gpui::Stateful<gpui::Div> {
        let used = w.used_percent.clamp(0., 100.);
        let remaining = w.remaining_percent();
        let kind = w.kind();
        let reset = w.human_reset_label(now);
        let selector = format!("usage-window-{}", w.minutes);
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .rounded(px(12.))
            .bg(content(0.045))
            .border_1()
            .border_color(content(0.07))
            .px(px(14.))
            .py(px(12.))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(26.))
                                    .line_height(px(30.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(1.))
                                    .child(format!("{remaining:.0}%")),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.5))
                                    .line_height(px(18.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(content(0.72))
                                    .child(format!("{} remaining", kind.label())),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.5))
                            .text_color(content(0.42))
                            .child(format!("{used:.0}% used")),
                    ),
            )
            .child(
                div()
                    .mt(px(3.))
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(content(0.58))
                    .child(reset),
            )
            .child(
                div()
                    .mt(px(10.))
                    .h(px(7.))
                    .w_full()
                    .rounded_full()
                    .bg(content(0.09))
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(gpui::relative(remaining as f32 / 100.))
                            .rounded_full()
                            .bg(usage_color(used)),
                    ),
            )
    }
    fn suggestion(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let center = crate::accounts::get(cx)?;
        let account = center
            .read(cx)
            .suggestion(self.kind, &self.key.profile.id)?;
        let kind = self.kind;
        let project = self.project.clone();
        let session = self.session;
        let (status, exhausted) = {
            let center = center.read(cx);
            (
                center.status(kind, &account.id),
                center.status(kind, &self.key.profile.id).tone == crate::accounts::Tone::Exhausted,
            )
        };
        Some(
            div()
                .mt_2()
                .rounded_lg()
                .bg(content(0.045))
                .border_1()
                .border_color(content(0.06))
                .px_3()
                .py(px(10.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(10.))
                                .line_height(px(16.))
                                .text_color(content(0.45))
                                .child(format!(
                                    "{} · switch to",
                                    if exhausted {
                                        "Out of usage"
                                    } else {
                                        "Running low"
                                    }
                                )),
                        )
                        .child(
                            div()
                                .mt(px(2.))
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(account.label.clone()),
                                )
                                .child(
                                    crate::accounts::ui::status_label(&status).text_size(px(10.)),
                                ),
                        ),
                )
                .child(
                    crate::settings::widgets::primary_button(
                        "switch-suggested-account",
                        "Switch",
                        false,
                    )
                    .aria_label("Switch account")
                    .h_7()
                    .flex_shrink_0()
                    .px(px(10.))
                    .rounded_md()
                    .text_size(px(11.))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        center.update(cx, |center, cx| {
                            center.choose(kind, account.id.clone(), project.clone(), session, cx)
                        });
                    })),
                )
                .into_any_element(),
        )
    }
}
#[derive(Clone, Copy)]
enum ConnectAction {
    Connect,
    Refresh,
    Dashboard,
}

fn probe_includes(kind: Kind) -> bool {
    kind.subscription_usage() || matches!(kind, Kind::OpenCode | Kind::Pi | Kind::Devin)
}

fn chip_text_for(kind: Kind, state: &CachedUsage, show_remaining: bool, now: i64) -> String {
    if let Some(w) = state.snapshot.as_ref().and_then(|snapshot| {
        snapshot
            .windows
            .iter()
            .max_by(|a, b| a.used_percent.total_cmp(&b.used_percent))
    }) {
        let used = w.used_percent.clamp(0., 100.);
        let percent = if show_remaining { 100. - used } else { used };
        if let Some(countdown) = w.human_countdown(now) {
            return format!("{percent:.0}% · {countdown}");
        }
        return format!(
            "{percent:.0}% {}",
            if show_remaining { "left" } else { "used" }
        );
    }
    if state.fetching || (state.snapshot.is_none() && state.error.is_none()) {
        return "Checking…".into();
    }
    if let Some(error) = &state.error {
        if error.unavailable {
            return if probe_includes(kind) {
                format!("Connect {}", kind.label())
            } else {
                format!("{} usage", kind.label())
            };
        }
        return "Usage error".into();
    }
    if state.snapshot.is_some() {
        return "Usage".into();
    }
    "Usage unavailable".into()
}

fn chip_description_for(state: &CachedUsage, now: i64) -> String {
    state
        .snapshot
        .as_ref()
        .map(|snapshot| {
            snapshot
                .windows
                .iter()
                .map(|window| {
                    format!(
                        "{:.0}% remaining · {}",
                        window.remaining_percent(),
                        window.human_reset_label(now)
                    )
                })
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .filter(|description| !description.is_empty())
        .or_else(|| state.error.as_ref().map(|error| error.message.clone()))
        .unwrap_or_else(|| "Loading usage".into())
}

fn updated_label(snapshot: Option<&usage::Snapshot>, now: i64) -> String {
    match snapshot {
        Some(snapshot) if snapshot.updated_at > 0 => {
            match (now - snapshot.updated_at).max(0) / 60_000 {
                0 => "Updated just now".into(),
                minutes @ 1..60 => format!("Updated {minutes}m ago"),
                minutes => format!("Updated {}h ago", minutes / 60),
            }
        }
        _ => "Rate-limit details".into(),
    }
}

fn connect_copy(kind: Kind, has_probe: bool) -> (String, String) {
    if !has_probe {
        return (
            format!("{} usage", kind.label()),
            format!(
                "{} doesn’t expose subscription quota here. Token usage and estimated cost from your turns are still tracked in the usage dashboard.",
                kind.label()
            ),
        );
    }
    let title = format!("Connect {}", kind.label());
    let body = match kind {
        Kind::OpenCode => {
            "OpenCode Go isn’t connected. Sign in with OpenCode (or add its API key) so Native Code can read your session, weekly, and monthly limits, then refresh."
        }
        Kind::Pi => {
            "Pi usage isn’t connected for this model. Sign in with Pi to an Anthropic or OpenAI Codex account, then refresh."
        }
        Kind::Devin => {
            "Connect your Devin account to see daily and weekly limits. Sign-in opens in your browser."
        }
        Kind::Claude => {
            "Connect your Claude Code account to see session and weekly limits. Sign-in opens in your browser."
        }
        Kind::Codex => {
            "Connect your Codex account to see session and weekly limits. Sign-in opens in your browser."
        }
        _ => {
            return (
                title,
                format!(
                    "Connect {} to see your remaining quota, then refresh. Sign-in opens in your browser.",
                    kind.label()
                ),
            );
        }
    };
    (title, body.into())
}

use crate::accounts::ui::bar_color as usage_color;
impl Render for UsageFooter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = &self.cache[index(self.kind)];
        let now = usage::now_ms();
        let label = self.chip_text(state, now);
        let description = self.chip_description(state, now);
        let fetching = state.fetching;
        let tightest_remaining = state.snapshot.as_ref().and_then(|snapshot| {
            snapshot
                .windows
                .iter()
                .map(usage::Window::remaining_percent)
                .reduce(f64::min)
        });
        let weak = cx.weak_entity();
        let classic = self.classic;
        div()
            .id("usage-footer")
            .role(Role::Group)
            .aria_label("Provider usage")
            .h(px(if classic { 28. } else { 30. }))
            .w_full()
            .flex_shrink_0()
            .when(!classic, |d| d.pb(px(2.)))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.))
            .text_color(content(0.55))
            .child(
                div()
                    .id("usage-provider-chip")
                    .role(Role::Button)
                    .aria_label(format!("{} usage details", self.kind.label()))
                    .aria_description(description)
                    .track_focus(&self.trigger)
                    .key_context("UsageChip")
                    .tab_index(0)
                    .relative()
                    .h(px(22.))
                    .map(|d| {
                        if classic {
                            d.mx(px(-4.)).px(px(4.)).rounded_md()
                        } else {
                            d.px(px(8.)).rounded_full()
                        }
                    })
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
                    .child(self.anchor.probe())
                    .child(provider_icon(self.kind.id(), 12.))
                    .when_some(tightest_remaining, |d, remaining| {
                        d.child(
                            div()
                                .w(px(30.))
                                .h(px(4.))
                                .rounded_full()
                                .bg(content(0.1))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(remaining as f32 / 100.))
                                        .rounded_full()
                                        .bg(usage_color(100. - remaining)),
                                ),
                        )
                    })
                    .child(label)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle(window, cx)))
                    .on_action(
                        cx.listener(|this, _: &ToggleUsage, window, cx| this.toggle(window, cx)),
                    ),
            )
            .child(
                div()
                    .id("refresh-usage")
                    .role(Role::Button)
                    .aria_label("Refresh usage")
                    .track_focus(&self.refresh_focus)
                    .tab_index(0)
                    .key_context("UsageRefresh")
                    .map(|d| {
                        if classic {
                            d.size(px(18.)).rounded_md()
                        } else {
                            d.size(px(20.)).ml(px(-4.)).rounded_full()
                        }
                    })
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .opacity(if fetching { 0.5 } else { 1. })
                    .when(!fetching, |d| d.hover(|s| s.bg(content(0.1))))
                    .child(icon("refresh", 12.))
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(true, cx)))
                    .on_action(cx.listener(|this, _: &RefreshUsage, _, cx| this.refresh(true, cx))),
            )
            .when(self.open, |d| {
                d.child(
                    popover("usage-details", Anchor::Slot(self.anchor.clone()))
                        .side(Side::Top)
                        .gap(7.)
                        .width(if self.show_accounts { 340. } else { 336. })
                        .max_height(560.)
                        .padding(10.)
                        .on_dismiss(move |window, cx| {
                            let _ = weak.update(cx, |this, cx| this.dismiss(window, cx));
                        })
                        .child(self.details(cx)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn details_open_with_keyboard_escape_restores_focus_and_provider_caches_stay_separate(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(bind);
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    UsageFooter::new(
                        Kind::Codex,
                        std::sync::Arc::new(std::sync::Mutex::new(
                            native_code_core::store::Store::open(std::path::Path::new(":memory:"))
                                .unwrap(),
                        )),
                        cx,
                    )
                })
            })
            .unwrap()
        });
        window
            .update(cx, |footer, w, cx| {
                footer.cache[0].complete(Ok(Snapshot {
                    windows: vec![usage::Window {
                        used_percent: 28.,
                        minutes: 300,
                        resets_at: None,
                    }],
                    updated_at: usage::now_ms(),
                    ..Default::default()
                }));
                w.focus(&footer.trigger, cx);
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        window
            .update(cx, |footer, w, cx| {
                assert!(footer.open);
                assert!(footer.details.is_focused(w));
                cx.notify();
            })
            .unwrap();
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        window
            .update(cx, |footer, w, cx| {
                assert!(!footer.open);
                assert!(footer.trigger.is_focused(w));
                footer.provider(Kind::Claude, cx);
                assert!(footer.cache[index(footer.kind)].snapshot.is_none());
                // A late Codex response belongs to Codex, while Claude stays in view.
                footer.cache[0].complete(Ok(Snapshot {
                    windows: vec![usage::Window {
                        used_percent: 42.,
                        minutes: 300,
                        resets_at: None,
                    }],
                    updated_at: usage::now_ms(),
                    ..Default::default()
                }));
                assert!(footer.cache[index(footer.kind)].snapshot.is_none());
                footer.provider(Kind::Codex, cx);
                assert_eq!(
                    footer.cache[0].snapshot.as_ref().unwrap().windows[0].used_percent,
                    42.
                );
            })
            .unwrap();
    }
    #[test]
    fn failed_refresh_keeps_snapshot_but_sign_out_clears_it() {
        let mut state = CachedUsage {
            snapshot: Some(Snapshot::default()),
            fetching: true,
            ..Default::default()
        };
        state.complete(Err(FetchError {
            message: "Offline".into(),
            unavailable: false,
        }));
        assert!(state.snapshot.is_some());
        assert!(!state.fetching);
        state.complete(Err(FetchError {
            message: "Signed out".into(),
            unavailable: true,
        }));
        assert!(state.snapshot.is_none());
        state.complete(Ok(Snapshot::default()));
        assert!(state.error.is_none());
    }

    fn footer_window(used: f64, minutes: u64, reset_in_ms: Option<i64>) -> usage::Window {
        usage::Window {
            used_percent: used,
            minutes,
            resets_at: reset_in_ms,
        }
    }

    #[test]
    fn chip_and_description_use_remaining_quota_without_bare_not_connected_copy() {
        let now = 1_000_000_000_i64;
        let state = CachedUsage {
            snapshot: Some(Snapshot {
                windows: vec![
                    footer_window(14., 300, Some(now + 19 * 60_000)),
                    footer_window(11., 10_080, Some(now + (60 + 37) * 60_000)),
                    footer_window(5., 43_200, Some(now + ((30 * 24 + 2) * 3_600_000))),
                ],
                updated_at: now - 60_000,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(
            chip_text_for(Kind::Claude, &state, true, now),
            "86% · 19 min"
        );
        assert_eq!(
            chip_text_for(Kind::Claude, &state, false, now),
            "14% · 19 min"
        );
        let description = chip_description_for(&state, now);
        assert!(description.contains("86% remaining · Resets in 19 min"));
        assert!(description.contains("89% remaining · Resets in 1 h 37 min"));
        assert!(description.contains("95% remaining · Resets in 30 d 2 h"));
        assert_eq!(
            updated_label(state.snapshot.as_ref(), now + 5_000),
            "Updated 1m ago"
        );

        let unavailable = CachedUsage {
            error: Some(FetchError {
                message: "OpenCode Go not connected".into(),
                unavailable: true,
            }),
            ..Default::default()
        };
        assert_eq!(
            chip_text_for(Kind::OpenCode, &unavailable, true, now),
            "Connect OpenCode"
        );
        assert_eq!(
            chip_text_for(Kind::Codex, &unavailable, true, now),
            "Connect Codex"
        );
        assert_eq!(
            chip_text_for(Kind::Cursor, &unavailable, true, now),
            "Cursor usage"
        );
        assert!(
            !chip_text_for(Kind::OpenCode, &unavailable, true, now)
                .to_lowercase()
                .contains("not connected")
        );
        let failed = CachedUsage {
            error: Some(FetchError {
                message: "Network offline".into(),
                unavailable: false,
            }),
            ..Default::default()
        };
        assert_eq!(
            chip_text_for(Kind::Claude, &failed, true, now),
            "Usage error"
        );
        assert_eq!(
            chip_text_for(Kind::Claude, &CachedUsage::default(), true, now),
            "Checking…"
        );
    }

    #[gpui::test]
    fn popover_renders_remaining_rows_header_actions_and_opens_dashboard(
        cx: &mut gpui::TestAppContext,
    ) {
        let store = std::sync::Arc::new(std::sync::Mutex::new(
            native_code_core::store::Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        let dashboard = cx.update(|cx| {
            crate::accounts::install(store.clone(), cx);
            crate::usage_dashboard::install(store, cx);
            crate::usage_dashboard::get(cx).unwrap()
        });
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    UsageFooter::new(
                        Kind::Claude,
                        std::sync::Arc::new(std::sync::Mutex::new(
                            native_code_core::store::Store::open(std::path::Path::new(":memory:"))
                                .unwrap(),
                        )),
                        cx,
                    )
                })
            })
            .unwrap()
        });
        cx.simulate_window_resize(window.into(), gpui::size(px(900.), px(760.)));
        window
            .update(cx, |footer, window, cx| {
                let now = usage::now_ms();
                footer.cache[index(footer.kind)].complete(Ok(Snapshot {
                    windows: vec![
                        footer_window(14., 300, Some(now + 19 * 60_000)),
                        footer_window(11., 10_080, Some(now + 97 * 60_000)),
                        footer_window(5., 43_200, Some(now + 31 * 86_400_000)),
                    ],
                    updated_at: now,
                    ..Default::default()
                }));
                window.focus(&footer.trigger, cx);
                footer.toggle(window, cx);
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("usage-details-content").is_some());
        assert!(visual.debug_bounds("usage-header-refresh").is_some());
        assert!(visual.debug_bounds("usage-dashboard-button").is_some());
        assert!(visual.debug_bounds("usage-window-300").is_some());
        assert!(visual.debug_bounds("usage-window-10080").is_some());
        assert!(visual.debug_bounds("usage-window-43200").is_some());
        let button = visual.debug_bounds("usage-dashboard-button").unwrap();
        visual.simulate_click(button.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(dashboard.read_with(visual, |dashboard, _| dashboard.is_open()));
        window
            .update(visual, |footer, _, _| {
                assert!(!footer.open, "opening the dashboard dismisses the popover");
            })
            .unwrap();
    }

    #[gpui::test]
    fn disconnected_popover_explains_provider_and_offers_actions(cx: &mut gpui::TestAppContext) {
        let store = std::sync::Arc::new(std::sync::Mutex::new(
            native_code_core::store::Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        cx.update(|cx| crate::accounts::install(store, cx));
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    UsageFooter::new(
                        Kind::OpenCode,
                        std::sync::Arc::new(std::sync::Mutex::new(
                            native_code_core::store::Store::open(std::path::Path::new(":memory:"))
                                .unwrap(),
                        )),
                        cx,
                    )
                })
            })
            .unwrap()
        });
        window
            .update(cx, |footer, window, cx| {
                footer.cache[index(Kind::OpenCode)] = CachedUsage {
                    error: Some(FetchError {
                        message: "OpenCode Go not connected".into(),
                        unavailable: true,
                    }),
                    ..Default::default()
                };
                footer.toggle(window, cx);
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("usage-connect-state").is_some());
        assert!(visual.debug_bounds("usage-connect-primary").is_some());
        assert!(visual.debug_bounds("usage-connect-secondary").is_some());
        assert!(visual.debug_bounds("usage-dashboard-button").is_some());
    }

    #[gpui::test]
    fn popover_shows_budget_progress_remaining_banner_and_empty_state(
        cx: &mut gpui::TestAppContext,
    ) {
        use native_code_core::usage_ledger::{
            BudgetPeriod, BudgetRule, BudgetTarget, Tokens, UsageRecord,
        };
        let store = std::sync::Arc::new(std::sync::Mutex::new(
            native_code_core::store::Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        {
            let db = locked(&store).unwrap();
            let day = native_code_core::usage_ledger::local_day(
                native_code_core::time::now_ms().min(i64::MAX as u64) as i64,
            );
            db.set_usage_budget(
                &BudgetTarget::Global,
                Some(BudgetRule::new(BudgetPeriod::Daily, 10., 80.)),
            )
            .unwrap();
            let pricing = db.usage_pricing().unwrap();
            for session in 1..=4 {
                let mut row = UsageRecord {
                    session_id: session,
                    turn_key: "t".into(),
                    at_ms: 0,
                    day: day.clone(),
                    project: "/repo".into(),
                    agent: "Main".into(),
                    agent_id: String::new(),
                    model: "claude-sonnet-5".into(),
                    harness: "claude".into(),
                    tokens: Tokens {
                        input: 1_000_000,
                        ..Default::default()
                    },
                    user_messages: 1,
                    assistant_messages: 1,
                    has_token_data: true,
                    cost_usd: None,
                };
                row.estimate_cost(&pricing);
                db.record_usage(&row).unwrap();
            }
        }
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| UsageFooter::new(Kind::Codex, store.clone(), cx))
            })
            .unwrap()
        });
        window
            .update(cx, |footer, window, cx| {
                footer.cache[index(Kind::Codex)].complete(Ok(Snapshot {
                    windows: vec![footer_window(14., 300, None)],
                    updated_at: usage::now_ms(),
                    ..Default::default()
                }));
                window.focus(&footer.trigger, cx);
                footer.toggle(window, cx);
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        window
            .update(visual, |footer, _, _| {
                let budget = footer.budget.as_ref().expect("global budget loaded");
                assert!((budget.percent_used - 80.).abs() < 1e-9);
                assert!((budget.remaining_usd - 2.).abs() < 1e-9);
                assert!(budget.warning);
            })
            .unwrap();
        assert!(visual.debug_bounds("usage-budget").is_some());
        assert!(visual.debug_bounds("usage-budget-bar").is_some());
        assert!(visual.debug_bounds("usage-budget-banner").is_some());
        assert!(visual.debug_bounds("usage-budget-empty").is_none());

        // An empty budget shows the empty-state hint instead of hiding usage.
        let empty = std::sync::Arc::new(std::sync::Mutex::new(
            native_code_core::store::Store::open(std::path::Path::new(":memory:")).unwrap(),
        ));
        let empty_window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| UsageFooter::new(Kind::Codex, empty, cx))
            })
            .unwrap()
        });
        empty_window
            .update(cx, |footer, window, cx| {
                footer.cache[index(Kind::Codex)].complete(Ok(Snapshot {
                    windows: vec![footer_window(14., 300, None)],
                    updated_at: usage::now_ms(),
                    ..Default::default()
                }));
                window.focus(&footer.trigger, cx);
                footer.toggle(window, cx);
            })
            .unwrap();
        let visual = &mut gpui::VisualTestContext::from_window(empty_window.into(), cx);
        visual.refresh().unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("usage-budget-empty").is_some());
        assert!(visual.debug_bounds("usage-budget-bar").is_none());
    }
}
