//! Headless context composition audit (`native-code context audit`).
//!
//! Reports what Native Code would inject for one harness turn, how large each
//! component is in characters and estimated tokens, and — when `probe` is on —
//! the live MCP tool schemas versus the compact gateway's fixed cost. It never
//! prints credentials or literal tool schemas, only counts and sizes.
use crate::bot;
use crate::context::estimate_tokens;
use crate::control::{self, ControlPrefs, ControlRoots};
use crate::mcp_gateway;
use crate::mcp_registry;
use crate::provider::Kind;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const HELP: &str = r#"Native Code context audit
Usage:
  native-code context audit --json '{"dataDir":"...","cwd":"...","harness":"claude|codex|pi|omp|opencode|acp","probe":false,"botRoot":"..."}'
  native-code context audit --input audit.json
`probe:true` connects to enabled MCP servers to measure their live tools/list
schemas (Vault references fail outside the running app). `botRoot` points at a
Bot folder (SOUL.md, MEMORY.md, DIARY.md) to measure prompt savings.
"#;

fn size(text: &str) -> Value {
    json!({
        "chars": text.chars().count(),
        "tokens": estimate_tokens(text),
    })
}

fn parse_harness(id: &str) -> Result<(Kind, bool, &'static str), String> {
    let trimmed = id.trim().to_ascii_lowercase();
    Ok(match trimmed.as_str() {
        "claude" => (Kind::Claude, false, "native_tool_search"),
        "codex" => (Kind::Codex, false, "native_tool_search"),
        "opencode" | "opencode-v2" => (Kind::OpenCode, false, "native_codemode"),
        "pi" => (Kind::Pi, true, "gateway"),
        "omp" => (Kind::Omp, true, "gateway"),
        "acp" | "cursor" | "acp-v1" => (Kind::Cursor, true, "gateway"),
        "custom-acp" => (Kind::Cursor, true, "direct"),
        other => {
            return Err(format!(
                "Unknown harness '{other}'. Use claude, codex, opencode, pi, omp, acp or custom-acp."
            ));
        }
    })
}

fn probe_server(def: &mcp_registry::McpServerDef) -> Value {
    let timeout = Duration::from_millis(
        def.timeout_ms
            .unwrap_or(mcp_registry::DEFAULT_TIMEOUT_MS)
            .min(20_000),
    );
    let result = mcp_registry::resolve_transport(&def.transport)
        .and_then(|transport| mcp_registry::fetch_tools(&transport, timeout));
    match result {
        Ok(tools) => {
            let encoded = serde_json::to_string(&tools).unwrap_or_default();
            json!({
                "name": def.name,
                "ok": true,
                "tools": tools.len(),
                "schemaChars": encoded.chars().count(),
                "schemaTokens": estimate_tokens(&encoded),
            })
        }
        Err(error) => json!({
            "name": def.name,
            "ok": false,
            "error": error,
        }),
    }
}

fn bot_audit(bot_root: &Path) -> Result<Value, String> {
    if !bot_root.is_dir() {
        return Err(format!("Bot folder not found: {}", bot_root.display()));
    }
    let memory = std::fs::read_to_string(bot_root.join("MEMORY.md")).unwrap_or_default();
    let prompt_memory = crate::bot::memory::within_budget(&memory);
    let soul = std::fs::read_to_string(bot_root.join("SOUL.md")).unwrap_or_default();
    let soul_trimmed = soul.trim();
    let soul_chars = soul_trimmed.chars().count();
    let soul_effective = if soul_chars > bot::MAX_SOUL_CHARS {
        let mut out: String = soul_trimmed.chars().take(bot::MAX_SOUL_CHARS).collect();
        out.push_str("\n… (soul truncated)");
        out
    } else {
        soul_trimmed.to_owned()
    };
    let diary = bot::diary::context_for_dir(bot_root);
    let topics = std::fs::read_dir(bot_root.join("memory"))
        .ok()
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| {
                    entry
                        .path()
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
                })
                .count()
        })
        .unwrap_or(0);
    let saved_chars = memory
        .chars()
        .count()
        .saturating_sub(prompt_memory.chars().count());
    Ok(json!({
        "soul": {
            "rawChars": soul_chars,
            "promptChars": soul_effective.chars().count(),
            "promptTokens": estimate_tokens(&soul_effective),
            "truncated": soul_chars > bot::MAX_SOUL_CHARS,
        },
        "memory": {
            "rawChars": memory.chars().count(),
            "rawTokens": estimate_tokens(&memory),
            "promptChars": prompt_memory.chars().count(),
            "promptTokens": estimate_tokens(&prompt_memory),
            "savedChars": saved_chars,
            "savedTokens": estimate_tokens(&memory).saturating_sub(estimate_tokens(&prompt_memory)),
        },
        "diary": {
            "promptChars": diary.chars().count(),
            "promptTokens": estimate_tokens(&diary),
        },
        "topicFiles": topics,
    }))
}

/// Runs the audit described by `input`.
pub fn audit(input: &Value) -> Result<Value, String> {
    let data_dir = input["dataDir"]
        .as_str()
        .map(PathBuf::from)
        .ok_or("Provide dataDir (the Native Code app data folder)")?;
    let cwd = input["cwd"]
        .as_str()
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let probe = input["probe"].as_bool().unwrap_or(false);
    let registry_path = mcp_registry::path_for_data(&data_dir);
    let registry = mcp_registry::load_at(&registry_path)?;
    let active = registry.active_servers();
    let lazy_enabled = active
        .iter()
        .filter(|server| server.tool_loading.is_lazy())
        .count();
    let eager = active.len().saturating_sub(lazy_enabled);

    let mut result = json!({
        "dataDir": data_dir,
        "cwd": cwd,
        "registry": {
            "path": registry_path,
            "enabled": registry.enabled,
            "lazyTools": registry.lazy_tools,
            "version": registry.version,
            "activeServers": active.len(),
            "lazyServers": lazy_enabled,
            "eagerServers": eager,
            "servers": active.iter().map(mcp_registry::public_json).collect::<Vec<_>>(),
        },
        "gateway": {
            "metaTools": mcp_gateway::meta_tools().len(),
            "metaChars": serde_json::to_string(&mcp_gateway::meta_tools()).map(|text| text.chars().count()).unwrap_or(0),
            "metaTokens": serde_json::to_string(&mcp_gateway::meta_tools()).map(|text| estimate_tokens(&text)).unwrap_or(0),
        },
    });

    if let Some(harness) = input["harness"].as_str() {
        let (kind, allow_gateway, default_mode) = parse_harness(harness)?;
        let mut prefs = ControlPrefs::default();
        if let Some(global) = input["globalInstructions"].as_str() {
            prefs.global_instructions = global.to_owned();
        }
        if let Some(project) = input["projectInstructions"].as_bool() {
            prefs.project_instructions = project;
        }
        if let Some(disabled) = input["disabledSkillPaths"].as_array() {
            prefs.disabled_skill_paths = disabled
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
        }
        let control = control::prepare_turn_with(
            kind,
            &cwd.to_string_lossy(),
            &[],
            &prefs,
            ControlRoots {
                registry: Some(&registry_path),
                library: input["skillsLibrary"].as_str().map(Path::new),
                data_dir: Some(&data_dir),
            },
            false,
        );
        // The CLI has no unlocked Vault, so `prepare_turn_with` skips servers
        // with unresolved `vault:` refs. Keep them in the budget with
        // placeholder transports so the report matches the app's real registry.
        let mut unresolved = Vec::new();
        let mut audit_servers = Vec::with_capacity(active.len());
        for def in &active {
            match mcp_registry::resolve_transport(&def.transport) {
                Ok(transport) => {
                    audit_servers.push(control::ControlMcpServer::from_def(def, transport))
                }
                Err(error) => {
                    unresolved.push(json!({"name": def.name, "error": error}));
                    let placeholder = match &def.transport {
                        mcp_registry::McpTransport::Stdio {
                            command,
                            args,
                            env,
                            cwd,
                        } => mcp_registry::ResolvedTransport::Stdio {
                            command: command.clone(),
                            args: args.clone(),
                            env: env
                                .keys()
                                .map(|key| (key.clone(), "unresolved:vault".into()))
                                .collect(),
                            cwd: cwd.clone(),
                        },
                        mcp_registry::McpTransport::Http { url, headers } => {
                            mcp_registry::ResolvedTransport::Http {
                                url: url.clone(),
                                headers: headers
                                    .keys()
                                    .map(|key| (key.clone(), "unresolved:vault".into()))
                                    .collect(),
                            }
                        }
                    };
                    audit_servers.push(control::ControlMcpServer::from_def(def, placeholder));
                }
            }
        }
        let mut audit_control = control.clone();
        audit_control.mcp = audit_servers;
        audit_control.lazy_mcp = registry.lazy_tools;
        let mut warnings = control.warnings.clone();
        for row in &unresolved {
            warnings.push(format!(
                "MCP server {} unresolved in this headless process (Vault locked); counted with placeholder credentials",
                row["name"].as_str().unwrap_or("?")
            ));
        }
        let executable = std::env::current_exe().ok();
        let delivery = mcp_gateway::deliver(
            &audit_control,
            executable.as_deref(),
            allow_gateway && default_mode != "direct",
        );
        let mode = if delivery.fallback.is_none() && !delivery.lazy.is_empty() {
            if allow_gateway && default_mode != "direct" {
                "gateway"
            } else {
                default_mode
            }
        } else if allow_gateway && default_mode == "gateway" {
            "direct"
        } else {
            default_mode
        };
        let gateway_instructions = if delivery.lazy.is_empty() {
            String::new()
        } else {
            mcp_gateway::gateway_instructions(&delivery.lazy)
        };
        let catalog = control::skills_catalog(&control.skills);
        result["control"] = json!({
            "harness": harness,
            "delivery": mode,
            "gatewayActive": delivery.config.is_some() && !delivery.lazy.is_empty(),
            "fallback": delivery.fallback,
            "warnings": warnings,
            "unresolvedServers": unresolved,
            "instructions": size(&control.instructions),
            "effectiveInstructions": size(&delivery.instructions),
            "gatewayInstructions": size(&gateway_instructions),
            "skills": {
                "count": control.skills.len(),
                "catalogChars": catalog.chars().count(),
                "catalogTokens": estimate_tokens(&catalog),
            },
            "mcp": {
                "total": audit_control.mcp.len(),
                "deferred": delivery.lazy.len(),
                "direct": delivery.servers.len(),
            },
        });
    }

    if let Some(bot_root) = input["botRoot"].as_str() {
        result["bot"] = bot_audit(Path::new(bot_root))?;
    }

    if probe {
        let probed: Vec<Value> = std::thread::scope(|scope| {
            let handles: Vec<_> = active
                .iter()
                .map(|server| {
                    let server = server.clone();
                    scope.spawn(move || probe_server(&server))
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| {
                    handle
                        .join()
                        .unwrap_or_else(|_| json!({"ok": false, "error": "probe task panicked"}))
                })
                .collect()
        });
        let schema_chars: usize = probed
            .iter()
            .filter_map(|row| row["schemaChars"].as_u64())
            .map(|value| value as usize)
            .sum();
        let schema_tokens: u64 = probed
            .iter()
            .filter_map(|row| row["schemaTokens"].as_u64())
            .sum();
        let gateway_meta_chars: u64 = result["gateway"]["metaChars"].as_u64().unwrap_or(0);
        let gateway_meta_tokens: u64 = result["gateway"]["metaTokens"].as_u64().unwrap_or(0);
        let note = "Vault references cannot be resolved outside the running app; those servers report ok:false.";
        let mut summary = json!({
            "servers": probed,
            "directSchemaChars": schema_chars,
            "directSchemaTokens": schema_tokens,
            "gatewayMetaChars": gateway_meta_chars,
            "gatewayMetaTokens": gateway_meta_tokens,
            "note": note,
        });
        match result["control"]["delivery"].as_str() {
            Some("gateway") if lazy_enabled > 0 => {
                let note_tokens: u64 = result["control"]["gatewayInstructions"]["tokens"]
                    .as_u64()
                    .unwrap_or(0);
                let cost = gateway_meta_tokens.saturating_add(note_tokens);
                summary["savingTokensVsGateway"] = json!(schema_tokens.saturating_sub(cost));
                summary["savingCharsVsGateway"] =
                    json!((schema_chars as u64).saturating_sub(gateway_meta_chars));
            }
            Some("native_tool_search" | "native_codemode") => {
                summary["deferrableSchemaTokens"] = json!(schema_tokens);
                summary["savingTokensVsGateway"] = Value::Null;
            }
            _ => {}
        }
        result["probe"] = summary;
    }

    Ok(json!({"ok": true, "result": result}))
}

/// CLI entry point for `native-code context ...`.
pub fn client(args: &[String]) -> Result<Value, String> {
    if args
        .first()
        .is_none_or(|arg| matches!(arg.as_str(), "help" | "--help" | "-h"))
    {
        return Ok(json!({"help": HELP}));
    }
    if args[0] != "audit" {
        return Err(format!(
            "Unknown context command '{}'. Run `native-code context help`.",
            args[0]
        ));
    }
    let mut input = json!({});
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--json" => {
                index += 1;
                let raw = args.get(index).ok_or("--json needs JSON")?;
                input = serde_json::from_str(raw).map_err(|e| e.to_string())?;
            }
            "--input" => {
                index += 1;
                let path = args.get(index).ok_or("--input needs a path")?;
                let raw = if path == "-" {
                    use std::io::Read;
                    let mut text = String::new();
                    std::io::stdin()
                        .take(1_048_577)
                        .read_to_string(&mut text)
                        .map_err(|e| e.to_string())?;
                    text
                } else {
                    std::fs::read_to_string(path).map_err(|e| e.to_string())?
                };
                if raw.len() > 1_048_576 {
                    return Err("Input too large".into());
                }
                input = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            }
            "--data-dir" => {
                index += 1;
                input["dataDir"] = json!(args.get(index).ok_or("--data-dir needs a path")?);
            }
            "--cwd" => {
                index += 1;
                input["cwd"] = json!(args.get(index).ok_or("--cwd needs a path")?);
            }
            "--harness" => {
                index += 1;
                input["harness"] = json!(args.get(index).ok_or("--harness needs a name")?);
            }
            "--bot-root" => {
                index += 1;
                input["botRoot"] = json!(args.get(index).ok_or("--bot-root needs a path")?);
            }
            "--probe" => input["probe"] = json!(true),
            raw if raw.starts_with('{') => {
                input = serde_json::from_str(raw).map_err(|e| e.to_string())?;
            }
            other => return Err(format!("Unknown context argument: {other}")),
        }
        index += 1;
    }
    audit(&input)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_registry(data: &Path, lazy: &str, extra_eager: bool) {
        let mut servers = vec![json!({
            "name": lazy,
            "enabled": true,
            "transport": {
                "type": "stdio",
                "command": "docker",
                "args": ["run", lazy],
                "env": {"MODE": "test"}
            }
        })];
        if extra_eager {
            servers.push(json!({
                "name": "eager-http",
                "enabled": true,
                "transport": {"type": "http", "url": "http://127.0.0.1:9/mcp"},
                "toolLoading": "eager"
            }));
        }
        std::fs::write(
            mcp_registry::path_for_data(data),
            serde_json::to_string_pretty(
                &json!({"version": 1, "enabled": true, "servers": servers}),
            )
            .unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn audit_reports_delivery_modes_catalog_and_memory_savings() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let project = root.path().join("project");
        let bot_root = root.path().join("bot");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(project.join(".agents/skills/review")).unwrap();
        std::fs::create_dir_all(&bot_root).unwrap();
        std::fs::write(project.join("AGENTS.md"), "Project rules for audit.\n").unwrap();
        std::fs::write(
            project.join(".agents/skills/review/SKILL.md"),
            "---\nname: review\ndescription: Review changes carefully\n---\nBody",
        )
        .unwrap();
        // Near-duplicate memory facts collapse; the newest survives.
        std::fs::write(
            bot_root.join("MEMORY.md"),
            "# Notes\n- 2026-12-01 · User prefers concise answers in Spanish for reviews\n- 2026-12-02 · User prefers concise answers in Spanish for reviews now\n- 2026-12-03 · Deploy target is staging\n",
        )
        .unwrap();
        std::fs::write(
            bot_root.join("SOUL.md"),
            "s".repeat(bot::MAX_SOUL_CHARS + 200),
        )
        .unwrap();
        std::fs::write(
            bot_root.join("DIARY.md"),
            "## 2026-12-02\n- 10:00 · Continued the review\n",
        )
        .unwrap();
        write_registry(&data, "coolify", true);

        let pi = audit(&json!({
            "dataDir": data,
            "cwd": project,
            "harness": "pi",
            "botRoot": bot_root,
        }))
        .unwrap()["result"]
            .clone();
        assert_eq!(pi["control"]["delivery"], "gateway");
        assert_eq!(pi["control"]["mcp"]["deferred"], 1);
        assert_eq!(pi["control"]["mcp"]["direct"], 2, "eager + gateway");
        assert_eq!(pi["control"]["gatewayActive"], true);
        assert!(
            pi["control"]["effectiveInstructions"]["tokens"]
                .as_u64()
                .unwrap()
                > pi["control"]["instructions"]["tokens"].as_u64().unwrap()
        );
        assert!(pi["control"]["skills"]["count"].as_u64().unwrap() >= 1);
        assert!(pi["control"]["skills"]["catalogChars"].as_u64().unwrap() < 16 * 1024);
        assert_eq!(pi["bot"]["soul"]["truncated"], true);
        assert!(pi["bot"]["memory"]["savedChars"].as_u64().unwrap() > 0);
        assert!(pi["bot"]["memory"]["savedTokens"].as_u64().unwrap() > 0);

        let claude = audit(&json!({
            "dataDir": data,
            "cwd": project,
            "harness": "claude",
        }))
        .unwrap()["result"]
            .clone();
        assert_eq!(claude["control"]["delivery"], "native_tool_search");
        assert_eq!(claude["control"]["gatewayActive"], false);
        assert_eq!(claude["control"]["mcp"]["deferred"], 0);

        let opencode = audit(&json!({
            "dataDir": data,
            "cwd": project,
            "harness": "opencode",
        }))
        .unwrap()["result"]
            .clone();
        assert_eq!(opencode["control"]["delivery"], "native_codemode");
        assert_eq!(opencode["control"]["gatewayActive"], false);

        // CLI parsing uses the same engine.
        let via_cli = client(&[
            "audit".into(),
            "--data-dir".into(),
            data.to_string_lossy().into_owned(),
            "--cwd".into(),
            project.to_string_lossy().into_owned(),
            "--harness".into(),
            "pi".into(),
        ])
        .unwrap();
        assert_eq!(via_cli["ok"], true);
        assert_eq!(via_cli["result"]["control"]["delivery"], "gateway");
        assert!(client(&["help".into()]).unwrap()["help"]
            .as_str()
            .unwrap()
            .contains("context audit"));
        assert!(client(&["bogus".into()]).is_err());
    }

    #[test]
    fn headless_audit_counts_vault_referencing_servers_without_resolving_secrets() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            mcp_registry::path_for_data(root.path()),
            serde_json::to_string_pretty(&json!({
                "version": 1,
                "enabled": true,
                "servers": [{
                    "name": "coolify",
                    "enabled": true,
                    "transport": {
                        "type": "stdio",
                        "command": "docker",
                        "args": ["run", "coolify"],
                        "env": {"API_TOKEN": "vault:coolify-token"}
                    }
                }]
            }))
            .unwrap(),
        )
        .unwrap();
        let result = audit(&json!({
            "dataDir": root.path(),
            "cwd": root.path(),
            "harness": "pi",
        }))
        .unwrap()["result"]
            .clone();
        assert_eq!(result["control"]["delivery"], "gateway");
        assert_eq!(result["control"]["mcp"]["total"], 1);
        assert_eq!(result["control"]["mcp"]["deferred"], 1);
        assert_eq!(result["control"]["gatewayActive"], true);
        assert_eq!(
            result["control"]["unresolvedServers"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(result["control"]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning.as_str().unwrap_or("").contains("Vault locked")));
        // The staged gateway config never contains the Vault reference value.
        let mcp_root = root.path().join("control").join("mcp");
        for entry in std::fs::read_dir(&mcp_root).unwrap().flatten() {
            let config = entry.path().join("config.json");
            if config.exists() {
                let text = std::fs::read_to_string(config).unwrap();
                assert!(!text.contains("coolify-token"));
                assert!(text.contains("NATIVE_CODE_MCP_COOLIFY_ENV_0"));
            }
        }
    }

    #[test]
    fn probe_measures_live_schemas_and_gateway_savings() {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for stream in listener.incoming().take(3).flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                let _ = reader.read_line(&mut request_line);
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(value) = lower.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap_or(0);
                    }
                    if line == "\n" || line == "\r\n" {
                        break;
                    }
                }
                let mut body = vec![0u8; length];
                let _ = reader.read_exact(&mut body);
                let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let method = value["method"].as_str().unwrap_or("");
                let (status, payload) = if method == "initialize" {
                    (
                        "200 OK",
                        json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"audit","version":"1"}}}).to_string(),
                    )
                } else if method == "tools/list" {
                    let tools: Vec<Value> = (0..40)
                        .map(|index| {
                            json!({
                                "name": format!("tool_{index}"),
                                "description": "A reasonably sized tool description used to measure schema budgets across many deferred tools",
                                "inputSchema": {
                                    "type": "object",
                                    "properties": {
                                        "query": {"type": "string", "description": "Search terms to match in the workspace"},
                                        "limit": {"type": "integer", "description": "Maximum number of results to return"},
                                        "cursor": {"type": "string", "description": "Opaque pagination cursor from the previous call"}
                                    },
                                    "required": ["query"]
                                }
                            })
                        })
                        .collect();
                    (
                        "200 OK",
                        json!({"jsonrpc":"2.0","id":2,"result":{"tools":tools}}).to_string(),
                    )
                } else {
                    ("202 Accepted", String::new())
                };
                let mut stream = stream;
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                        payload.len()
                    )
                    .as_bytes(),
                );
            }
        });
        let root = tempfile::tempdir().unwrap();
        let data = root.path();
        std::fs::write(
            mcp_registry::path_for_data(data),
            serde_json::to_string_pretty(&json!({
                "version": 1,
                "enabled": true,
                "servers": [{
                    "name": "audit-http",
                    "enabled": true,
                    "transport": {"type": "http", "url": format!("http://{addr}/mcp")}
                }]
            }))
            .unwrap(),
        )
        .unwrap();
        let pi = audit(&json!({
            "dataDir": data,
            "cwd": data,
            "harness": "pi",
            "probe": true,
        }))
        .unwrap()["result"]
            .clone();
        let probe = &pi["probe"];
        assert_eq!(probe["servers"][0]["ok"], true, "{probe}");
        assert_eq!(probe["servers"][0]["tools"], 40);
        assert!(probe["servers"][0]["schemaChars"].as_u64().unwrap() > 5_000);
        assert!(probe["directSchemaTokens"].as_u64().unwrap() > 100);
        assert!(probe["gatewayMetaTokens"].as_u64().unwrap() > 0);
        assert!(probe["savingTokensVsGateway"].as_u64().unwrap() > 0);

        let claude = audit(&json!({
            "dataDir": data,
            "cwd": data,
            "harness": "claude",
            "probe": false,
        }))
        .unwrap()["result"]
            .clone();
        assert_eq!(claude["control"]["delivery"], "native_tool_search");
        let _ = server.join();
    }
}
