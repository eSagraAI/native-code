//! Command-line entry points: bridge subcommands (MCP/CLI clients) and the
//! desktop launch flags. Kept apart from `main.rs` so dispatch is table-driven
//! and launch parsing is unit-testable without starting GPUI.
use std::path::PathBuf;

pub(crate) const HELP: &str = "native-code [--cwd PATH] [--dev-data | --native-code-data | --native-code-db PATH | --legacy-data | --legacy-db PATH]\nDevelopment builds use a separate database; release builds use the installed Native Code database.\n--dev-data opens an isolated development database under Native Code Development.\n--native-code-data opens the installed desktop database (ai.esagra.nativecode/native-code.db).\n--native-code-db PATH opens a specific desktop database.\n--legacy-data opens the legacy desktop database from the original app.\n--legacy-db PATH opens a specific legacy-schema database.\n--fixture, --chat-fixture, --activity-fixture, --visual-fixture, --artifact-fixture and --todo-fixture add local samples to isolated development data only.\nvisual docs prints the native visual SDK reference.\nvisual check/show --input FILE validates or publishes native session visuals.\nartifact docs prints the artifact guide; artifact publish/update publish into a live session.\nvisual-mcp runs the session visual and artifact tool server over standard input/output.\nmcp serve runs the external MCP server (threads and Bots) over standard input/output; see docs/MCP.md.\nrun <prompt>, send <session> <prompt>, wait <session>, status, stop <session>, export <session> [dir] and automations run <id> drive the running app through the same grant file (see docs/CLI.md and `<command> --help`).\ninbox list, allow, deny, dismiss, choose and answer read and resolve what waits on the user (see docs/INBOX.md).\nbot-desktop status, build, start, stop, restart and remove manage the Linux desktops Bots work in (see docs/BOT_DESKTOPS.md).\nwebhooks docs prints the incoming webhooks agent guide; webhooks <action> forwards webhooks.* app actions.\n--check-data validates and lists the selected store read-only, then exits.";

/// Runs a bridge or MCP subcommand when `args[0]` names one. Returns the
/// process exit code, or `None` when the arguments belong to the desktop app.
/// `sandbox_root` is only invoked for the `sandbox` client so other commands
/// keep the previous launch path untouched.
pub(crate) fn run_bridge(args: &[String], sandbox_root: fn() -> PathBuf) -> Option<i32> {
    let command = args.first()?.as_str();
    let rest = args.get(1..).unwrap_or(&[]);
    Some(match command {
        "visual-mcp" => mcp(native_code_core::visual_bridge::mcp_stdio),
        "interact-mcp" => mcp(native_code_core::interact::mcp_stdio),
        "app-mcp" => mcp(native_code_core::bot::bridge::mcp_stdio),
        "mcp-gateway" => status(native_code_core::mcp_gateway::mcp_stdio(rest)),
        "mcp" => status(native_code_core::external_bridge::mcp_main(rest)),
        "run" | "send" | "wait" | "status" | "stop" | "export" | "automations" | "inbox" => {
            native_code_core::headless_cli::cli_main(command, rest)
        }
        "browser-mcp" => mcp(native_code_core::browser_bridge::mcp_stdio),
        "sandbox-mcp" => mcp(native_code_core::sandbox_bridge::mcp_stdio),
        "computer-mcp" => mcp(native_code_core::computer_bridge::mcp_stdio),
        "vault-mcp" => mcp(native_code_core::vault_bridge::mcp_stdio),
        "email-mcp" => mcp(native_code_core::email_bridge::mcp_stdio),
        "image-mcp" => mcp(native_code_core::image_bridge::mcp_stdio),
        "web-mcp" => mcp(native_code_core::web_bridge::mcp_stdio),
        "connectors-mcp" => mcp(native_code_core::connectors_bridge::mcp_stdio),
        "connectors" => text_client(native_code_core::connectors_bridge::client(rest)),
        "webhooks" => text_client(native_code_core::webhooks_bridge::client(rest)),
        "telegram" => text_client(native_code_core::telegram_bridge::client(rest)),
        "sandbox" => text_client(native_code_core::sandbox_bridge::client_auto(
            rest,
            &sandbox_root(),
        )),
        "bot-desktop" => text_client(native_code_core::desktops::client(
            rest,
            &sandbox_root().with_file_name("desktops"),
        )),
        "computer" => text_client(native_code_core::computer_bridge::client(rest)),
        "vault" => text_client(native_code_core::vault_bridge::client(rest)),
        "email" => text_client(native_code_core::email_bridge::client(rest)),
        "image" => text_client(native_code_core::image_bridge::client(rest)),
        "web" => text_client(native_code_core::web_bridge::client(rest)),
        "browser" => text_client(native_code_core::browser_bridge::client(rest)),
        "visual" => json_client(native_code_core::visual_bridge::client(rest)),
        "interact" => text_client(native_code_core::interact::client(rest)),
        "artifact" => json_client(native_code_core::visual_bridge::artifact_client(rest)),
        "app" => json_client(native_code_core::bot::bridge::client(rest)),
        "context" => json_client(native_code_core::context_audit::client(rest)),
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

fn text_client(result: Result<serde_json::Value, String>) -> i32 {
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

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LaunchOptions {
    pub fixture: bool,
    pub chat_fixture: bool,
    pub activity_fixture: bool,
    pub visual_fixture: bool,
    pub artifact_fixture: bool,
    pub todo_fixture: bool,
    #[cfg(debug_assertions)]
    pub dock_fixture: bool,
    #[cfg(debug_assertions)]
    pub interactions_fixture: bool,
    /// Development stays separate; release builds use the installed app's data.
    pub use_desktop: bool,
    pub desktop_db: PathBuf,
    pub check_data: bool,
    pub explicit_cwd: bool,
    pub cwd: PathBuf,
}

impl LaunchOptions {
    pub(crate) fn new(cwd: PathBuf, use_desktop: bool, desktop_db: PathBuf) -> Self {
        Self {
            fixture: false,
            chat_fixture: false,
            activity_fixture: false,
            visual_fixture: false,
            artifact_fixture: false,
            todo_fixture: false,
            #[cfg(debug_assertions)]
            dock_fixture: false,
            #[cfg(debug_assertions)]
            interactions_fixture: false,
            use_desktop,
            desktop_db,
            check_data: false,
            explicit_cwd: false,
            cwd,
        }
    }

    pub(crate) fn any_fixture(&self) -> bool {
        let any = self.fixture
            || self.chat_fixture
            || self.activity_fixture
            || self.visual_fixture
            || self.artifact_fixture
            || self.todo_fixture;
        #[cfg(debug_assertions)]
        {
            any || self.dock_fixture || self.interactions_fixture
        }
        #[cfg(not(debug_assertions))]
        {
            any
        }
    }
}

pub(crate) enum LaunchAction {
    Help,
    Run(LaunchOptions),
}

/// Parses the desktop launch flags. Missing path arguments and unknown options
/// return an error for the caller to report and exit with status 2 instead of
/// panicking.
pub(crate) fn parse_launch_args(
    args: impl IntoIterator<Item = String>,
    mut options: LaunchOptions,
) -> Result<LaunchAction, String> {
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--fixture" => options.fixture = true,
            "--chat-fixture" => options.chat_fixture = true,
            "--activity-fixture" => options.activity_fixture = true,
            "--visual-fixture" => options.visual_fixture = true,
            "--artifact-fixture" => options.artifact_fixture = true,
            "--todo-fixture" => options.todo_fixture = true,
            #[cfg(debug_assertions)]
            "--dock-fixture" => options.dock_fixture = true,
            #[cfg(debug_assertions)]
            "--interactions-fixture" => options.interactions_fixture = true,
            "--dev-data" => options.use_desktop = false,
            "--native-code-data" => {
                options.use_desktop = true;
                options.desktop_db = native_code_core::store::desktop_database();
            }
            "--native-code-db" => {
                options.use_desktop = true;
                options.desktop_db =
                    PathBuf::from(args.next().ok_or("--native-code-db needs a path")?);
            }
            "--legacy-data" => {
                options.use_desktop = true;
                options.desktop_db = native_code_core::store::legacy_desktop_database();
            }
            "--legacy-db" => {
                options.use_desktop = true;
                options.desktop_db = PathBuf::from(args.next().ok_or("--legacy-db needs a path")?);
            }
            "--check-data" => options.check_data = true,
            "--cwd" => {
                options.explicit_cwd = true;
                options.cwd = PathBuf::from(args.next().ok_or("--cwd needs a path")?);
            }
            "--help" | "-h" => return Ok(LaunchAction::Help),
            _ => return Err(format!("Unknown option: {arg}")),
        }
    }
    Ok(LaunchAction::Run(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> LaunchOptions {
        LaunchOptions::new(
            PathBuf::from("/work"),
            false,
            PathBuf::from("/db/desktop.db"),
        )
    }

    #[test]
    fn unknown_commands_belong_to_the_desktop_app() {
        assert_eq!(
            run_bridge(&[], || panic!("sandbox root must not be read")),
            None
        );
        assert_eq!(
            run_bridge(&["--version".into()], || panic!(
                "sandbox root must not be read"
            )),
            None
        );
        assert_eq!(
            run_bridge(&["not-a-bridge".into()], || panic!(
                "sandbox root must not be read"
            )),
            None
        );
    }

    #[test]
    fn headless_commands_dispatch_to_the_grant_server_cli() {
        assert_eq!(
            run_bridge(&["run".into(), "--help".into()], || panic!(
                "sandbox root must not be read"
            )),
            Some(0)
        );
        assert_eq!(
            run_bridge(&["automations".into()], || panic!(
                "sandbox root must not be read"
            )),
            Some(0)
        );
        assert_eq!(
            run_bridge(&["thread-notes".into(), "--help".into()], || panic!(
                "sandbox root must not be read"
            )),
            None,
            "thread-notes is no longer a bridge command; it is not a launch flag either"
        );
        assert_eq!(
            run_bridge(&["run".into(), "--json".into()], || panic!(
                "sandbox root must not be read"
            )),
            Some(2)
        );
    }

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

    #[test]
    fn launch_flags_parse_and_missing_paths_are_errors() {
        let parsed = parse_launch_args(
            [
                "--fixture".to_string(),
                "--cwd".to_string(),
                "/repo".to_string(),
                "--native-code-db".to_string(),
                "/data/app.db".to_string(),
            ],
            base(),
        );
        let Ok(LaunchAction::Run(options)) = parsed else {
            panic!("flags should parse");
        };
        assert!(options.fixture);
        assert!(options.any_fixture());
        assert!(options.explicit_cwd);
        assert_eq!(options.cwd, PathBuf::from("/repo"));
        assert!(options.use_desktop);
        assert_eq!(options.desktop_db, PathBuf::from("/data/app.db"));
        assert!(matches!(
            parse_launch_args(["--help".to_string()], base()),
            Ok(LaunchAction::Help)
        ));
        assert_eq!(
            parse_launch_args(["--cwd".to_string()], base())
                .err()
                .as_deref(),
            Some("--cwd needs a path")
        );
        assert_eq!(
            parse_launch_args(["--native-code-db".to_string()], base())
                .err()
                .as_deref(),
            Some("--native-code-db needs a path")
        );
        assert_eq!(
            parse_launch_args(["--bogus".to_string()], base())
                .err()
                .as_deref(),
            Some("Unknown option: --bogus")
        );
    }
}
