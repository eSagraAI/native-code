//! Tool execution: argument checking, compact output and the calls into
//! [`SandboxService`]. Every reply is a short JSON document.
use super::{
    service::SandboxService,
    tool_spec::TOOL_NAMES,
    types::{CreateOptions, DesktopAction, ProviderId, Sandbox},
};
use serde_json::{json, Value};

const MAX_STREAM: usize = 12_000;
const MAX_CONTENT: usize = 262_144;
/// The most one file may hold on its way to or from a sandbox.
pub const MAX_FILE: usize = 8 * 1024 * 1024;

pub fn execute(tool: &str, arguments: &Value, service: &SandboxService) -> Result<String, String> {
    if !TOOL_NAMES.contains(&tool) {
        return Err(format!("Unknown sandbox tool {tool}. Call sandbox_docs."));
    }
    let arguments = if arguments.is_null() {
        json!({})
    } else if arguments.is_object() {
        arguments.clone()
    } else {
        return Err("Sandbox tool arguments must be a JSON object".into());
    };
    match tool {
        "sandbox_docs" => Ok(super::tool_spec::documentation_text()),
        "sandbox_providers" => Ok(encode(providers(service))),
        "sandbox_list" => list(&arguments, service),
        "sandbox_create" => create(&arguments, service),
        "sandbox_status" => status(&arguments, service),
        "sandbox_exec" => exec(&arguments, service),
        "sandbox_upload" => upload(&arguments, service),
        "sandbox_download" => download(&arguments, service),
        "sandbox_url" => url(&arguments, service),
        "sandbox_desktop" => desktop(&arguments, service),
        "sandbox_stop" => stop(&arguments, service),
        "sandbox_delete" => delete(&arguments, service),
        _ => Err(format!("Unknown sandbox tool {tool}")),
    }
}

fn encode(value: Value) -> String {
    serde_json::to_string(&value).unwrap_or_else(|_| "{}".into())
}

fn provider(arguments: &Value) -> Result<ProviderId, String> {
    let id = arguments
        .get("provider")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            format!(
                "Provide provider: one of {}.",
                ProviderId::ALL
                    .iter()
                    .map(|provider| provider.id())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
    ProviderId::from_id(id).ok_or_else(|| {
        format!(
            "Unknown provider {id:?}; use one of {}.",
            ProviderId::ALL
                .iter()
                .map(|provider| provider.id())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

fn sandbox_id(arguments: &Value) -> Result<String, String> {
    arguments
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.len() <= 200)
        .map(str::to_owned)
        .ok_or_else(|| {
            "Provide the sandbox id from sandbox_list or sandbox_create, or bind one to this thread from the composer's Environment menu."
                .into()
        })
}

fn text_arg(arguments: &Value, key: &str, max: usize) -> Result<Option<String>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            if text.len() > max {
                Err(format!("{key} is longer than {max} bytes"))
            } else {
                Ok(Some(text.clone()))
            }
        }
        Some(_) => Err(format!("{key} must be text")),
    }
}

fn required_text(arguments: &Value, key: &str, max: usize) -> Result<String, String> {
    text_arg(arguments, key, max)?
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| format!("Provide {key}."))
}

fn sandbox_json(sandbox: &Sandbox) -> Value {
    let mut value = json!({
        "provider": sandbox.provider.id(),
        "id": sandbox.id,
        "state": sandbox.state.id(),
    });
    if let Some(name) = &sandbox.name {
        value["name"] = json!(name);
    }
    if let Some(template) = &sandbox.template {
        value["template"] = json!(template);
    }
    if let Some(size) = &sandbox.size {
        value["size"] = json!(size);
    }
    if let Some(url) = &sandbox.url {
        value["url"] = json!(url);
    }
    if sandbox.state == super::types::SandboxState::Unknown {
        value["rawState"] = json!(sandbox.raw_state);
    }
    value
}

fn providers(service: &SandboxService) -> Value {
    let providers: Vec<Value> = service
        .providers()
        .into_iter()
        .map(|view| {
            json!({
                "provider": view.id.id(),
                "label": view.label,
                "connected": view.has_key,
                "enabled": view.enabled,
                "baseUrl": view.base_url,
                "template": if view.template.is_empty() { Value::Null } else { json!(view.template) },
                "docs": view.docs_url,
            })
        })
        .collect();
    let mut reply = json!({"providers": providers});
    if let Some(notice) = service.notice() {
        reply["notice"] = json!(notice);
    }
    reply
}

fn list(arguments: &Value, service: &SandboxService) -> Result<String, String> {
    let limit = arguments
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(20)
        .clamp(1, 100) as usize;
    let provider = arguments
        .get("provider")
        .map(|_| provider(arguments))
        .transpose()?;
    let mut sandboxes = Vec::new();
    let mut errors = Vec::new();
    match provider {
        Some(provider) => match service.list(provider) {
            Ok(list) => sandboxes.extend(list.into_iter().take(limit)),
            Err(error) => return Err(error.into_message()),
        },
        None => {
            for (provider, result) in service.list_all() {
                match result {
                    Ok(list) => sandboxes.extend(list.into_iter().take(limit)),
                    Err(error) => errors.push(json!({
                        "provider": provider.id(),
                        "error": error.message,
                    })),
                }
            }
        }
    }
    let mut reply = json!({
        "count": sandboxes.len(),
        "sandboxes": sandboxes.iter().map(sandbox_json).collect::<Vec<_>>(),
    });
    if !errors.is_empty() {
        reply["errors"] = json!(errors);
    }
    if sandboxes.is_empty() && errors.is_empty() {
        reply["next"] = json!("No sandboxes yet: sandbox_create needs a connected provider.");
    }
    Ok(encode(reply))
}

fn create(arguments: &Value, service: &SandboxService) -> Result<String, String> {
    let provider = provider(arguments)?;
    let options = CreateOptions {
        template: text_arg(arguments, "template", 200)?,
        name: text_arg(arguments, "name", 120)?,
        timeout_seconds: arguments.get("timeout").and_then(Value::as_u64),
        region: None,
    };
    let sandbox = service
        .create(provider, &options)
        .map_err(|error| error.into_message())?;
    Ok(encode(json!({"created": sandbox_json(&sandbox)})))
}

fn status(arguments: &Value, service: &SandboxService) -> Result<String, String> {
    let provider = provider(arguments)?;
    let id = sandbox_id(arguments)?;
    let sandbox = service
        .get(provider, &id)
        .map_err(|error| error.into_message())?;
    Ok(encode(json!({"sandbox": sandbox_json(&sandbox)})))
}

fn clip(text: &str) -> (String, bool) {
    if text.chars().count() <= MAX_STREAM {
        return (text.to_owned(), false);
    }
    let clipped: String = text.chars().take(MAX_STREAM).collect();
    (clipped, true)
}

fn exec(arguments: &Value, service: &SandboxService) -> Result<String, String> {
    let provider = provider(arguments)?;
    let id = sandbox_id(arguments)?;
    let command = required_text(arguments, "command", 64 * 1024)?;
    let timeout = arguments.get("timeout").and_then(Value::as_u64);
    let output = service
        .exec(provider, &id, &command, timeout)
        .map_err(|error| error.into_message())?;
    let (stdout, stdout_cut) = clip(&output.stdout);
    let (stderr, stderr_cut) = clip(&output.stderr);
    Ok(encode(json!({
        "provider": provider.id(),
        "id": id,
        "exit": output.exit_code,
        "stdout": stdout,
        "stderr": stderr,
        "truncated": output.truncated || stdout_cut || stderr_cut,
    })))
}

fn upload(arguments: &Value, service: &SandboxService) -> Result<String, String> {
    let provider = provider(arguments)?;
    let id = sandbox_id(arguments)?;
    let path = required_text(arguments, "path", 4096)?;
    let encoding = text_arg(arguments, "encoding", 16)?.unwrap_or_else(|| "utf8".into());
    let bytes = match text_arg(arguments, "contentBase64", MAX_FILE.div_ceil(3) * 4)? {
        Some(encoded) => super::adapters::util::unb64(&encoded)
            .map_err(|_| "contentBase64 is not valid base64.".to_owned())?,
        None => match text_arg(arguments, "content", 1024 * 1024)? {
            Some(content) if encoding == "base64" => super::adapters::util::unb64(&content)
                .map_err(|_| "content is not valid base64 with encoding base64.".to_owned())?,
            Some(content) => content.into_bytes(),
            None => return Err("Provide content or contentBase64.".into()),
        },
    };
    let written = service
        .write_file(provider, &id, &path, &bytes)
        .map_err(|error| error.into_message())?;
    Ok(encode(json!({
        "provider": provider.id(),
        "id": id,
        "path": path,
        "bytes": written,
    })))
}

fn download(arguments: &Value, service: &SandboxService) -> Result<String, String> {
    let provider = provider(arguments)?;
    let id = sandbox_id(arguments)?;
    let path = required_text(arguments, "path", 4096)?;
    let encoding = text_arg(arguments, "encoding", 16)?.unwrap_or_else(|| "utf8".into());
    let max = arguments
        .get("maxBytes")
        .and_then(Value::as_u64)
        .unwrap_or(MAX_CONTENT as u64)
        .clamp(1, MAX_FILE as u64) as usize;
    let bytes = service
        .read_file(provider, &id, &path)
        .map_err(|error| error.into_message())?;
    let total = bytes.len();
    let shown = &bytes[..total.min(max)];
    let mut reply = json!({
        "provider": provider.id(),
        "id": id,
        "path": path,
        "bytes": total,
        "truncated": total > shown.len(),
    });
    if encoding == "base64" {
        reply["contentBase64"] = json!(super::adapters::util::b64(shown));
    } else {
        reply["content"] = json!(String::from_utf8_lossy(shown));
        if total > shown.len() {
            reply["next"] = json!("Raise maxBytes, or ask for encoding base64 to receive bytes.");
        }
    }
    Ok(encode(reply))
}

fn url(arguments: &Value, service: &SandboxService) -> Result<String, String> {
    let provider = provider(arguments)?;
    let id = sandbox_id(arguments)?;
    let port = arguments
        .get("port")
        .and_then(Value::as_u64)
        .map(|port| port.clamp(1, 65_535) as u16);
    let url = service
        .url(provider, &id, port)
        .map_err(|error| error.into_message())?;
    Ok(encode(
        json!({"provider": provider.id(), "id": id, "url": url}),
    ))
}

fn desktop(arguments: &Value, service: &SandboxService) -> Result<String, String> {
    let provider = provider(arguments)?;
    let id = sandbox_id(arguments)?;
    let number = |key: &str| {
        arguments
            .get(key)
            .and_then(Value::as_u64)
            .map(|value| value.min(u64::from(u32::MAX)) as u32)
    };
    let action = match text_arg(arguments, "action", 16)?
        .as_deref()
        .unwrap_or("status")
    {
        "status" => DesktopAction::Status,
        "install" => DesktopAction::Install,
        "start" => DesktopAction::Start {
            width: number("width"),
            height: number("height"),
        },
        "link" => DesktopAction::Link {
            control: arguments.get("control") == Some(&Value::Bool(true)),
            ttl_seconds: number("ttl").unwrap_or(3600),
        },
        "revoke" => DesktopAction::Revoke,
        other => {
            return Err(format!(
                "Unknown action {other:?}; use status, install, start, link or revoke."
            ))
        }
    };
    let state = service
        .desktop(provider, &id, action)
        .map_err(|error| error.into_message())?;
    Ok(encode(
        json!({"provider": provider.id(), "id": id, "desktop": state}),
    ))
}

fn stop(arguments: &Value, service: &SandboxService) -> Result<String, String> {
    let provider = provider(arguments)?;
    let id = sandbox_id(arguments)?;
    let sandbox = service
        .stop(provider, &id)
        .map_err(|error| error.into_message())?;
    Ok(encode(json!({"stopped": sandbox_json(&sandbox)})))
}

fn delete(arguments: &Value, service: &SandboxService) -> Result<String, String> {
    let provider = provider(arguments)?;
    let id = sandbox_id(arguments)?;
    service
        .delete(provider, &id)
        .map_err(|error| error.into_message())?;
    Ok(encode(json!({
        "provider": provider.id(),
        "id": id,
        "deleted": true,
        "note": "The sandbox and its disk were removed at the provider.",
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::service::{ConnectInput, SandboxService};

    fn service() -> (tempfile::TempDir, SandboxService) {
        let dir = tempfile::tempdir().unwrap();
        let vault = std::sync::Arc::new(
            crate::vault::VaultService::start(dir.path().join("vault")).unwrap(),
        );
        vault
            .initialize(
                crate::vault::KeyMode::Passphrase,
                Some("fixture-passphrase"),
            )
            .unwrap();
        let service = SandboxService::start_with(dir.path().join("sandbox"), Some(vault)).unwrap();
        (dir, service)
    }

    #[test]
    fn unknown_tools_and_bad_arguments_are_actionable() {
        let (_dir, service) = service();
        assert!(execute("sandbox_nope", &json!({}), &service)
            .unwrap_err()
            .contains("sandbox_docs"));
        assert!(execute("sandbox_list", &json!([]), &service)
            .unwrap_err()
            .contains("JSON object"));
        let error = execute("sandbox_create", &json!({}), &service).unwrap_err();
        assert!(error.contains("instabox"));
        let error = execute("sandbox_create", &json!({"provider": "nope"}), &service).unwrap_err();
        assert!(error.contains("Unknown provider"));
        let error =
            execute("sandbox_status", &json!({"provider": "instabox"}), &service).unwrap_err();
        assert!(error.contains("sandbox id"));
    }

    #[test]
    fn disconnected_providers_explain_how_to_connect() {
        let (_dir, service) = service();
        let error =
            execute("sandbox_list", &json!({"provider": "instabox"}), &service).unwrap_err();
        assert!(error.contains("not connected"));
        assert!(error.contains("Settings -> Sandbox Providers"));
    }

    #[test]
    fn providers_and_empty_lists_are_compact() {
        let (_dir, service) = service();
        service
            .save(
                ProviderId::Instabox,
                &ConnectInput {
                    api_key: "ibk_example_12345678".into(),
                    enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let reply = execute("sandbox_providers", &json!({}), &service).unwrap();
        assert!(reply.contains("\"connected\":true"));
        assert!(!reply.contains("ibk_example_12345678"));
        assert!(reply.contains("instabox.sh/docs"));
        assert!(!reply.contains(' '));
    }

    #[test]
    fn docs_reply_is_the_guide() {
        let (_dir, service) = service();
        let guide = execute("sandbox_docs", &json!({}), &service).unwrap();
        assert!(guide.starts_with("# Cloud sandbox tools"));
        assert!(guide.contains("sandbox_exec"));
    }

    #[test]
    fn clipping_marks_what_it_cut() {
        let (text, cut) = clip("short");
        assert_eq!(text, "short");
        assert!(!cut);
        let long = "x".repeat(MAX_STREAM + 10);
        let (text, cut) = clip(&long);
        assert!(cut);
        assert_eq!(text.chars().count(), MAX_STREAM);
    }
}
