//! `native-code bot-desktop`: the same desktops from a terminal. It talks to
//! Docker directly, so it works while the app is closed too.
use super::{BuildState, DesktopService, DesktopTarget, Overview};
use serde_json::{json, Value};
use std::path::Path;

pub const HELP: &str = r#"Native Code Bot desktops
Usage:
  native-code bot-desktop status [--json]      Docker, the image and every desktop
  native-code bot-desktop build                download and build the desktop image
  native-code bot-desktop start <bot-id>|shared
  native-code bot-desktop stop <name>
  native-code bot-desktop restart <name>
  native-code bot-desktop remove <name> --yes  delete it with its browser profile
Names are the containers `status` prints (native-code-bot-..., native-code-shared-vm);
only desktops made by Native Code are accepted. Limits and the default place are in
Settings -> Bot desktops. The full guide is docs/BOT_DESKTOPS.md.
"#;

pub fn client(args: &[String], root: &Path) -> Result<Value, String> {
    let command = args.first().map(String::as_str).unwrap_or("help");
    if matches!(command, "help" | "--help" | "-h") || args.iter().any(|arg| arg == "--help") {
        return Ok(json!({"help": HELP}));
    }
    let known = ["status", "build", "start", "stop", "restart", "remove"];
    if !known.contains(&command) {
        return Err(format!("Unknown command {command:?}.\n\n{HELP}"));
    }
    run(
        command,
        &args[1..],
        &*DesktopService::start(root.to_owned())?,
    )
}

pub(super) fn run(
    command: &str,
    args: &[String],
    service: &DesktopService,
) -> Result<Value, String> {
    let name = || {
        args.iter()
            .find(|arg| !arg.starts_with("--"))
            .map(String::as_str)
            .ok_or_else(|| format!("{command} needs a name.\n\n{HELP}"))
    };
    let flag = |flag: &str| args.iter().any(|arg| arg == flag);
    let text = |text: String| Ok(json!({"text": text}));
    match command {
        "status" => {
            let overview = service.refresh();
            if flag("--json") {
                text(as_json(&overview).to_string())
            } else {
                text(as_text(&overview))
            }
        }
        "build" => {
            service.refresh();
            service.build_image(&|line| eprintln!("{line}"))?;
            text("The desktop image is ready.".into())
        }
        "start" => {
            let who = name()?;
            let target = if who == "shared" {
                DesktopTarget::Shared
            } else {
                DesktopTarget::Private
            };
            service.refresh();
            let seat = service.ensure(target, who)?;
            text(format!("{} is running.", seat.container))
        }
        "stop" | "restart" | "remove" => {
            let name = name()?;
            let overview = service.refresh();
            if let Some(problem) = overview.engine.problem() {
                return Err(problem.into());
            }
            if overview.find(name).is_none() {
                return Err(format!(
                    "{name} is not a desktop made by Native Code. See `native-code bot-desktop status`."
                ));
            }
            match command {
                "stop" => service.stop(name)?,
                "restart" => service.restart(name)?,
                _ if !flag("--yes") => {
                    return Err(format!(
                        "This deletes {name} with its browser profile and sign-ins; the Bot's work folder is kept. Add --yes to confirm."
                    ))
                }
                _ => service.remove(name)?,
            }
            text(format!(
                "{name}: {}.",
                match command {
                    "stop" => "stopped",
                    "restart" => "restarted",
                    _ => "removed",
                }
            ))
        }
        _ => Err(HELP.into()),
    }
}

fn as_json(overview: &Overview) -> Value {
    json!({
        "docker": {
            "ready": overview.engine.problem().is_none(),
            "state": overview.engine.label(),
            "version": overview.engine.version,
            "problem": overview.engine.problem(),
        },
        "image": {
            "tag": super::image_tag(),
            "ready": overview.image.is_some(),
            "sizeMb": overview.image.as_ref().map(|image| image.size_mb),
        },
        "desktops": overview.desktops.iter().map(|desktop| json!({
            "name": desktop.name,
            "shared": desktop.shared,
            "bot": desktop.bot,
            "state": desktop.state.label(),
            "outdated": desktop.outdated,
            "detail": desktop.detail,
        })).collect::<Vec<_>>(),
        "error": overview.error,
    })
}

fn as_text(overview: &Overview) -> String {
    let mut lines = vec![match overview.engine.problem() {
        Some(problem) => format!("Docker: {}. {problem}", overview.engine.label()),
        None => format!(
            "Docker: {} {}",
            overview.engine.label(),
            overview.engine.version
        ),
    }];
    lines.push(match (&overview.image, &overview.build) {
        (Some(image), _) => format!("Image: {} ({} MB)", super::image_tag(), image.size_mb),
        (None, BuildState::Failed(error)) => format!("Image: the last build failed: {error}"),
        (None, _) => "Image: not built; run `native-code bot-desktop build`".into(),
    });
    if overview.desktops.is_empty() {
        lines.push("No desktops yet: each starts when a Bot first needs it.".into());
    }
    for desktop in &overview.desktops {
        let mut line = format!("{}  {}", desktop.name, desktop.state.label());
        if desktop.outdated {
            line.push_str("  (updates on its next start)");
        }
        lines.push(line);
    }
    if let Some(error) = &overview.error {
        lines.push(error.clone());
    }
    lines.join("\n")
}
