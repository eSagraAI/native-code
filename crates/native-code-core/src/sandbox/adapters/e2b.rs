//! E2B: the control plane at `https://api.e2b.app` (`X-API-Key`) and envd on
//! `https://sandbox.e2b.app`, which takes Connect-framed JSON for commands and
//! plain HTTP for files.
use super::{
    util::{self, json, number, text},
    Adapter, Ctx,
};
use crate::sandbox::{
    http::Body,
    types::{CreateOptions, ExecOutput, Sandbox, SandboxError, SandboxState},
};
use serde_json::{json, Value};

pub(super) struct E2b;

const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);
const ENVD_PORT: u16 = 49_983;

impl E2b {
    fn headers(ctx: &Ctx<'_>) -> Vec<(String, String)> {
        vec![
            ("X-API-Key".into(), ctx.key().to_owned()),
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

    fn parse(ctx: &Ctx<'_>, value: &Value) -> Sandbox {
        let raw = text(value, &["state"]).unwrap_or_else(|| "running".into());
        let id = text(value, &["sandboxID"])
            .or_else(|| text(value, &["sandboxId"]))
            .unwrap_or_default();
        if let Some(token) = text(value, &["envdAccessToken"]) {
            if !id.is_empty() {
                ctx.tokens.set(ctx.provider, &id, &token);
            }
        }
        let size = match (number(value, &["cpuCount"]), number(value, &["memoryMB"])) {
            (Some(cpus), Some(memory)) => Some(format!("{cpus} vCPU · {} MiB", memory)),
            _ => None,
        };
        Sandbox::new(ctx.provider, id.as_str(), SandboxState::parse(&raw), &raw)
            .named(text(value, &["alias"]))
            .from_template(text(value, &["templateID"]).as_deref())
            .dated(text(value, &["startedAt"]))
            .sized(size)
    }

    fn access_token(&self, ctx: &Ctx<'_>, id: &str) -> Result<String, SandboxError> {
        if let Some(token) = ctx.tokens.get(ctx.provider, id) {
            return Ok(token);
        }
        let reply = self.call(
            ctx,
            "GET",
            &format!("sandboxes/{}", util::query(id)),
            Body::Empty,
            TIMEOUT,
        )?;
        let value = json(ctx.provider, &reply, "E2B")?;
        let token = text(&value, &["envdAccessToken"]).ok_or_else(|| {
            ctx.error("E2B did not return the sandbox's envd access token")
                .hint("Reconnect the E2B provider, or check the sandbox still exists.")
        })?;
        ctx.tokens.set(ctx.provider, id, &token);
        Ok(token)
    }

    fn envd_headers(_ctx: &Ctx<'_>, id: &str, token: &str) -> Vec<(String, String)> {
        vec![
            ("X-Access-Token".into(), token.to_owned()),
            ("E2b-Sandbox-Id".into(), id.to_owned()),
            ("E2b-Sandbox-Port".into(), ENVD_PORT.to_string()),
        ]
    }
}

impl Adapter for E2b {
    fn validate(&self, ctx: &Ctx<'_>) -> Result<String, SandboxError> {
        let reply = self.call(ctx, "GET", "v2/sandboxes", Body::Empty, TIMEOUT)?;
        let value = json(ctx.provider, &reply, "E2B")?;
        let count = value
            .as_array()
            .map(Vec::len)
            .or_else(|| value.get("data").and_then(Value::as_array).map(Vec::len))
            .unwrap_or(0);
        Ok(match count {
            0 => "E2B key accepted; no sandboxes running".into(),
            count => format!("E2B key accepted; {count} sandboxes visible"),
        })
    }

    fn list(&self, ctx: &Ctx<'_>) -> Result<Vec<Sandbox>, SandboxError> {
        let reply = self.call(ctx, "GET", "v2/sandboxes", Body::Empty, TIMEOUT)?;
        let value = json(ctx.provider, &reply, "E2B")?;
        let list = value
            .as_array()
            .or_else(|| value.get("data").and_then(Value::as_array))
            .ok_or_else(|| ctx.error("E2B's sandbox list is missing"))?;
        Ok(list.iter().map(|item| Self::parse(ctx, item)).collect())
    }

    fn get(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        let reply = self.call(
            ctx,
            "GET",
            &format!("sandboxes/{}", util::query(id)),
            Body::Empty,
            TIMEOUT,
        )?;
        Ok(Self::parse(ctx, &json(ctx.provider, &reply, "E2B")?))
    }

    fn create(&self, ctx: &Ctx<'_>, options: &CreateOptions) -> Result<Sandbox, SandboxError> {
        let template = ctx.template(options).ok_or_else(|| {
            ctx.error("E2B needs a template ID")
                .hint("Set a default template in Settings -> Sandbox Providers, or pass template.")
        })?;
        let mut body = serde_json::Map::new();
        body.insert("templateID".into(), json!(template));
        if let Some(seconds) = options.timeout_seconds {
            body.insert("timeout".into(), json!(seconds.clamp(1, 86_400)));
        }
        if let Some(name) = &options.name {
            body.insert("metadata".into(), json!({"name": name}));
        }
        let reply = self.call(
            ctx,
            "POST",
            "v2/sandboxes",
            Body::Json(&Value::Object(body)),
            std::time::Duration::from_secs(120),
        )?;
        let value = json(ctx.provider, &reply, "E2B")?;
        if text(&value, &["sandboxID"]).is_none() {
            return Err(ctx
                .error("E2B returned no sandbox ID")
                .hint("The template may not support secured envd access; check its docs."));
        }
        Ok(Self::parse(ctx, &value))
    }

    fn exec(
        &self,
        ctx: &Ctx<'_>,
        id: &str,
        command: &str,
        timeout_seconds: Option<u64>,
    ) -> Result<ExecOutput, SandboxError> {
        let token = self.access_token(ctx, id)?;
        let seconds = timeout_seconds.unwrap_or(120).clamp(1, 600);
        let payload = json!({
            "process": {"cmd": "/bin/bash", "args": ["-lc", command]},
            "stdin": false
        });
        let body = frame(&payload);
        let mut headers = Self::envd_headers(ctx, id, &token);
        headers.push(("Content-Type".into(), "application/connect+json".into()));
        headers.push(("Connect-Protocol-Version".into(), "1".into()));
        headers.push(("Connect-Timeout-Ms".into(), (seconds * 1000).to_string()));
        let reply = ctx
            .http
            .send(
                ctx.provider,
                "POST",
                &util::join(
                    &ctx.config.data_endpoint(ctx.provider),
                    "process.Process/Start",
                ),
                &headers,
                Body::Bytes(&body),
                ctx.exec_timeout(Some(seconds)),
            )
            .map_err(|error| error.scrub(ctx.key()))?;
        decode_start(ctx, &reply)
    }

    fn read_file(&self, ctx: &Ctx<'_>, id: &str, path: &str) -> Result<Vec<u8>, SandboxError> {
        let token = self.access_token(ctx, id)?;
        let url = format!(
            "{}?path={}",
            util::join(&ctx.config.data_endpoint(ctx.provider), "files"),
            util::query(path)
        );
        ctx.http
            .download(
                ctx.provider,
                &url,
                &Self::envd_headers(ctx, id, &token),
                "GET",
                8 * 1024 * 1024,
                std::time::Duration::from_secs(120),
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
        let token = self.access_token(ctx, id)?;
        let url = format!(
            "{}?path={}",
            util::join(&ctx.config.data_endpoint(ctx.provider), "files"),
            util::query(path)
        );
        let filename = path.rsplit('/').next().unwrap_or("file");
        ctx.http
            .upload(
                ctx.provider,
                &url,
                &Self::envd_headers(ctx, id, &token),
                "file",
                filename,
                bytes,
                std::time::Duration::from_secs(120),
            )
            .map_err(|error| error.scrub(ctx.key()))?;
        Ok(bytes.len() as u64)
    }

    fn stop(&self, ctx: &Ctx<'_>, id: &str) -> Result<Sandbox, SandboxError> {
        self.call(
            ctx,
            "POST",
            &format!("sandboxes/{}/pause", util::query(id)),
            Body::Json(&json!({})),
            std::time::Duration::from_secs(90),
        )?;
        Ok(Sandbox::new(
            ctx.provider,
            id,
            SandboxState::Paused,
            "paused",
        ))
    }

    fn delete(&self, ctx: &Ctx<'_>, id: &str) -> Result<(), SandboxError> {
        self.call(
            ctx,
            "DELETE",
            &format!("sandboxes/{}", util::query(id)),
            Body::Empty,
            std::time::Duration::from_secs(60),
        )?;
        ctx.tokens.forget(ctx.provider, id);
        Ok(())
    }

    fn url(&self, ctx: &Ctx<'_>, id: &str, port: Option<u16>) -> Result<String, SandboxError> {
        let port = port.ok_or_else(|| {
            ctx.error("E2B URLs are per port")
                .hint("Pass the port your service listens on, for example 3000.")
        })?;
        let reply = self.call(
            ctx,
            "GET",
            &format!("sandboxes/{}", util::query(id)),
            Body::Empty,
            TIMEOUT,
        )?;
        let value = json(ctx.provider, &reply, "E2B")?;
        let domain = text(&value, &["domain"]).unwrap_or_else(|| "e2b.app".into());
        Ok(format!("https://{port}-{id}.{domain}"))
    }
}

/// One Connect envelope: a flags byte, a 4-byte big-endian length, then JSON.
fn frame(value: &Value) -> Vec<u8> {
    let payload = value.to_string();
    let mut body = Vec::with_capacity(payload.len() + 5);
    body.push(0u8);
    body.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    body.extend_from_slice(payload.as_bytes());
    body
}

/// Decodes the Connect stream into an [`ExecOutput`]. The RPC can answer HTTP
/// 200 and still fail: an end-stream frame carries the error.
fn decode_start(ctx: &Ctx<'_>, reply: &[u8]) -> Result<ExecOutput, SandboxError> {
    if let Ok(value) = serde_json::from_slice::<Value>(reply) {
        if !value.is_object() {
            return Err(ctx.error("E2B sent an unexpected reply"));
        }
        return from_events(ctx, &[value]);
    }
    let mut offset = 0;
    let mut events = Vec::new();
    while offset + 5 <= reply.len() {
        let flags = reply[offset];
        let length = u32::from_be_bytes([
            reply[offset + 1],
            reply[offset + 2],
            reply[offset + 3],
            reply[offset + 4],
        ]) as usize;
        offset += 5;
        if offset + length > reply.len() {
            return Err(ctx
                .error("E2B's reply was cut short")
                .hint("Retry; a long command may need a smaller chunk of output."));
        }
        let payload = &reply[offset..offset + length];
        offset += length;
        if let Ok(value) = serde_json::from_slice::<Value>(payload) {
            events.push(value);
        } else if length > 0 {
            return Err(ctx.error("E2B sent a frame Native Code cannot read"));
        }
        if flags & 2 != 0 {
            break;
        }
    }
    if events.is_empty() {
        return Err(ctx.error("E2B returned no command output"));
    }
    from_events(ctx, &events)
}

fn from_events(ctx: &Ctx<'_>, events: &[Value]) -> Result<ExecOutput, SandboxError> {
    let mut stdout = String::new();
    let mut stderr = String::new();
    let mut exit_code = None;
    let mut error = None;
    let mut truncated = false;
    for event in events {
        if let Some(detail) = event.get("error").filter(|error| !error.is_null()) {
            let message = detail
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("the command was rejected")
                .to_owned();
            let code = detail
                .get("code")
                .and_then(Value::as_str)
                .map(str::to_owned);
            error = Some(ctx.error(message).code(code));
        }
        collect(event, "stdout", &mut stdout);
        collect(event, "stderr", &mut stderr);
        truncated |= find_bool(event, "truncated");
        if exit_code.is_none() {
            exit_code = find_number(event, "exitCode").or_else(|| find_number(event, "exit_code"));
        }
    }
    if let Some(error) = error {
        return Err(error);
    }
    Ok(ExecOutput {
        exit_code: exit_code.map(|code| code as i32),
        stdout: decode_text(&stdout),
        stderr: decode_text(&stderr),
        truncated,
        retryable: false,
    })
}

/// The SDK's data events carry base64 strings; a test or a proxy may send plain
/// text. Decode as base64 only when it round-trips cleanly.
fn decode_text(chunks: &str) -> String {
    if chunks.is_empty() {
        return String::new();
    }
    match util::unb64(chunks) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(_) => chunks.to_owned(),
    }
}

fn collect(value: &Value, key: &str, out: &mut String) {
    match value {
        Value::Object(map) => {
            for (name, child) in map {
                if name == key {
                    if let Some(text) = child.as_str() {
                        out.push_str(text);
                    }
                }
                collect(child, key, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect(item, key, out);
            }
        }
        _ => {}
    }
}

fn find_number(value: &Value, key: &str) -> Option<i64> {
    match value {
        Value::Object(map) => map
            .iter()
            .find_map(|(name, child)| {
                if name == key {
                    child
                        .as_i64()
                        .or_else(|| child.as_str().and_then(|text| text.parse().ok()))
                } else {
                    None
                }
            })
            .or_else(|| map.values().find_map(|child| find_number(child, key))),
        Value::Array(items) => items.iter().find_map(|item| find_number(item, key)),
        _ => None,
    }
}

fn find_bool(value: &Value, key: &str) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(name, child)| {
            (name == key && child.as_bool() == Some(true)) || find_bool(child, key)
        }),
        Value::Array(items) => items.iter().any(|item| find_bool(item, key)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::types::ProviderId;

    fn ctx() -> (
        crate::sandbox::http::Http,
        crate::sandbox::config::ProviderConfig,
        crate::sandbox::adapters::Tokens,
    ) {
        (
            crate::sandbox::http::Http::new(),
            crate::sandbox::config::ProviderConfig::with_key("e2b_test"),
            crate::sandbox::adapters::Tokens::default(),
        )
    }

    #[test]
    fn connect_frames_round_trip() {
        let body = frame(&json!({"process": {"cmd": "ls"}}));
        assert_eq!(body[0], 0);
        let length = u32::from_be_bytes([body[1], body[2], body[3], body[4]]) as usize;
        assert_eq!(length, body.len() - 5);
        let value: Value = serde_json::from_slice(&body[5..]).unwrap();
        assert_eq!(value["process"]["cmd"], "ls");
    }

    #[test]
    fn start_events_are_decoded() {
        let (http, config, tokens) = ctx();
        let ctx = Ctx {
            provider: ProviderId::E2b,
            http: &http,
            config: &config,
            tokens: &tokens,
        };
        let data = util::b64(b"hello\n");
        let stream = [
            frame(&json!({"event": {"start": {"pid": 1}}})),
            frame(&json!({"event": {"data": {"stdout": data}}})),
            {
                let mut end = vec![2u8];
                let payload = json!({"event": {"end": {"exitCode": 0}}});
                let text = payload.to_string();
                end.extend_from_slice(&(text.len() as u32).to_be_bytes());
                end.extend_from_slice(text.as_bytes());
                end
            },
        ]
        .concat();
        let output = decode_start(&ctx, &stream).unwrap();
        assert_eq!(output.exit_code, Some(0));
        assert_eq!(output.stdout, "hello\n");
    }

    #[test]
    fn terminal_errors_are_reported() {
        let (http, config, tokens) = ctx();
        let ctx = Ctx {
            provider: ProviderId::E2b,
            http: &http,
            config: &config,
            tokens: &tokens,
        };
        let mut end = vec![2u8];
        let payload = json!({"error": {"code": "invalid_argument", "message": "missing cwd"}});
        let text = payload.to_string();
        end.extend_from_slice(&(text.len() as u32).to_be_bytes());
        end.extend_from_slice(text.as_bytes());
        let error = decode_start(&ctx, &end).unwrap_err();
        assert!(error.to_string().contains("missing cwd"));
        assert_eq!(error.code.as_deref(), Some("invalid_argument"));
    }
}
