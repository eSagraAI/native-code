//! Command-line entry points: bridge subcommands (MCP/CLI clients) and the
//! desktop launch flags. Kept apart from `main.rs` so dispatch is table-driven
//! and launch parsing is unit-testable without starting GPUI.
use native_code_core::bridge_cli::text_client;
use std::path::PathBuf;

pub(crate) const HELP: &str = "native-code [--cwd PATH] [--dev-data | --native-code-data | --native-code-db PATH | --legacy-data | --legacy-db PATH]\nDevelopment builds use a separate database; release builds use the installed Native Code database.\n--dev-data opens an isolated development database under Native Code Development.\n--native-code-data opens the installed desktop database (ai.esagra.nativecode/native-code.db).\n--native-code-db PATH opens a specific desktop database.\n--legacy-data opens the legacy desktop database from the original app.\n--legacy-db PATH opens a specific legacy-schema database.\n--fixture, --chat-fixture, --activity-fixture, --visual-fixture, --artifact-fixture, --todo-fixture, --web-fixture and --jobs-fixture add local samples to isolated development data only.\nvisual docs prints the native visual SDK reference.\nvisual check/show --input FILE validates or publishes native session visuals.\nartifact docs prints the artifact guide; artifact publish/update publish into a live session.\nvisual-mcp runs the session visual and artifact tool server over standard input/output.\nmcp serve runs the external MCP server (threads and Bots) over standard input/output; see docs/MCP.md.\nrun <prompt>, send <session> <prompt>, wait <session>, status, stop <session>, export <session> [dir] and automations run <id> drive the running app through the same grant file (see docs/CLI.md and `<command> --help`).\ninbox list, allow, deny, dismiss, choose and answer read and resolve what waits on the user (see docs/INBOX.md).\nbot-desktop status, build, start, stop, restart and remove manage the Linux desktops Bots work in (see docs/BOT_DESKTOPS.md).\nwebhooks docs prints the incoming webhooks agent guide; webhooks <action> forwards webhooks.* app actions.\n--check-data validates and lists the selected store read-only, then exits.";

/// Runs a bridge or MCP subcommand when `args[0]` names one. Returns the
/// process exit code, or `None` when the arguments belong to the desktop app.
/// `sandbox_root` is only invoked for the clients that keep data there.
pub(crate) fn run_bridge(args: &[String], sandbox_root: fn() -> PathBuf) -> Option<i32> {
    let rest = args.get(1..).unwrap_or(&[]);
    Some(match args.first()?.as_str() {
        "sandbox" => text_client(native_code_core::sandbox_bridge::client_auto(
            rest,
            &sandbox_root(),
        )),
        "bot-desktop" => text_client(native_code_core::desktops::client(
            rest,
            &sandbox_root().with_file_name("desktops"),
        )),
        _ => return native_code_core::bridge_cli::run(args),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LaunchOptions {
    pub fixture: bool,
    pub chat_fixture: bool,
    pub activity_fixture: bool,
    pub visual_fixture: bool,
    pub artifact_fixture: bool,
    pub todo_fixture: bool,
    pub web_fixture: bool,
    pub jobs_fixture: bool,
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
            web_fixture: false,
            jobs_fixture: false,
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
            || self.todo_fixture
            || self.web_fixture
            || self.jobs_fixture;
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
            "--web-fixture" => options.web_fixture = true,
            "--jobs-fixture" => options.jobs_fixture = true,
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
