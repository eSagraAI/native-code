//! Agent guide and CLI help for per-Bot Telegram connections.

pub const HELP: &str = r#"native-code telegram — connect each Bot to its own Telegram bot (BotFather)

  telegram docs                          Print the setup and security guide
  telegram status [--json '{"botId":"…"}']      Connection status, pairing code and chats
  telegram connect --json '{"token":"…","botId":"…"}'  Validate with getMe, store the token in the Vault
  telegram disconnect [--json '{"botId":"…"}']  Stop the runner, remove chats and delete the stored token
  telegram chats [--json '{"botId":"…"}']       List paired Telegram chats
  telegram unlink_chat --json '{"chatId":123}'  Unpair one Telegram chat
  telegram regenerate_code [--json '{"botId":"…"}']  Create a new one-time pairing code

A Bot can only manage its own connection; Operator manages the Bots working on its
project. Actions never return the bot token. The token is stored only in the encrypted
Vault (tag telegram); creating/rotating tokens happens at @BotFather in Telegram.
"#;

pub const TELEGRAM_GUIDE: &str = r#"# Native Code — Telegram per Bot

Each Native Code **Bot** can link its own Telegram bot (created with @BotFather).
Only Telegram chats paired with the user can talk to it; every incoming message
reaches the Bot as untrusted external data and visible card in its transcript.
The Bot's reply returns to the Telegram chat that originated that turn.

## 1. Create a Telegram bot (BotFather)

1. Open Telegram and start a chat with [@BotFather](https://t.me/BotFather).
2. Send `/newbot`, pick a display name and a username ending in `bot`.
3. Copy the token BotFather gives you (`123456789:ABC…`). Treat it like a password.

## 2. Connect it in Native Code

1. Open **Settings → Telegram** and pick a Bot.
2. Paste the token in the masked field and press **Connect**.
3. Native Code calls `getMe` to check the token and shows `@username`.
4. If a webhook is already configured for that Telegram bot, Telegram answers
   `409 Conflict`. Native Code explains it and offers **Remove webhook and connect**
   (or `deleteWebhook: true`), which clears it before long polling starts.
5. The connection starts **listening** in the background (one long-poll worker per
   enabled Bot). Errors (401 token rejected, 409 webhook conflict, 429 rate limit,
   network failures) are shown in the page and the Bot profile.

The token is saved only in the encrypted **Vault** (entry tagged `telegram`,
associated with the Bot). It never appears in SQLite, logs, errors, transcripts,
cards, app actions or the UI after pasting.

## 3. Pair a chat

After connecting, Settings → Telegram shows a one-time pairing code and deep link:

- `https://t.me/<bot_username>?start=<code>` — opens Telegram and sends `/start <code>`.
- Or send `/start <code>` / `/pair <code>` to the bot yourself.

Only one chat consumes the code. Generate a new code to pair another chat.
Chats that are not paired are answered with a neutral message and never reach the
Bot (validated in the backend, not just the UI). You can see paired chats and
unlink them in Settings → Telegram; disconnecting removes chats, stops the runner
and deletes the Vault entry.

## 4. Telegram commands

- `/start` or `/help` — short help.
- `/new` — creates a new Bot conversation thread and binds this chat to it.
- `/status` — Bot connection state, pairing and current thread.
- `/stop` — stops the Bot's running turn.

Normal text arrives in the Bot's bound thread as an internal turn wrapped in an
explicit untrusted-data envelope (`--- BEGIN UNTRUSTED TELEGRAM DATA ---`), with a
visible Telegram card in the transcript including the sender. The Bot's permissions,
runtime mode, budgets, queue/steering and completion notifications apply as usual.
Replies from turns originated in Telegram are split at 4096 characters and sent back;
replies from conversations started in the Native Code UI are never forwarded.

## 5. Architecture

| Path | Responsibility |
| --- | --- |
| `crates/native-code-core/src/telegram/types.rs` | Models, views, untrusted envelope, 4096-char splitting, reply-origin helper. |
| `crates/native-code-core/src/telegram/api.rs` | Bot API over `ureq` (`getMe`, `getWebhookInfo`, `deleteWebhook`, `getUpdates`, `sendMessage`), 401/409/429 mapping, token redaction. |
| `crates/native-code-core/src/telegram/service.rs` | SQLite `<data>/telegram/telegram.db` (connections, chats, update offsets/dedupe), Vault-backed tokens, pairing and authorization. |
| `crates/native-code-core/src/telegram/runner.rs` | Long-poll worker per connection: offset, dedupe, backoff, 429 `retry_after`, clean stop. |
| `crates/native-code-core/src/telegram/tools.rs` | `telegram.*` actions with Bot/Operator scoping; never returns tokens. |
| `crates/native-code-gpui/src/shell/telegram.rs` | Runner lifecycle and dispatch of incoming Telegram messages into Bots. |
| `crates/native-code-gpui/src/settings/pages/telegram.rs` | Settings → Telegram page and BotFather wizard. |

## 6. Actions and CLI

- `telegram.status { botId? }` — connection view, pairing code/link and chats (never the token).
- `telegram.connect { botId?, token, deleteWebhook? }` — validates with `getMe`, stores in Vault.
- `telegram.disconnect { botId? }` — stops runner, removes chats and deletes the Vault entry.
- `telegram.chats { botId? }` — linked chats.
- `telegram.unlink_chat { botId?, chatId }` — unpairs one chat.
- `telegram.regenerate_code { botId? }` — new one-time pairing code.

Scoping: a Bot only manages its own connection (`botId` defaults to itself; another
Bot is rejected). An Operator thread manages the Bots that work on its project.
`native-code telegram <action> --json '{...}'` forwards to the same app actions.

## 7. Limits and what is not tested against real Telegram

- Long polling only (no public HTTPS webhook); the desktop app must be open.
- Text messages only; attachments, voice, photos, edits and callback buttons are ignored.
- Incoming text is truncated at 8,000 characters; outgoing replies are split into at
  most 32 chunks of 4,096 characters.
- Telegram tests use a deterministic loopback mock of the Bot API; the real
  `api.telegram.org` service was not contacted during development/CI.
"#;

pub fn documentation_text() -> &'static str {
    TELEGRAM_GUIDE
}
