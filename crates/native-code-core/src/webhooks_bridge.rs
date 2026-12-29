//! CLI surface for incoming webhooks: `native-code webhooks docs` prints the
//! agent guide without needing a running turn, and every other subcommand
//! forwards a scoped `webhooks.*` app action over the turn's app capability.
use crate::webhooks::tools::TOOL_NAMES;
use crate::webhooks::{documentation_text, HELP};
use serde_json::{json, Value};

const ACTIONS: [&str; 8] = [
    "list",
    "read",
    "create",
    "update",
    "delete",
    "rotate_secret",
    "test",
    "deliveries",
];

/// Parses and runs one `native-code webhooks ...` invocation.
pub fn client(args: &[String]) -> Result<Value, String> {
    let Some(command) = args.first().map(String::as_str) else {
        return Ok(json!({"help": HELP}));
    };
    match command {
        "help" | "--help" | "-h" => return Ok(json!({"help": HELP})),
        "docs" => {
            if args.len() > 1 {
                return Err("`native-code webhooks docs` takes no extra arguments".into());
            }
            return Ok(json!({"guide": documentation_text()}));
        }
        _ => {}
    }
    let mut index = 0;
    let raw_action = if command == "call" {
        index = 1;
        args.get(1)
            .map(String::as_str)
            .ok_or("`native-code webhooks call` needs an action name")?
    } else {
        command
    };
    let action = raw_action.strip_prefix("webhooks.").unwrap_or(raw_action);
    if !ACTIONS.contains(&action) {
        return Err(format!(
            "Unknown webhooks command {raw_action:?}. Run `native-code webhooks --help` or `native-code webhooks docs`."
        ));
    }
    let full = format!("webhooks.{action}");
    if !TOOL_NAMES.contains(&full.as_str()) {
        return Err(format!("Unknown webhook action {full:?}"));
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
        assert!(text.contains("curl"));
        assert!(text.contains("import hashlib, hmac"));
        assert!(text.contains("timingSafeEqual"));
        assert!(text.contains("X-Hub-Signature-256"));
        assert!(text.contains("webhooks.create"));
        assert!(client(&["--help".into()]).unwrap()["help"]
            .as_str()
            .unwrap()
            .contains("native-code webhooks docs"));
        assert!(client(&[]).unwrap()["help"].is_string());
    }

    #[test]
    fn unknown_actions_point_to_docs_and_valid_actions_need_app_capability() {
        let unknown = client(&["bogus".into()]).unwrap_err();
        assert!(unknown.contains("webhooks docs"), "{unknown}");
        // Valid actions forward over the app bridge. Without a turn's
        // capability the bridge answers with an error envelope.
        // Outside an app session there is no bridge to answer at all.
        let error = match client(&["list".into(), "--json".into(), "{}".into()]) {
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
