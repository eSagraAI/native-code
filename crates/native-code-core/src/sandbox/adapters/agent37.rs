//! Agent37: the control plane at `https://api.agent37.com/v1` (bearer keys) and
//! the Sandbox API at `https://sandbox.agent37.app` (`X-Agent37-Key`), which
//! runs commands; files live on each instance's own URL.
use super::{
    util::{self, json, number, text},
    Adapter, Ctx,
};
use crate::sandbox::{
    http::Body,
    types::{CreateOptions, ExecOutput, Sandbox, SandboxError, SandboxState},
};
use serde_json::json;

pub(super) struct Agent37;

const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);
impl Agent37 {
    fn control_headers(ctx: &Ctx<'_>) -> Vec<(String, String)> {
        vec![
            ("Authorization".into(), format!("Bearer {}", ctx.key())),
            ("Accept".into(), "application/json".into()),
        ]
    }

    fn sandbox_headers(ctx: &Ctx<'_>) -> Vec<(String, String)> {
        vec![
            ("X-Agent37-Key".into(), ctx.key().to_owned()),
            ("Accept".into(), "application/json".into()),
        ]
    }

    fn control(
        &self,
        ctx: &Ctx<'_>,
        method: &str,
        path: &str,
        body: Body<'_>,
        timeout: std::time::Duration,
    ) -> Result<Vec<u8>, SandboxError> {
        ctx.http
            .send(
                ctx.provider,
                method,
                &util::join(&ctx.base(), path),
                &Self::control_headers(ctx),
                body,
                timeout,
            )
            .map_err(|error| error.scrub(ctx.key()))
    }

    fn instance_url(id: &str) -> String {
        format!("https://{id}.agent37.app")
    }

    /// The Sandbox API root for commands. A configured sandbox host (a proxy,
    /// or a test server) replaces it.
    fn sandbox_api(ctx: &Ctx<'_>) -> String {
        ctx.config.data_endpoint(ctx.provider)
    }

    /// Files live on each instance's own URL unless a sandbox host is set, in
    /// which case that host serves them too.
    fn files_url(ctx: &Ctx<'_>, id: &str) -> String {
        if ctx.config.data_url.trim().is_empty() {
            format!("{}/v1/files/content", Self::instance_url(id))
        } else {
            format!(
                "{}/instances/{}/files/content",
                Self::sandbox_api(ctx),
                util::query(id)
            )
        }
    }

    fn parse(ctx: &Ctx<'_>, value: &serde_json::Value) -> Sandbox {
        let raw = text(value, &["status"]).unwrap_or_else(|| "unknown".into());
        let id = text(value, &["id"]).unwrap_or_default();
        let created = number(value, &["created_at"])
            .or_else(|| number(value, &["createdAt"]))
            .and_then(|seconds| {
                chrono::DateTime::from_timestamp(seconds, 0).map(|date| date.to_rfc3339())
            });
        Sandbox::new(ctx.provider, id.as_str(), SandboxState::parse(&raw), &raw)
            .named(text(value, &["name"]))
            .from_template(text(value, &["template"]).as_deref())
            .dated(created)
            .linked((!id.is_empty()).then(|| Self::instance_url(&id)))
    }

    fn parse_page(ctx: &Ctx<'_>, value: &serde_json::Value) -> Vec<Sandbox> {
        value
            .get("data")
            .and_then(|data| data.as_array())
            .map(|items| items.iter().map(|item| Self::parse(ctx, item)).collect())
            .unwrap_or_default()
    }
}

impl Adapter for Agent37 {
    fn validate(&self, ctx: &Ctx<'_>) -> Result<String, SandboxError> {
        let reply = self.control(ctx, "GET", "instances", Body::Empty, TIMEOUT)?;
        let value = json(ctx.provider, &reply, "Agent37")?;
        let count = value
            .get("data")
            .and_then(|data| data.as_array())
            .map(Vec::len)
            .unwrap_or(0);
        Ok(match count {
            0 => "Agent37 key accepted; no instances yet".into(),
            count => format!("Agent37 key accepted; {count} instances visible"),
        })
    }

    fn list(&self, ctx: &Ctx<'_>) -> Result<Vec<Sandbox>, SandboxError> {
        let reply = self.control(ctx, "GET", "instances", Body::Empty, TIMEOUT)?;
        Ok(Self::parse_page(
            ctx,
            &json(ctx.provider, &reply, "Agent37")?,
        ))
    }

    fn get(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        let reply = self.control(
            ctx,
            "GET",
            &format!("instances/{}", util::query(id)),
            Body::Empty,
            TIMEOUT,
        )?;
        Ok(Self::parse(ctx, &json(ctx.provider, &reply, "Agent37")?))
    }

    fn create(&self, ctx: &Ctx<'_>, options: &CreateOptions) -> Result<Sandbox, SandboxError> {
        let mut body = serde_json::Map::new();
        if let Some(template) = ctx.template(options) {
            body.insert("template".into(), json!(template));
        }
        if let Some(name) = &options.name {
            body.insert("name".into(), json!(name));
        }
        let reply = self.control(
            ctx,
            "POST",
            "instances",
            Body::Json(&serde_json::Value::Object(body)),
            std::time::Duration::from_secs(150),
        )?;
        let value = json(ctx.provider, &reply, "Agent37")?;
        let instance = value.get("instance").unwrap_or(&value);
        Ok(Self::parse(ctx, instance))
    }

    fn exec(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        command: &str,
        timeout_seconds: Option<u64>,
    ) -> Result<ExecOutput, SandboxError> {
        let url = format!(
            "{}/instances/{}/exec",
            Self::sandbox_api(ctx),
            util::query(id)
        );
        let body = json!({"command": command});
        let reply = ctx
            .http
            .send(
                ctx.provider,
                "POST",
                &url,
                &Self::sandbox_headers(ctx),
                Body::Json(&body),
                ctx.exec_timeout(timeout_seconds),
            )
            .map_err(|error| error.scrub(ctx.key()))?;
        let value = json(ctx.provider, &reply, "Agent37")?;
        Ok(ExecOutput {
            exit_code: number(&value, &["exit_code"]).map(|code| code as i32),
            stdout: text(&value, &["stdout"]).unwrap_or_default(),
            stderr: text(&value, &["stderr"]).unwrap_or_default(),
            truncated: util::boolean(&value, &["truncated"]).unwrap_or(false),
            retryable: false,
        })
    }

    fn read_file(&self, ctx: &Ctx<'_>, id: &str, path: &str) -> Result<Vec<u8>, SandboxError> {
        let url = format!("{}?path={}", Self::files_url(ctx, id), util::query(path));
        ctx.http
            .download(
                ctx.provider,
                &url,
                &Self::sandbox_headers(ctx),
                "GET",
                8 * 1024 * 1024,
                TIMEOUT,
            )
            .map(|(bytes, _)| bytes)
            .map_err(|error| error.scrub(ctx.key()))
    }

    fn write_file(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<u64, SandboxError> {
        let url = format!("{}?path={}", Self::files_url(ctx, id), util::query(path));
        let mut headers = Self::sandbox_headers(ctx);
        headers.push(("Content-Type".into(), "application/octet-stream".into()));
        ctx.http
            .send(
                ctx.provider,
                "PUT",
                &url,
                &headers,
                Body::Bytes(bytes),
                std::time::Duration::from_secs(120),
            )
            .map_err(|error| error.scrub(ctx.key()))?;
        Ok(bytes.len() as u64)
    }

    fn stop(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        self.control(
            ctx,
            "POST",
            &format!("instances/{}/stop", util::query(id)),
            Body::Json(&json!({})),
            std::time::Duration::from_secs(90),
        )?;
        self.get(ctx, id)
    }

    fn delete(&self, ctx: &Ctx<'_>, id: &str) -> Result<(), SandboxError> {
        self.control(
            ctx,
            "DELETE",
            &format!("instances/{}", util::query(id)),
            Body::Empty,
            std::time::Duration::from_secs(60),
        )?;
        Ok(())
    }

    fn url(&self, _ctx: &Ctx<'_>, id: &str, port: Option<u16>) -> Result<String, SandboxError> {
        Ok(match port {
            Some(port) => format!("https://{id}-{port}.agent37.app"),
            None => Self::instance_url(id),
        })
    }
}
