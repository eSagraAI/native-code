//! Tool execution: argument checking, compact JSON output and the calls
//! into [`EmailService`]. No reply ever contains credentials, and no tool
//! sends mail — `email_draft` saves a draft and says so explicitly.
use super::service::EmailService;
use super::tool_spec::TOOL_NAMES;
use super::types::{ComposeInput, MessageQuery, SpecialFolder};
use serde_json::{json, Value};

/// Executes one email tool. `service` is the process-wide email service.
pub fn execute(tool: &str, arguments: &Value, service: &EmailService) -> Result<String, String> {
    if !TOOL_NAMES.contains(&tool) {
        return Err(format!("Unknown email tool {tool}. Call email_docs."));
    }
    let arguments = if arguments.is_null() {
        json!({})
    } else if arguments.is_object() {
        arguments.clone()
    } else {
        return Err("Email tool arguments must be a JSON object".into());
    };
    match tool {
        "email_docs" => Ok(super::tool_spec::documentation_text()),
        "email_accounts" => accounts(service),
        "email_list" => list(&arguments, service),
        "email_read" => read(&arguments, service),
        "email_search" => search(&arguments, service),
        "email_draft" => draft(&arguments, service),
        _ => Err(format!("Unknown email tool {tool}")),
    }
}

fn encode(value: Value) -> String {
    serde_json::to_string(&value).unwrap_or_else(|_| "{}".into())
}

fn text(arguments: &Value, key: &str, max: usize) -> Result<String, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= max)
        .map(str::to_owned)
        .ok_or_else(|| format!("Provide {key} (1..{max} characters)."))
}

fn optional_text(arguments: &Value, key: &str, max: usize) -> Result<Option<String>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => text(arguments, key, max).map(Some),
    }
}

fn accounts(service: &EmailService) -> Result<String, String> {
    let statuses = service.list_accounts()?;
    let accounts: Vec<Value> = statuses
        .iter()
        .map(|status| {
            json!({
                "id": status.account.id,
                "name": status.account.name,
                "address": status.account.address,
                "imap": {
                    "host": status.account.imap.host,
                    "port": status.account.imap.port,
                    "tls": status.account.imap.tls.id(),
                },
                "smtp": {
                    "host": status.account.smtp.host,
                    "port": status.account.smtp.port,
                    "tls": status.account.smtp.tls.id(),
                },
                "unread_total": status.unread_total,
                "last_sync_ms": status.last_sync_ms,
                "last_error": status.last_error,
                "syncing": status.syncing,
                "folders": service.folders(&status.account.id).unwrap_or_default()
                    .iter()
                    .map(|folder| json!({
                        "id": folder.id,
                        "name": folder.name,
                        "path": folder.path,
                        "special": folder.special.id(),
                        "unread": folder.unread,
                        "total": folder.total,
                    }))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(encode(json!({
        "accounts": accounts,
        "count": accounts.len(),
        "credentials": "never returned; passwords live in the encrypted vault"
    })))
}

fn query_from(arguments: &Value) -> Result<MessageQuery, String> {
    let folder_special = match arguments.get("folder_special").and_then(Value::as_str) {
        None | Some("") => None,
        Some(id) => Some(SpecialFolder::from_id(id)),
    };
    let limit = arguments
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(50)
        .clamp(1, 200) as usize;
    let offset = arguments.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    Ok(MessageQuery {
        account_id: optional_text(arguments, "account_id", 64)?,
        folder_id: arguments.get("folder").and_then(Value::as_i64),
        folder_special,
        unread_only: arguments
            .get("unread_only")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        flagged_only: arguments
            .get("flagged_only")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        query: None,
        limit,
        offset,
    })
}

fn list(arguments: &Value, service: &EmailService) -> Result<String, String> {
    let query = query_from(arguments)?;
    let messages = service.messages(&query)?;
    let total = service.count_messages(&query)?;
    Ok(encode(json!({
        "messages": messages,
        "count": messages.len(),
        "total": total,
    })))
}

fn search(arguments: &Value, service: &EmailService) -> Result<String, String> {
    let mut query = query_from(arguments)?;
    query.query = Some(text(arguments, "query", 200)?);
    let messages = service.messages(&query)?;
    Ok(encode(json!({
        "messages": messages,
        "count": messages.len(),
    })))
}

fn read(arguments: &Value, service: &EmailService) -> Result<String, String> {
    let message_id = arguments
        .get("message_id")
        .and_then(Value::as_i64)
        .ok_or_else(|| "Provide message_id (an integer from email_list).".to_owned())?;
    let mark_read = arguments
        .get("mark_read")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // Body download happens on demand inside fetch_body when pending.
    let pending = service
        .message(message_id)?
        .is_some_and(|detail| detail.body_pending);
    let detail = if pending {
        service.fetch_body(message_id)?
    } else {
        service
            .message(message_id)?
            .ok_or_else(|| format!("No message {message_id}."))?
    };
    if mark_read && detail.summary.is_unread() {
        let _ = service.set_flags(message_id, Some(true), None);
    }
    Ok(encode(json!({
        "message": {
            "id": detail.summary.id,
            "account_id": detail.summary.account_id,
            "folder": detail.summary.folder_name,
            "subject": detail.summary.subject,
            "from": {
                "name": detail.summary.from_name,
                "address": detail.summary.from_addr,
            },
            "to": detail.summary.to_addrs,
            "cc": detail.cc_addrs,
            "date_ms": detail.summary.date_ms,
            "flags": detail.summary.flags,
            "unread": detail.summary.is_unread(),
            "flagged": detail.summary.is_flagged(),
            "message_id": detail.message_id,
            "in_reply_to": detail.in_reply_to,
            "references": detail.references,
            "body_text": detail.body_text,
            "body_html_sanitized": detail.body_html,
            "has_remote_images": detail.has_remote_images,
            "remote_images": "blocked by default; shown only on explicit user request in the UI",
            "attachments": detail.attachments,
        }
    })))
}

fn draft(arguments: &Value, service: &EmailService) -> Result<String, String> {
    let account_id = text(arguments, "account_id", 64)?;
    let input = ComposeInput {
        account_id,
        to: text(arguments, "to", 4000)?,
        cc: optional_text(arguments, "cc", 4000)?.unwrap_or_default(),
        bcc: optional_text(arguments, "bcc", 4000)?.unwrap_or_default(),
        subject: text(arguments, "subject", 500)?,
        body: text(arguments, "body", 100_000)?,
        ..Default::default()
    };
    let draft_id = service.save_draft(&input)?;
    Ok(encode(json!({
        "status": "draft_saved",
        "draft_id": draft_id,
        "sent": false,
        "note": "Draft saved to the Drafts folder. No email tool sends mail: the user reviews and sends from the Native Code Email view with explicit confirmation."
    })))
}
