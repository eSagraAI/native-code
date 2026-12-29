//! The tools the agent sees, their JSON schemas and the guide `sandbox_docs`
//! returns.
use serde_json::{json, Value};

use super::types::ProviderId;

pub const TOOL_NAMES: &[&str] = &[
    "sandbox_docs",
    "sandbox_providers",
    "sandbox_list",
    "sandbox_create",
    "sandbox_status",
    "sandbox_exec",
    "sandbox_upload",
    "sandbox_download",
    "sandbox_url",
    "sandbox_desktop",
    "sandbox_stop",
    "sandbox_delete",
];

pub const SANDBOX_GUIDE: &str = r#"# Cloud sandbox tools

Native Code connects directly to the sandbox providers the user configured in
Settings -> Sandbox Providers. Nothing here needs a local runtime: the tools
call the provider's own HTTPS API with the stored key.

## Providers
instabox.

`sandbox_providers` says which are connected, their base URL and default
template. A tool that names a provider the user has not connected fails with an
actionable message: tell the user to connect it in Settings, do not invent a key.

## Workflow
1. `sandbox_providers` once to see what is available.
2. `sandbox_list` (all connected providers) or with `provider`.
3. `sandbox_create {provider, template?, name?, timeout?}` when the task needs a
   new machine. Creation can take a while; the reply carries its state.
4. When the user bound a sandbox to this thread from the composer's
   Environment menu, the tools that take `id` use it if you omit the id.
5. `sandbox_exec {provider, id, command, timeout?}` for work inside it. Quote
   paths for a POSIX shell; every provider runs `bash -lc` or an equivalent.
6. `sandbox_upload` / `sandbox_download` move files. Text is sent as `content`
   with `encoding: "utf8"`; binary as base64 with `encoding: "base64"`. To move
   a file between your working folder and the sandbox, pass `localPath` instead
   of its content: up to 8 MiB, inside the folder you work in, and a download
   never overwrites an existing file.
7. `sandbox_url {provider, id, port?}` when a preview URL exists.
8. `sandbox_desktop {provider, id, action}` for a graphical desktop: `status`
   first; `install` when it is not installed, then poll `status`; `start`; and
   `link` for a page where the user can watch it. There are no click or type
   tools for it: drive its browser or apps with `sandbox_exec`, or use the
   provider's own agent tools inside the sandbox.
9. `sandbox_stop` ends compute but keeps the disk where the provider does;
   `sandbox_delete` is permanent and needs the user's intent.

## Tools
- sandbox_docs — this guide.
- sandbox_providers — connected providers, their base URL and default template.
- sandbox_list {provider?, limit?} — compact sandbox rows across providers.
- sandbox_create {provider, template?, name?, timeout?}.
- sandbox_status {provider, id}.
- sandbox_exec {provider, id, command, timeout?}.
- sandbox_upload {provider, id, path, localPath? | content? | contentBase64?, encoding?}.
- sandbox_download {provider, id, path, localPath?, encoding?, maxBytes?}.
- sandbox_url {provider, id, port?}.
- sandbox_desktop {provider, id, action?, width?, height?, control?, ttl?}.
- sandbox_stop {provider, id}.
- sandbox_delete {provider, id}.

## Output
Replies are compact JSON. Commands return `exit`, `stdout`, `stderr` and
`truncated`; large output is shortened, so page or tail inside the sandbox when
it matters. Files return `bytes` and either `content` or `contentBase64`.

## Rules
- Never print API keys or capability environment variables.
- Whoever has a desktop link can open it. Give it only to the user, keep it
  view-only unless they want to take over, and `revoke` it when done.
- Deleting a sandbox destroys its disk: only do it when the user asked.
- Prefer the provider's default template unless the task names one.
- Poll `sandbox_status` instead of assuming a sandbox finished starting.
- Sandboxes cost money per minute; stop the ones you created when the work ends.
"#;

pub fn documentation_text() -> String {
    SANDBOX_GUIDE.trim().to_owned()
}

fn empty_schema() -> Value {
    json!({"type": "object", "properties": {}, "additionalProperties": false})
}

fn provider_property() -> Value {
    json!({
        "type": "string",
        "enum": ProviderId::ALL.iter().map(|provider| provider.id()).collect::<Vec<_>>(),
        "description": "The sandbox provider: instabox"
    })
}

fn sandbox_id_property() -> Value {
    json!({"type": "string", "minLength": 1, "maxLength": 200, "description": "The sandbox id returned by sandbox_list or sandbox_create. Omit it when the thread is bound to a sandbox from the composer's Environment menu"})
}

fn tool(name: &str, description: &str, schema: Value, read_only: bool, destructive: bool) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": destructive,
            "openWorldHint": true
        }
    })
}

pub fn definitions() -> Vec<Value> {
    vec![
        tool(
            "sandbox_docs",
            "Read the cloud sandbox guide: providers, workflow, every tool and its arguments, output shape and safety rules. Call once before using the other sandbox tools.",
            empty_schema(),
            true,
            false,
        ),
        tool(
            "sandbox_providers",
            "List the sandbox providers configured in Native Code, whether each is connected and enabled, its base URL, default template and documentation link. Start here.",
            empty_schema(),
            true,
            false,
        ),
        tool(
            "sandbox_list",
            "List sandboxes. Without provider, lists every connected provider (one failing provider does not hide the others). Compact rows: provider, id, state, name, template, url.",
            json!({
                "type": "object",
                "properties": {
                    "provider": provider_property(),
                    "limit": {"type": "integer", "minimum": 1, "maximum": 100, "description": "Default 20 per provider"}
                },
                "additionalProperties": false
            }),
            true,
            false,
        ),
        tool(
            "sandbox_create",
            "Create a sandbox at a provider. Returns its id and state; it may still be starting. Uses the provider's default template from Settings unless template is given.",
            json!({
                "type": "object",
                "properties": {
                    "provider": provider_property(),
                    "template": {"type": "string", "maxLength": 200, "description": "Template, image, snapshot, blueprint or environment name"},
                    "name": {"type": "string", "maxLength": 120},
                    "timeout": {"type": "integer", "minimum": 30, "maximum": 86400, "description": "Seconds before the provider stops it, when supported"}
                },
                "required": ["provider"],
                "additionalProperties": false
            }),
            false,
            false,
        ),
        tool(
            "sandbox_status",
            "Read one sandbox's current state, name, template, size, URL and createdAt.",
            json!({
                "type": "object",
                "properties": {"provider": provider_property(), "id": sandbox_id_property()},
                "required": ["provider"],
                "additionalProperties": false
            }),
            true,
            false,
        ),
        tool(
            "sandbox_exec",
            "Run a shell command inside a sandbox and return exit code, stdout and stderr. Output is capped; page or tail in the sandbox for more.",
            json!({
                "type": "object",
                "properties": {
                    "provider": provider_property(),
                    "id": sandbox_id_property(),
                    "command": {"type": "string", "minLength": 1, "maxLength": 65536, "description": "Command run with a POSIX shell inside the sandbox"},
                    "timeout": {"type": "integer", "minimum": 1, "maximum": 600, "description": "Seconds; default 120"}
                },
                "required": ["provider", "command"],
                "additionalProperties": false
            }),
            false,
            false,
        ),
        tool(
            "sandbox_upload",
            "Write a file inside a sandbox. Send a file you have as localPath, text as content with encoding utf8, or bytes as contentBase64. Parent directories are created where the provider allows it.",
            json!({
                "type": "object",
                "properties": {
                    "provider": provider_property(),
                    "id": sandbox_id_property(),
                    "path": {"type": "string", "minLength": 1, "maxLength": 4096, "description": "Absolute path inside the sandbox"},
                    "localPath": {"type": "string", "minLength": 1, "maxLength": 4096, "description": "File inside your working folder to send, up to 8 MiB; replaces content"},
                    "content": {"type": "string", "description": "File text; ignored when contentBase64 is present"},
                    "contentBase64": {"type": "string", "description": "File bytes, base64-encoded; at most 8 MiB"},
                    "encoding": {"type": "string", "enum": ["utf8", "base64"], "description": "How to read content; default utf8"}
                },
                "required": ["provider", "path"],
                "additionalProperties": false
            }),
            false,
            false,
        ),
        tool(
            "sandbox_download",
            "Read a file from a sandbox. Text is returned as content; binary as contentBase64 when encoding is base64. With localPath the file is saved there instead. The reply says how many bytes the file had.",
            json!({
                "type": "object",
                "properties": {
                    "provider": provider_property(),
                    "id": sandbox_id_property(),
                    "path": {"type": "string", "minLength": 1, "maxLength": 4096},
                    "localPath": {"type": "string", "minLength": 1, "maxLength": 4096, "description": "New file inside your working folder to save it to, up to 8 MiB"},
                    "encoding": {"type": "string", "enum": ["utf8", "base64"], "description": "Default utf8"},
                    "maxBytes": {"type": "integer", "minimum": 1, "maximum": 1048576, "description": "Default 262144"}
                },
                "required": ["provider", "path"],
                "additionalProperties": false
            }),
            false,
            false,
        ),
        tool(
            "sandbox_url",
            "Return a reachable URL for a sandbox port when the provider exposes one. Some providers need the port; some have no public URL and say why.",
            json!({
                "type": "object",
                "properties": {
                    "provider": provider_property(),
                    "id": sandbox_id_property(),
                    "port": {"type": "integer", "minimum": 1, "maximum": 65535}
                },
                "required": ["provider"],
                "additionalProperties": false
            }),
            true,
            false,
        ),
        tool(
            "sandbox_desktop",
            "A sandbox's graphical desktop, where the provider has one: read its status, install or start it, make a temporary link to watch it, or revoke every link. It cannot click or type.",
            json!({
                "type": "object",
                "properties": {
                    "provider": provider_property(),
                    "id": sandbox_id_property(),
                    "action": {"type": "string", "enum": ["status", "install", "start", "link", "revoke"], "description": "Default status"},
                    "width": {"type": "integer", "minimum": 800, "maximum": 2560, "description": "For start"},
                    "height": {"type": "integer", "minimum": 600, "maximum": 1600, "description": "For start"},
                    "control": {"type": "boolean", "description": "For link: whoever opens it can also click and type. Default false, view only"},
                    "ttl": {"type": "integer", "minimum": 60, "maximum": 86400, "description": "For link: seconds it can be opened; default 3600"}
                },
                "required": ["provider"],
                "additionalProperties": false
            }),
            false,
            false,
        ),
        tool(
            "sandbox_stop",
            "Stop a sandbox, ending compute while keeping its disk where the provider does. Reversible with the provider's own start.",
            json!({
                "type": "object",
                "properties": {"provider": provider_property(), "id": sandbox_id_property()},
                "required": ["provider"],
                "additionalProperties": false
            }),
            false,
            false,
        ),
        tool(
            "sandbox_delete",
            "Delete a sandbox and its disk permanently. Only after the user asked for it.",
            json!({
                "type": "object",
                "properties": {"provider": provider_property(), "id": sandbox_id_property()},
                "required": ["provider"],
                "additionalProperties": false
            }),
            false,
            true,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn definitions_cover_every_tool_once_with_valid_schemas() {
        let definitions = definitions();
        assert_eq!(definitions.len(), TOOL_NAMES.len());
        let mut names = std::collections::HashSet::new();
        for definition in &definitions {
            let name = definition["name"].as_str().unwrap();
            assert!(TOOL_NAMES.contains(&name), "{name} is not in TOOL_NAMES");
            assert!(names.insert(name.to_owned()), "{name} is duplicated");
            assert_eq!(definition["inputSchema"]["type"], "object");
            assert!(definition["description"].as_str().unwrap().len() > 30);
        }
        assert!(TOOL_NAMES.iter().all(|name| names.contains(*name)));
        let delete = definitions
            .iter()
            .find(|definition| definition["name"] == "sandbox_delete")
            .unwrap();
        assert_eq!(delete["annotations"]["destructiveHint"], true);
        let providers = definitions
            .iter()
            .find(|definition| definition["name"] == "sandbox_list")
            .unwrap();
        assert!(providers["inputSchema"]["properties"]["provider"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("instabox")));
    }

    #[test]
    fn the_guide_names_every_tool_and_provider() {
        let guide = documentation_text();
        for name in TOOL_NAMES {
            assert!(guide.contains(name), "the guide should mention {name}");
        }
        for provider in ProviderId::ALL {
            assert!(guide.contains(provider.id()));
        }
        assert!(guide.contains("Settings -> Sandbox Providers"));
    }
}
