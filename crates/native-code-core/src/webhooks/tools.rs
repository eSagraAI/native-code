//! `webhooks.*` app actions shared by Operator threads and Bots.
//!
//! Every action is scoped to the caller's Bots and automation events and
//! never returns a secret value: create/rotate store it in the Vault and the
//! user copies it from Settings → Webhooks.
use super::server;
use super::service::WebhookService;
use super::types::*;
use crate::automations::Service as AutomationService;
use serde_json::{json, Value};

pub const TOOL_NAMES: &[&str] = &[
    "webhooks.list",
    "webhooks.read",
    "webhooks.create",
    "webhooks.update",
    "webhooks.delete",
    "webhooks.rotate_secret",
    "webhooks.test",
    "webhooks.deliveries",
];

/// What the caller may see and target. A Bot gets its own id and the webhook
/// events of automations in its projects; an Operator thread gets the Bots
/// working on its project and that project's automation events.
#[derive(Clone, Debug, Default)]
pub struct ToolScope {
    pub bot_ids: Vec<String>,
    pub events: Vec<String>,
    pub projects: Vec<String>,
}

impl ToolScope {
    pub fn for_bot(bot_id: &str, events: Vec<String>, projects: Vec<String>) -> Self {
        Self {
            bot_ids: vec![bot_id.to_owned()],
            events,
            projects,
        }
    }
    fn visible(&self, webhook: &Webhook) -> bool {
        match webhook.destination {
            Destination::Bot => self.bot_ids.iter().any(|id| id == &webhook.target),
            Destination::Automation => self.events.iter().any(|event| event == &webhook.target),
        }
    }
    fn target_allowed(&self, destination: Destination, target: &str) -> bool {
        match destination {
            Destination::Bot => self.bot_ids.iter().any(|id| id == target),
            Destination::Automation => self.events.iter().any(|event| event == target),
        }
    }
}

/// Automation `webhook` event names in the given project paths (normalized
/// with the same path key as the rest of the app).
pub fn event_names_for_projects(
    automations: &mut AutomationService,
    projects: &[String],
) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for automation in automations.list()? {
        if !projects.iter().any(|project| {
            crate::files::path_key(project) == crate::files::path_key(&automation.cwd)
        }) {
            continue;
        }
        for trigger in automation.triggers() {
            if trigger.kind == "webhook" {
                let event = trigger.event.trim();
                if !event.is_empty() {
                    names.push(event.to_owned());
                }
            }
        }
    }
    names.sort();
    names.dedup();
    Ok(names)
}

fn text(input: &Value, key: &str, max: usize) -> Result<String, String> {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= max)
        .map(str::to_owned)
        .ok_or_else(|| format!("Provide {key} (up to {max} bytes)."))
}

fn optional_text(input: &Value, key: &str, max: usize) -> Result<Option<String>, String> {
    match input.get(key) {
        None => Ok(None),
        Some(Value::String(value)) => {
            if value.len() > max {
                return Err(format!("{key} is limited to {max} bytes."));
            }
            Ok(Some(value.clone()))
        }
        Some(_) => Err(format!("{key} must be text.")),
    }
}

fn destination(input: &Value) -> Result<Option<Destination>, String> {
    match input.get("destination") {
        None => Ok(None),
        Some(Value::String(value)) => Destination::from_id(value.trim())
            .map(Some)
            .ok_or_else(|| "destination must be bot or automation.".into()),
        Some(_) => Err("destination must be bot or automation.".into()),
    }
}

fn enabled(input: &Value) -> Result<Option<bool>, String> {
    match input.get("enabled") {
        None => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err("enabled must be true or false.".into()),
    }
}

fn scoped(service: &WebhookService, scope: &ToolScope, input: &Value) -> Result<Webhook, String> {
    let id = text(input, "id", 64)?;
    let webhook = service
        .get(&id)?
        .filter(|webhook| scope.visible(webhook))
        .ok_or_else(|| "Webhook not found in this scope.".to_string())?;
    Ok(webhook)
}

fn view_json(service: &WebhookService, webhook: &Webhook) -> Value {
    let base = service.server_status().base_url();
    json!(webhook.view(base.as_deref()))
}

/// Runs one `webhooks.*` action. `now` keeps tests deterministic.
pub fn action(
    service: &WebhookService,
    action: &str,
    input: &Value,
    scope: &ToolScope,
    now: i64,
) -> Result<Value, String> {
    match action {
        "webhooks.list" => {
            let views: Vec<WebhookView> = service
                .list()?
                .iter()
                .filter(|webhook| scope.visible(webhook))
                .map(|webhook| {
                    let base = service.server_status().base_url();
                    webhook.view(base.as_deref())
                })
                .collect();
            Ok(json!({
                "total": views.len(),
                "webhooks": views,
                "receiver": service.server_status(),
            }))
        }
        "webhooks.read" => {
            let webhook = scoped(service, scope, input)?;
            Ok(json!({
                "webhook": view_json(service, &webhook),
                "receiver": service.server_status(),
            }))
        }
        "webhooks.create" => {
            let name = text(input, "name", MAX_NAME)?;
            let destination = destination(input)?
                .ok_or_else(|| "Provide destination (bot or automation).".to_string())?;
            let target = text(input, "target", MAX_TARGET)?;
            if !scope.target_allowed(destination, &target) {
                return Err(match destination {
                    Destination::Bot => "A Bot can only create webhooks that wake itself.".into(),
                    Destination::Automation => {
                        "This event is not used by a webhook-triggered automation in this scope."
                            .into()
                    }
                });
            }
            let webhook_input = WebhookInput {
                id: String::new(),
                name,
                description: optional_text(input, "description", MAX_DESCRIPTION)?
                    .unwrap_or_default(),
                enabled: enabled(input)?.unwrap_or(true),
                destination,
                target,
                template: optional_text(input, "template", MAX_TEMPLATE_BYTES)?.unwrap_or_default(),
            };
            let created = service.create(&webhook_input, now)?;
            Ok(json!({
                "created": true,
                "webhook": view_json(service, &created),
                "guidance": "Copy the secret from Settings → Webhooks to configure the external service.",
            }))
        }
        "webhooks.update" => {
            let existing = scoped(service, scope, input)?;
            let mut changed = false;
            let name = match optional_text(input, "name", MAX_NAME)? {
                Some(name) => {
                    if name.trim().is_empty() {
                        return Err("name cannot be empty.".into());
                    }
                    changed = true;
                    name
                }
                None => existing.name.clone(),
            };
            let description = match optional_text(input, "description", MAX_DESCRIPTION)? {
                Some(value) => {
                    changed = true;
                    value
                }
                None => existing.description.clone(),
            };
            let destination = match destination(input)? {
                Some(value) => {
                    changed = true;
                    value
                }
                None => existing.destination,
            };
            let target = match optional_text(input, "target", MAX_TARGET)? {
                Some(value) if !value.trim().is_empty() => {
                    if value.trim() != existing.target || destination != existing.destination {
                        changed = true;
                    }
                    value.trim().to_owned()
                }
                Some(_) => return Err("target cannot be empty.".into()),
                None => existing.target.clone(),
            };
            let template = match input.get("template") {
                None => existing.template.clone(),
                Some(Value::String(value)) if value.len() <= MAX_TEMPLATE_BYTES => {
                    changed = true;
                    value.clone()
                }
                Some(Value::String(_)) => {
                    return Err(format!(
                        "template is limited to {MAX_TEMPLATE_BYTES} bytes."
                    ))
                }
                Some(_) => return Err("template must be text.".into()),
            };
            let next_enabled = match enabled(input)? {
                Some(value) => {
                    changed = true;
                    value
                }
                None => existing.enabled,
            };
            if !changed {
                return Err("Supply a field to update: name, description, destination, target, template or enabled.".into());
            }
            if !scope.target_allowed(destination, &target) {
                return Err("The webhook target is outside this scope.".into());
            }
            let updated = service.update(
                &WebhookInput {
                    id: existing.id.clone(),
                    name,
                    description,
                    enabled: next_enabled,
                    destination,
                    target,
                    template,
                },
                now,
            )?;
            Ok(json!({"updated": true, "webhook": view_json(service, &updated)}))
        }
        "webhooks.delete" => {
            let webhook = scoped(service, scope, input)?;
            service.delete(&webhook.id)?;
            Ok(json!({"id": webhook.id, "deleted": true}))
        }
        "webhooks.rotate_secret" => {
            let webhook = scoped(service, scope, input)?;
            // The secret is zeroized when dropped; only the UI reveals it.
            let _secret = service.rotate_secret(&webhook.id, now)?;
            Ok(json!({
                "id": webhook.id,
                "rotated": true,
                "secretMasked": "••••••••••••",
                "guidance": "Copy the new secret from Settings → Webhooks and update the external service.",
            }))
        }
        "webhooks.test" => {
            let webhook = scoped(service, scope, input)?;
            let mut result = server::self_test(service, &webhook.id, now)?;
            result["webhook"] = view_json(service, &webhook);
            Ok(result)
        }
        "webhooks.deliveries" => {
            let webhook = scoped(service, scope, input)?;
            let limit = input
                .get("limit")
                .map(|value| {
                    value
                        .as_u64()
                        .filter(|limit| (1..=MAX_DELIVERIES as u64).contains(limit))
                        .map(|limit| limit as usize)
                        .ok_or_else(|| "limit must be from 1 to 50.".to_string())
                })
                .transpose()?
                .unwrap_or(20);
            let deliveries = service.deliveries(&webhook.id, limit)?;
            Ok(json!({"webhookId": webhook.id, "deliveries": deliveries}))
        }
        _ => Err("Unknown webhook action. Run `native-code webhooks docs`.".into()),
    }
}

/// Validates the input shape of `webhooks.*` before any mutation, used by
/// app access so a typo never reaches the service.
pub fn validate(action: &str, input: &Value) -> Result<(), String> {
    let object = input.as_object().ok_or("Input must be an object")?;
    let fields = match action {
        "webhooks.list" => "",
        "webhooks.read" | "webhooks.delete" | "webhooks.rotate_secret" | "webhooks.test" => "id",
        "webhooks.create" => "name description destination target template enabled",
        "webhooks.update" => "id name description destination target template enabled",
        "webhooks.deliveries" => "id limit",
        _ => return Err("Unknown webhook action. Run `native-code webhooks docs`.".into()),
    };
    for (key, value) in object {
        if !fields.split_whitespace().any(|field| field == key) {
            return Err(format!("{action} does not take {key}"));
        }
        match key.as_str() {
            "enabled" if !value.is_boolean() => return Err("enabled must be true or false".into()),
            "limit"
                if value
                    .as_u64()
                    .is_none_or(|limit| !(1..=50).contains(&limit)) =>
            {
                return Err("limit must be from 1 to 50".into())
            }
            "id" | "name" | "description" | "destination" | "target" | "template"
                if !value.is_string() =>
            {
                return Err(format!("{key} must be text"))
            }
            _ => {}
        }
    }
    if matches!(
        action,
        "webhooks.read" | "webhooks.delete" | "webhooks.rotate_secret" | "webhooks.test"
    ) && object
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(|id| id.trim().is_empty() || id.len() > 64)
    {
        return Err("Provide id of the webhook".into());
    }
    if action == "webhooks.create" {
        if object
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
        {
            return Err("name is required".into());
        }
        let destination = object
            .get("destination")
            .and_then(Value::as_str)
            .and_then(Destination::from_id)
            .ok_or("destination must be bot or automation")?;
        let target = object
            .get("target")
            .and_then(Value::as_str)
            .filter(|target| !target.trim().is_empty())
            .ok_or("target is required")?;
        if destination == Destination::Automation && target.trim().is_empty() {
            return Err("target is required".into());
        }
    }
    if action == "webhooks.update" {
        if object
            .get("id")
            .and_then(Value::as_str)
            .is_none_or(|id| id.trim().is_empty() || id.len() > 64)
        {
            return Err("Provide id of the webhook".into());
        }
        if ![
            "name",
            "description",
            "destination",
            "target",
            "template",
            "enabled",
        ]
        .iter()
        .any(|field| object.contains_key(*field))
        {
            return Err(
                "Supply a field to update: name, description, destination, target, template or enabled."
                    .into(),
            );
        }
        if object.contains_key("destination") && !object.contains_key("target") {
            return Err("destination changes need target too".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webhooks::{crypto::hmac_sha256_hex, MemorySecrets, ServerSettings, WebhookServer};
    use std::sync::Arc;

    fn setup() -> (tempfile::TempDir, Arc<WebhookService>, Arc<MemorySecrets>) {
        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(MemorySecrets::new());
        let service = Arc::new(
            WebhookService::open(&dir.path().join("webhooks.db"), secrets.clone()).unwrap(),
        );
        (dir, service, secrets)
    }

    fn scope() -> ToolScope {
        ToolScope {
            bot_ids: vec!["bot-a".into()],
            events: vec!["deploy".into()],
            projects: vec!["/repo".into()],
        }
    }

    #[test]
    fn create_list_read_update_and_scope_never_expose_secrets() {
        let (_dir, service, _) = setup();
        let created = action(
            &service,
            "webhooks.create",
            &json!({
                "name": "Deploy",
                "destination": "bot",
                "target": "bot-a",
                "description": "from CI",
                "template": "{{event}}",
                "enabled": true,
            }),
            &scope(),
            1_000,
        )
        .unwrap();
        let id = created["webhook"]["id"].as_str().unwrap().to_owned();
        let text = created.to_string();
        assert!(!text.contains("whsec_"));
        assert!(!text.contains("secretEntryId"));
        assert!(created["webhook"]["secretMasked"].is_string());
        assert!(!service.reveal_secret(&id).unwrap().is_empty());

        // The same Bot sees it; another Bot or an unrelated event does not.
        let listed = action(&service, "webhooks.list", &json!({}), &scope(), 2_000).unwrap();
        assert_eq!(listed["total"], 1);
        let other = ToolScope::for_bot("bot-b", vec![], vec!["/repo".into()]);
        let listed = action(&service, "webhooks.list", &json!({}), &other, 2_000).unwrap();
        assert_eq!(listed["total"], 0);
        let read = action(&service, "webhooks.read", &json!({"id": id}), &other, 2_000);
        assert!(read.unwrap_err().contains("not found"));
        let denied = action(
            &service,
            "webhooks.create",
            &json!({"name": "Bad", "destination": "bot", "target": "bot-a"}),
            &other,
            2_000,
        )
        .unwrap_err();
        assert!(denied.contains("only create webhooks that wake itself"));

        // Automation targets must be an event of a webhook-triggered automation in scope.
        let automation = action(
            &service,
            "webhooks.create",
            &json!({"name": "Deploy run", "destination": "automation", "target": "deploy"}),
            &scope(),
            2_000,
        )
        .unwrap();
        assert_eq!(automation["webhook"]["target"], "deploy");
        let missing_event = action(
            &service,
            "webhooks.create",
            &json!({"name": "Nope", "destination": "automation", "target": "unknown"}),
            &scope(),
            2_000,
        )
        .unwrap_err();
        assert!(missing_event.contains("not used"));

        let updated = action(
            &service,
            "webhooks.update",
            &json!({"id": id, "name": "Deploy bot", "enabled": false}),
            &scope(),
            3_000,
        )
        .unwrap();
        assert_eq!(updated["webhook"]["name"], "Deploy bot");
        assert_eq!(updated["webhook"]["enabled"], false);
        let unchanged = action(
            &service,
            "webhooks.update",
            &json!({"id": id}),
            &scope(),
            3_000,
        );
        assert!(unchanged.is_err());
    }

    #[test]
    fn rotate_secret_test_deliveries_and_delete_work_for_scoped_callers() {
        let (_dir, service, _) = setup();
        let created = action(
            &service,
            "webhooks.create",
            &json!({"name": "CI", "destination": "automation", "target": "deploy"}),
            &scope(),
            1_000,
        )
        .unwrap();
        let id = created["webhook"]["id"].as_str().unwrap().to_owned();
        let before = service.reveal_secret(&id).unwrap().to_string();
        let rotated = action(
            &service,
            "webhooks.rotate_secret",
            &json!({"id": id}),
            &scope(),
            2_000,
        )
        .unwrap();
        assert_eq!(rotated["rotated"], true);
        assert!(!rotated.to_string().contains("whsec_"));
        let after = service.reveal_secret(&id).unwrap().to_string();
        assert_ne!(before, after);

        // Start the receiver and run the signed self-test through it.
        let (server, events) = WebhookServer::start(
            service.clone(),
            &ServerSettings {
                port: 0,
                bind_lan: false,
            },
        )
        .unwrap();
        let tested = action(
            &service,
            "webhooks.test",
            &json!({"id": id}),
            &scope(),
            3_000,
        )
        .unwrap();
        assert_eq!(tested["ok"], true);
        let event = events.try_recv().unwrap();
        assert_eq!(event.webhook.id, id);
        assert_eq!(event.payload["test"], true);
        service
            .complete_delivery(
                &id,
                &event.delivery_id,
                "failed",
                Some("no automation"),
                4_000,
            )
            .unwrap();
        let deliveries = action(
            &service,
            "webhooks.deliveries",
            &json!({"id": id, "limit": 5}),
            &scope(),
            5_000,
        )
        .unwrap();
        assert_eq!(deliveries["deliveries"].as_array().unwrap().len(), 1);
        assert_eq!(deliveries["deliveries"][0]["status"], "failed");
        let listed = action(&service, "webhooks.list", &json!({}), &scope(), 5_000).unwrap();
        let url = listed["webhooks"][0]["url"].as_str().unwrap().to_owned();
        assert!(url.starts_with("http://127.0.0.1:"));
        assert_eq!(listed["receiver"]["running"], true);
        drop(server);
        assert_eq!(service.server_status().running, false);

        let deleted = action(
            &service,
            "webhooks.delete",
            &json!({"id": id}),
            &scope(),
            6_000,
        )
        .unwrap();
        assert_eq!(deleted["deleted"], true);
        assert!(service.get(&id).unwrap().is_none());
    }

    #[test]
    fn validate_rejects_unknown_fields_bad_destinations_and_empty_updates() {
        assert!(validate("webhooks.list", &json!({})).is_ok());
        assert!(validate("webhooks.list", &json!({"x": 1})).is_err());
        assert!(validate(
            "webhooks.create",
            &json!({"name": "A", "destination": "nope", "target": "x"})
        )
        .is_err());
        assert!(validate(
            "webhooks.create",
            &json!({"name": "A", "destination": "bot"})
        )
        .is_err());
        assert!(validate(
            "webhooks.create",
            &json!({"name": "A", "destination": "bot", "target": "b", "enabled": "yes"})
        )
        .is_err());
        assert!(validate("webhooks.update", &json!({"id": "w1"})).is_err());
        assert!(validate(
            "webhooks.update",
            &json!({"id": "w1", "destination": "automation"})
        )
        .is_err());
        assert!(validate("webhooks.deliveries", &json!({"id": "w1", "limit": 0})).is_err());
        assert!(validate("webhooks.read", &json!({"id": ""})).is_err());
        assert!(validate("webhooks.nope", &json!({})).is_err());
    }

    #[test]
    fn event_names_for_projects_lists_webhook_triggers_in_scope() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("repo");
        std::fs::create_dir_all(&project).unwrap();
        let mut automations = AutomationService::open(&dir.path().join("sessions.sqlite")).unwrap();
        let mut draft = crate::automations::AutomationUpsert::new(
            project.to_string_lossy().into_owned(),
            "codex".into(),
            String::new(),
        );
        draft.name = "Deploy".into();
        draft.prompt = "Check deploy".into();
        draft.triggers = Some(vec![crate::automations::AutomationTrigger::new(
            "webhook", "deploy",
        )]);
        draft.sync_triggers(crate::time::now_ms() as i64);
        automations.upsert(draft).unwrap();
        let events =
            event_names_for_projects(&mut automations, &[project.to_string_lossy().into_owned()])
                .unwrap();
        assert_eq!(events, vec!["deploy".to_string()]);
        let other = event_names_for_projects(&mut automations, &["/elsewhere".into()]).unwrap();
        assert!(other.is_empty());
        // The HMAC helper is part of the public docs surface.
        assert_eq!(hmac_sha256_hex("s", b"b").len(), 64);
    }
}
