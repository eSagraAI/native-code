//! The subcommands agents reach their tools through. Every executable that
//! starts agents, the desktop app and the remote host, answers to them.
/// Runs a bridge or MCP subcommand when `args[0]` names one. Returns the
/// process exit code, or `None` when the arguments name something else.
pub fn run(args: &[String]) -> Option<i32> {
    let command = args.first()?.as_str();
    let rest = args.get(1..).unwrap_or(&[]);
    Some(match command {
        "visual-mcp" => mcp(crate::visual_bridge::mcp_stdio),
        "interact-mcp" => mcp(crate::interact::mcp_stdio),
        "app-mcp" => mcp(crate::bot::bridge::mcp_stdio),
        "mcp-bridge" => mcp(crate::mcp_bridge::mcp_stdio),
        "mcp-gateway" => status(crate::mcp_gateway::mcp_stdio(rest)),
        "mcp" => status(crate::external_bridge::mcp_main(rest)),
        "run" | "send" | "wait" | "status" | "stop" | "export" | "automations" | "inbox" => {
            crate::headless_cli::cli_main(command, rest)
        }
        "browser-mcp" => mcp(crate::browser_bridge::mcp_stdio),
        "sandbox-mcp" => mcp(crate::sandbox_bridge::mcp_stdio),
        "computer-mcp" => mcp(crate::computer_bridge::mcp_stdio),
        "vault-mcp" => mcp(crate::vault_bridge::mcp_stdio),
        "email-mcp" => mcp(crate::email_bridge::mcp_stdio),
        "image-mcp" => mcp(crate::image_bridge::mcp_stdio),
        "web-mcp" => mcp(crate::web_bridge::mcp_stdio),
        "connectors-mcp" => mcp(crate::connectors_bridge::mcp_stdio),
        "connectors" => text_client(crate::connectors_bridge::client(rest)),
        "webhooks" => text_client(crate::webhooks_bridge::client(rest)),
        "telegram" => text_client(crate::telegram_bridge::client(rest)),
        "computer" => text_client(crate::computer_bridge::client(rest)),
        "sandbox" => text_client(crate::sandbox_bridge::client(rest)),
        "vault" => text_client(crate::vault_bridge::client(rest)),
        "email" => text_client(crate::email_bridge::client(rest)),
        "image" => text_client(crate::image_bridge::client(rest)),
        "web" => text_client(crate::web_bridge::client(rest)),
        "browser" => text_client(crate::browser_bridge::client(rest)),
        "visual" => json_client(crate::visual_bridge::client(rest)),
        "interact" => text_client(crate::interact::client(rest)),
        "artifact" => json_client(crate::visual_bridge::artifact_client(rest)),
        "app" => json_client(crate::bot::bridge::client(rest)),
        "context" => json_client(crate::context_audit::client(rest)),
        _ => return None,
    })
}

fn status(result: Result<(), String>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

fn mcp(server: fn() -> Result<(), String>) -> i32 {
    status(server())
}

pub fn text_client(result: Result<serde_json::Value, String>) -> i32 {
    match result {
        Ok(value) => {
            if let Some(text) = value.get("text").and_then(serde_json::Value::as_str) {
                println!("{text}");
            } else if let Some(help) = value.get("help").and_then(serde_json::Value::as_str) {
                println!("{help}");
            } else if let Some(guide) = value.get("guide").and_then(serde_json::Value::as_str) {
                println!("{guide}");
            } else {
                println!("{value}");
            }
            0
        }
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

fn json_client(result: Result<serde_json::Value, String>) -> i32 {
    match result {
        Ok(value) => {
            println!("{value}");
            if value.get("ok") == Some(&serde_json::Value::Bool(false)) {
                1
            } else {
                0
            }
        }
        Err(error) => {
            println!("{}", serde_json::json!({"ok":false,"error":error}));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_results_map_to_exit_codes() {
        assert_eq!(status(Ok(())), 0);
        assert_eq!(status(Err("x".into())), 1);
        assert_eq!(mcp(|| Ok(())), 0);
        assert_eq!(mcp(|| Err("x".into())), 1);
        assert_eq!(text_client(Ok(serde_json::json!({"text":"ok"}))), 0);
        assert_eq!(text_client(Ok(serde_json::json!({"help":"help"}))), 0);
        assert_eq!(text_client(Err("x".into())), 1);
        assert_eq!(json_client(Ok(serde_json::json!({"ok":true}))), 0);
        assert_eq!(json_client(Ok(serde_json::json!({"ok":false}))), 1);
        assert_eq!(json_client(Err("x".into())), 1);
    }
}
