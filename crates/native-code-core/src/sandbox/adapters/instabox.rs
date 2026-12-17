//! Instabox: `https://api.instabox.sh/v1`, `X-API-Key` keys, `/machines` with
//! `exec`, raw file reads and streamed writes.
use super::{
    util::{self, json, number, text},
    Adapter, Ctx,
};
use crate::sandbox::{
    http::Body,
    types::{CreateOptions, ExecOutput, Sandbox, SandboxError, SandboxState},
};
use serde_json::json;

pub(super) struct Instabox;

const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

impl Instabox {
    fn headers(ctx: &Ctx<'_>, content_type: Option<&str>) -> Vec<(String, String)> {
        let mut headers = vec![
            ("X-API-Key".into(), ctx.key().to_owned()),
            ("Accept".into(), "application/json".into()),
        ];
        if let Some(content_type) = content_type {
            headers.push(("Content-Type".into(), content_type.into()));
        }
        headers
    }

    fn call(
        &self,
        ctx: &Ctx<'_>,
        method: &str,
        path: &str,
        content_type: Option<&str>,
        body: Body<'_>,
        timeout: std::time::Duration,
    ) -> Result<Vec<u8>, SandboxError> {
        ctx.http
            .send(
                ctx.provider,
                method,
                &util::join(&ctx.base(), path),
                &Self::headers(ctx, content_type),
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
}

impl Adapter for Instabox {
    fn validate(&self, ctx: &Ctx<'_>) -> Result<String, SandboxError> {
        let reply = self.call(ctx, "GET", "machines?limit=1", None, Body::Empty, TIMEOUT)?;
        let value = json(ctx.provider, &reply, "Instabox")?;
        let count = value
            .get("machines")
            .and_then(|list| list.as_array())
            .map(Vec::len)
            .unwrap_or(0);
        Ok(if count == 0 {
            "Instabox key accepted; no sandboxes yet".into()
        } else {
            "Instabox key accepted; sandboxes visible".to_owned()
        })
    }

    fn list(&self, ctx: &Ctx<'_>) -> Result<Vec<Sandbox>, SandboxError> {
        let reply = self.call(ctx, "GET", "machines", None, Body::Empty, TIMEOUT)?;
        let value = json(ctx.provider, &reply, "Instabox")?;
        let list = value
            .get("machines")
            .and_then(|list| list.as_array())
            .ok_or_else(|| ctx.error("Instabox's sandbox list is missing"))?;
        Ok(list.iter().map(|item| Self::parse(ctx, item)).collect())
    }

    fn get(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        let reply = self.call(
            ctx,
            "GET",
            &format!("machines/{}", util::query(id)),
            None,
            Body::Empty,
            TIMEOUT,
        )?;
        Ok(Self::parse(ctx, &json(ctx.provider, &reply, "Instabox")?))
    }

    fn create(&self, ctx: &Ctx<'_>, options: &CreateOptions) -> Result<Sandbox, SandboxError> {
        let mut body = serde_json::Map::new();
        if let Some(template) = ctx.template(options) {
            body.insert("templateId".into(), json!(template));
        }
        if let Some(name) = &options.name {
            body.insert("name".into(), json!(name));
        }
        let reply = self.call(
            ctx,
            "POST",
            "machines",
            None,
            Body::Json(&serde_json::Value::Object(body)),
            std::time::Duration::from_secs(120),
        )?;
        Ok(Self::parse(ctx, &json(ctx.provider, &reply, "Instabox")?))
    }

    fn exec(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        command: &str,
        timeout_seconds: Option<u64>,
    ) -> Result<ExecOutput, SandboxError> {
        let body = json!({"cmd": command});
        let reply = self.call(
            ctx,
            "POST",
            &format!("machines/{}/exec", util::query(id)),
            None,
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
            None,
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
        self.call(
            ctx,
            "PUT",
            &format!(
                "machines/{}/files?path={}&parents=true",
                util::query(id),
                util::query(path)
            ),
            Some("application/octet-stream"),
            Body::Bytes(bytes),
            std::time::Duration::from_secs(120),
        )?;
        Ok(bytes.len() as u64)
    }

    fn stop(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        let reply = self.call(
            ctx,
            "POST",
            &format!("machines/{}/stop", util::query(id)),
            None,
            Body::Json(&json!({})),
            std::time::Duration::from_secs(90),
        )?;
        if reply.is_empty() {
            return self.get(ctx, id);
        }
        let value = json(ctx.provider, &reply, "Instabox")?;
        if value.get("id").is_some() {
            Ok(Self::parse(ctx, &value))
        } else {
            self.get(ctx, id)
        }
    }

    fn delete(&self, ctx: &Ctx<'_>, id: &str) -> Result<(), SandboxError> {
        self.call(
            ctx,
            "DELETE",
            &format!("machines/{}?now=true", util::query(id)),
            None,
            Body::Empty,
            std::time::Duration::from_secs(60),
        )?;
        Ok(())
    }

    fn url(&self, ctx: &Ctx<'_>, id: &str, port: Option<u16>) -> Result<String, SandboxError> {
        let reply = self.call(
            ctx,
            "GET",
            &format!("machines/{}/ports", util::query(id)),
            None,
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
            .and_then(|entry| text(&entry, &["url"]).or_else(|| text(&entry, &["tokenUrl"])))
            .ok_or_else(|| {
                ctx.error(match port {
                    Some(port) => format!("Instabox has no public port {port}"),
                    None => "Instabox has no public port published".into(),
                })
                .hint("Publish one with `POST /v1/machines/{id}/ports`; the sandbox can also print its own preview URL.")
            })
    }
}
