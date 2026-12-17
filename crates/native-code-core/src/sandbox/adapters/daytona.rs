//! Daytona: the control API at `https://app.daytona.io/api` (bearer keys) and
//! each sandbox's toolbox proxy for commands and files.
use super::{
    util::{self, json, number, text},
    Adapter, Ctx,
};
use crate::sandbox::{
    http::Body,
    types::{CreateOptions, ExecOutput, Sandbox, SandboxError, SandboxState},
};
use serde_json::json;

pub(super) struct Daytona;

const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

impl Daytona {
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
        timeout: std::time::Duration,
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
        let raw = text(value, &["state"]).unwrap_or_else(|| "unknown".into());
        let id = text(value, &["id"]).unwrap_or_default();
        let size = match (number(value, &["cpu"]), number(value, &["memory"])) {
            (Some(cpus), Some(memory)) => Some(format!("{cpus} vCPU · {memory} GiB")),
            _ => None,
        };
        Sandbox::new(ctx.provider, id.as_str(), SandboxState::parse(&raw), &raw)
            .named(text(value, &["name"]))
            .from_template(text(value, &["snapshot"]).as_deref())
            .dated(text(value, &["createdAt"]))
            .sized(size)
    }

    /// The per-sandbox toolbox proxy, which carries commands and files.
    fn toolbox(&self, ctx: &Ctx<'_>, id: &str) -> Result<String, SandboxError> {
        let reply = self.call(
            ctx,
            "GET",
            &format!("sandbox/{}", util::query(id)),
            Body::Empty,
            TIMEOUT,
        )?;
        let value = json(ctx.provider, &reply, "Daytona")?;
        text(&value, &["toolboxProxyUrl"]).ok_or_else(|| {
            ctx.error("Daytona returned no toolbox URL for this sandbox")
                .hint("The sandbox may still be starting; retry in a moment.")
        })
    }

    fn toolbox_call(
        &self,
        ctx: &Ctx<'_>,
        method: &str,
        url: &str,
        body: Body<'_>,
        timeout: std::time::Duration,
        content_type: Option<&str>,
    ) -> Result<Vec<u8>, SandboxError> {
        let mut headers = Self::headers(ctx);
        if let Some(content_type) = content_type {
            headers.push(("Content-Type".into(), content_type.into()));
        }
        ctx.http
            .send(ctx.provider, method, url, &headers, body, timeout)
            .map_err(|error| error.scrub(ctx.key()))
    }
}

impl Adapter for Daytona {
    fn validate(&self, ctx: &Ctx<'_>) -> Result<String, SandboxError> {
        let reply = self.call(ctx, "GET", "sandbox?limit=1", Body::Empty, TIMEOUT)?;
        let value = json(ctx.provider, &reply, "Daytona")?;
        let count = value
            .get("items")
            .and_then(|items| items.as_array())
            .map(Vec::len)
            .unwrap_or(0);
        Ok(match count {
            0 => "Daytona key accepted; no sandboxes yet".into(),
            _ => "Daytona key accepted; sandboxes visible".to_owned(),
        })
    }

    fn list(&self, ctx: &Ctx<'_>) -> Result<Vec<Sandbox>, SandboxError> {
        let mut path = String::from("sandbox?limit=50");
        let mut sandboxes = Vec::new();
        let mut seen = 0;
        while seen < 10 {
            let reply = self.call(ctx, "GET", &path, Body::Empty, TIMEOUT)?;
            let value = json(ctx.provider, &reply, "Daytona")?;
            let items = value
                .get("items")
                .and_then(|items| items.as_array())
                .ok_or_else(|| ctx.error("Daytona's sandbox list is missing"))?;
            sandboxes.extend(items.iter().map(|item| Self::parse(ctx, item)));
            match text(&value, &["nextCursor"]) {
                Some(cursor) if !cursor.is_empty() => {
                    path = format!("sandbox?limit=50&cursor={}", util::query(&cursor));
                    seen += 1;
                }
                _ => break,
            }
        }
        Ok(sandboxes)
    }

    fn get(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        let reply = self.call(
            ctx,
            "GET",
            &format!("sandbox/{}", util::query(id)),
            Body::Empty,
            TIMEOUT,
        )?;
        Ok(Self::parse(ctx, &json(ctx.provider, &reply, "Daytona")?))
    }

    fn create(&self, ctx: &Ctx<'_>, options: &CreateOptions) -> Result<Sandbox, SandboxError> {
        let mut body = serde_json::Map::new();
        if let Some(template) = ctx.template(options) {
            body.insert("snapshot".into(), json!(template));
        }
        if let Some(name) = &options.name {
            body.insert("name".into(), json!(name));
        }
        if let Some(region) = ctx.region(options) {
            body.insert("target".into(), json!(region));
        }
        if let Some(seconds) = options.timeout_seconds {
            body.insert("autoStopInterval".into(), json!((seconds / 60).max(1)));
        }
        let reply = self.call(
            ctx,
            "POST",
            "sandbox",
            Body::Json(&serde_json::Value::Object(body)),
            std::time::Duration::from_secs(120),
        )?;
        Ok(Self::parse(ctx, &json(ctx.provider, &reply, "Daytona")?))
    }

    fn exec(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        command: &str,
        timeout_seconds: Option<u64>,
    ) -> Result<ExecOutput, SandboxError> {
        let toolbox = self.toolbox(ctx, id)?;
        let seconds = timeout_seconds.unwrap_or(120).clamp(1, 600);
        let body = json!({"command": command, "timeout": seconds});
        let reply = self.toolbox_call(
            ctx,
            "POST",
            &util::join(&toolbox, "process/execute"),
            Body::Json(&body),
            ctx.exec_timeout(Some(seconds)),
            None,
        )?;
        let value = json(ctx.provider, &reply, "Daytona")?;
        Ok(ExecOutput {
            exit_code: number(&value, &["exitCode"]).map(|code| code as i32),
            stdout: text(&value, &["result"]).unwrap_or_default(),
            stderr: String::new(),
            truncated: false,
            retryable: false,
        })
    }

    fn read_file(&self, ctx: &Ctx<'_>, id: &str, path: &str) -> Result<Vec<u8>, SandboxError> {
        let toolbox = self.toolbox(ctx, id)?;
        let url = format!("{}/files/download?path={}", toolbox, util::query(path));
        self.toolbox_call(
            ctx,
            "GET",
            &url,
            Body::Empty,
            std::time::Duration::from_secs(120),
            None,
        )
    }

    fn write_file(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<u64, SandboxError> {
        let toolbox = self.toolbox(ctx, id)?;
        let url = format!("{}/files/upload-v2?path={}", toolbox, util::query(path));
        self.toolbox_call(
            ctx,
            "POST",
            &url,
            Body::Bytes(bytes),
            std::time::Duration::from_secs(120),
            Some("application/octet-stream"),
        )?;
        Ok(bytes.len() as u64)
    }

    fn stop(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        let reply = self.call(
            ctx,
            "POST",
            &format!("sandbox/{}/stop", util::query(id)),
            Body::Json(&json!({})),
            std::time::Duration::from_secs(90),
        )?;
        Ok(Self::parse(ctx, &json(ctx.provider, &reply, "Daytona")?))
    }

    fn delete(&self, ctx: &Ctx<'_>, id: &str) -> Result<(), SandboxError> {
        self.call(
            ctx,
            "DELETE",
            &format!("sandbox/{}", util::query(id)),
            Body::Empty,
            std::time::Duration::from_secs(60),
        )?;
        Ok(())
    }

    fn url(&self, ctx: &Ctx<'_>, id: &str, port: Option<u16>) -> Result<String, SandboxError> {
        let port = port.ok_or_else(|| {
            ctx.error("Daytona preview URLs are per port")
                .hint("Pass the port your service listens on, for example 3000.")
        })?;
        let reply = self.call(
            ctx,
            "GET",
            &format!("sandbox/{}/ports/{port}/preview-url", util::query(id)),
            Body::Empty,
            TIMEOUT,
        )?;
        let value = json(ctx.provider, &reply, "Daytona")?;
        text(&value, &["url"]).ok_or_else(|| ctx.error("Daytona returned no preview URL"))
    }
}
