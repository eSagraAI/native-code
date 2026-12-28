//! Settings → Telegram: link each Bot to its own Telegram bot created with
//! @BotFather, pair chats with a one-time code/deep link, list or unlink
//! linked chats and disconnect (stopping the runner and deleting the Vault
//! entry). The token field is masked and cleared after a successful connect;
//! no view ever returns or logs the token.
use super::super::widgets::{
    Tone, confirm, empty, field, loading, mark, note, notice, primary_button, secondary_button,
    status_badge,
};
use super::super::{Section, SettingsEvent, SettingsView};
use crate::input::Input;
use crate::theme::*;
use gpui::{
    AnyElement, ClipboardItem, Context, Entity, FontWeight, SharedString, Task, Window, div,
    prelude::*, px,
};
use native_code_core::telegram::{ChatView, ConnectionView, TelegramService};
use std::collections::HashMap;
use std::sync::Arc;

const BOTFATHER_URL: &str = "https://t.me/BotFather";

#[derive(Debug, Default)]
pub(crate) struct TelegramState {
    pub loaded: bool,
    pub loading: bool,
    pub views: HashMap<String, ConnectionView>,
    pub chats: HashMap<String, Vec<ChatView>>,
    pub error: Option<String>,
    pub notice: Option<(String, bool)>,
    pub busy: Option<String>,
    pub confirm_disconnect: Option<String>,
    pub confirm_unlink: Option<(String, i64)>,
    pub confirm_webhook: Option<String>,
    pub generation: u64,
    pub task: Option<Task<()>>,
    pub action_task: Option<Task<()>>,
    pub copied: Option<String>,
}

fn now_ms() -> i64 {
    native_code_core::time::now_ms().min(i64::MAX as u64) as i64
}

fn state_badge(state: &str) -> (&'static str, gpui::Hsla) {
    match state {
        "listening" => ("Listening", status_ok()),
        "connecting" => ("Connecting", status_warn()),
        "error" => ("Error", status_fail()),
        "stopped" => ("Stopped", content(0.45)),
        _ => ("Connected", content(0.6)),
    }
}

impl SettingsView {
    pub(crate) fn telegram_service(&self) -> Option<Arc<TelegramService>> {
        self.ctx
            .telegram
            .clone()
            .or_else(native_code_core::telegram::global)
    }

    pub(crate) fn watch_telegram(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Telegram {
            return;
        }
        if self.telegram_service().is_none() {
            self.telegram.error =
                Some("The Telegram service is unavailable on this machine.".into());
            self.telegram.loaded = true;
            cx.notify();
            return;
        }
        self.refresh_telegram(cx);
    }

    pub(crate) fn leave_telegram(&mut self, cx: &mut Context<Self>) {
        self.telegram.generation += 1;
        self.telegram.task = None;
        self.telegram.action_task = None;
        self.telegram.loading = false;
        self.telegram.busy = None;
        self.telegram.loaded = false;
        self.telegram.views.clear();
        self.telegram.chats.clear();
        self.telegram.notice = None;
        self.telegram.error = None;
        self.telegram.confirm_disconnect = None;
        self.telegram.confirm_unlink = None;
        self.telegram.confirm_webhook = None;
        self.telegram.copied = None;
        // Never keep a pasted token in a reusable field after leaving.
        let keys: Vec<String> = self
            .fields
            .keys()
            .filter(|key| key.starts_with("telegram-token-"))
            .cloned()
            .collect();
        for key in keys {
            if let Some(input) = self.fields.get(&key) {
                input.update(cx, |input, cx| input.set_text(String::new(), cx));
            }
        }
    }

    /// Re-reads connection views and linked chats for the visible Bots.
    pub(crate) fn refresh_telegram(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Telegram {
            return;
        }
        let Some(service) = self.telegram_service() else {
            return;
        };
        self.telegram.generation += 1;
        let generation = self.telegram.generation;
        let bot_ids: Vec<String> = self
            .ctx
            .bots
            .iter()
            .filter(|bot| !bot.archived)
            .map(|bot| bot.id.clone())
            .collect();
        self.telegram.loading = true;
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            let views = service.views()?;
            let mut chats = HashMap::new();
            for view in &views {
                chats.insert(view.bot_id.clone(), service.chats(&view.bot_id)?);
            }
            Ok::<_, String>((views, chats, bot_ids))
        });
        self.telegram.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.telegram.generation != generation {
                    return;
                }
                this.telegram.loading = false;
                match result {
                    Ok((views, chats, bot_ids)) => {
                        this.telegram.views = views
                            .into_iter()
                            .filter(|view| bot_ids.iter().any(|id| id == &view.bot_id))
                            .map(|view| (view.bot_id.clone(), view))
                            .collect();
                        this.telegram.chats = chats;
                        this.telegram.error = None;
                        this.telegram.loaded = true;
                    }
                    Err(error) => this.telegram.error = Some(error),
                }
                cx.notify();
            });
        }));
    }

    /// Called by the shell when a runner changes state or a connection edits.
    pub(crate) fn telegram_activity(&mut self, cx: &mut Context<Self>) {
        if self.section == Section::Telegram {
            self.refresh_telegram(cx);
        }
    }

    fn telegram_token_input(&mut self, bot_id: &str, cx: &mut Context<Self>) -> Entity<Input> {
        let key = format!("telegram-token-{bot_id}");
        if let Some(input) = self.fields.get(&key) {
            return input.clone();
        }
        let input = cx.new(|cx| {
            let mut input = Input::field(
                "Telegram bot token",
                "123456:ABC… from @BotFather",
                content(0.35),
                cx,
            );
            input.set_font_size(12.);
            input.set_secret(true);
            input
        });
        self._subscriptions
            .push(cx.subscribe(&input, |_, _, _: &crate::input::Changed, cx| cx.notify()));
        self.fields.insert(key, input.clone());
        input
    }

    fn telegram_token_value(&self, bot_id: &str, cx: &Context<Self>) -> String {
        self.fields
            .get(&format!("telegram-token-{bot_id}"))
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_default()
    }

    fn telegram_clear_token(&mut self, bot_id: &str, cx: &mut Context<Self>) {
        if let Some(input) = self.fields.get(&format!("telegram-token-{bot_id}")) {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
    }

    fn telegram_notice(&mut self, message: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.telegram.notice = Some((message.into(), error));
        cx.notify();
    }

    fn set_telegram_busy(&mut self, label: Option<&str>, cx: &mut Context<Self>) {
        self.telegram.busy = label.map(str::to_owned);
        cx.notify();
    }

    fn connect_telegram(&mut self, bot_id: String, delete_webhook: bool, cx: &mut Context<Self>) {
        if self.telegram.busy.is_some() {
            return;
        }
        let Some(service) = self.telegram_service() else {
            return;
        };
        let token = self.telegram_token_value(&bot_id, cx);
        if token.trim().is_empty() {
            self.telegram_notice("Paste the token @BotFather gave you.", true, cx);
            return;
        }
        self.telegram.confirm_webhook = None;
        self.set_telegram_busy(
            Some(if delete_webhook {
                "Removing the webhook and connecting…"
            } else {
                "Checking the token with Telegram…"
            }),
            cx,
        );
        let target = bot_id.clone();
        let now = now_ms();
        let work = cx
            .background_executor()
            .spawn(async move { service.connect(&target, &token, delete_webhook, now) });
        self.telegram.action_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.telegram.busy = None;
                match result {
                    Ok(view) => {
                        this.telegram_clear_token(&bot_id, cx);
                        let username = view
                            .username
                            .clone()
                            .map(|name| format!("@{name}"))
                            .unwrap_or_default();
                        this.telegram.notice = Some((
                            format!(
                                "Connected to {username}. Pair a chat with the link below (one use per code)."
                            ),
                            false,
                        ));
                        cx.emit(SettingsEvent::TelegramChanged);
                    }
                    Err(error) => {
                        if error.contains("409") || error.to_lowercase().contains("webhook") {
                            this.telegram.confirm_webhook = Some(bot_id.clone());
                        }
                        this.telegram.notice = Some((error, true));
                    }
                }
                this.refresh_telegram(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn disconnect_telegram(&mut self, bot_id: String, cx: &mut Context<Self>) {
        if self.telegram.busy.is_some() {
            return;
        }
        let Some(service) = self.telegram_service() else {
            return;
        };
        self.telegram.confirm_disconnect = None;
        self.set_telegram_busy(Some("Disconnecting Telegram…"), cx);
        let now = now_ms();
        let target = bot_id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.disconnect(&target, now) });
        self.telegram.action_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.telegram.busy = None;
                match result {
                    Ok(_) => {
                        this.telegram_clear_token(&bot_id, cx);
                        this.telegram.notice = Some((
                            "Telegram disconnected. The runner stopped, linked chats were removed and the token was deleted from the Vault."
                                .into(),
                            false,
                        ));
                    }
                    Err(error) => {
                        this.telegram.notice = Some((error, true));
                    }
                }
                // Reconcile even after a partial failure: the connection row
                // may already be gone.
                cx.emit(SettingsEvent::TelegramChanged);
                this.refresh_telegram(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn regenerate_telegram_code(&mut self, bot_id: String, cx: &mut Context<Self>) {
        if self.telegram.busy.is_some() {
            return;
        }
        let Some(service) = self.telegram_service() else {
            return;
        };
        self.set_telegram_busy(Some("Generating a new pairing code…"), cx);
        let now = now_ms();
        let work = cx
            .background_executor()
            .spawn(async move { service.regenerate_code(&bot_id, now) });
        self.telegram.action_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.telegram.busy = None;
                match result {
                    Ok(_) => {
                        this.telegram.notice = Some((
                            "New one-time pairing code ready. It works once; regenerate it to pair another chat."
                                .into(),
                            false,
                        ));
                    }
                    Err(error) => this.telegram.notice = Some((error, true)),
                }
                this.refresh_telegram(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn unlink_telegram_chat(&mut self, bot_id: String, chat_id: i64, cx: &mut Context<Self>) {
        if self.telegram.busy.is_some() {
            return;
        }
        let Some(service) = self.telegram_service() else {
            return;
        };
        self.telegram.confirm_unlink = None;
        self.set_telegram_busy(Some("Unlinking the Telegram chat…"), cx);
        let work = cx
            .background_executor()
            .spawn(async move { service.unlink_chat(&bot_id, chat_id) });
        self.telegram.action_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.telegram.busy = None;
                match result {
                    Ok(true) => {
                        this.telegram.notice = Some((
                            "Telegram chat unlinked. It can no longer talk to this Bot.".into(),
                            false,
                        ));
                    }
                    Ok(false) => {
                        this.telegram.notice =
                            Some(("That chat was already unlinked.".into(), false));
                    }
                    Err(error) => this.telegram.notice = Some((error, true)),
                }
                this.refresh_telegram(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Escape closes inline confirmations before Settings itself.
    pub(crate) fn dismiss_telegram_transient(&mut self, cx: &mut Context<Self>) -> bool {
        if self.telegram.confirm_disconnect.take().is_some()
            || self.telegram.confirm_unlink.take().is_some()
            || self.telegram.confirm_webhook.take().is_some()
        {
            cx.notify();
            return true;
        }
        false
    }

    fn telegram_copy(&mut self, text: String, label: &str, id: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.telegram.copied = Some(id);
        self.telegram_notice(format!("{label} copied to the clipboard."), false, cx);
    }

    pub(crate) fn telegram_page(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut page: Vec<AnyElement> = Vec::new();
        if let Some((message, error)) = self.telegram.notice.clone() {
            page.push(notice(
                "telegram-notice",
                if error { Tone::Bad } else { Tone::Good },
                message,
                None,
            ));
        }
        if let Some(busy) = self.telegram.busy.clone() {
            page.push(notice("telegram-busy", Tone::Info, busy, None));
        }
        if self.telegram_service().is_none() {
            page.push(self.lead(vec![note("Telegram is not available on this PC.")]));
            return page;
        }
        if !self.telegram.loaded && self.telegram.loading {
            page.push(self.lead(vec![loading("Loading Telegram connections…")]));
            return page;
        }
        if let Some(error) = self.telegram.error.clone() {
            page.push(notice("telegram-error", Tone::Bad, error, None));
        }
        page.push(self.telegram_setup_group(cx));

        let bots: Vec<_> = self
            .ctx
            .bots
            .iter()
            .filter(|bot| !bot.archived)
            .cloned()
            .collect();
        let rows: Vec<AnyElement> = if bots.is_empty() {
            vec![
                empty(
                    "bot",
                    "No Bots yet",
                    Some(
                        "Create a Bot from the rail first, then link its own Telegram bot here."
                            .into(),
                    ),
                    None,
                )
                .into_any_element(),
            ]
        } else {
            bots.iter()
                .enumerate()
                .map(|(index, bot)| self.telegram_bot_block(bot, index > 0, cx))
                .collect()
        };
        page.push(self.group(
            Some("telegram-bots"),
            false,
            "Your Bots",
            Some("Each Bot can have one active Telegram connection. Only paired chats can talk to it.".into()),
            None,
            rows,
        ));
        page
    }

    fn telegram_setup_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let open = secondary_button("telegram-open-botfather", "Open @BotFather", false, false)
            .debug_selector(|| "telegram-open-botfather".into())
            .on_click(cx.listener(|_, _, _, cx| cx.open_url(BOTFATHER_URL)));
        let copy = secondary_button("telegram-copy-botfather", "Copy link", false, false)
            .debug_selector(|| "telegram-copy-botfather".into())
            .on_click(cx.listener(|this, _, _, cx| {
                this.telegram_copy(
                    BOTFATHER_URL.to_owned(),
                    "@BotFather link",
                    "botfather".into(),
                    cx,
                );
            }));
        let step = |number: &'static str, text: &'static str| {
            div()
                .flex()
                .items_start()
                .gap_2p5()
                .text_size(px(12.5))
                .line_height(px(18.))
                .text_color(content(0.72))
                .child(
                    div()
                        .size(px(18.))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(content(0.08))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.5))
                        .text_color(content(0.65))
                        .child(number),
                )
                .child(text)
        };
        let body = div()
            .debug_selector(|| "telegram-setup".into())
            .px_4()
            .py(px(14.))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(step(
                        "1",
                        "Open @BotFather in Telegram, send /newbot and choose a name and a username ending in bot.",
                    ))
                    .child(step(
                        "2",
                        "Copy the token BotFather gives you (for example 123456789:ABC…). Treat it like a password.",
                    ))
                    .child(step(
                        "3",
                        "Paste it below and press Connect. Native Code checks it with getMe and keeps it only in the encrypted Vault.",
                    ))
                    .child(step(
                        "4",
                        "Open the pairing link (or send /start <code>) from the Telegram chat that should talk to the Bot. Each code works once.",
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(open)
                    .child(copy),
            )
            .into_any_element();
        self.group(
            Some("telegram-setup-card"),
            true,
            "Connect a Telegram bot",
            Some("One Telegram bot per Native Code Bot, created with @BotFather.".into()),
            None,
            vec![body],
        )
    }

    fn telegram_bot_block(
        &mut self,
        bot: &crate::settings::BotSetting,
        divided: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = bot.id.clone();
        let view = self.telegram.views.get(&id).cloned();
        let busy = self.telegram.busy.is_some();
        let (status_label, tint) = match &view {
            Some(view) => state_badge(&view.state),
            None => ("Not connected", content(0.45)),
        };
        let header = div()
            .flex()
            .items_center()
            .gap_2p5()
            .px_4()
            .py(px(12.))
            .when(divided, |d| d.border_t_1().border_color(content(0.05)))
            .child(mark(icon("send", 15.).text_color(content(0.7))))
            .child(
                div()
                    .min_w(px(140.))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(19.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.95))
                            .child(bot.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(content(0.45))
                            .child(match &view {
                                Some(view) => {
                                    let mut line = view
                                        .username
                                        .as_deref()
                                        .map(|name| format!("@{name}"))
                                        .unwrap_or_else(|| "Telegram bot".into());
                                    if let Some(bot_name) = view
                                        .bot_name
                                        .as_deref()
                                        .filter(|name| !name.trim().is_empty())
                                    {
                                        line = format!("{line} · {bot_name}");
                                    }
                                    line
                                }
                                None => "Link this Bot to its own Telegram bot".into(),
                            }),
                    ),
            )
            .child(status_badge(status_label, tint, true));

        let body = match view {
            Some(view) => self.telegram_connected_body(&id, &view, busy, cx),
            None => self.telegram_connect_body(&id, busy, cx),
        };
        div()
            .id(SharedString::from(format!("telegram-bot-{id}")))
            .debug_selector({
                let id = id.clone();
                move || format!("telegram-bot-{id}")
            })
            .flex()
            .flex_col()
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn telegram_connect_body(
        &mut self,
        bot_id: &str,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self.telegram_token_input(bot_id, cx);
        let target = bot_id.to_owned();
        let connect = primary_button(
            SharedString::from(format!("telegram-connect-{bot_id}")),
            "Connect",
            busy,
        )
        .debug_selector({
            let bot_id = bot_id.to_owned();
            move || format!("telegram-connect-{bot_id}")
        })
        .when(!busy, |d| {
            d.on_click(
                cx.listener(move |this, _, _, cx| this.connect_telegram(target.clone(), false, cx)),
            )
        });
        let open = secondary_button(
            SharedString::from(format!("telegram-open-botfather-{bot_id}")),
            "@BotFather",
            false,
            busy,
        )
        .on_click(cx.listener(|_, _, _, cx| cx.open_url(BOTFATHER_URL)));
        let mut body = div()
            .debug_selector({
                let bot_id = bot_id.to_owned();
                move || format!("telegram-connect-body-{bot_id}")
            })
            .px_4()
            .pb_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(content(0.42))
                    .child("Bot token (masked, stored only in the Vault)"),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w(px(220.))
                            .flex_1()
                            .debug_selector({
                                let bot_id = bot_id.to_owned();
                                move || format!("settings-telegram-token-{bot_id}")
                            })
                            .child(field(input)),
                    )
                    .child(connect)
                    .child(open),
            );
        if self.telegram.confirm_webhook.as_deref() == Some(bot_id) {
            let target = bot_id.to_owned();
            body = body.child(confirm(
                "Telegram says a webhook is already configured for this bot (409). Remove that webhook and connect with long polling?",
                vec![
                    secondary_button(
                        SharedString::from(format!("telegram-cancel-webhook-{bot_id}")),
                        "Cancel",
                        false,
                        busy,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.telegram.confirm_webhook = None;
                        cx.notify();
                    }))
                    .into_any_element(),
                    primary_button(
                        SharedString::from(format!("telegram-confirm-webhook-{bot_id}")),
                        "Remove webhook and connect",
                        busy,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.connect_telegram(target.clone(), true, cx)
                    }))
                    .into_any_element(),
                ],
            ));
        }
        body.into_any_element()
    }

    fn telegram_connected_body(
        &mut self,
        bot_id: &str,
        view: &ConnectionView,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div()
            .debug_selector({
                let bot_id = bot_id.to_owned();
                move || format!("telegram-connected-body-{bot_id}")
            })
            .px_4()
            .pb_4()
            .flex()
            .flex_col()
            .gap_3();
        if let Some(error) = view
            .last_error
            .as_deref()
            .filter(|error| !error.trim().is_empty())
        {
            body = body.child(
                div()
                    .debug_selector({
                        let bot_id = bot_id.to_owned();
                        move || format!("telegram-error-{bot_id}")
                    })
                    .rounded_lg()
                    .bg(status_fail().opacity(0.08))
                    .px_3()
                    .py_2()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(status_fail())
                    .child(error.to_owned()),
            );
        }
        // Pairing code and deep link.
        if let Some(code) = view
            .pairing_code
            .clone()
            .filter(|code| !code.trim().is_empty())
        {
            let target = bot_id.to_owned();
            let copy_code_owner = bot_id.to_owned();
            let copy_code = code.clone();
            body = body.child(
                div()
                    .debug_selector({
                        let bot_id = bot_id.to_owned();
                        move || format!("telegram-pairing-{bot_id}")
                    })
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.03))
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.45))
                            .child("One-time pairing code"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .debug_selector({
                                        let bot_id = bot_id.to_owned();
                                        move || format!("telegram-pairing-code-{bot_id}")
                                    })
                                    .font_family(crate::fonts::mono())
                                    .text_size(px(12.5))
                                    .text_color(content(0.92))
                                    .child(code.clone()),
                            )
                            .child(
                                secondary_button(
                                    SharedString::from(format!("telegram-copy-code-{bot_id}")),
                                    "Copy code",
                                    false,
                                    busy,
                                )
                                .when(!busy, |d| {
                                    let copy_code = copy_code.clone();
                                    let copy_id = copy_code_owner.clone();
                                    d.on_click(cx.listener(move |this, _, _, cx| {
                                        this.telegram_copy(
                                            copy_code.clone(),
                                            "Pairing code",
                                            copy_id.clone(),
                                            cx,
                                        );
                                    }))
                                }),
                            ),
                    )
                    .when_some(view.deep_link.clone(), |d, link| {
                        let copy_link = link.clone();
                        let copy_id = copy_code_owner.clone();
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .debug_selector({
                                            let bot_id = bot_id.to_owned();
                                            move || format!("telegram-deep-link-{bot_id}")
                                        })
                                        .min_w(px(160.))
                                        .flex_1()
                                        .truncate()
                                        .font_family(crate::fonts::mono())
                                        .text_size(px(11.5))
                                        .text_color(content(0.68))
                                        .child(link),
                                )
                                .child(
                                    secondary_button(
                                        SharedString::from(format!("telegram-copy-link-{bot_id}")),
                                        "Copy link",
                                        false,
                                        busy,
                                    )
                                    .when(!busy, |d| {
                                        let copy_link = copy_link.clone();
                                        let copy_id = copy_id.clone();
                                        d.on_click(cx.listener(move |this, _, _, cx| {
                                            this.telegram_copy(
                                                copy_link.clone(),
                                                "Pairing link",
                                                copy_id.clone(),
                                                cx,
                                            );
                                        }))
                                    }),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                secondary_button(
                                    SharedString::from(format!("telegram-regenerate-{bot_id}")),
                                    "Regenerate code",
                                    false,
                                    busy,
                                )
                                .when(!busy, |d| {
                                    d.on_click(cx.listener(move |this, _, _, cx| {
                                        this.regenerate_telegram_code(target.clone(), cx)
                                    }))
                                }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(content(0.4))
                                    .child("The code works once, for one Telegram chat."),
                            ),
                    ),
            );
        } else {
            let target = bot_id.to_owned();
            body = body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(content(0.5))
                            .child("Pairing code used. Generate a new one to pair another chat."),
                    )
                    .child(
                        secondary_button(
                            SharedString::from(format!("telegram-regenerate-{bot_id}")),
                            "Regenerate code",
                            false,
                            busy,
                        )
                        .when(!busy, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                this.regenerate_telegram_code(target.clone(), cx)
                            }))
                        }),
                    ),
            );
        }

        // Linked chats.
        let chats = self.telegram.chats.get(bot_id).cloned().unwrap_or_default();
        let mut chats_block = div()
            .debug_selector({
                let bot_id = bot_id.to_owned();
                move || format!("telegram-chats-{bot_id}")
            })
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.45))
                    .child(format!("Linked chats · {}", chats.len())),
            );
        if chats.is_empty() {
            chats_block = chats_block.child(
                div()
                    .debug_selector(|| "telegram-chats-empty".into())
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(content(0.42))
                    .child("No Telegram chats linked yet. Open the pairing link from Telegram."),
            );
        } else {
            for chat in chats {
                let chat_id = chat.chat_id;
                let confirming = self
                    .telegram
                    .confirm_unlink
                    .as_ref()
                    .is_some_and(|(bot, id)| bot == bot_id && *id == chat_id);
                let mut row = div()
                    .debug_selector({
                        let bot_id = bot_id.to_owned();
                        move || format!("telegram-chat-{bot_id}-{chat_id}")
                    })
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.07))
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .min_w(px(150.))
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(content(0.9))
                                    .child({
                                        let mut label = if chat.display_name.trim().is_empty() {
                                            "Telegram chat".to_string()
                                        } else {
                                            chat.display_name.clone()
                                        };
                                        if let Some(username) = chat.username.as_deref() {
                                            label = format!("{label} · @{username}");
                                        }
                                        label
                                    }),
                            )
                            .child(div().text_size(px(11.)).text_color(content(0.42)).child(
                                format!(
                                    "Chat {chat_id} · thread {}",
                                    if chat.thread_id == "main" {
                                        "main"
                                    } else {
                                        chat.thread_id.as_str()
                                    }
                                ),
                            )),
                    );
                if confirming {
                    let target = bot_id.to_owned();
                    row = row.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                secondary_button(
                                    SharedString::from(format!(
                                        "telegram-cancel-unlink-{bot_id}-{chat_id}"
                                    )),
                                    "Cancel",
                                    false,
                                    busy,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.telegram.confirm_unlink = None;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                secondary_button(
                                    SharedString::from(format!(
                                        "telegram-confirm-unlink-{bot_id}-{chat_id}"
                                    )),
                                    "Unlink",
                                    true,
                                    busy,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.unlink_telegram_chat(target.clone(), chat_id, cx)
                                    },
                                )),
                            ),
                    );
                } else {
                    let target = bot_id.to_owned();
                    let unlink_selector = format!("telegram-unlink-{bot_id}-{chat_id}");
                    row = row.child(
                        secondary_button(
                            SharedString::from(unlink_selector.clone()),
                            "Unlink",
                            true,
                            busy,
                        )
                        .debug_selector(move || unlink_selector.clone())
                        .when(!busy, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                this.telegram.confirm_unlink = Some((target.clone(), chat_id));
                                this.telegram.confirm_disconnect = None;
                                cx.notify();
                            }))
                        }),
                    );
                }
                chats_block = chats_block.child(row);
            }
        }
        body = body.child(chats_block);

        // Disconnect (with inline confirmation).
        let confirming_disconnect = self.telegram.confirm_disconnect.as_deref() == Some(bot_id);
        if confirming_disconnect {
            let target = bot_id.to_owned();
            body = body.child(confirm(
                "Disconnect Telegram for this Bot? The runner stops, linked chats are removed and the token is deleted from the Vault.",
                vec![
                    secondary_button(
                        SharedString::from(format!("telegram-cancel-disconnect-{bot_id}")),
                        "Cancel",
                        false,
                        busy,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.telegram.confirm_disconnect = None;
                        cx.notify();
                    }))
                    .into_any_element(),
                    secondary_button(
                        SharedString::from(format!("telegram-confirm-disconnect-{bot_id}")),
                        "Disconnect",
                        true,
                        busy,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.disconnect_telegram(target.clone(), cx)
                    }))
                    .into_any_element(),
                ],
            ));
        } else {
            let target = bot_id.to_owned();
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        secondary_button(
                            SharedString::from(format!("telegram-disconnect-{bot_id}")),
                            "Disconnect",
                            true,
                            busy,
                        )
                        .debug_selector({
                            let bot_id = bot_id.to_owned();
                            move || format!("telegram-disconnect-{bot_id}")
                        })
                        .when(!busy, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                this.telegram.confirm_disconnect = Some(target.clone());
                                this.telegram.confirm_unlink = None;
                                this.telegram.confirm_webhook = None;
                                cx.notify();
                            }))
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child("Stops the runner and deletes the stored token."),
                    ),
            );
        }
        body.into_any_element()
    }
}
