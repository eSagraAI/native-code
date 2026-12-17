//! Boat: `https://boat.dev/api/v1`, bearer API keys, sandboxes with a commands
//! endpoint and JSON file reads and writes.
use super::{
    util::{self, json, number, text},
    Adapter, Ctx,
};
use crate::sandbox::{
    http::Body,
    types::{CreateOptions, ExecOutput, Sandbox, SandboxError, SandboxState},
};
use serde_json::json;

pub(super) struct Boat;

const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

impl Boat {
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
        extra: Vec<(String, String)>,
        body: Body<'_>,
        timeout: std::time::Duration,
    ) -> Result<Vec<u8>, SandboxError> {
        let mut headers = Self::headers(ctx);
        headers.extend(extra);
        ctx.http
            .send(
                ctx.provider,
                method,
                &util::join(&ctx.base(), path),
                &headers,
                body,
                timeout,
            )
            .map_err(|error| error.scrub(ctx.key()))
    }

    fn parse(ctx: &Ctx<'_>, value: &serde_json::Value) -> Sandbox {
        let raw = text(value, &["state"]).unwrap_or_else(|| "unknown".into());
        let id = text(value, &["id"]).unwrap_or_default();
        Sandbox::new(ctx.provider, &id, SandboxState::parse(&raw), &raw)
            .named(text(value, &["name"]))
            .from_template(text(value, &["environment", "name"]).as_deref())
            .dated(text(value, &["createdAt"]))
            .linked(text(value, &["url"]))
            .sized(text(value, &["type"]))
    }

    fn one(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        let reply = self.call(
            ctx,
            "GET",
            &format!("sandboxes/{}", util::query(id)),
            Vec::new(),
            Body::Empty,
            TIMEOUT,
        )?;
        let value = json(ctx.provider, &reply, "Boat")?;
        let sandbox = value.get("sandbox").unwrap_or(&value);
        let parsed = Self::parse(ctx, sandbox);
        if parsed.id.is_empty() {
            return Err(ctx
                .error(format!("Boat returned no sandbox for {id}"))
                .hint("Refresh the sandbox list; the sandbox may have been deleted."));
        }
        Ok(parsed)
    }
}

impl Adapter for Boat {
    fn validate(&self, ctx: &Ctx<'_>) -> Result<String, SandboxError> {
        let reply = self.call(
            ctx,
            "GET",
            "sandboxes?limit=1",
            Vec::new(),
            Body::Empty,
            TIMEOUT,
        )?;
        let value = json(ctx.provider, &reply, "Boat")?;
        let count = value
            .get("sandboxes")
            .and_then(|list| list.as_array())
            .map(Vec::len)
            .unwrap_or(0);
        let more = value
            .get("pageInfo")
            .and_then(|page| page.get("hasMore"))
            .and_then(|more| more.as_bool())
            .unwrap_or(false);
        Ok(if count == 0 && !more {
            "Boat key accepted; no sandboxes yet".into()
        } else {
            "Boat key accepted; sandboxes visible".to_owned()
        })
    }

    fn list(&self, ctx: &Ctx<'_>) -> Result<Vec<Sandbox>, SandboxError> {
        let reply = self.call(ctx, "GET", "sandboxes", Vec::new(), Body::Empty, TIMEOUT)?;
        let value = json(ctx.provider, &reply, "Boat")?;
        let list = value
            .get("sandboxes")
            .and_then(|list| list.as_array())
            .ok_or_else(|| ctx.error("Boat's sandbox list is missing"))?;
        Ok(list.iter().map(|item| Self::parse(ctx, item)).collect())
    }

    fn get(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        self.one(ctx, id)
    }

    fn create(&self, ctx: &Ctx<'_>, options: &CreateOptions) -> Result<Sandbox, SandboxError> {
        let mut body = serde_json::Map::new();
        if let Some(template) = ctx.template(options) {
            body.insert("environment".into(), json!(template));
        }
        if let Some(name) = &options.name {
            body.insert("name".into(), json!(name));
        }
        if let Some(seconds) = options.timeout_seconds {
            body.insert("ttlSeconds".into(), json!(seconds.clamp(1, 2_592_000)));
        }
        let reply = self.call(
            ctx,
            "POST",
            "sandboxes",
            Vec::new(),
            Body::Json(&serde_json::Value::Object(body)),
            std::time::Duration::from_secs(90),
        )?;
        let value = json(ctx.provider, &reply, "Boat")?;
        let sandbox = value.get("sandbox").unwrap_or(&value);
        Ok(Self::parse(ctx, sandbox))
    }

    fn exec(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        command: &str,
        timeout_seconds: Option<u64>,
    ) -> Result<ExecOutput, SandboxError> {
        let seconds = timeout_seconds.unwrap_or(120).clamp(1, 600);
        let body = json!({"command": command, "timeoutSeconds": seconds});
        let reply = self.call(
            ctx,
            "POST",
            &format!("sandboxes/{}/commands", util::query(id)),
            Vec::new(),
            Body::Json(&body),
            ctx.exec_timeout(Some(seconds)),
        )?;
        let value = json(ctx.provider, &reply, "Boat")?;
        if let Some(error) = text(&value, &["error"]) {
            return Err(ctx
                .error(format!("Boat refused the command: {error}"))
                .code(text(&value, &["code"])));
        }
        Ok(ExecOutput {
            exit_code: number(&value, &["exitCode"]).map(|code| code as i32),
            stdout: text(&value, &["stdout"]).unwrap_or_default(),
            stderr: text(&value, &["stderr"]).unwrap_or_default(),
            truncated: util::boolean(&value, &["stdoutTruncated"]).unwrap_or(false)
                || util::boolean(&value, &["stderrTruncated"]).unwrap_or(false)
                || util::boolean(&value, &["timedOut"]).unwrap_or(false),
            retryable: false,
        })
    }

    fn read_file(&self, ctx: &Ctx<'_>, id: &str, path: &str) -> Result<Vec<u8>, SandboxError> {
        let reply = self.call(
            ctx,
            "GET",
            &format!(
                "sandboxes/{}/files?path={}&encoding=base64",
                util::query(id),
                util::query(path)
            ),
            Vec::new(),
            Body::Empty,
            TIMEOUT,
        )?;
        let value = json(ctx.provider, &reply, "Boat")?;
        let content =
            text(&value, &["content"]).ok_or_else(|| ctx.error("Boat returned no content"))?;
        util::unb64(&content)
            .map_err(|error| ctx.error(format!("Boat sent invalid base64: {error}")))
    }

    fn write_file(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<u64, SandboxError> {
        let body = json!({"path": path, "content": util::b64(bytes), "encoding": "base64"});
        self.call(
            ctx,
            "PUT",
            &format!("sandboxes/{}/files", util::query(id)),
            Vec::new(),
            Body::Json(&body),
            TIMEOUT,
        )?;
        Ok(bytes.len() as u64)
    }

    fn stop(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        let reply = self.call(
            ctx,
            "POST",
            &format!("sandboxes/{}/stop", util::query(id)),
            Vec::new(),
            Body::Json(&json!({})),
            std::time::Duration::from_secs(60),
        )?;
        let value = json(ctx.provider, &reply, "Boat")?;
        if let Some(sandbox) = value.get("sandbox").filter(|sandbox| sandbox.is_object()) {
            Ok(Self::parse(ctx, sandbox))
        } else {
            self.one(ctx, id)
        }
    }

    fn delete(&self, ctx: &Ctx<'_>, id: &str) -> Result<(), SandboxError> {
        self.call(
            ctx,
            "DELETE",
            &format!("sandboxes/{}", util::query(id)),
            vec![("X-Ascii-Confirm-Delete".into(), id.to_owned())],
            Body::Empty,
            std::time::Duration::from_secs(60),
        )?;
        Ok(())
    }

    fn url(&self, ctx: &Ctx<'_>, id: &str, port: Option<u16>) -> Result<String, SandboxError> {
        if let Some(port) = port {
            let reply = self.call(
                ctx,
                "GET",
                &format!("sandboxes/{}/ports", util::query(id)),
                Vec::new(),
                Body::Empty,
                TIMEOUT,
            )?;
            let value = json(ctx.provider, &reply, "Boat")?;
            let ports = value
                .get("ports")
                .and_then(|ports| ports.as_array())
                .cloned()
                .unwrap_or_default();
            if let Some(url) = ports
                .iter()
                .find(|entry| number(entry, &["port"]) == Some(i64::from(port)))
                .and_then(|entry| text(entry, &["url"]).or_else(|| text(entry, &["previewUrl"])))
            {
                return Ok(url);
            }
            return Err(ctx
                .error(format!("Boat exposes no URL for port {port}"))
                .hint("Publish the port first: `native-code sandbox exec` with Boat's port tooling, or GET /ports."));
        }
        match self.one(ctx, id)?.url {
            Some(url) => Ok(url),
            None => Err(ctx
                .error("Boat has no URL for this sandbox yet")
                .hint("A sandbox gets its URL once it is ready. Ask again after it finishes provisioning.")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::types::ProviderId;

    #[test]
    fn parses_a_sandbox_list_item() {
        let value = serde_json::json!({
            "id": "bx_23456789",
            "name": "Sandbox 12:00",
            "state": "idle",
            "type": "small",
            "url": "https://machine.on.boat.dev",
            "createdAt": "2026-05-31T12:00:00Z"
        });
        let ctx = Ctx {
            provider: ProviderId::Boat,
            http: &crate::sandbox::http::Http::new(),
            config: &crate::sandbox::config::ProviderConfig::with_key("boat_test"),
            tokens: &Default::default(),
        };
        let sandbox = Boat::parse(&ctx, &value);
        assert_eq!(sandbox.id, "bx_23456789");
        assert_eq!(sandbox.state, SandboxState::Running);
        assert_eq!(sandbox.size.as_deref(), Some("small"));
        assert_eq!(sandbox.url.as_deref(), Some("https://machine.on.boat.dev"));
    }
}
