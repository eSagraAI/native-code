//! CLI surface for per-Bot Telegram connections: `native-code telegram docs`
//! prints the agent guide without a turn, every other subcommand forwards a
//! scoped `telegram.*` app action over the turn's app capability.
use crate::telegram::docs::{HELP, TELEGRAM_GUIDE};
use crate::telegram::tools::TOOL_NAMES;
use serde_json::{json, Value};

const ACTIONS: [&str; 6] = [
    "status",
    "connect",
    "disconnect",
    "chats",
    "unlink_chat",
    "regenerate_code",
];

/// Parses and runs one `native-code telegram ...` invocation.
pub fn client(args: &[String]) -> Result<Value, String> {
    let Some(command) = args.first().map(String::as_str) else {
        return Ok(json!({"help": HELP}));
    };
    match command {
        "help" | "--help" | "-h" => return Ok(json!({"help": HELP})),
        "docs" => {
            if args.len() > 1 {
                return Err("`native-code telegram docs` takes no extra arguments".into());
            }
            return Ok(json!({"guide": TELEGRAM_GUIDE}));
        }
        _ => {}
    }
    let mut index = 0;
    let raw_action = if command == "call" {
        index = 1;
        args.get(1)
            .map(String::as_str)
            .ok_or("`native-code telegram call` needs an action name")?
    } else {
        command
    };
    let action = raw_action.strip_prefix("telegram.").unwrap_or(raw_action);
    if !ACTIONS.contains(&action) {
        return Err(format!(
            "Unknown telegram command {raw_action:?}. Run `native-code telegram --help` or `native-code telegram docs`."
        ));
    }
    let full = format!("telegram.{action}");
    if !TOOL_NAMES.contains(&full.as_str()) {
        return Err(format!("Unknown telegram action {full:?}"));
    }
    let mut mapped = Vec::with_capacity(args.len() - index);
    mapped.push(full);
    mapped.extend(args.iter().skip(index + 1).cloned());
    crate::bot::bridge::client(&mapped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docs_and_help_work_without_an_app_capability() {
        let guide = client(&["docs".into()]).unwrap();
        let text = guide["guide"].as_str().unwrap();
        assert!(text.contains("@BotFather"));
        assert!(text.contains("getMe"));
        assert!(text.contains("telegram.connect"));
        assert!(client(&["--help".into()]).unwrap()["help"]
            .as_str()
            .unwrap()
            .contains("telegram docs"));
        assert!(client(&[]).unwrap()["help"].is_string());
    }

    #[test]
    fn unknown_actions_point_to_docs_and_valid_actions_need_app_capability() {
        let unknown = client(&["bogus".into()]).unwrap_err();
        assert!(unknown.contains("telegram docs"), "{unknown}");
        // Outside an app session there is no bridge to answer at all.
        let error = match client(&["status".into(), "--json".into(), "{}".into()]) {
            Ok(forwarded) => {
                assert_eq!(forwarded["ok"], false);
                forwarded["error"].as_str().unwrap().to_owned()
            }
            Err(error) => error,
        };
        assert!(
            error.contains("Operator")
                || error.contains("App access")
                || error.contains("App capability")
                || error.contains("App session"),
            "{error}"
        );
    }
}
