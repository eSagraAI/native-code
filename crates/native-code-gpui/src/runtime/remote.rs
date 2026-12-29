//! The host owns agent execution. Desktop disconnection never cancels it.
use super::*;
mod bridge;
use base64::{Engine, engine::general_purpose::STANDARD};
use native_code_core::{
    agent::{Decision, Question, QuestionItem, QuestionOption},
    store::{RemoteSession, RemoteUpload},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
};

fn update(status: impl Into<String>, finished: bool) -> Update {
    Update {
        worktree_cwd: None,
        commands: None,
        provider_turn_id: None,
        turn_ready: false,
        follow_up_delivered: vec![],
        follow_up_errors: vec![],
        delivered: None,
        start: 0,
        rows: vec![],
        provider_id: None,
        model: None,
        turn_identity: None,
        config_model: None,
        config_settings: None,
        title: None,
        context: None,
        metrics: None,
        usage_limit: None,
        background: None,
        approvals: vec![],
        approvals_resolved: vec![],
        questions: vec![],
        questions_resolved: vec![],
        handoff: None,
        status: status.into(),
        finished,
    }
}
fn command(kind: &str, session_id: Option<&str>) -> Value {
    let mut value = json!({"type":kind,"commandId":native_code_core::bot::new_id()});
    if let Some(id) = session_id {
        value["sessionId"] = json!(id);
    }
    value
}
pub(crate) fn host_model(provider: &str, model: Option<&str>) -> Result<String, String> {
    let model = model
        .filter(|value| !value.trim().is_empty())
        .ok_or("Choose a model on the remote machine before sending")?;
    Ok(if model.starts_with(&format!("{provider}:")) {
        model.into()
    } else {
        format!("{provider}:{model}")
    })
}
fn model_settings(provider: &str, settings: &Settings) -> HashMap<String, String> {
    native_code_core::remote::protocol::wire_model_settings(provider, settings)
}
/// Serializes command preparation with idle setting updates for this desktop
/// session, while observation itself never holds an operation lock.
fn operation_lock(store: &Database, id: i64) -> Arc<Mutex<()>> {
    type Locks = Mutex<HashMap<(usize, i64), std::sync::Weak<Mutex<()>>>>;
    static LOCKS: std::sync::OnceLock<Locks> = std::sync::OnceLock::new();
    let mut locks = LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    locks.retain(|_, lock| lock.strong_count() > 0);
    let key = (Arc::as_ptr(store) as usize, id);
    if let Some(lock) = locks.get(&key).and_then(std::sync::Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(Mutex::new(()));
    locks.insert(key, Arc::downgrade(&lock));
    lock
}
fn configure_command(
    provider: &str,
    settings: &Settings,
    session_id: &str,
) -> Result<Value, String> {
    let mut value = command("configure", Some(session_id));
    value["model"] = json!(host_model(provider, settings.model.as_deref())?);
    value["modelSettings"] = json!(model_settings(provider, settings));
    value["runtimeMode"] = json!(settings.access.id());
    Ok(value)
}
/// Called off-thread after saving an idle remote conversation's settings.
/// Read the latest settings after acquiring the operation lock so an older
/// background callback cannot overwrite a more recent model/access choice.
pub(crate) fn configure_saved(store: Database, id: i64) -> Result<(), String> {
    let lock = operation_lock(&store, id);
    let _guard = lock.lock().map_err(|_| "Remote session is unavailable")?;
    let (mut binding, settings) = {
        let store = locked(&store)?;
        let Some(binding) = store.remote_session(id)? else {
            return Ok(());
        };
        if binding.session_id.is_none() || !binding.outbox.is_empty() {
            return Ok(());
        }
        (binding, store.agent_settings(id)?.unwrap_or_default())
    };
    let client = native_code_core::remote::default_connections()?;
    let machine = binding.machine(&client)?;
    let snapshot =
        client.load_session(&machine.id, binding.session_id.as_deref().unwrap(), None)?;
    if snapshot["status"] == "running" {
        return Ok(());
    }
    let next = configure_command(
        &binding.summary.provider,
        &settings,
        binding.session_id.as_deref().unwrap(),
    )?;
    if next["model"] == snapshot["session"]["model"]
        && next["modelSettings"] == snapshot["session"]["modelSettings"]
        && next["runtimeMode"] == snapshot["session"]["runtimeMode"]
    {
        return Ok(());
    }
    commit(&store, &mut binding, |saved| saved.outbox.push(next))?;
    dispatch_outbox(&client, &machine.id, &store, &mut binding).map(|_| ())
}

/// Changes the saved session and the worker's view of it together. The app may
/// have queued commands of its own since the worker last looked.
fn commit(
    store: &Database,
    binding: &mut RemoteSession,
    change: impl FnOnce(&mut RemoteSession),
) -> Result<(), String> {
    *binding = locked(store)?
        .update_remote_session(binding.summary.id, change)?
        .0;
    Ok(())
}
/// The host said no, so repeating the same request would change nothing.
fn rejected(error: &str) -> bool {
    error.starts_with("Host rejected request:")
}
/// Commands whose refusal says nothing about the ones queued after them.
fn stands_alone(command: &Value) -> bool {
    matches!(
        command["type"].as_str(),
        Some("post" | "card" | "steer" | "cancel" | "approve" | "answer")
    )
}
/// Whether this conversation is a Bot's, whose messages wait in its own queue.
fn by_bot(binding: &RemoteSession) -> bool {
    binding
        .outbox
        .iter()
        .any(|command| command["bot"].is_object() || command["botId"].is_string())
}
/// A person decides whether to repeat their own message.
pub(crate) fn awaits_retry(binding: &RemoteSession) -> bool {
    !by_bot(binding) && binding.outbox.iter().any(|command| !stands_alone(command))
}
type Refused = Vec<(Value, String)>;
/// Commands are written before I/O. A lost response leaves the original ID for
/// Retry or restart recovery; the host's receipt is the only commit boundary.
/// Returns the commands that were refused without stopping the others.
fn dispatch_outbox(
    client: &native_code_core::remote::Connections,
    machine: &str,
    store: &Database,
    binding: &mut RemoteSession,
) -> Result<Refused, String> {
    let mut refused = Refused::new();
    loop {
        *binding = locked(store)?
            .remote_session(binding.summary.id)?
            .ok_or("Remote session no longer exists")?;
        let Some(mut next) = binding.outbox.first().cloned() else {
            return Ok(refused);
        };
        let command_id = next["commandId"].clone();
        if next["type"] != "create" && next["sessionId"].is_null() {
            next["sessionId"] = json!(
                binding
                    .session_id
                    .as_deref()
                    .ok_or("Remote session creation has not been confirmed")?
            );
            commit(store, binding, |saved| {
                if let Some(held) = saved
                    .outbox
                    .iter_mut()
                    .find(|held| held["commandId"] == command_id)
                {
                    *held = next.clone();
                }
            })?;
        }
        if binding
            .uploads
            .iter()
            .any(|upload| Some(upload.command_id.as_str()) == next["commandId"].as_str())
        {
            return Err("Remote attachments have not finished uploading".into());
        }
        let receipt = match client.request(machine, "commands.dispatch", next.clone()) {
            Ok(receipt) => receipt,
            Err(error) if rejected(&error) => {
                if stands_alone(&next) {
                    commit(store, binding, |saved| {
                        saved.outbox.retain(|held| held["commandId"] != command_id);
                    })?;
                    log::warn!(
                        "A machine refused {}: {error}",
                        next["type"].as_str().unwrap_or("a command")
                    );
                    refused.push((next, error));
                    continue;
                }
                discard(store, binding, &error)?;
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        let id = receipt["sessionId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("Host command receipt has no session identity")?;
        if receipt["commandId"] != next["commandId"] {
            return Err("Host returned a receipt for another command".into());
        }
        if next["type"] != "create" && binding.session_id.as_deref() != Some(id) {
            return Err("Host returned a receipt for another session".into());
        }
        if receipt["revision"].as_u64().is_none() {
            return Err("Host command receipt has no revision".into());
        }
        commit(store, binding, |saved| {
            if next["type"] == "create" {
                saved.session_id = Some(id.into());
            }
            saved.outbox.retain(|held| held["commandId"] != command_id);
        })?;
    }
}
/// Gives up on a message and what depends on it. A Bot still has its message
/// in its own queue; a person gets theirs back through Restore.
fn discard(store: &Database, binding: &mut RemoteSession, error: &str) -> Result<(), String> {
    let bot = by_bot(binding);
    commit(store, binding, |saved| {
        let (kept, dropped): (Vec<_>, Vec<_>) = std::mem::take(&mut saved.outbox)
            .into_iter()
            .partition(stands_alone);
        saved.outbox = kept;
        let uploads = std::mem::take(&mut saved.uploads);
        if !bot {
            saved.rejected = Some(json!({"error":error,"commands":dropped,"uploads":uploads}));
        }
    })
}
/// Settles the commands a machine had not confirmed, now that it is back.
pub(crate) fn settle(
    client: &native_code_core::remote::Connections,
    machine: &str,
    store: &Database,
    id: i64,
) -> Result<(), String> {
    let lock = operation_lock(store, id);
    let _guard = lock.lock().map_err(|_| "Remote session is unavailable")?;
    let binding = locked(store)?
        .remote_session(id)?
        .ok_or("Remote session no longer exists")?;
    flush(client, machine, store, binding)
}
fn flush(
    client: &native_code_core::remote::Connections,
    machine: &str,
    store: &Database,
    mut binding: RemoteSession,
) -> Result<(), String> {
    if binding.outbox.is_empty() || awaits_retry(&binding) {
        return Ok(());
    }
    if by_bot(&binding) {
        // A Bot's message either arrived, and the conversation shows it, or
        // its queue sends it again with everything it needs by then.
        if let Some(session) = binding.session_id.clone() {
            client.load_session(machine, &session, None)?;
        }
        commit(store, &mut binding, |saved| {
            saved
                .outbox
                .retain(|command| stands_alone(command) || command["type"] == "create");
            saved
                .uploads
                .retain(|upload| upload.command_id.contains(':'));
        })?;
    }
    let sent = upload_pending(client, machine, store, &mut binding)
        .and_then(|()| dispatch_outbox(client, machine, store, &mut binding));
    match sent {
        Err(error) if !native_code_core::remote::unreachable(&error) => {
            discard(store, &mut binding, &error)
        }
        sent => sent.map(|_| ()),
    }
}
/// A steered message keeps its identity in front of the run it was meant for.
pub(crate) fn message_id(command: &str) -> &str {
    command.split(':').next().unwrap_or(command)
}
pub(crate) fn user_messages(snapshot: &Value) -> impl Iterator<Item = &str> {
    snapshot["session"]["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["role"] == "user" && block["draft"] != true)
        .filter_map(|block| block["id"].as_str().map(message_id))
}
/// How the last run ended, when it did not end well.
fn failure(snapshot: &Value) -> Option<String> {
    let blocks = snapshot["session"]["blocks"].as_array()?;
    blocks
        .iter()
        .rev()
        .take_while(|block| block["role"] != "user")
        .find(|block| !block["botCard"].is_object())
        .filter(|block| block["role"] == "error" || block["notice"] == "error")
        .and_then(|block| block["text"].as_str())
        .map(str::to_owned)
}
const MAX_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;
const ATTACHMENT_CHUNK_BYTES: usize = 512 * 1024;

fn attachment_type(path: &std::path::Path) -> (&'static str, &'static str) {
    if let Some(mime) = native_code_core::composer::image_mime(path) {
        return (mime, "image");
    }
    match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "wav" => ("audio/wav", "audio"),
        "mp3" => ("audio/mpeg", "audio"),
        "m4a" => ("audio/mp4", "audio"),
        "pdf" => ("application/pdf", "file"),
        _ => ("application/octet-stream", "file"),
    }
}
/// Reserves host references locally so the whole send can be journaled before
/// any attachment bytes leave this desktop. The local paths never go on wire.
fn prepare_attachments(
    files: &[std::path::PathBuf],
    command_id: &str,
) -> Result<(Vec<Value>, Vec<RemoteUpload>), String> {
    if files.len() > 20 {
        return Err("Too many attachments (20 maximum)".into());
    }
    let mut references = Vec::new();
    let mut uploads = Vec::new();
    for path in files {
        let metadata =
            std::fs::metadata(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        if !metadata.is_file() {
            return Err(format!("{} is not a file", path.display()));
        }
        let size = metadata.len();
        if size > MAX_ATTACHMENT_BYTES {
            return Err(format!(
                "{} is too large to send to a remote machine (20 MB maximum)",
                path.display()
            ));
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|name| !name.trim().is_empty() && name.encode_utf16().count() <= 255)
            .ok_or("Invalid attachment file name")?;
        let id = native_code_core::remote::protocol::new_attachment_id();
        let (mime, kind) = attachment_type(path);
        references.push(json!({"id":id,"name":name,"size":size,"mimeType":mime,"kind":kind}));
        uploads.push(RemoteUpload {
            command_id: command_id.into(),
            id,
            path: path.clone(),
            size,
        });
    }
    Ok((references, uploads))
}
fn prepare_for_session(
    client: &native_code_core::remote::Connections,
    machine: &str,
    environment: &str,
    files: &[std::path::PathBuf],
    command_id: &str,
) -> Result<(Vec<Value>, Vec<RemoteUpload>), String> {
    if files.len() > 20 {
        return Err("Too many attachments (20 maximum)".into());
    }
    let mut references = Vec::new();
    let mut uploads = Vec::new();
    for path in files {
        let source = path.to_string_lossy();
        if native_code_core::remote::attachments::is_attachment_source(&source) {
            let source = native_code_core::remote::attachments::parse_source(&source)
                .ok_or("Invalid remote attachment")?;
            if source.environment != environment {
                return Err("Attachment belongs to another machine".into());
            }
            let snapshot = client.load_session(machine, &source.session, None)?;
            let file = snapshot["session"]["blocks"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|block| block["attachments"].as_array().into_iter().flatten())
                .find(|file| {
                    file["id"].as_str() == Some(source.id.as_str())
                        && file["size"].as_u64() == Some(source.size as u64)
                })
                .ok_or("Original remote attachment is no longer available")?;
            let mut reference = json!({});
            for key in ["id", "name", "mimeType", "kind", "size"] {
                reference[key] = file[key].clone();
            }
            references.push(reference);
        } else {
            let (files, pending) = prepare_attachments(std::slice::from_ref(path), command_id)?;
            references.extend(files);
            uploads.extend(pending);
        }
    }
    Ok((references, uploads))
}

fn upload_pending(
    client: &native_code_core::remote::Connections,
    machine: &str,
    store: &Database,
    binding: &mut RemoteSession,
) -> Result<(), String> {
    while let Some(upload) = binding.uploads.first().cloned() {
        let mut file = std::fs::File::open(&upload.path)
            .map_err(|e| format!("Cannot read {}: {e}", upload.path.display()))?;
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        if !metadata.is_file()
            || metadata.len() != upload.size
            || upload.size > MAX_ATTACHMENT_BYTES
        {
            return Err(
                "Attachment changed before upload. Restore the original file before retrying."
                    .into(),
            );
        }
        let mut offset = 0u64;
        loop {
            let mut data = vec![0; ATTACHMENT_CHUNK_BYTES];
            let read = file.read(&mut data).map_err(|e| e.to_string())?;
            data.truncate(read);
            if read == 0 && offset > 0 {
                break;
            }
            let expected = offset + read as u64;
            if expected > upload.size {
                return Err("Attachment changed during upload".into());
            }
            let reply = client.request(machine,"attachments.upload",json!({"id":upload.id,"offset":offset,"size":upload.size,"data":STANDARD.encode(&data)}))?;
            if reply["offset"].as_u64() != Some(expected) {
                return Err("Host returned an invalid attachment offset".into());
            }
            offset = expected;
            if read == 0 {
                break;
            }
        }
        if offset != upload.size {
            return Err("Attachment changed during upload".into());
        }
        commit(store, binding, |saved| {
            saved.uploads.retain(|held| held.id != upload.id);
        })?;
    }
    Ok(())
}
fn accounting(
    snapshot: &Value,
) -> (
    Option<native_code_core::context::Usage>,
    Option<native_code_core::agent::TurnMetrics>,
) {
    let context = snapshot["session"]
        .get("context")
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok());
    let metrics = snapshot["session"]["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .find(|block| block["role"] == "user" && block["draft"] != true)
        .and_then(|block| block.get("turnMetrics"))
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok());
    (context, metrics)
}

pub(crate) fn question(snapshot: &Value) -> Option<Question> {
    let prompt = &snapshot["session"]["pendingQuestion"];
    let id = prompt["requestId"].as_i64()?;
    let items = prompt["questions"]
        .as_array()?
        .iter()
        .map(|item| QuestionItem {
            id: item["id"].as_str().unwrap_or("").into(),
            prompt: item["prompt"].as_str().unwrap_or("").into(),
            multiple: item["multiSelect"] == true,
            allow_custom: item["allowCustom"] == true,
            options: item["options"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|option| QuestionOption {
                    id: option["id"].as_str().unwrap_or("").into(),
                    label: option["label"].as_str().unwrap_or("").into(),
                    description: option["description"].as_str().unwrap_or("").into(),
                })
                .collect(),
        })
        .collect();
    Some(Question {
        id: id.to_string(),
        title: prompt["title"].as_str().unwrap_or("Question").into(),
        items,
        auto_resolve_at: prompt["autoResolveAt"].as_u64(),
    })
}
pub(crate) fn approvals(snapshot: &Value) -> Vec<Approval> {
    snapshot["session"]["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| {
            let approval = &block["approval"];
            if !approval.is_object()
                || approval
                    .get("decided")
                    .is_some_and(|value| !value.is_null())
            {
                return None;
            }
            Some(Approval {
                id: approval["requestId"].as_i64()?.to_string(),
                title: block["tool"]["title"]
                    .as_str()
                    .or(block["text"].as_str())
                    .unwrap_or("Approval required")
                    .into(),
                detail: block["tool"]["preview"]["title"]
                    .as_str()
                    .or(block["tool"]["detail"].as_str())
                    .unwrap_or("")
                    .into(),
                can_remember: false,
            })
        })
        .collect()
}
fn reply(question: &Question, answers: Vec<Vec<String>>) -> Value {
    let mut selected = serde_json::Map::new();
    let mut custom = serde_json::Map::new();
    for (item, values) in question.items.iter().zip(answers) {
        let mut ids = vec![];
        for value in values {
            if let Some(option) = item
                .options
                .iter()
                .find(|option| option.id == value)
                .or_else(|| item.options.iter().find(|option| option.label == value))
            {
                ids.push(option.id.clone());
            } else if item.allow_custom {
                custom.insert(item.id.clone(), json!(value));
            }
        }
        if !ids.is_empty() {
            selected.insert(item.id.clone(), json!(ids));
        }
    }
    json!({"kind":"answered","answers":selected,"custom":custom})
}
pub(crate) fn run(
    summary: Session,
    prompt: String,
    settings: Settings,
    controls: std::sync::mpsc::Receiver<Control>,
    store: Database,
    cancel: Arc<AtomicBool>,
    tx: async_channel::Sender<Update>,
) {
    match native_code_core::remote::default_connections() {
        Ok(client) => run_with_client(
            client, summary, prompt, settings, controls, store, cancel, tx,
        ),
        Err(error) => {
            let _ = tx.send_blocking(update(error, true));
        }
    }
}
#[allow(
    clippy::too_many_arguments,
    reason = "Mirrors the turn worker inputs while injecting the remote transport for isolation"
)]
pub(crate) fn run_with_client(
    client: Arc<native_code_core::remote::Connections>,
    summary: Session,
    prompt: String,
    mut settings: Settings,
    controls: std::sync::mpsc::Receiver<Control>,
    store: Database,
    cancel: Arc<AtomicBool>,
    tx: async_channel::Sender<Update>,
) {
    let mut latest_rows = Vec::new();
    let result = (|| -> Result<(), String> {
        if tx.is_closed() {
            return Ok(());
        }
        let operation = operation_lock(&store, summary.id);
        let guard = operation
            .lock()
            .map_err(|_| "Remote session is unavailable")?;
        let mut binding = locked(&store)?
            .remote_session(summary.id)?
            .ok_or("Remote session no longer exists")?;
        let action = settings
            .remote_action
            .take()
            .unwrap_or_else(|| json!({"type":"send"}));
        let attaching = action["type"] == "attach";
        let retrying = action["type"] == "retry";
        if !attaching
            && let Some(recovery) = binding
                .rejected
                .as_ref()
                .filter(|value| value["legacyRecovery"] == true)
        {
            return Err(recovery["error"]
                .as_str()
                .unwrap_or("Older pending requests need recovery in the original desktop app.")
                .into());
        }
        let machine = binding.machine(&client)?;
        let environment = binding.project.environment_id.clone();
        let (owner, mut capabilities) = {
            let store = locked(&store)?;
            let roster = native_code_core::bot::Roster::load(&store).ok();
            let owner =
                native_code_core::desktops::turn_owner(summary.id, &settings, roster.as_ref());
            let capabilities = store.resolve_session_capabilities(summary.id, owner.as_ref());
            (owner, capabilities)
        };
        // Its place among the desktops here; the machine's own is `grant`'s.
        let screen = owner.and_then(|mut bot| {
            bot.workplace = bot.workplace_from_afar();
            let router = bot_desktop_router(summary.id, &bot, &settings, capabilities)?;
            let plan = router.plan();
            capabilities.sandbox = plan.sandbox;
            (!plan.desktop.is_empty()).then_some(router)
        });
        let mut services = bridge::Context::new(
            store.clone(),
            summary.clone(),
            environment.clone(),
            machine.name.clone(),
            &settings,
            capabilities,
            bridge::Own::granted(capabilities, screen),
        );
        let mut delivered = None;
        if !attaching && !retrying {
            flush(&client, &machine.id, &store, binding.clone())?;
            binding = locked(&store)?
                .remote_session(summary.id)?
                .ok_or("Remote session no longer exists")?;
            if !binding.outbox.is_empty() {
                return Err("A remote command needs confirmation. Choose Retry before sending another message.".into());
            }
            if settings.operator || settings.orchestrator {
                return Err(
                    "Operator and orchestration are not available on remote projects".into(),
                );
            }
            let described = client.request(&machine.id, "environment.describe", json!({}));
            if settings.bot.is_some() {
                // Its message stays in the Bot's queue until the machine is here.
                let descriptor = described.as_ref().map_err(Clone::clone)?;
                available(descriptor, &summary.provider)?;
                if !offers(descriptor, "bots") {
                    return Err(
                        "Update Native Code on this machine in Settings → Connections to run Bots there."
                            .into(),
                    );
                }
            }
            if settings
                .model
                .as_deref()
                .is_none_or(|value| value.trim().is_empty())
            {
                let models =
                    native_code_core::catalog::remote_models(&summary.cwd, &summary.provider)?;
                if let Some(model) = models
                    .iter()
                    .find(|model| model.default)
                    .or_else(|| models.first())
                {
                    settings.model = Some(model.id.clone());
                    if settings.effort.is_none() {
                        settings.effort = model.default_effort.clone();
                    }
                    for control in &model.controls {
                        settings
                            .model_settings
                            .entry(control.id.clone())
                            .or_insert_with(|| control.current.clone());
                    }
                }
            }
            let mut commands = Vec::new();
            if binding.session_id.is_none() {
                let mut create = command("create", None);
                create["projectId"] = json!(binding.project.project_id);
                create["harness"] = json!(summary.provider);
                create["model"] = json!(host_model(&summary.provider, settings.model.as_deref())?);
                create["modelSettings"] = json!(model_settings(&summary.provider, &settings));
                create["runtimeMode"] = json!(settings.access.id());
                if let Some(context) = &settings.bot {
                    create["botId"] = json!(context.bot.id);
                }
                if !binding.summary.title.starts_with("New ") {
                    create["title"] = json!(binding.summary.title);
                }
                if let Some(path) = &settings.worktree_cwd {
                    let remote = native_code_core::remote::parse_remote_path(path)
                        .ok_or("Invalid remote worktree")?;
                    if remote.environment_id != environment {
                        return Err("Worktree belongs to another machine".into());
                    }
                    create["worktreeCwd"] = json!(remote.host_path);
                }
                commands.push(create);
            } else {
                let mut configure = command("configure", binding.session_id.as_deref());
                configure["model"] =
                    json!(host_model(&summary.provider, settings.model.as_deref())?);
                configure["modelSettings"] = json!(model_settings(&summary.provider, &settings));
                configure["runtimeMode"] = json!(settings.access.id());
                commands.push(configure);
            }
            let operation = action["type"].as_str().unwrap_or("send");
            let operation = if prompt.trim() == "/compact" {
                "compact"
            } else {
                operation
            };
            let mut send = command(operation, binding.session_id.as_deref());
            let mut uploads = Vec::new();
            if matches!(operation, "send" | "compact")
                && let Some(id) = &settings.bot_message_id
            {
                send["commandId"] = json!(id);
                if let Some(context) = &settings.bot {
                    send["bot"] = json!({"id":context.bot.id});
                }
                delivered = Some(id.clone());
            }
            if matches!(operation, "send" | "draft") {
                if operation == "send"
                    && described
                        .as_ref()
                        .is_ok_and(|descriptor| offers(descriptor, "bridge"))
                {
                    if let Ok(descriptor) = &described {
                        services.limit_to(descriptor);
                    }
                    send["bridges"] = json!(services.services);
                    send["mcp"] = json!(services.mcp);
                }
                send["text"] = json!(prompt);
                if operation == "send" {
                    grant(&mut send, &settings, capabilities, &environment)?;
                }
                let (references, pending) = prepare_for_session(
                    &client,
                    &machine.id,
                    &environment,
                    &settings.attachments,
                    send["commandId"]
                        .as_str()
                        .ok_or("Remote command identity is missing")?,
                )?;
                send["attachments"] = json!(references);
                uploads = pending;
                if settings.plan {
                    send["intent"] = json!("plan");
                }
                for key in ["draftBlockId", "planBlockId", "intent"] {
                    if let Some(value) = action.get(key) {
                        send[key] = value.clone();
                    }
                }
            } else if operation == "removeDraft" {
                send["draftBlockId"] = action["draftBlockId"].clone();
            }
            commands.push(send);
            commit(&store, &mut binding, |saved| {
                saved.outbox.extend(commands);
                saved.uploads.extend(uploads);
                saved.rejected = None;
                saved.summary.has_messages = true;
                saved.summary.updated_at = native_code_core::time::now_ms();
            })?;
            available(&described?, &summary.provider)?;
        }
        if !attaching {
            let sent = upload_pending(&client, &machine.id, &store, &mut binding).and_then(|()| {
                dispatch_outbox(&client, &machine.id, &store, &mut binding).map(|_| ())
            });
            if let Err(error) = sent {
                if settings.bot.is_some() && !native_code_core::remote::unreachable(&error) {
                    discard(&store, &mut binding, &error)?;
                }
                return Err(error);
            }
        }
        drop(guard);
        let id = binding
            .session_id
            .clone()
            .ok_or("No remote session has been started")?;
        let _bridge = bridge::serve(client.clone(), &machine.id, &id, services);
        let mut known = None;
        let mut seen_approvals = HashSet::new();
        let mut seen_questions = HashSet::new();
        let mut seen_messages = HashSet::<String>::new();
        let mut steers = HashSet::<String>::new();
        let mut last_revision = None;
        let mut control_commands = Vec::<Value>::new();
        let mut stopping_run = None::<String>;
        let mut steerable = false;
        loop {
            // Cancel is explicit Stop. Dropping the desktop receiver simply
            // ends observation, leaving the host process and run untouched.
            if tx.is_closed() {
                return Ok(());
            }
            let snapshot = match client.load_session(&machine.id, &id, known.as_ref()) {
                Ok(snapshot) => snapshot,
                Err(error) if native_code_core::remote::unreachable(&error) => {
                    // The run goes on without this desktop; so does the wait.
                    if cancel.load(Ordering::Relaxed) {
                        if let Some(run) = known.as_ref().and_then(run_id)
                            && stopping_run.is_none()
                        {
                            let stop = stop(&id, run);
                            commit(&store, &mut binding, |saved| saved.outbox.push(stop))?;
                        }
                        return Err(format!(
                            "Stopped. {} is offline, so the turn ends there when it reconnects.",
                            machine.name
                        ));
                    }
                    let mut next = update(format!("Reconnecting to {}…", machine.name), false);
                    next.start = latest_rows.len();
                    tx.send_blocking(next).map_err(|_| "Window closed")?;
                    pause(Duration::from_secs(3), &tx, &cancel);
                    continue;
                }
                Err(error) => return Err(error),
            };
            let revision = snapshot["revision"].as_u64();
            let running = snapshot["status"] == "running";
            let current_approvals = approvals(&snapshot);
            let current_question = question(&snapshot);
            let mut next = update(if running { "Working…" } else { "Ready" }, !running);
            if !running && let Some(error) = failure(&snapshot) {
                next.status = error;
            }
            next.start = latest_rows.len();
            next.delivered = delivered.take();
            next.turn_ready = running && !std::mem::replace(&mut steerable, running);
            if revision != last_revision {
                let mut projected = snapshot.clone();
                native_code_core::remote::attachments::qualify_snapshot(
                    &mut projected,
                    &environment,
                    &id,
                );
                let (history, _) =
                    native_code_core::store::Store::project_remote_history(&projected)?;
                let prefix = latest_rows
                    .iter()
                    .zip(&history.rows)
                    .take_while(|(known, next)| known == next)
                    .count();
                next.start = prefix;
                next.rows = history.rows[prefix..].to_vec();
                latest_rows = history.rows;
                for message in user_messages(&snapshot) {
                    if seen_messages.insert(message.into())
                        && (steers.remove(message) || settings.bot.is_some())
                    {
                        next.follow_up_delivered.push(message.into());
                    }
                }
                for refused in snapshot["refusedSteers"].as_array().into_iter().flatten() {
                    let message = message_id(refused["id"].as_str().unwrap_or_default());
                    if steers.remove(message) {
                        next.follow_up_errors.push((
                            message.into(),
                            refused["error"].as_str().unwrap_or("Refused").into(),
                        ));
                    }
                }
            }
            next.provider_id = snapshot["session"]["providerSessionId"]
                .as_str()
                .map(str::to_owned);
            next.model = snapshot["session"]["model"].as_str().map(str::to_owned);
            (next.context, next.metrics) = accounting(&snapshot);
            let current_ids: HashSet<_> = current_approvals.iter().map(|a| a.id.clone()).collect();
            next.approvals_resolved = seen_approvals.difference(&current_ids).cloned().collect();
            next.approvals = current_approvals
                .into_iter()
                .filter(|a| !seen_approvals.contains(&a.id))
                .collect();
            seen_approvals = current_ids;
            let question_ids: HashSet<_> = current_question.iter().map(|q| q.id.clone()).collect();
            next.questions_resolved = seen_questions.difference(&question_ids).cloned().collect();
            next.questions = current_question
                .iter()
                .filter(|q| !seen_questions.contains(&q.id))
                .cloned()
                .collect();
            seen_questions = question_ids;
            let title = snapshot["session"]["title"]
                .as_str()
                .unwrap_or(&binding.summary.title)
                .to_owned();
            // Only a host change reaches the open view; it is never written back.
            if binding.summary.title != title {
                next.title = Some(title.clone());
            }
            // Keep the selected desktop handle when creation's receipt binds a
            // new host session. Metadata refreshes find this binding by host ID.
            commit(&store, &mut binding, |saved| {
                saved.running = running;
                saved.needs_input = !seen_approvals.is_empty() || !seen_questions.is_empty();
                saved.summary.title = title;
                saved.summary.provider_id = next.provider_id.clone();
                saved.summary.updated_at = snapshot["updatedAt"]
                    .as_u64()
                    .unwrap_or(saved.summary.updated_at);
            })?;
            tx.send_blocking(next).map_err(|_| "Window closed")?;
            last_revision = revision;
            if !running {
                break;
            }
            if cancel.load(Ordering::Relaxed) && stopping_run.is_none() {
                let run = run_id(&snapshot).ok_or("Running host session has no run identity")?;
                control_commands.push(stop(&id, run));
                stopping_run = Some(run.into());
            }
            while let Ok(control) = controls.try_recv() {
                if let Decision::Steer(message) = control.decision {
                    match steer(&client, &machine.id, &environment, &snapshot, &id, &message) {
                        Ok((command, uploads)) => {
                            steers.insert(message.id);
                            commit(&store, &mut binding, |saved| saved.uploads.extend(uploads))?;
                            control_commands.push(command);
                        }
                        Err(error) => refuse(&tx, latest_rows.len(), message.id, error)?,
                    }
                    continue;
                }
                let mut next = command("approve", Some(&id));
                next["runId"] = snapshot["runId"].clone();
                next["requestId"] = json!(
                    control
                        .id
                        .parse::<i64>()
                        .map_err(|_| "Invalid host request ID")?
                );
                match control.decision {
                    Decision::Allow | Decision::Session => next["decision"] = json!("allow"),
                    Decision::Deny
                        if current_question
                            .as_ref()
                            .is_some_and(|q| q.id == control.id) =>
                    {
                        next["type"] = json!("answer");
                        next["reply"] = json!({"kind":"skipped"});
                    }
                    Decision::Deny => next["decision"] = json!("deny"),
                    Decision::Answer(answers) => {
                        let Some(question) =
                            current_question.as_ref().filter(|q| q.id == control.id)
                        else {
                            continue;
                        };
                        next["type"] = json!("answer");
                        next["reply"] = reply(question, answers);
                    }
                    Decision::KeepOpen | Decision::Steer(_) => continue,
                }
                control_commands.push(next);
            }
            if !control_commands.is_empty() {
                let commands = std::mem::take(&mut control_commands);
                commit(&store, &mut binding, |saved| saved.outbox.extend(commands))?;
            }
            if binding.outbox.first().is_some_and(stands_alone) {
                let sent = upload_pending(&client, &machine.id, &store, &mut binding)
                    .and_then(|()| dispatch_outbox(&client, &machine.id, &store, &mut binding));
                match sent {
                    Ok(refused) => {
                        for (command, error) in refused {
                            let message = message_id(command["commandId"].as_str().unwrap_or(""));
                            if steers.remove(message) {
                                refuse(&tx, latest_rows.len(), message.into(), error)?;
                            }
                        }
                    }
                    Err(error) if native_code_core::remote::unreachable(&error) => {}
                    Err(error) => return Err(error),
                }
            }
            known = Some(snapshot);
            let stopping = AtomicBool::new(false);
            let stop = if stopping_run.is_some() {
                &stopping
            } else {
                &*cancel
            };
            pause(Duration::from_millis(750), &tx, stop);
        }
        Ok(())
    })();
    if let Err(error) = result {
        let mut next = update(error, true);
        // Every valid snapshot was already published. An empty error patch
        // preserves any optimistic prompt awaiting a host receipt.
        next.start = latest_rows.len();
        let _ = tx.send_blocking(next);
    }
}

fn run_id(snapshot: &Value) -> Option<&str> {
    snapshot["runId"].as_str().filter(|id| !id.is_empty())
}
fn stop(session: &str, run: &str) -> Value {
    let mut stop = command("cancel", Some(session));
    stop["runId"] = json!(run);
    stop
}
fn pause(length: Duration, tx: &async_channel::Sender<Update>, cancel: &AtomicBool) {
    let started = std::time::Instant::now();
    while started.elapsed() < length && !tx.is_closed() && !cancel.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
    }
}
fn refuse(
    tx: &async_channel::Sender<Update>,
    at: usize,
    message: String,
    error: String,
) -> Result<(), String> {
    let mut next = update("Working…", false);
    next.start = at;
    next.follow_up_errors.push((message, error));
    tx.send_blocking(next).map_err(|_| "Window closed".into())
}
fn steer(
    client: &native_code_core::remote::Connections,
    machine: &str,
    environment: &str,
    snapshot: &Value,
    session: &str,
    message: &native_code_core::follow_up::Message,
) -> Result<(Value, Vec<RemoteUpload>), String> {
    let run = run_id(snapshot).ok_or("Running host session has no run identity")?;
    let mut steer = command("steer", Some(session));
    let id = format!("{}:{run}", message.id);
    let (references, uploads) =
        prepare_for_session(client, machine, environment, &message.attachments, &id)?;
    steer["commandId"] = json!(id);
    steer["runId"] = json!(run);
    steer["text"] = json!(message.text);
    steer["attachments"] = json!(references);
    Ok((steer, uploads))
}
fn offers(descriptor: &Value, capability: &str) -> bool {
    descriptor["capabilities"]
        .as_array()
        .is_some_and(|all| all.iter().any(|one| one == capability))
}
fn available(descriptor: &Value, provider: &str) -> Result<(), String> {
    if descriptor["providers"]
        .as_array()
        .is_some_and(|providers| providers.iter().any(|one| one == provider))
    {
        Ok(())
    } else {
        Err(format!("{provider} is not installed on this machine"))
    }
}
/// What this turn may use on the machine, and who a Bot is while it runs there.
fn grant(
    send: &mut Value,
    settings: &Settings,
    capabilities: native_code_core::capabilities::EffectiveCapabilities,
    environment: &str,
) -> Result<(), String> {
    let computer = settings.bot.as_ref().is_some_and(|context| {
        capabilities.computer && context.bot.may_use_machine_desktop(settings.unattended)
    });
    send["tools"] = json!({"browser":capabilities.browser,"computer":computer});
    if let Some(handoff) = &settings.handoff {
        send["prepared"] = json!(native_code_core::response::wrap_handoff_prompt(
            &handoff.from,
            &handoff.brief,
            send["text"].as_str().unwrap_or_default(),
        ));
    }
    let Some(context) = &settings.bot else {
        return Ok(());
    };
    let bot = &context.bot;
    let files = native_code_core::bot::load_files(&context.root, bot)?;
    let projects: Vec<String> = bot
        .reachable_projects()
        .filter_map(|path| native_code_core::remote::parse_remote_path(path))
        .filter(|path| path.environment_id == environment)
        .map(|path| path.host_path)
        .collect();
    send["bot"] = json!({
        "id": bot.id,
        "name": bot.label(),
        "projects": projects,
        "context": native_code_core::bot::context(
            bot, &context.root, &files, &context.executable, true,
        ),
        "disabledSkills": bot.disabled_skills,
        "proactivity": bot.proactivity,
        "notesPerTurn": bot.notes_per_turn,
        "unattended": settings.unattended,
        "internal": settings.internal_message,
        "fallback": settings.fallback.as_ref().or(bot.fallback.as_ref()),
    });
    Ok(())
}

#[cfg(test)]
pub(crate) mod live;
#[cfg(test)]
mod tests;
