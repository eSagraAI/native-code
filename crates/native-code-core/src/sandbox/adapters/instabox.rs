//! Instabox: `https://api.instabox.sh/v1`, `X-API-Key` keys, `/machines` with
//! `exec`, raw file reads and streamed writes.
//!
//! Mutating POST/DELETE calls require a fresh `Idempotency-Key` and answer
//! `202 Accepted` with an `Operation`; changes are asynchronous, so the adapter
//! long-polls `GET /v1/operations/{id}?wait=25s` until `succeeded` or `failed`.
use super::{
    util::{self, json, number, text},
    Adapter, Ctx,
};
use crate::sandbox::{
    http::Body,
    types::{CreateOptions, DesktopAction, ExecOutput, Sandbox, SandboxError, SandboxState},
};
use serde_json::json;
use std::time::{Duration, Instant};

pub(super) struct Instabox;

const TIMEOUT: Duration = Duration::from_secs(45);
const MUTATION_TIMEOUT: Duration = Duration::from_secs(45);
const CREATE_WAIT: Duration = Duration::from_secs(300);
const STOP_WAIT: Duration = Duration::from_secs(180);
const DELETE_WAIT: Duration = Duration::from_secs(180);
const LONG_POLL_TIMEOUT: Duration = Duration::from_secs(35);
const LONG_POLL_MIN_REMAINING: Duration = Duration::from_secs(26);
const LIST_PAGE_LIMIT: usize = 100;
const MAX_LIST_PAGES: usize = 100;

impl Instabox {
    fn headers(ctx: &Ctx<'_>, extra: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut headers = vec![
            ("X-API-Key".into(), ctx.key().to_owned()),
            ("Accept".into(), "application/json".into()),
        ];
        headers.extend(
            extra
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
        );
        headers
    }

    /// A fresh printable-ASCII key for one mutating action. The API keeps it
    /// for 7 days and replays the original response for the same key, so every
    /// new action gets a new one.
    fn idempotency_key() -> String {
        format!("native-code-{:032x}", rand::random::<u128>())
    }

    /// Instabox snapshot ids start with `sn_` (new) or `im_` (older); create
    /// takes them as `snapshotId`, not as `templateId`.
    fn looks_like_snapshot(value: &str) -> bool {
        value.starts_with("sn_") || value.starts_with("im_")
    }

    fn call(
        &self,
        ctx: &Ctx<'_>,
        method: &str,
        path: &str,
        extra: &[(&str, &str)],
        body: Body<'_>,
        timeout: Duration,
    ) -> Result<Vec<u8>, SandboxError> {
        ctx.http
            .send(
                ctx.provider,
                method,
                &util::join(&ctx.base(), path),
                &Self::headers(ctx, extra),
                body,
                timeout,
            )
            .map_err(|error| error.scrub(ctx.key()))
    }

    fn parse(ctx: &Ctx<'_>, value: &serde_json::Value) -> Sandbox {
        let raw = text(value, &["state"]).unwrap_or_else(|| "unknown".into());
        let id = text(value, &["id"]).unwrap_or_default();
        let size = match (
            number(value, &["spec", "vcpus"]),
            number(value, &["spec", "memMiB"]),
        ) {
            (Some(cpus), Some(mem)) => Some(format!("{cpus} vCPU · {} GiB", mem / 1024)),
            _ => None,
        };
        Sandbox::new(ctx.provider, id.as_str(), SandboxState::parse(&raw), &raw)
            .named(text(value, &["name"]))
            .from_template(text(value, &["template", "id"]).as_deref())
            .dated(text(value, &["createdAt"]))
            .sized(size)
    }

    fn link_hint(error: SandboxError) -> SandboxError {
        if error.code.as_deref() != Some("permission_denied") {
            return error;
        }
        error.hint(
            "Only the personal key of the person who created the sandbox can share its desktop; open it from the Instabox dashboard instead.",
        )
    }

    fn is_operation(value: &serde_json::Value) -> bool {
        value.get("machineId").is_some() && value.get("type").is_some()
    }

    /// Polls an operation with the documented long poll until it reaches a
    /// terminal state. A succeeded operation carries `machine` when the key
    /// can read sandboxes; failed operations carry the API error.
    fn wait_operation(
        &self,
        ctx: &Ctx<'_>,
        operation: &serde_json::Value,
        budget: Duration,
    ) -> Result<serde_json::Value, SandboxError> {
        let mut current = operation.clone();
        let id = text(&current, &["id"])
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                ctx.error("Instabox returned an operation without an id")
                    .hint("Check the Instabox dashboard before retrying.")
            })?;
        let deadline = Instant::now() + budget;
        loop {
            match text(&current, &["state"]).as_deref() {
                Some("succeeded") => return Ok(current),
                Some("failed") => {
                    return Err(Self::operation_error(ctx, &current));
                }
                _ => {}
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let state = text(&current, &["state"]).unwrap_or_else(|| "unknown".into());
                let machine = text(&current, &["machineId"]).unwrap_or_default();
                let hint = if machine.is_empty() {
                    "Check the Instabox dashboard before retrying.".to_owned()
                } else {
                    format!(
                        "The sandbox is {machine}. Check sandbox_status before retrying so a new sandbox is not created."
                    )
                };
                return Err(ctx
                    .error(format!(
                        "Instabox operation {id} is still {state} after waiting"
                    ))
                    .hint(hint));
            }
            let (path, timeout) = if remaining >= LONG_POLL_MIN_REMAINING {
                (
                    format!("operations/{}?wait=25s", util::query(&id)),
                    LONG_POLL_TIMEOUT,
                )
            } else {
                (
                    format!("operations/{}", util::query(&id)),
                    remaining.max(Duration::from_secs(5)),
                )
            };
            let reply = self.call(ctx, "GET", &path, &[], Body::Empty, timeout)?;
            current = json(ctx.provider, &reply, "Instabox")?;
        }
    }

    fn operation_error(ctx: &Ctx<'_>, operation: &serde_json::Value) -> SandboxError {
        let error = operation.get("error").unwrap_or(&serde_json::Value::Null);
        let code = text(error, &["code"]);
        let message = text(error, &["message"])
            .or_else(|| code.clone())
            .unwrap_or_else(|| "Instabox operation failed".into());
        let mut failure = SandboxError::new(ctx.provider, message).code(code);
        if let Some(hint) = text(error, &["hint"]) {
            failure = failure.hint(hint);
        } else if util::boolean(error, &["retryable"]).unwrap_or(false) {
            failure = failure.hint("The operation is retryable; wait a moment and try again.");
        }
        if let Some(id) = text(operation, &["id"]) {
            failure.message = format!("{} (operation {id})", failure.message);
        }
        failure
    }

    fn machine_from_operation(
        &self,
        ctx: &Ctx<'_>,
        operation: &serde_json::Value,
        fallback_id: Option<&str>,
    ) -> Result<Sandbox, SandboxError> {
        if let Some(machine) = operation
            .get("machine")
            .filter(|machine| machine.is_object())
        {
            let parsed = Self::parse(ctx, machine);
            if !parsed.id.is_empty() {
                return Ok(parsed);
            }
        }
        let id = text(operation, &["machineId"])
            .or_else(|| fallback_id.map(str::to_owned))
            .unwrap_or_default();
        if id.is_empty() {
            return Err(ctx
                .error("Instabox's operation named no sandbox")
                .hint("Refresh the sandbox list; the sandbox may have been deleted."));
        }
        self.get(ctx, &id)
    }

    /// Creatable template ids advertised by `GET /v1/templates`, deduplicated
    /// in server order. Hidden and non-creatable versions are skipped.
    fn creatable_templates(&self, ctx: &Ctx<'_>) -> Result<Vec<String>, SandboxError> {
        let reply = self.call(ctx, "GET", "templates", &[], Body::Empty, TIMEOUT)?;
        let value = json(ctx.provider, &reply, "Instabox")?;
        let templates = value
            .get("templates")
            .and_then(|templates| templates.as_array())
            .ok_or_else(|| ctx.error("Instabox's template list is missing"))?;
        let mut ids: Vec<String> = Vec::new();
        for template in templates {
            let hidden = util::boolean(template, &["hidden"]).unwrap_or(false);
            let creatable = util::boolean(template, &["creatable"]).unwrap_or(!hidden);
            if hidden || !creatable {
                continue;
            }
            if let Some(id) = text(template, &["id"]).filter(|id| !id.is_empty()) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        Ok(ids)
    }

    /// Turns an Instabox template refusal into an actionable error listing the
    /// templates this connection can create from, without hardcoding any.
    fn template_hint(&self, ctx: &Ctx<'_>, mut error: SandboxError) -> SandboxError {
        let code = error.code.as_deref().unwrap_or("");
        let lower = error.message.to_ascii_lowercase();
        let template_error = code.starts_with("template")
            || code == "kernel_unavailable"
            || lower.contains("template");
        let snapshot_error = lower.contains("snapshot");
        if !template_error && !snapshot_error {
            return error;
        }
        if snapshot_error && !template_error {
            return error.hint(
                "Check the snapshot id in Settings -> Sandbox Providers (GET /v1/snapshots) or pass a template id from GET /v1/templates.",
            );
        }
        match self.creatable_templates(ctx) {
            Ok(templates) if !templates.is_empty() => {
                error = error.hint(format!(
                    "Creatable templates on this server: {}. Change Default template in Settings -> Sandbox Providers, or pass template.",
                    templates.join(", ")
                ));
            }
            _ => {
                error = error.hint(
                    "List the templates this connection can create from with GET /v1/templates and set Default template in Settings -> Sandbox Providers.",
                );
            }
        }
        error
    }
}

impl Adapter for Instabox {
    fn validate(&self, ctx: &Ctx<'_>) -> Result<String, SandboxError> {
        let reply = self.call(ctx, "GET", "machines?limit=1", &[], Body::Empty, TIMEOUT)?;
        let value = json(ctx.provider, &reply, "Instabox")?;
        let count = value
            .get("machines")
            .and_then(|list| list.as_array())
            .map(Vec::len)
            .unwrap_or(0);
        let configured = ctx.config.template.trim();
        if !configured.is_empty() && !Self::looks_like_snapshot(configured) {
            if let Ok(templates) = self.creatable_templates(ctx) {
                if !templates.is_empty() {
                    let base = configured.split('@').next().unwrap_or(configured);
                    if !templates.iter().any(|id| id == base || id == configured) {
                        return Err(ctx
                            .error(format!(
                                "Instabox template {configured:?} is not available for this connection"
                            ))
                            .hint(format!(
                                "Creatable templates on this server: {}. Change Default template in Settings -> Sandbox Providers, or leave it empty for Instabox's default.",
                                templates.join(", ")
                            )));
                    }
                }
            }
        }
        Ok(if count == 0 {
            "Instabox key accepted; no sandboxes yet".into()
        } else {
            "Instabox key accepted; sandboxes visible".to_owned()
        })
    }

    fn list(&self, ctx: &Ctx<'_>) -> Result<Vec<Sandbox>, SandboxError> {
        let mut sandboxes = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_LIST_PAGES {
            let path = match &cursor {
                Some(cursor) => format!(
                    "machines?limit={LIST_PAGE_LIMIT}&cursor={}",
                    util::query(cursor)
                ),
                None => format!("machines?limit={LIST_PAGE_LIMIT}"),
            };
            let reply = self.call(ctx, "GET", &path, &[], Body::Empty, TIMEOUT)?;
            let value = json(ctx.provider, &reply, "Instabox")?;
            let list = value
                .get("machines")
                .and_then(|list| list.as_array())
                .ok_or_else(|| ctx.error("Instabox's sandbox list is missing"))?;
            sandboxes.extend(list.iter().map(|item| Self::parse(ctx, item)));
            cursor = text(&value, &["nextCursor"]).filter(|cursor| !cursor.is_empty());
            if cursor.is_none() {
                return Ok(sandboxes);
            }
        }
        Err(ctx
            .error("Instabox's sandbox list has too many pages")
            .hint("Refresh the list; narrow it down at the Instabox dashboard."))
    }

    fn get(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        let reply = self.call(
            ctx,
            "GET",
            &format!("machines/{}", util::query(id)),
            &[],
            Body::Empty,
            TIMEOUT,
        )?;
        let value = json(ctx.provider, &reply, "Instabox")?;
        let sandbox = Self::parse(ctx, &value);
        if sandbox.id.is_empty() {
            return Err(ctx
                .error(format!("Instabox returned no sandbox for {id}"))
                .hint("Refresh the sandbox list; the sandbox may have been deleted."));
        }
        Ok(sandbox)
    }

    fn create(&self, ctx: &Ctx<'_>, options: &CreateOptions) -> Result<Sandbox, SandboxError> {
        let mut body = serde_json::Map::new();
        if let Some(template) = ctx.template(options) {
            let field = if Self::looks_like_snapshot(&template) {
                "snapshotId"
            } else {
                "templateId"
            };
            body.insert(field.into(), json!(template));
        }
        if let Some(name) = &options.name {
            body.insert("name".into(), json!(name));
        }
        let key = Self::idempotency_key();
        let reply = self
            .call(
                ctx,
                "POST",
                "machines",
                &[("Idempotency-Key", key.as_str())],
                Body::Json(&serde_json::Value::Object(body)),
                MUTATION_TIMEOUT,
            )
            .map_err(|error| self.template_hint(ctx, error))?;
        let value = json(ctx.provider, &reply, "Instabox")?;
        if Self::is_operation(&value) {
            let done = self.wait_operation(ctx, &value, CREATE_WAIT)?;
            return self.machine_from_operation(ctx, &done, None);
        }
        let sandbox = Self::parse(ctx, &value);
        if sandbox.id.is_empty() {
            return Err(ctx
                .error("Instabox returned no sandbox for the create")
                .hint("Refresh the sandbox list; the sandbox may have been created."));
        }
        Ok(sandbox)
    }

    fn exec(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        command: &str,
        timeout_seconds: Option<u64>,
    ) -> Result<ExecOutput, SandboxError> {
        let mut body = serde_json::Map::new();
        body.insert("cmd".into(), json!(command));
        if let Some(timeout) = timeout_seconds {
            body.insert("timeoutSeconds".into(), json!(timeout.clamp(1, 600)));
        }
        let body = serde_json::Value::Object(body);
        let reply = self.call(
            ctx,
            "POST",
            &format!("machines/{}/exec", util::query(id)),
            &[],
            Body::Json(&body),
            ctx.exec_timeout(timeout_seconds),
        )?;
        let value = json(ctx.provider, &reply, "Instabox")?;
        Ok(ExecOutput {
            exit_code: number(&value, &["exitCode"]).map(|code| code as i32),
            stdout: text(&value, &["stdout"]).unwrap_or_default(),
            stderr: text(&value, &["stderr"]).unwrap_or_default(),
            truncated: util::boolean(&value, &["truncated"]).unwrap_or(false)
                || util::boolean(&value, &["timedOut"]).unwrap_or(false),
            retryable: false,
        })
    }

    fn read_file(&self, ctx: &Ctx<'_>, id: &str, path: &str) -> Result<Vec<u8>, SandboxError> {
        self.call(
            ctx,
            "GET",
            &format!(
                "machines/{}/files/content?path={}",
                util::query(id),
                util::query(path)
            ),
            &[],
            Body::Empty,
            TIMEOUT,
        )
    }

    fn write_file(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<u64, SandboxError> {
        let reply = self.call(
            ctx,
            "PUT",
            &format!(
                "machines/{}/files?path={}&parents=true",
                util::query(id),
                util::query(path)
            ),
            &[("Content-Type", "application/octet-stream")],
            Body::Bytes(bytes),
            Duration::from_secs(120),
        )?;
        let written = serde_json::from_slice::<serde_json::Value>(&reply)
            .ok()
            .and_then(|value| number(&value, &["size"]))
            .filter(|size| *size >= 0)
            .map(|size| size as u64)
            .unwrap_or(bytes.len() as u64);
        Ok(written)
    }

    fn stop(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        let key = Self::idempotency_key();
        let reply = self.call(
            ctx,
            "POST",
            &format!("machines/{}/stop", util::query(id)),
            &[("Idempotency-Key", key.as_str())],
            Body::Json(&json!({})),
            MUTATION_TIMEOUT,
        )?;
        if reply.is_empty() {
            return self.get(ctx, id);
        }
        let value = json(ctx.provider, &reply, "Instabox")?;
        if Self::is_operation(&value) {
            let done = self.wait_operation(ctx, &value, STOP_WAIT)?;
            self.machine_from_operation(ctx, &done, Some(id))
        } else {
            Ok(Self::parse(ctx, &value))
        }
    }

    fn delete(&self, ctx: &Ctx<'_>, id: &str) -> Result<(), SandboxError> {
        let key = Self::idempotency_key();
        let reply = self.call(
            ctx,
            "DELETE",
            &format!("machines/{}?now=true", util::query(id)),
            &[("Idempotency-Key", key.as_str()), ("X-Confirm-Delete", id)],
            Body::Empty,
            MUTATION_TIMEOUT,
        )?;
        if reply.is_empty() {
            return Ok(());
        }
        let value = json(ctx.provider, &reply, "Instabox")?;
        if Self::is_operation(&value) {
            self.wait_operation(ctx, &value, DELETE_WAIT)?;
        }
        Ok(())
    }

    fn url(&self, ctx: &Ctx<'_>, id: &str, port: Option<u16>) -> Result<String, SandboxError> {
        let reply = self.call(
            ctx,
            "GET",
            &format!("machines/{}/ports", util::query(id)),
            &[],
            Body::Empty,
            TIMEOUT,
        )?;
        let value = json(ctx.provider, &reply, "Instabox")?;
        let ports = value
            .get("ports")
            .and_then(|ports| ports.as_array())
            .cloned()
            .unwrap_or_default();
        let chosen = match port {
            Some(port) => ports
                .iter()
                .find(|entry| number(entry, &["port"]) == Some(i64::from(port)))
                .cloned(),
            None => ports.first().cloned(),
        };
        chosen
            .and_then(|entry| {
                text(&entry, &["url"])
                    .filter(|url| !url.trim().is_empty())
                    .or_else(|| {
                        text(&entry, &["tokenUrl"]).filter(|url| !url.trim().is_empty())
                    })
            })
            .ok_or_else(|| {
                ctx.error(match port {
                    Some(port) => format!("Instabox has no public port {port}"),
                    None => "Instabox has no public port published".into(),
                })
                .hint(format!(
                    "Publish one with `POST /v1/machines/{id}/ports`; the sandbox can also print its own preview URL."
                ))
            })
    }

    /// `POST /machines/{id}/desktop` and its `/stream` links. Clicking and
    /// typing are not part of this API: they go through the computer-use MCP
    /// inside the machine.
    fn desktop(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        action: DesktopAction,
    ) -> Result<serde_json::Value, SandboxError> {
        let desktop = format!("machines/{}/desktop", util::query(id));
        let stream = format!("{desktop}/stream");
        let body = match action {
            DesktopAction::Status => json!({"action": "status"}),
            DesktopAction::Install => json!({"action": "install"}),
            DesktopAction::Start { width, height } => {
                let mut body = json!({"action": "start"});
                if let Some(width) = width {
                    body["width"] = json!(width.clamp(800, 2560));
                }
                if let Some(height) = height {
                    body["height"] = json!(height.clamp(600, 1600));
                }
                body
            }
            DesktopAction::Link {
                control,
                ttl_seconds,
            } => {
                let body = json!({
                    "viewOnly": !control,
                    "ttlSeconds": ttl_seconds.clamp(60, 86_400),
                });
                let reply = self
                    .call(ctx, "POST", &stream, &[], Body::Json(&body), TIMEOUT)
                    .map_err(Self::link_hint)?;
                let value = json(ctx.provider, &reply, "Instabox")?;
                let url = text(&value, &["url"])
                    .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
                    .ok_or_else(|| ctx.error("Instabox returned no desktop link"))?;
                return Ok(json!({
                    "url": url,
                    "expiresAt": text(&value, &["expiresAt"]),
                    "viewOnly": !control,
                }));
            }
            DesktopAction::Revoke => {
                self.call(ctx, "DELETE", &stream, &[], Body::Empty, TIMEOUT)
                    .map_err(Self::link_hint)?;
                return Ok(json!({"revoked": true}));
            }
        };
        let timeout = match action {
            // It answers once the desktop's screen server is up.
            DesktopAction::Start { .. } => Duration::from_secs(120),
            _ => TIMEOUT,
        };
        let reply = self.call(ctx, "POST", &desktop, &[], Body::Json(&body), timeout)?;
        let value = json(ctx.provider, &reply, "Instabox")?;
        let mut state = serde_json::Map::new();
        for key in [
            "kind",
            "installed",
            "installing",
            "running",
            "failed",
            "controller",
            "hint",
            "log",
        ] {
            if let Some(found) = value.get(key).filter(|found| !found.is_null()) {
                state.insert(key.into(), found.clone());
            }
        }
        Ok(serde_json::Value::Object(state))
    }
}
