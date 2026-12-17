//! Runloop: `https://api.runloop.ai/v1` with bearer keys. Devboxes run
//! commands as executions and read or write file contents as text.
use super::{
    util::{self, json, number, text},
    Adapter, Ctx,
};
use crate::sandbox::{
    http::Body,
    types::{CreateOptions, ExecOutput, Sandbox, SandboxError, SandboxState},
};
use serde_json::json;
use std::time::{Duration, Instant};

pub(super) struct Runloop;

const TIMEOUT: Duration = Duration::from_secs(45);

impl Runloop {
    fn headers(ctx: &Ctx<'_>) -> Vec<(String, String)> {
        vec![
            ("Authorization".into(), format!("Bearer {}", ctx.key())),
            ("Accept".into(), "application/json".into()),
        ]
    }

    fn call(
        &self,
        ctx: &Ctx<'_>,
        method: &str,
        path: &str,
        body: Body<'_>,
        timeout: Duration,
    ) -> Result<Vec<u8>, SandboxError> {
        ctx.http
            .send(
                ctx.provider,
                method,
                &util::join(&ctx.base(), path),
                &Self::headers(ctx),
                body,
                timeout,
            )
            .map_err(|error| error.scrub(ctx.key()))
    }

    fn parse(ctx: &Ctx<'_>, value: &serde_json::Value) -> Sandbox {
        let raw = text(value, &["status"]).unwrap_or_else(|| "unknown".into());
        let id = text(value, &["id"]).unwrap_or_default();
        let created = number(value, &["create_time_ms"]).and_then(|millis| {
            chrono::DateTime::from_timestamp_millis(millis).map(|date| date.to_rfc3339())
        });
        let size = text(value, &["launch_parameters", "resource_size_request"]);
        Sandbox::new(ctx.provider, id.as_str(), SandboxState::parse(&raw), &raw)
            .named(text(value, &["name"]))
            .from_template(
                text(value, &["blueprint_name"])
                    .or_else(|| text(value, &["blueprint_id"]))
                    .as_deref(),
            )
            .dated(created)
            .sized(size)
    }

    fn command_id() -> String {
        // UUIDv7: a 48-bit millisecond timestamp, then random bits with the
        // version and variant set. Runloop asks for this shape for idempotency.
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or(0);
        let mut bytes = [0u8; 16];
        bytes[..6].copy_from_slice(&millis.to_be_bytes()[2..]);
        let random: [u8; 10] = rand::random();
        bytes[6..].copy_from_slice(&random);
        bytes[6] = (bytes[6] & 0x0f) | 0x70;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        uuid::Uuid::from_bytes(bytes).to_string()
    }

    fn execution(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        execution: &str,
    ) -> Result<ExecOutput, SandboxError> {
        let reply = self.call(
            ctx,
            "GET",
            &format!(
                "v1/devboxes/{}/executions/{}",
                util::query(id),
                util::query(execution)
            ),
            Body::Empty,
            TIMEOUT,
        )?;
        let value = json(ctx.provider, &reply, "Runloop")?;
        Ok(ExecOutput {
            exit_code: number(&value, &["exit_status"]).map(|code| code as i32),
            stdout: text(&value, &["stdout"]).unwrap_or_default(),
            stderr: text(&value, &["stderr"]).unwrap_or_default(),
            truncated: util::boolean(&value, &["stdout_truncated"]).unwrap_or(false)
                || util::boolean(&value, &["stderr_truncated"]).unwrap_or(false),
            retryable: false,
        })
    }
}

impl Adapter for Runloop {
    fn validate(&self, ctx: &Ctx<'_>) -> Result<String, SandboxError> {
        let reply = self.call(ctx, "GET", "v1/devboxes", Body::Empty, TIMEOUT)?;
        let value = json(ctx.provider, &reply, "Runloop")?;
        let count = value
            .get("devboxes")
            .and_then(|list| list.as_array())
            .map(Vec::len)
            .unwrap_or(0);
        Ok(match count {
            0 => "Runloop key accepted; no devboxes yet".into(),
            count => format!("Runloop key accepted; {count} devboxes visible"),
        })
    }

    fn list(&self, ctx: &Ctx<'_>) -> Result<Vec<Sandbox>, SandboxError> {
        let reply = self.call(ctx, "GET", "v1/devboxes", Body::Empty, TIMEOUT)?;
        let value = json(ctx.provider, &reply, "Runloop")?;
        let list = value
            .get("devboxes")
            .and_then(|list| list.as_array())
            .ok_or_else(|| ctx.error("Runloop's devbox list is missing"))?;
        Ok(list.iter().map(|item| Self::parse(ctx, item)).collect())
    }

    fn get(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        let reply = self.call(
            ctx,
            "GET",
            &format!("v1/devboxes/{}", util::query(id)),
            Body::Empty,
            TIMEOUT,
        )?;
        Ok(Self::parse(ctx, &json(ctx.provider, &reply, "Runloop")?))
    }

    fn create(&self, ctx: &Ctx<'_>, options: &CreateOptions) -> Result<Sandbox, SandboxError> {
        let mut body = serde_json::Map::new();
        if let Some(template) = ctx.template(options) {
            body.insert("blueprint_name".into(), json!(template));
        }
        if let Some(name) = &options.name {
            body.insert("name".into(), json!(name));
        }
        let reply = self.call(
            ctx,
            "POST",
            "v1/devboxes",
            Body::Json(&serde_json::Value::Object(body)),
            Duration::from_secs(90),
        )?;
        Ok(Self::parse(ctx, &json(ctx.provider, &reply, "Runloop")?))
    }

    fn exec(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        command: &str,
        timeout_seconds: Option<u64>,
    ) -> Result<ExecOutput, SandboxError> {
        let deadline = Instant::now() + ctx.exec_timeout(timeout_seconds);
        let body = json!({
            "command_id": Self::command_id(),
            "command": command,
            "optimistic_timeout": 25
        });
        let reply = self.call(
            ctx,
            "POST",
            &format!("v1/devboxes/{}/execute", util::query(id)),
            Body::Json(&body),
            Duration::from_secs(40),
        )?;
        let value = json(ctx.provider, &reply, "Runloop")?;
        let execution = text(&value, &["execution_id"]).ok_or_else(|| {
            ctx.error("Runloop returned no execution ID")
                .hint("Retry the command; the devbox may be restarting.")
        })?;
        let mut status = text(&value, &["status"]).unwrap_or_default();
        if status == "completed" {
            return Ok(ExecOutput {
                exit_code: number(&value, &["exit_status"]).map(|code| code as i32),
                stdout: text(&value, &["stdout"]).unwrap_or_default(),
                stderr: text(&value, &["stderr"]).unwrap_or_default(),
                truncated: util::boolean(&value, &["stdout_truncated"]).unwrap_or(false)
                    || util::boolean(&value, &["stderr_truncated"]).unwrap_or(false),
                retryable: false,
            });
        }
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(700));
            let polled = self.call(
                ctx,
                "GET",
                &format!(
                    "v1/devboxes/{}/executions/{}",
                    util::query(id),
                    util::query(&execution)
                ),
                Body::Empty,
                TIMEOUT,
            )?;
            let detail = json(ctx.provider, &polled, "Runloop")?;
            status = text(&detail, &["status"]).unwrap_or(status);
            if status == "completed" {
                return self.execution(ctx, id, &execution);
            }
        }
        Err(ctx
            .error(format!("the command is still {status} after the wait"))
            .hint("Raise timeout, or poll the execution with Runloop's executions endpoint."))
    }

    fn read_file(&self, ctx: &Ctx<'_>, id: &str, path: &str) -> Result<Vec<u8>, SandboxError> {
        let body = json!({"file_path": path});
        self.call(
            ctx,
            "POST",
            &format!("v1/devboxes/{}/read_file_contents", util::query(id)),
            Body::Json(&body),
            Duration::from_secs(90),
        )
    }

    fn write_file(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<u64, SandboxError> {
        match std::str::from_utf8(bytes) {
            Ok(contents) => {
                let body = json!({"file_path": path, "contents": contents});
                self.call(
                    ctx,
                    "POST",
                    &format!("v1/devboxes/{}/write_file_contents", util::query(id)),
                    Body::Json(&body),
                    Duration::from_secs(90),
                )?;
            }
            Err(_) => {
                // Binary files go in through the shell, base64-encoded.
                let command = util::write_command(ctx.provider, path, bytes)?;
                let output = self.exec(ctx, id, &command, Some(120))?;
                if !output.succeeded() {
                    return Err(ctx
                        .error(format!("Runloop could not write {path}"))
                        .hint(output.stderr.trim().to_owned()));
                }
            }
        }
        Ok(bytes.len() as u64)
    }

    fn stop(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        let reply = self.call(
            ctx,
            "POST",
            &format!("v1/devboxes/{}/shutdown", util::query(id)),
            Body::Json(&json!({})),
            Duration::from_secs(90),
        )?;
        let value = json(ctx.provider, &reply, "Runloop")?;
        Ok(if value.get("id").is_some() {
            Self::parse(ctx, &value)
        } else {
            Sandbox::new(ctx.provider, id, SandboxState::Stopped, "shutdown")
        })
    }

    fn delete(&self, ctx: &Ctx<'_>, id: &str) -> Result<(), SandboxError> {
        // Runloop ends a devbox by shutting it down; there is no separate delete.
        self.stop(ctx, id).map(|_| ())
    }

    fn url(&self, ctx: &Ctx<'_>, _id: &str, _port: Option<u16>) -> Result<String, SandboxError> {
        Err(super::unsupported(
            ctx.provider,
            "A public URL",
            "Runloop serves ports through its tunnels and gateways; enable one with `POST /v1/devboxes/{id}/enable_tunnel` and read `gateways` on the devbox.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_ids_are_uuid_v7() {
        let id = Runloop::command_id();
        let parsed = uuid::Uuid::parse_str(&id).unwrap();
        assert_eq!(parsed.get_version_num(), 7);
        assert_eq!(id.len(), 36);
        let another = Runloop::command_id();
        assert_ne!(id, another);
    }
}
