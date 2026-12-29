//! Tool execution: argument checking, compact output and the calls into
//! [`VaultService`]. Every reply is a short JSON document and never contains
//! a secret value.
use super::{
    service::{
        run_with_secret, ExecInput, ExecMode, ReleasedSecret, SecretRequestInput, VaultService,
        DEFAULT_TTL_SECONDS, DEFAULT_WAIT_SECONDS, MAX_WAIT_SECONDS,
    },
    tool_spec::TOOL_NAMES,
    types::{EntryKind, Scope},
};
use serde_json::{json, Value};
use std::{path::Path, time::Duration};

/// A turn that runs on another computer: what its project is called here and
/// the name of the machine that will use the secrets.
#[derive(Clone, Debug)]
pub struct Elsewhere {
    pub project: String,
    pub machine: String,
}

/// Executes one vault tool for `session` (the turn's thread). `vault_request`
/// blocks until the user answers in the native form.
pub fn execute(
    tool: &str,
    arguments: &Value,
    service: &VaultService,
    session: i64,
) -> Result<String, String> {
    execute_from(tool, arguments, service, session, None)
}

/// [`execute`] for a turn on another computer. Its commands run there, through
/// [`exec_released`], so `vault_exec` is refused here: a machine must not get a
/// shell on this one.
pub fn execute_elsewhere(
    tool: &str,
    arguments: &Value,
    service: &VaultService,
    session: i64,
    place: &Elsewhere,
) -> Result<String, String> {
    if tool == "vault_exec" {
        return Err("vault_exec runs on the machine that asked, not here.".into());
    }
    execute_from(tool, arguments, service, session, Some(place))
}

/// Runs `vault_exec` on this computer with a secret kept on another one.
/// Everything that can fail is checked before asking for it.
pub fn exec_released(
    arguments: &Value,
    default_cwd: &Path,
    release: impl FnOnce(&ExecInput) -> Result<ReleasedSecret, String>,
) -> Result<String, String> {
    let input = exec_input(arguments)?;
    input.check()?;
    let cwd = match &input.cwd {
        Some(cwd) => default_cwd.join(cwd),
        None => default_cwd.to_path_buf(),
    };
    if !cwd.is_dir() {
        return Err(format!(
            "The working directory {} does not exist.",
            cwd.display()
        ));
    }
    let secret = release(&input)?;
    let outcome = run_with_secret(&input, &cwd, &secret)?;
    Ok(encode(serde_json::to_value(outcome).unwrap_or(json!({}))))
}

fn execute_from(
    tool: &str,
    arguments: &Value,
    service: &VaultService,
    session: i64,
    place: Option<&Elsewhere>,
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
        "vault_request" => request(&arguments, service, session, place),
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

fn request(
    arguments: &Value,
    service: &VaultService,
    session: i64,
    place: Option<&Elsewhere>,
) -> Result<String, String> {
    let name = text(arguments, "name", 120)?;
    let kind = kind(arguments, "kind")?;
    let reason = text(arguments, "reason", 2000)?;
    let description = optional_text(arguments, "description", 2000)?.unwrap_or_default();
    let scope = match arguments.get("scope").and_then(Value::as_str) {
        Some("project") => Scope::Project(
            place
                .map(|place| place.project.clone())
                .or_else(|| service.default_cwd_display())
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
            machine: place.map(|place| place.machine.clone()),
        },
        Duration::from_secs(wait_seconds),
    )?;
    Ok(encode(serde_json::to_value(outcome).unwrap_or(json!({}))))
}

fn exec_input(arguments: &Value) -> Result<ExecInput, String> {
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
    Ok(ExecInput {
        handle,
        command,
        mode,
        env_name,
        cwd,
        timeout_seconds,
    })
}

fn exec(arguments: &Value, service: &VaultService, session: i64) -> Result<String, String> {
    let outcome = service.exec_with_handle(session, exec_input(arguments)?)?;
    Ok(encode(serde_json::to_value(outcome).unwrap_or(json!({}))))
}

fn forget(arguments: &Value, service: &VaultService, session: i64) -> Result<String, String> {
    let handle = text(arguments, "handle", 80)?;
    let revoked = service.forget_handle(session, &handle)?;
    Ok(encode(json!({"revoked": revoked})))
}
