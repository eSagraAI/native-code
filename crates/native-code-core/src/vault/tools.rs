//! Tool execution: argument checking, compact output and the calls into
//! [`VaultService`]. Every reply is a short JSON document and never contains
//! a secret value.
use super::{
    service::{
        ExecInput, ExecMode, SecretRequestInput, VaultService, DEFAULT_TTL_SECONDS,
        DEFAULT_WAIT_SECONDS, MAX_WAIT_SECONDS,
    },
    tool_spec::TOOL_NAMES,
    types::{EntryKind, Scope},
};
use serde_json::{json, Value};
use std::time::Duration;

/// Executes one vault tool for `session` (the turn's thread). `vault_request`
/// blocks until the user answers in the native form.
pub fn execute(
    tool: &str,
    arguments: &Value,
    service: &VaultService,
    session: i64,
) -> Result<String, String> {
    if !TOOL_NAMES.contains(&tool) {
        return Err(format!("Unknown vault tool {tool}. Call vault_docs."));
    }
    let arguments = if arguments.is_null() {
        json!({})
    } else if arguments.is_object() {
        arguments.clone()
    } else {
        return Err("Vault tool arguments must be a JSON object".into());
    };
    match tool {
        "vault_docs" => Ok(super::tool_spec::documentation_text()),
        "vault_status" => Ok(encode(
            serde_json::to_value(service.status()).unwrap_or(json!({})),
        )),
        "vault_list" => list(&arguments, service),
        "vault_request" => request(&arguments, service, session),
        "vault_exec" => exec(&arguments, service, session),
        "vault_forget" => forget(&arguments, service, session),
        _ => Err(format!("Unknown vault tool {tool}")),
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

fn kind(arguments: &Value, key: &str) -> Result<EntryKind, String> {
    let id = text(arguments, key, 40)?;
    EntryKind::from_id(&id).ok_or_else(|| {
        format!(
            "Unknown kind {id:?}; use one of {}.",
            EntryKind::ALL
                .iter()
                .map(|kind| kind.id())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

fn list(arguments: &Value, service: &VaultService) -> Result<String, String> {
    let query = optional_text(arguments, "query", 200)?;
    let kind = match arguments.get("kind") {
        None | Some(Value::Null) => None,
        Some(_) => Some(kind(arguments, "kind")?),
    };
    let project = optional_text(arguments, "project", 4096)?;
    let entries = service.list(query.as_deref(), kind, project.as_deref())?;
    Ok(encode(json!({
        "entries": entries,
        "count": entries.len(),
        "values": "never returned; use vault_request + vault_exec to use a secret"
    })))
}

fn request(arguments: &Value, service: &VaultService, session: i64) -> Result<String, String> {
    let name = text(arguments, "name", 120)?;
    let kind = kind(arguments, "kind")?;
    let reason = text(arguments, "reason", 2000)?;
    let description = optional_text(arguments, "description", 2000)?.unwrap_or_default();
    let scope = match arguments.get("scope").and_then(Value::as_str) {
        Some("project") => Scope::Project(
            service
                .default_cwd_display()
                .unwrap_or_else(|| "project".into()),
        ),
        _ => Scope::Global,
    };
    let ttl_seconds = arguments
        .get("ttl_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_TTL_SECONDS);
    let env_name = optional_text(arguments, "env_name", 64)?;
    let wait_seconds = arguments
        .get("wait_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_WAIT_SECONDS)
        .clamp(10, MAX_WAIT_SECONDS);
    let outcome = service.request_secret(
        session,
        SecretRequestInput {
            name,
            kind,
            description,
            reason,
            scope,
            ttl_seconds,
            env_name,
        },
        Duration::from_secs(wait_seconds),
    )?;
    Ok(encode(serde_json::to_value(outcome).unwrap_or(json!({}))))
}

fn exec(arguments: &Value, service: &VaultService, session: i64) -> Result<String, String> {
    let handle = text(arguments, "handle", 80)?;
    let command = text(arguments, "command", 65_536)?;
    let mode = match arguments.get("mode").and_then(Value::as_str) {
        None | Some("env") => ExecMode::Env,
        Some("file") => ExecMode::File,
        Some(other) => {
            return Err(format!("Unknown mode {other:?}; use env or file."));
        }
    };
    let env_name = optional_text(arguments, "env_name", 64)?;
    let cwd = optional_text(arguments, "cwd", 4096)?;
    let timeout_seconds = arguments.get("timeout_seconds").and_then(Value::as_u64);
    let outcome = service.exec_with_handle(
        session,
        ExecInput {
            handle,
            command,
            mode,
            env_name,
            cwd,
            timeout_seconds,
        },
    )?;
    Ok(encode(serde_json::to_value(outcome).unwrap_or(json!({}))))
}

fn forget(arguments: &Value, service: &VaultService, session: i64) -> Result<String, String> {
    let handle = text(arguments, "handle", 80)?;
    let revoked = service.forget_handle(session, &handle)?;
    Ok(encode(json!({"revoked": revoked})))
}
