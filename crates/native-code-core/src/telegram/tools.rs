//! `telegram.*` app actions shared by Operator threads and Bots.
//!
//! Every action is scoped to the caller's Bots. A Bot may only manage its own
//! connection; an Operator may manage the Bots working on its project. No
//! action ever returns the bot token or the Vault entry id.
use super::service::TelegramService;
use serde_json::{json, Value};

pub const TOOL_NAMES: &[&str] = &[
    "telegram.status",
    "telegram.connect",
    "telegram.disconnect",
    "telegram.chats",
    "telegram.unlink_chat",
    "telegram.regenerate_code",
];

#[derive(Clone, Debug, Default)]
pub struct ToolScope {
    pub bot_ids: Vec<String>,
    pub operator: bool,
}

impl ToolScope {
    pub fn for_bot(bot_id: &str) -> Self {
        Self {
            bot_ids: vec![bot_id.to_owned()],
            operator: false,
        }
    }
    pub fn for_operator(bot_ids: Vec<String>) -> Self {
        Self {
            bot_ids,
            operator: true,
        }
    }
    fn visible(&self, bot_id: &str) -> bool {
        self.bot_ids.iter().any(|id| id == bot_id)
    }
}

pub fn validate(action: &str, input: &Value) -> Result<(), String> {
    let fields = match action {
        "telegram.status"
        | "telegram.disconnect"
        | "telegram.chats"
        | "telegram.regenerate_code" => "botId",
        "telegram.connect" => "botId token deleteWebhook",
        "telegram.unlink_chat" => "botId chatId",
        _ => return Err("Unknown app action. Run app help".into()),
    };
    let object = input.as_object().ok_or("Input must be an object")?;
    for (key, value) in object {
        if !fields.split_whitespace().any(|field| field == key) {
            return Err(format!("{action} does not take {key}"));
        }
        match key.as_str() {
            "botId" => {
                if value
                    .as_str()
                    .is_none_or(|id| id.trim().is_empty() || id.len() > 128)
                {
                    return Err("botId must be a non-empty Bot id".into());
                }
            }
            "token" => {
                if value
                    .as_str()
                    .is_none_or(|token| token.trim().is_empty() || token.len() > 512)
                {
                    return Err("token must be the bot token from @BotFather".into());
                }
            }
            "deleteWebhook" => {
                if !value.is_boolean() {
                    return Err("deleteWebhook must be true or false".into());
                }
            }
            "chatId" => {
                let valid = value.as_i64().is_some()
                    || value
                        .as_str()
                        .and_then(|text| text.trim().parse::<i64>().ok())
                        .is_some();
                if !valid {
                    return Err("chatId must be a Telegram chat id".into());
                }
            }
            _ => {}
        }
    }
    if action == "telegram.connect" && input.get("token").is_none() {
        return Err("telegram.connect needs token".into());
    }
    if action == "telegram.unlink_chat" && input.get("chatId").is_none() {
        return Err("telegram.unlink_chat needs chatId".into());
    }
    Ok(())
}

fn target(scope: &ToolScope, input: &Value, required: bool) -> Result<Option<String>, String> {
    let requested = input
        .get("botId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    match requested {
        Some(id) => {
            if !scope.operator && !scope.visible(id) {
                return Err("A Bot can only manage its own Telegram connection.".into());
            }
            if !scope.visible(id) {
                return Err("Bot not found in this scope.".into());
            }
            Ok(Some(id.to_owned()))
        }
        None => {
            if scope.bot_ids.len() == 1 {
                Ok(Some(scope.bot_ids[0].clone()))
            } else if required {
                Err("Provide botId (one of the Bots in this scope).".into())
            } else {
                Ok(None)
            }
        }
    }
}

fn chat_id(input: &Value) -> Result<i64, String> {
    match input.get("chatId") {
        Some(Value::Number(number)) => number
            .as_i64()
            .ok_or_else(|| "chatId must be a Telegram chat id".to_string()),
        Some(Value::String(text)) => text
            .trim()
            .parse::<i64>()
            .map_err(|_| "chatId must be a Telegram chat id".to_string()),
        _ => Err("telegram.unlink_chat needs chatId".into()),
    }
}

/// Runs one `telegram.*` action. `now` keeps tests deterministic.
pub fn action(
    service: &TelegramService,
    action: &str,
    input: &Value,
    scope: &ToolScope,
    now: i64,
) -> Result<Value, String> {
    validate(action, input)?;
    match action {
        "telegram.status" => {
            if let Some(bot_id) = target(scope, input, false)? {
                let connection = service.view(&bot_id)?;
                let chats = service.chats(&bot_id)?;
                Ok(json!({
                    "botId": bot_id,
                    "connected": connection.is_some(),
                    "connection": connection,
                    "chats": chats,
                }))
            } else {
                let views: Vec<_> = service
                    .views()?
                    .into_iter()
                    .filter(|view| scope.visible(&view.bot_id))
                    .collect();
                Ok(json!({
                    "connections": views,
                    "total": views.len(),
                }))
            }
        }
        "telegram.connect" => {
            let bot_id = target(scope, input, true)?
                .ok_or_else(|| "Provide botId of the Bot to connect.".to_string())?;
            let token = input
                .get("token")
                .and_then(Value::as_str)
                .ok_or("telegram.connect needs token")?;
            let delete_webhook = input
                .get("deleteWebhook")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let connection = service.connect(&bot_id, token, delete_webhook, now)?;
            Ok(json!({
                "connected": true,
                "botId": bot_id,
                "connection": connection,
                "guidance": "Open the pairing link in Telegram or send /start <code> to the bot from the chat that should talk to this Bot.",
            }))
        }
        "telegram.disconnect" => {
            let bot_id = target(scope, input, true)?
                .ok_or_else(|| "Provide botId of the Bot to disconnect.".to_string())?;
            let disconnected = service.disconnect(&bot_id, now)?;
            Ok(json!({
                "botId": bot_id,
                "disconnected": disconnected,
            }))
        }
        "telegram.regenerate_code" => {
            let bot_id = target(scope, input, true)?
                .ok_or_else(|| "Provide botId of the Bot.".to_string())?;
            let connection = service.regenerate_code(&bot_id, now)?;
            Ok(json!({
                "botId": bot_id,
                "connection": connection,
            }))
        }
        "telegram.chats" => {
            let bot_id = target(scope, input, true)?
                .ok_or_else(|| "Provide botId of the Bot.".to_string())?;
            let chats = service.chats(&bot_id)?;
            Ok(json!({
                "botId": bot_id,
                "total": chats.len(),
                "chats": chats,
            }))
        }
        "telegram.unlink_chat" => {
            let bot_id = target(scope, input, true)?
                .ok_or_else(|| "Provide botId of the Bot.".to_string())?;
            let chat_id = chat_id(input)?;
            let unlinked = service.unlink_chat(&bot_id, chat_id)?;
            Ok(json!({
                "botId": bot_id,
                "chatId": chat_id,
                "unlinked": unlinked,
            }))
        }
        _ => Err("Unknown app action. Run app help".into()),
    }
}
