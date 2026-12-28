//! Minimal Telegram Bot API client over `ureq`.
//!
//! Throws away every byte of the token in errors: the token rides in the URL
//! path (`/bot<token>/<method>`), so redaction happens before any error is
//! returned, logged or stored.
use super::types::{DEFAULT_API_BASE, MAX_MESSAGE_CHARS};
use serde_json::{json, Value};
use std::io::Read;
use std::time::Duration;

const MAX_REPLY_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ERROR_BYTES: u64 = 16 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TelegramUser {
    pub id: i64,
    pub username: String,
    pub first_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TelegramError {
    Unauthorized(String),
    Conflict(String),
    RateLimited {
        retry_after: u64,
        description: String,
    },
    Network(String),
    Api {
        code: u16,
        description: String,
    },
}

impl TelegramError {
    pub fn code(&self) -> Option<u16> {
        match self {
            TelegramError::Unauthorized(_) => Some(401),
            TelegramError::Conflict(_) => Some(409),
            TelegramError::RateLimited { .. } => Some(429),
            TelegramError::Api { code, .. } => Some(*code),
            TelegramError::Network(_) => None,
        }
    }

    /// Human-facing message. Always free of the token.
    pub fn message(&self) -> String {
        match self {
            TelegramError::Unauthorized(description) => {
                let detail = clean_detail(description);
                if detail.is_empty() {
                    "Telegram rejected the bot token (401). Check the token @BotFather gave you."
                        .into()
                } else {
                    format!(
                        "Telegram rejected the bot token (401): {detail}. Check the token @BotFather gave you."
                    )
                }
            }
            TelegramError::Conflict(description) => {
                let detail = clean_detail(description);
                if detail.is_empty() {
                    "Telegram reports a webhook is already configured for this bot (409). Remove that webhook and connect again.".into()
                } else {
                    format!(
                        "Telegram reports a webhook is already configured for this bot (409): {detail}. Remove that webhook and connect again."
                    )
                }
            }
            TelegramError::RateLimited {
                retry_after,
                description,
            } => {
                let detail = clean_detail(description);
                let suffix = if detail.is_empty() {
                    String::new()
                } else {
                    format!(" ({detail})")
                };
                format!(
                    "Telegram is rate limiting this bot (429): retry in {retry_after}s{suffix}."
                )
            }
            TelegramError::Network(detail) => format!("Cannot reach Telegram: {detail}"),
            TelegramError::Api { code, description } => {
                format!(
                    "Telegram Bot API error {code}: {}",
                    clean_detail(description)
                )
            }
        }
    }

    pub fn retry_after(&self) -> Option<u64> {
        match self {
            TelegramError::RateLimited { retry_after, .. } => Some(*retry_after),
            _ => None,
        }
    }

    pub fn is_transient(&self) -> bool {
        match self {
            TelegramError::Network(_) => true,
            TelegramError::RateLimited { .. } => true,
            TelegramError::Api { code, .. } => *code >= 500,
            _ => false,
        }
    }
}

fn clean_detail(description: &str) -> String {
    let trimmed = description.trim();
    let mut out: String = trimmed.chars().take(240).collect();
    if out.chars().count() < trimmed.chars().count() {
        out.push('…');
    }
    out
}

/// Removes the token (and its URL-encoded form) from arbitrary text.
pub fn redact_token(text: &str, token: &str) -> String {
    if token.is_empty() {
        return text.to_owned();
    }
    let mut out = text.replace(token, "[redacted]");
    // Telegram tokens contain `:`, which some encoders turn into `%3A`.
    if let Some((id, secret)) = token.split_once(':') {
        let encoded = format!("{id}%3A{secret}");
        out = out.replace(&encoded, "[redacted]");
    }
    // Last-resort: hide anything that looks like `bot<digits>:<secret>`.
    if let Some(index) = out.find("/bot") {
        let rest = &out[index + 4..];
        let end = rest
            .find(|ch: char| ch == '/' || ch.is_whitespace() || ch == '?' || ch == '"')
            .unwrap_or(rest.len());
        if rest[..end].contains(':') {
            out.replace_range(index + 4..index + 4 + end, "[redacted]");
        }
    }
    out
}

/// Validates the `123456:ABC…` shape without echoing the value back.
pub fn validate_token(token: &str) -> Result<String, String> {
    let token = token.trim();
    if token.is_empty() {
        return Err("Paste the token @BotFather gave you.".into());
    }
    if token.len() > 256
        || token
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(
            "A bot token is one line with no spaces. Copy it from @BotFather and paste it again."
                .into(),
        );
    }
    let Some((id, secret)) = token.split_once(':') else {
        return Err(
            "That does not look like a Telegram bot token (expected <numbers>:<letters>).".into(),
        );
    };
    let valid_id = (5..=20).contains(&id.len()) && id.chars().all(|ch| ch.is_ascii_digit());
    let valid_secret = (10..=200).contains(&secret.len())
        && secret
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-');
    if !valid_id || !valid_secret {
        return Err(
            "That does not look like a Telegram bot token (expected <numbers>:<letters>).".into(),
        );
    }
    Ok(token.to_owned())
}

#[derive(Clone, Debug)]
pub struct TelegramApi {
    base_url: String,
}

impl TelegramApi {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
        }
    }

    /// Production API, or `NATIVE_CODE_TELEGRAM_API_BASE` for isolated runs.
    pub fn from_env() -> Self {
        let base = std::env::var(super::types::API_BASE_ENV)
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_API_BASE.to_owned());
        Self::new(base)
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn agent(&self, read_timeout: Duration) -> ureq::Agent {
        ureq::AgentBuilder::new()
            .timeout_connect(CONNECT_TIMEOUT)
            .timeout_write(WRITE_TIMEOUT)
            .timeout_read(read_timeout)
            .timeout(read_timeout.max(CONNECT_TIMEOUT))
            .redirects(0)
            .build()
    }

    fn call(
        &self,
        token: &str,
        method: &str,
        body: Option<&Value>,
        read_timeout: Duration,
    ) -> Result<Value, TelegramError> {
        let url = format!("{}/bot{}/{}", self.base_url, token, method);
        let agent = self.agent(read_timeout);
        let request = match body {
            Some(payload) => agent
                .post(&url)
                .set("Content-Type", "application/json")
                .set("Accept", "application/json")
                .send_string(&payload.to_string()),
            None => agent.get(&url).set("Accept", "application/json").call(),
        };
        let response = match request {
            Ok(response) => response,
            Err(ureq::Error::Status(status, response)) => {
                let mut bytes = Vec::new();
                let _ = response
                    .into_reader()
                    .take(MAX_ERROR_BYTES)
                    .read_to_end(&mut bytes);
                let text = String::from_utf8_lossy(&bytes).into_owned();
                return Err(classify_http_error(status, &text, token));
            }
            Err(ureq::Error::Transport(error)) => {
                let detail = error.message().unwrap_or("connection failed");
                return Err(TelegramError::Network(redact_token(
                    &clean_detail(detail),
                    token,
                )));
            }
        };
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(MAX_REPLY_BYTES)
            .read_to_end(&mut bytes)
            .map_err(|error| {
                TelegramError::Network(redact_token(
                    &format!("could not read the reply: {error}"),
                    token,
                ))
            })?;
        let parsed: Value = serde_json::from_slice(&bytes).map_err(|_| TelegramError::Api {
            code: 502,
            description: "Telegram returned a malformed response.".into(),
        })?;
        if parsed.get("ok").and_then(Value::as_bool) != Some(true) {
            let code = parsed
                .get("error_code")
                .and_then(Value::as_u64)
                .and_then(|value| u16::try_from(value).ok())
                .unwrap_or(502);
            let description = parsed
                .get("description")
                .and_then(Value::as_str)
                .map(|value| redact_token(value, token))
                .unwrap_or_else(|| "request failed".into());
            return Err(classify_api_error(
                code,
                &description,
                parsed.get("parameters"),
            ));
        }
        Ok(parsed.get("result").cloned().unwrap_or(Value::Null))
    }

    pub fn get_me(&self, token: &str) -> Result<TelegramUser, TelegramError> {
        let result = self.call(token, "getMe", None, Duration::from_secs(15))?;
        let id = result
            .get("id")
            .and_then(Value::as_i64)
            .ok_or_else(|| TelegramError::Api {
                code: 502,
                description: "getMe returned no bot id.".into(),
            })?;
        if result.get("is_bot").and_then(Value::as_bool) == Some(false) {
            return Err(TelegramError::Unauthorized(
                "that token belongs to a user account, not a bot".into(),
            ));
        }
        let username = result
            .get("username")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| TelegramError::Api {
                code: 502,
                description: "getMe returned no username.".into(),
            })?;
        let first_name = result
            .get("first_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        Ok(TelegramUser {
            id,
            username: username.to_owned(),
            first_name,
        })
    }

    /// URL of the currently configured webhook, or empty when none is set.
    pub fn get_webhook_info(&self, token: &str) -> Result<String, TelegramError> {
        let result = self.call(token, "getWebhookInfo", None, Duration::from_secs(15))?;
        Ok(result
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned())
    }

    pub fn delete_webhook(&self, token: &str) -> Result<(), TelegramError> {
        self.call(
            token,
            "deleteWebhook",
            Some(&json!({"drop_pending_updates": false})),
            Duration::from_secs(15),
        )?;
        Ok(())
    }

    pub fn get_updates(
        &self,
        token: &str,
        offset: i64,
        timeout_secs: u64,
    ) -> Result<Vec<Value>, TelegramError> {
        let body = json!({
            "offset": offset,
            "timeout": timeout_secs,
            "allowed_updates": ["message"],
        });
        let result = self.call(
            token,
            "getUpdates",
            Some(&body),
            Duration::from_secs(timeout_secs.saturating_add(15)),
        )?;
        Ok(result.as_array().cloned().unwrap_or_default())
    }

    pub fn send_message(
        &self,
        token: &str,
        chat_id: i64,
        text: &str,
    ) -> Result<Value, TelegramError> {
        let clipped: String = text.chars().take(MAX_MESSAGE_CHARS).collect();
        let body = json!({
            "chat_id": chat_id,
            "text": clipped,
            "disable_web_page_preview": true,
        });
        self.call(token, "sendMessage", Some(&body), Duration::from_secs(20))
    }
}

fn classify_http_error(status: u16, body: &str, token: &str) -> TelegramError {
    let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let description = parsed
        .get("description")
        .and_then(Value::as_str)
        .map(|value| redact_token(value, token))
        .unwrap_or_default();
    classify_api_error(status, &description, parsed.get("parameters"))
}

fn classify_api_error(code: u16, description: &str, parameters: Option<&Value>) -> TelegramError {
    let description = clean_detail(description);
    match code {
        401 => TelegramError::Unauthorized(description),
        409 => TelegramError::Conflict(description),
        429 => {
            let retry_after = parameters
                .and_then(|value| value.get("retry_after"))
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .clamp(1, 3_600);
            TelegramError::RateLimited {
                retry_after,
                description,
            }
        }
        other => TelegramError::Api {
            code: other,
            description: if description.is_empty() {
                "request failed".into()
            } else {
                description
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_validation_and_redaction() {
        assert_eq!(
            validate_token(" 123456789:ABCdefGHIjklMNOpqrSTUvwxYZ-1234567 ").unwrap(),
            "123456789:ABCdefGHIjklMNOpqrSTUvwxYZ-1234567"
        );
        assert!(validate_token("123456:short").is_err());
        assert!(validate_token("not-a-token").is_err());
        assert!(validate_token("123456:abc def ghi jkl").is_err());
        let token = "123456789:ABCdefGHIjklMNOpqrSTUvwxYZ-1234567";
        let text = format!("failed to POST https://api.telegram.org/bot{token}/getMe");
        let redacted = redact_token(&text, token);
        assert!(!redacted.contains(token));
        assert!(redacted.contains("[redacted]"));
        let encoded =
            "https://api.telegram.org/bot123456789%3AABCdefGHIjklMNOpqrSTUvwxYZ-1234567/getMe";
        assert!(!redact_token(encoded, token).contains("ABCdef"));
    }

    #[test]
    fn error_messages_never_carry_the_token() {
        let token = "123456789:ABCdefGHIjklMNOpqrSTUvwxYZ-1234567";
        let error = classify_http_error(
            401,
            &format!(
                r#"{{"ok":false,"error_code":401,"description":"Unauthorized for bot{token}"}}"#
            ),
            token,
        );
        let message = error.message();
        assert!(message.contains("401"));
        assert!(!message.contains(token), "{message}");
        let rate = classify_http_error(
            429,
            r#"{"ok":false,"error_code":429,"description":"Too Many Requests","parameters":{"retry_after":7}}"#,
            token,
        );
        assert_eq!(rate.retry_after(), Some(7));
        assert!(rate.message().contains("7s"));
        let conflict = classify_http_error(
            409,
            r#"{"ok":false,"error_code":409,"description":"Conflict: can't use getUpdates method while webhook is active"}"#,
            token,
        );
        assert!(matches!(conflict, TelegramError::Conflict(_)));
        assert!(conflict.message().contains("webhook"));
    }
}
