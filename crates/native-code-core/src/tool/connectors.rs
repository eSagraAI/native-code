//! Human presentation for connector tools: Composio `connectors_execute`
//! slugs and direct MCP tools (`github__*`, `google_workspace_*`).
//!
//! This module stays independent from the desktop brand/logo table: it
//! resolves the app name, monogram, accent and a human action title per state,
//! plus bounded, redacted argument/output summaries that are safe to render.
use super::{ToolCall, ToolState};
use serde_json::Value;

/// Resolved presentation of one connector tool call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectorPresentation {
    /// Stable app id (`gmail`, `slack`, `github`, ...), or a neutral fallback
    /// derived from an unknown toolkit prefix.
    pub app_id: String,
    pub app_name: String,
    pub monogram: String,
    pub accent: u32,
    /// State-aware human phrase: "Searching mail", "Searched mail",
    /// "Couldn't search mail" or "Stopped searching mail".
    pub title: String,
    /// Original Composio slug or direct MCP tool name.
    pub slug: String,
    /// Optional account label/id passed to `connectors_execute`.
    pub account: Option<String>,
    /// Bounded, redacted argument summary (empty when there are no arguments).
    pub arguments_summary: String,
    /// Bounded, redacted output summary (empty while there is no output).
    pub output_summary: String,
}

#[derive(Clone, Copy, Debug)]
struct Brand {
    id: &'static str,
    name: &'static str,
    monogram: &'static str,
    accent: u32,
    prefixes: &'static [&'static str],
}

const NEUTRAL_ACCENT: u32 = 0x9aa4b2;

/// Composio toolkit prefixes (longest match wins). Aliases keep the app id
/// aligned with `connectors::catalog` and the shared brand/logo module.
const BRANDS: &[Brand] = &[
    Brand {
        id: "googlecalendar",
        name: "Google Calendar",
        monogram: "GC",
        accent: 0x7fa8e8,
        prefixes: &["GOOGLE_CALENDAR", "GOOGLECALENDAR", "GCAL"],
    },
    Brand {
        id: "googledrive",
        name: "Google Drive",
        monogram: "GD",
        accent: 0xd6b36a,
        prefixes: &["GOOGLE_DRIVE", "GOOGLEDRIVE"],
    },
    Brand {
        id: "googledocs",
        name: "Google Docs",
        monogram: "DC",
        accent: 0x7fa8e8,
        prefixes: &["GOOGLE_DOCS", "GOOGLEDOCS"],
    },
    Brand {
        id: "googlesheets",
        name: "Google Sheets",
        monogram: "GS",
        accent: 0x8fbf8f,
        prefixes: &["GOOGLE_SHEETS", "GOOGLESHEETS"],
    },
    Brand {
        id: "google_workspace",
        name: "Google Workspace",
        monogram: "GW",
        accent: 0x7fa8e8,
        prefixes: &["GOOGLE_WORKSPACE", "GOOGLEWORKSPACE"],
    },
    Brand {
        id: "microsoft_teams",
        name: "Microsoft Teams",
        monogram: "MT",
        accent: 0x7fa8e8,
        prefixes: &["MICROSOFT_TEAMS", "MICROSOFTTEAMS", "TEAMS"],
    },
    Brand {
        id: "microsoft_365",
        name: "Microsoft 365",
        monogram: "MS",
        accent: 0x7fa8e8,
        prefixes: &[
            "MICROSOFT_365",
            "MICROSOFT",
            "ONEDRIVE",
            "SHAREPOINT",
            "EXCEL",
            "POWERPOINT",
            "WORD",
        ],
    },
    Brand {
        id: "outlook",
        name: "Outlook",
        monogram: "OL",
        accent: 0x7fa8e8,
        prefixes: &["OUTLOOK"],
    },
    Brand {
        id: "azuredevops",
        name: "Azure DevOps",
        monogram: "AZ",
        accent: 0x7fa8e8,
        prefixes: &["AZURE_DEVOPS", "AZUREDEVOPS"],
    },
    Brand {
        id: "github",
        name: "GitHub",
        monogram: "GH",
        accent: 0x9aa4b2,
        prefixes: &["GITHUB"],
    },
    Brand {
        id: "gmail",
        name: "Gmail",
        monogram: "GM",
        accent: 0xd9776b,
        prefixes: &["GMAIL"],
    },
    Brand {
        id: "slack",
        name: "Slack",
        monogram: "SL",
        accent: 0xb08bd8,
        prefixes: &["SLACK"],
    },
    Brand {
        id: "notion",
        name: "Notion",
        monogram: "NO",
        accent: 0xb8b8b8,
        prefixes: &["NOTION"],
    },
    Brand {
        id: "linear",
        name: "Linear",
        monogram: "LI",
        accent: 0x9b8fe0,
        prefixes: &["LINEAR"],
    },
    Brand {
        id: "jira",
        name: "Jira",
        monogram: "JI",
        accent: 0x7fa8e8,
        prefixes: &["JIRA", "ATLASSIAN_JIRA"],
    },
    Brand {
        id: "gitlab",
        name: "GitLab",
        monogram: "GL",
        accent: 0xd9776b,
        prefixes: &["GITLAB"],
    },
    Brand {
        id: "discord",
        name: "Discord",
        monogram: "DI",
        accent: 0x8c93d8,
        prefixes: &["DISCORD"],
    },
    Brand {
        id: "figma",
        name: "Figma",
        monogram: "FI",
        accent: 0xd8a0a0,
        prefixes: &["FIGMA"],
    },
    Brand {
        id: "dropbox",
        name: "Dropbox",
        monogram: "DB",
        accent: 0x7fa8e8,
        prefixes: &["DROPBOX"],
    },
    Brand {
        id: "stripe",
        name: "Stripe",
        monogram: "ST",
        accent: 0xb08bd8,
        prefixes: &["STRIPE"],
    },
    Brand {
        id: "trello",
        name: "Trello",
        monogram: "TR",
        accent: 0x7fb6d8,
        prefixes: &["TRELLO"],
    },
    Brand {
        id: "asana",
        name: "Asana",
        monogram: "AS",
        accent: 0xd8a0a0,
        prefixes: &["ASANA"],
    },
    Brand {
        id: "clickup",
        name: "ClickUp",
        monogram: "CU",
        accent: 0xb08bd8,
        prefixes: &["CLICKUP"],
    },
    Brand {
        id: "hubspot",
        name: "HubSpot",
        monogram: "HS",
        accent: 0xd9a27a,
        prefixes: &["HUBSPOT"],
    },
    Brand {
        id: "salesforce",
        name: "Salesforce",
        monogram: "SF",
        accent: 0x7fb6d8,
        prefixes: &["SALESFORCE"],
    },
    Brand {
        id: "zendesk",
        name: "Zendesk",
        monogram: "ZE",
        accent: 0x8fbf8f,
        prefixes: &["ZENDESK"],
    },
    Brand {
        id: "intercom",
        name: "Intercom",
        monogram: "IN",
        accent: 0x7fa8e8,
        prefixes: &["INTERCOM"],
    },
    Brand {
        id: "zoom",
        name: "Zoom",
        monogram: "ZM",
        accent: 0x7fa8e8,
        prefixes: &["ZOOM"],
    },
    Brand {
        id: "confluence",
        name: "Confluence",
        monogram: "CF",
        accent: 0x7fa8e8,
        prefixes: &["CONFLUENCE"],
    },
    Brand {
        id: "bitbucket",
        name: "Bitbucket",
        monogram: "BB",
        accent: 0x7fa8e8,
        prefixes: &["BITBUCKET"],
    },
    Brand {
        id: "vercel",
        name: "Vercel",
        monogram: "VE",
        accent: 0xb8b8b8,
        prefixes: &["VERCEL"],
    },
    Brand {
        id: "cloudflare",
        name: "Cloudflare",
        monogram: "CF",
        accent: 0xf38020,
        prefixes: &["CLOUDFLARE"],
    },
    Brand {
        id: "sentry",
        name: "Sentry",
        monogram: "SE",
        accent: 0xb08bd8,
        prefixes: &["SENTRY"],
    },
    Brand {
        id: "supabase",
        name: "Supabase",
        monogram: "SB",
        accent: 0x8fbf8f,
        prefixes: &["SUPABASE"],
    },
    Brand {
        id: "todoist",
        name: "Todoist",
        monogram: "TD",
        accent: 0xd9776b,
        prefixes: &["TODOIST"],
    },
    Brand {
        id: "airtable",
        name: "Airtable",
        monogram: "AT",
        accent: 0xd6b36a,
        prefixes: &["AIRTABLE"],
    },
    Brand {
        id: "calendly",
        name: "Calendly",
        monogram: "CA",
        accent: 0x7fb6d8,
        prefixes: &["CALENDLY"],
    },
    Brand {
        id: "box",
        name: "Box",
        monogram: "BX",
        accent: 0x7fa8e8,
        prefixes: &["BOX"],
    },
    Brand {
        id: "paypal",
        name: "PayPal",
        monogram: "PP",
        accent: 0x7fa8e8,
        prefixes: &["PAYPAL"],
    },
    Brand {
        id: "quickbooks",
        name: "QuickBooks",
        monogram: "QB",
        accent: 0x8fbf8f,
        prefixes: &["QUICKBOOKS"],
    },
];

/// Every app id a connector call can resolve to, for logo coverage checks.
pub fn connector_app_ids() -> impl Iterator<Item = &'static str> {
    BRANDS.iter().map(|brand| brand.id)
}

/// The connector tools that only find out what an app can do, under any
/// provider's MCP naming. They prepare a connector call without making one.
pub(super) fn is_lookup(name: &str) -> bool {
    let leaf = name
        .trim()
        .rsplit("__")
        .next()
        .and_then(|part| part.rsplit(['.', ':']).next())
        .unwrap_or(name);
    matches!(
        leaf,
        "connectors_docs" | "connectors_list" | "connectors_search" | "connectors_test"
    )
}

pub(super) fn resolve(call: &ToolCall) -> Option<ConnectorPresentation> {
    if let Some(slug) = connectors_execute_slug(&call.name, &call.input) {
        return Some(from_composio(call, &slug));
    }
    let (server, tool) = direct_mcp_tool(&call.name)?;
    from_direct_mcp(call, &server, &tool)
}

/// `connectors_execute` under any provider's MCP naming.
fn connectors_execute_slug(name: &str, input: &str) -> Option<String> {
    let trimmed = name.trim();
    let leaf = trimmed
        .rsplit("__")
        .next()
        .and_then(|part| part.rsplit(['.', ':']).next())
        .unwrap_or(trimmed);
    if leaf != "connectors_execute" && trimmed != "connectors_execute" {
        return None;
    }
    let value: Value = serde_json::from_str(input).ok()?;
    find_string(&value, "tool_slug", 0).map(|slug| bound_chars(&slug, 120))
}

fn find_string(value: &Value, key: &str, depth: usize) -> Option<String> {
    if depth > 4 {
        return None;
    }
    if let Some(text) = value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        return Some(text.to_owned());
    }
    if let Some(object) = value.as_object() {
        for nested_key in ["arguments", "args", "input", "params", "rawInput"] {
            if let Some(found) = object
                .get(nested_key)
                .and_then(|nested| find_string(nested, key, depth + 1))
            {
                return Some(found);
            }
        }
        // Encoded JSON nested inside a string argument.
        for nested in object.values() {
            let Some(text) = nested.as_str() else {
                continue;
            };
            if !text.trim_start().starts_with('{') {
                continue;
            }
            let Ok(parsed) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            if let Some(found) = find_string(&parsed, key, depth + 1) {
                return Some(found);
            }
        }
    }
    None
}

fn from_composio(call: &ToolCall, slug: &str) -> ConnectorPresentation {
    let upper = slug.to_ascii_uppercase();
    let mut best: Option<(&Brand, &'static str, usize)> = None;
    for brand in BRANDS {
        for prefix in brand.prefixes {
            if prefix_match(&upper, prefix)
                && best.is_none_or(|(_, _, length)| prefix.len() > length)
            {
                best = Some((brand, prefix, prefix.len()));
            }
        }
    }
    let (brand_id, brand_name, monogram, accent, action) = if let Some((brand, prefix, _)) = best {
        let rest = upper[prefix.len()..].trim_start_matches('_');
        (
            brand.id.to_owned(),
            brand.name.to_owned(),
            brand.monogram.to_owned(),
            brand.accent,
            rest.to_owned(),
        )
    } else {
        let mut parts = upper.splitn(2, '_');
        let prefix = parts.next().unwrap_or("").trim();
        let fallback = if prefix.is_empty() { &upper } else { prefix };
        let id = fallback.to_ascii_lowercase();
        let name = title_case(fallback);
        let monogram = monogram_for(fallback);
        let rest = parts.next().unwrap_or("").trim_start_matches('_');
        (
            id,
            name,
            monogram,
            NEUTRAL_ACCENT,
            if rest.is_empty() {
                upper.clone()
            } else {
                rest.to_owned()
            },
        )
    };
    let title = action_title(&action, &brand_id, &call.state);
    let value: Value = serde_json::from_str(&call.input).unwrap_or(Value::Null);
    let args = value
        .get("arguments")
        .or_else(|| value.get("args"))
        .unwrap_or(&Value::Null);
    let arguments_summary = if args.is_object() {
        summarize_arguments(args)
    } else {
        String::new()
    };
    let account = value
        .get("account")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|account| !account.is_empty())
        .map(|account| bound_chars(account, 80));
    ConnectorPresentation {
        app_id: brand_id,
        app_name: brand_name,
        monogram,
        accent,
        title,
        slug: bound_chars(slug, 120),
        account,
        arguments_summary,
        output_summary: summarize_output(&call.output),
    }
}

fn prefix_match(slug: &str, prefix: &str) -> bool {
    if slug == prefix {
        return true;
    }
    slug.strip_prefix(prefix)
        .is_some_and(|rest| rest.starts_with('_'))
}

fn from_direct_mcp(call: &ToolCall, server: &str, tool: &str) -> Option<ConnectorPresentation> {
    let server = server.trim().to_ascii_lowercase();
    let (brand_id, name, monogram, accent, app_token): (
        String,
        String,
        String,
        u32,
        Option<&'static str>,
    ) = if server == "google_workspace" || server == "googleworkspace" || server == "google" {
        let lower = tool.to_ascii_lowercase();
        let has = |needle: &str| {
            lower
                .split(['_', '-', '.', ' '])
                .any(|token| token == needle)
        };
        if has("gmail") || lower.contains("gmail") {
            (
                "gmail".into(),
                "Gmail".into(),
                "GM".into(),
                0xd9776b,
                Some("gmail"),
            )
        } else if lower.contains("calendar") {
            (
                "googlecalendar".into(),
                "Google Calendar".into(),
                "GC".into(),
                0x7fa8e8,
                Some("calendar"),
            )
        } else if lower.contains("drive") {
            (
                "googledrive".into(),
                "Google Drive".into(),
                "GD".into(),
                0xd6b36a,
                Some("drive"),
            )
        } else if lower.contains("sheet") {
            (
                "googlesheets".into(),
                "Google Sheets".into(),
                "GS".into(),
                0x8fbf8f,
                Some("sheets"),
            )
        } else if lower.contains("doc") {
            (
                "googledocs".into(),
                "Google Docs".into(),
                "DC".into(),
                0x7fa8e8,
                Some("docs"),
            )
        } else {
            (
                "google_workspace".into(),
                "Google Workspace".into(),
                "GW".into(),
                0x7fa8e8,
                Some("google_workspace"),
            )
        }
    } else if server == "github" {
        (
            "github".into(),
            "GitHub".into(),
            "GH".into(),
            0x9aa4b2,
            Some("github"),
        )
    } else if server == "cloudflare" {
        (
            "cloudflare".into(),
            "Cloudflare".into(),
            "CF".into(),
            0xf38020,
            Some("cloudflare"),
        )
    } else {
        let brand = BRANDS.iter().find(|brand| brand.id == server)?;
        (
            brand.id.into(),
            brand.name.into(),
            brand.monogram.into(),
            brand.accent,
            None,
        )
    };
    let title = action_title_filtered(tool, &brand_id, app_token, &call.state);
    let value: Value = serde_json::from_str(&call.input).unwrap_or(Value::Null);
    let args = unwrap_arguments(&value);
    let arguments_summary = summarize_arguments(&args);
    Some(ConnectorPresentation {
        app_id: brand_id,
        app_name: name,
        monogram,
        accent,
        title,
        slug: bound_chars(&format!("{server}__{tool}"), 120),
        account: None,
        arguments_summary,
        output_summary: summarize_output(&call.output),
    })
}

fn unwrap_arguments(value: &Value) -> Value {
    if let Some(inner) = value.get("arguments").or_else(|| value.get("args")) {
        if inner.is_object() {
            return inner.clone();
        }
    }
    if let Some(desktop) = value.get("__desktop") {
        if desktop.is_object() {
            if let Some(raw) = value.get("rawInput").or_else(|| desktop.get("rawInput")) {
                if let Some(text) = raw.as_str() {
                    if let Ok(parsed) = serde_json::from_str::<Value>(text) {
                        return parsed;
                    }
                }
                if raw.is_object() {
                    return raw.clone();
                }
            }
            return desktop.clone();
        }
    }
    value.clone()
}

/// `mcp__github__create_issue`, `github__create_issue`, `github.create_issue`
/// and `google_workspace_*` map to (server, tool).
fn direct_mcp_tool(name: &str) -> Option<(String, String)> {
    let trimmed = name.trim();
    let stripped = trimmed.strip_prefix("mcp__").unwrap_or(trimmed);
    if let Some((server, tool)) = stripped.split_once("__") {
        let lower = server.to_ascii_lowercase();
        let known = matches!(
            lower.as_str(),
            "github" | "google_workspace" | "googleworkspace" | "gmail" | "gcal" | "gdrive"
        ) || BRANDS.iter().any(|brand| brand.id == lower);
        if known && !tool.is_empty() {
            return Some((lower, tool.to_owned()));
        }
        return None;
    }
    for (prefix, server) in [
        ("google_workspace_", "google_workspace"),
        ("google_workspace.", "google_workspace"),
        ("github__", "github"),
        ("github_", "github"),
        ("github.", "github"),
        ("cloudflare__", "cloudflare"),
        ("cloudflare_", "cloudflare"),
        ("cloudflare.", "cloudflare"),
        ("slack_", "slack"),
        ("slack.", "slack"),
        ("notion_", "notion"),
        ("linear_", "linear"),
        ("jira_", "jira"),
    ] {
        if let Some(rest) = stripped.strip_prefix(prefix) {
            if !rest.is_empty() {
                return Some((server.to_owned(), rest.to_owned()));
            }
        }
    }
    None
}

fn action_title(action: &str, app_id: &str, state: &ToolState) -> String {
    action_title_filtered(action, app_id, None, state)
}

fn action_title_filtered(
    action: &str,
    app_id: &str,
    app_token: Option<&'static str>,
    state: &ToolState,
) -> String {
    let mut tokens = tokenize(action);
    if let Some(app_token) = app_token {
        if tokens.len() > 1 {
            let app_parts: Vec<String> = app_token
                .split('_')
                .map(|part| part.to_ascii_lowercase())
                .collect();
            let filtered: Vec<String> = tokens
                .iter()
                .filter(|token| !app_parts.iter().any(|part| part == *token))
                .cloned()
                .collect();
            if !filtered.is_empty() {
                tokens = filtered;
            }
        }
    }
    if tokens.is_empty() {
        return state_title(state, "run", "Running", "Ran", "");
    }
    // Most names lead with their verb; some MCP servers close with it
    // (`issue_write`, `pull_request_read`).
    let is_verb = |token: &String| verb_for(token).is_some();
    let verb_at = tokens
        .iter()
        .take(2)
        .position(is_verb)
        .or_else(|| tokens.iter().rposition(is_verb));
    let (base, ing, past, object_tokens) = match verb_at {
        Some(index) => {
            let (ing, past, base) = verb_for(&tokens[index]).unwrap_or(("Running", "Ran", "run"));
            // What the verb acts on follows it, unless the verb comes last.
            let object = match &tokens[index + 1..] {
                [] => &tokens[..index],
                after => after,
            };
            let rest = object
                .iter()
                .map(|token| humanize_noun(token, app_id))
                .filter(|token| !token.is_empty())
                .collect::<Vec<_>>();
            (base, ing, past, rest)
        }
        None => (
            "check",
            "Checking",
            "Checked",
            tokens
                .iter()
                .map(|token| humanize_noun(token, app_id))
                .filter(|token| !token.is_empty())
                .collect(),
        ),
    };
    let object_tokens: Vec<String> = object_tokens.into_iter().take(4).collect();
    let object = object_tokens.join(" ");
    // Gmail's fetch/search actions read best as "Searching mail".
    let (ing, past, base) = if app_id == "gmail"
        && matches!(base, "fetch" | "search")
        && object_tokens
            .iter()
            .any(|token| token.starts_with("mail") || token == "messages")
    {
        ("Searching", "Searched", "search")
    } else {
        (ing, past, base)
    };
    state_title(state, base, ing, past, &object)
}

fn state_title(state: &ToolState, base: &str, ing: &str, past: &str, object: &str) -> String {
    let phrase = |verb: &str| {
        if object.is_empty() {
            verb.to_owned()
        } else {
            format!("{verb} {object}")
        }
    };
    match state {
        ToolState::Running => phrase(if ing.is_empty() { "Running" } else { ing }),
        ToolState::Completed => phrase(if past.is_empty() { "Ran" } else { past }),
        ToolState::Failed => format!(
            "Couldn't {}",
            phrase(if base.is_empty() { "run" } else { base })
        ),
        ToolState::Cancelled => {
            let ing = if ing.is_empty() { "running" } else { ing };
            let lower = ing
                .chars()
                .next()
                .map(|first| first.to_lowercase().collect::<String>() + &ing[first.len_utf8()..])
                .unwrap_or_default();
            format!("Stopped {}", phrase(&lower))
        }
    }
}

fn verb_for(token: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match token {
        "search" | "find" | "query" | "lookup" => ("Searching", "Searched", "search"),
        "fetch" => ("Fetching", "Fetched", "fetch"),
        "get" | "read" | "retrieve" => ("Reading", "Read", "read"),
        "list" => ("Listing", "Listed", "list"),
        "send" | "dm" | "reply" | "forward" | "email" => ("Sending", "Sent", "send"),
        "post" | "publish" => ("Posting", "Posted", "post"),
        "create" | "make" | "insert" | "new" => ("Creating", "Created", "create"),
        "add" => ("Adding", "Added", "add"),
        "update" | "edit" | "modify" | "patch" | "change" | "write" => {
            ("Updating", "Updated", "update")
        }
        "delete" | "remove" | "trash" | "destroy" | "clear" => ("Deleting", "Deleted", "delete"),
        "upload" => ("Uploading", "Uploaded", "upload"),
        "download" => ("Downloading", "Downloaded", "download"),
        "comment" => ("Commenting", "Commented", "comment"),
        "merge" => ("Merging", "Merged", "merge"),
        "close" => ("Closing", "Closed", "close"),
        "open" => ("Opening", "Opened", "open"),
        "assign" => ("Assigning", "Assigned", "assign"),
        "label" => ("Labeling", "Labeled", "label"),
        "archive" => ("Archiving", "Archived", "archive"),
        "move" => ("Moving", "Moved", "move"),
        "copy" | "duplicate" => ("Copying", "Copied", "copy"),
        "share" => ("Sharing", "Shared", "share"),
        "invite" => ("Inviting", "Invited", "invite"),
        "cancel" => ("Canceling", "Canceled", "cancel"),
        "schedule" => ("Scheduling", "Scheduled", "schedule"),
        "run" | "execute" | "trigger" => ("Running", "Ran", "run"),
        "test" | "verify" => ("Testing", "Tested", "test"),
        "subscribe" => ("Subscribing", "Subscribed", "subscribe"),
        "unsubscribe" => ("Unsubscribing", "Unsubscribed", "unsubscribe"),
        "star" => ("Starring", "Starred", "star"),
        "unstar" => ("Unstarring", "Unstarred", "unstar"),
        "react" => ("Reacting", "Reacted", "react"),
        "pin" => ("Pinning", "Pinned", "pin"),
        "unpin" => ("Unpinning", "Unpinned", "unpin"),
        "replace" => ("Replacing", "Replaced", "replace"),
        "rename" => ("Renaming", "Renamed", "rename"),
        "set" => ("Setting", "Set", "set"),
        "mark" => ("Marking", "Marked", "mark"),
        "sync" => ("Syncing", "Synced", "sync"),
        "import" => ("Importing", "Imported", "import"),
        "export" => ("Exporting", "Exported", "export"),
        "generate" => ("Generating", "Generated", "generate"),
        "summarize" => ("Summarizing", "Summarized", "summarize"),
        "translate" => ("Translating", "Translated", "translate"),
        "view" | "inspect" => ("Viewing", "Viewed", "view"),
        "analyze" => ("Analyzing", "Analyzed", "analyze"),
        "approve" => ("Approving", "Approved", "approve"),
        "reject" => ("Rejecting", "Rejected", "reject"),
        "submit" => ("Submitting", "Submitted", "submit"),
        "fork" => ("Forking", "Forked", "fork"),
        "watch" => ("Watching", "Watched", "watch"),
        "do" => ("Doing", "Did", "do"),
        _ => return None,
    })
}

fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, tokens: &mut Vec<String>| {
        if !current.is_empty() {
            tokens.push(std::mem::take(current));
        }
    };
    let mut previous_lower = false;
    for ch in text.chars() {
        if !ch.is_alphanumeric() {
            flush(&mut current, &mut tokens);
            previous_lower = false;
            continue;
        }
        if ch.is_uppercase() && previous_lower {
            flush(&mut current, &mut tokens);
        }
        previous_lower = ch.is_lowercase() || ch.is_ascii_digit();
        current.extend(ch.to_lowercase());
    }
    flush(&mut current, &mut tokens);
    tokens
}

fn humanize_noun(token: &str, app_id: &str) -> String {
    if matches!(
        token,
        "a" | "an"
            | "the"
            | "by"
            | "for"
            | "to"
            | "of"
            | "in"
            | "on"
            | "at"
            | "with"
            | "from"
            | "into"
            | "about"
            | "using"
            | "via"
            | "and"
            | "or"
            | "my"
            | "all"
            | "single"
            | "new"
            | "existing"
            | "id"
            | "ids"
    ) {
        return String::new();
    }
    let mapped = match token {
        "me" => "profile",
        "email" | "emails" | "mail" | "mails" => {
            if app_id == "gmail" {
                "mail"
            } else if token.ends_with('s') {
                "emails"
            } else {
                "email"
            }
        }
        "message" | "messages" | "msg" | "msgs" => {
            if app_id == "gmail" {
                "mail"
            } else if token.ends_with('s') {
                "messages"
            } else {
                "message"
            }
        }
        "pr" | "prs" => {
            if token.ends_with('s') {
                "pull requests"
            } else {
                "pull request"
            }
        }
        "pull" => "pull",
        "request" | "requests" => token,
        "repo" | "repos" | "repository" | "repositories" => {
            if token == "repositories" || token == "repos" {
                "repositories"
            } else {
                "repository"
            }
        }
        "issue" | "issues" | "ticket" | "tickets" | "task" | "tasks" | "file" | "files"
        | "folder" | "folders" | "event" | "events" | "calendar" | "calendars" | "document"
        | "documents" | "doc" | "docs" | "sheet" | "sheets" | "spreadsheet" | "spreadsheets"
        | "page" | "pages" | "database" | "databases" | "db" | "record" | "records" | "contact"
        | "contacts" | "comment" | "comments" | "project" | "projects" | "user" | "users"
        | "customer" | "customers" | "invoice" | "invoices" | "payment" | "payments" | "order"
        | "orders" | "draft" | "drafts" | "label" | "labels" | "attachment" | "attachments"
        | "member" | "members" | "team" | "teams" | "board" | "boards" | "card" | "cards"
        | "sprint" | "sprints" | "cycle" | "cycles" | "thread" | "threads" | "channel"
        | "channels" | "webhook" | "webhooks" | "reaction" | "reactions" | "star" | "stars"
        | "branch" | "branches" | "commit" | "commits" | "release" | "releases" | "workflow"
        | "workflows" | "review" | "reviews" | "account" | "accounts" | "profile" | "profiles"
        | "workspace" | "workspaces" | "space" | "spaces" | "list" | "lists" | "note" | "notes" => {
            match token {
                "doc" | "docs" => {
                    if token == "docs" {
                        "documents"
                    } else {
                        "document"
                    }
                }
                "sheet" | "sheets" => {
                    if token == "sheets" {
                        "spreadsheets"
                    } else {
                        "spreadsheet"
                    }
                }
                "db" | "database" | "databases" => {
                    if token == "databases" {
                        "databases"
                    } else {
                        "database"
                    }
                }
                other => other,
            }
        }
        other => other,
    };
    mapped.to_owned()
}

fn title_case(text: &str) -> String {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return "App".into();
    };
    format!(
        "{}{}",
        first.to_uppercase(),
        chars.as_str().to_ascii_lowercase()
    )
}

fn monogram_for(text: &str) -> String {
    let letters: String = text
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .take(2)
        .collect::<String>()
        .to_ascii_uppercase();
    if letters.is_empty() {
        "AP".into()
    } else {
        letters
    }
}

const SECRET_KEY_PARTS: &[&str] = &[
    "token",
    "secret",
    "password",
    "passwd",
    "passcode",
    "api_key",
    "apikey",
    "api-key",
    "authorization",
    "auth",
    "cookie",
    "credential",
    "private_key",
    "privatekey",
    "access_key",
    "client_secret",
];

fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SECRET_KEY_PARTS.iter().any(|part| lower.contains(part))
}

fn redact_inline(text: &str) -> String {
    let mut out = Vec::new();
    let mut hide_next = false;
    for raw in text.split_whitespace() {
        let lower = raw.to_ascii_lowercase();
        let cleaned = lower.trim_matches(|ch: char| {
            matches!(
                ch,
                '"' | '\'' | ',' | '{' | '}' | '[' | ']' | '(' | ')' | ';'
            )
        });
        let value_pair = cleaned.contains('=') || cleaned.contains(':');
        let key_like = value_pair
            && (SECRET_KEY_PARTS.iter().any(|part| cleaned.contains(part))
                || cleaned.contains("authorization"));
        let looks_secret = cleaned.starts_with("bearer")
            || cleaned.starts_with("ghp_")
            || cleaned.starts_with("gho_")
            || cleaned.starts_with("ghs_")
            || cleaned.starts_with("github_pat_")
            || cleaned.starts_with("xoxb-")
            || cleaned.starts_with("xoxp-")
            || cleaned.starts_with("xoxa-")
            || cleaned.starts_with("sk-")
            || cleaned.starts_with("ya29.")
            || cleaned.starts_with("eyj")
            || cleaned.contains("token=")
            || cleaned.contains("secret=")
            || cleaned.contains("password=")
            || cleaned.contains("api_key=")
            || cleaned.contains("apikey=")
            || cleaned.contains("authorization:");
        if hide_next {
            out.push("[redacted]".into());
            hide_next = false;
            continue;
        }
        if cleaned == "bearer" {
            out.push(raw.to_owned());
            hide_next = true;
            continue;
        }
        if key_like || looks_secret {
            let key = raw
                .split(['=', ':'])
                .next()
                .map(|key| key.trim_matches(['"', '\'', '{']))
                .filter(|key| !key.is_empty() && !key.contains("http"));
            if value_pair {
                if let Some(key) = key {
                    out.push(format!("{key}=[redacted]"));
                } else {
                    out.push("[redacted]".into());
                }
            } else {
                out.push("[redacted]".into());
            }
        } else {
            out.push(raw.to_owned());
        }
    }
    out.join(" ")
}

fn bound_chars(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn summarize_value(value: &Value, limit: usize) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(text) => {
            let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
            bound_chars(&redact_inline(&flat), limit)
        }
        Value::Array(items) => format!("{} items", items.len()),
        Value::Object(map) => format!("{} fields", map.len()),
    }
}

fn summarize_arguments(value: &Value) -> String {
    let Some(object) = value.as_object() else {
        let text = value
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| value.to_string());
        return bound_chars(&redact_inline(&text), 200);
    };
    let mut parts = Vec::new();
    for (key, value) in object {
        if parts.len() >= 5 {
            break;
        }
        if key == "confirm" && value.as_bool() == Some(false) {
            continue;
        }
        if is_secret_key(key) {
            parts.push(format!("{key}: [redacted]"));
            continue;
        }
        let shown = summarize_value(value, 60);
        if !shown.is_empty() {
            parts.push(format!("{key}: {shown}"));
        }
    }
    bound_chars(&parts.join(" · "), 240)
}

fn summarize_output(output: &str) -> String {
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() > 16_000 {
        let head = redact_inline(
            &trimmed
                .chars()
                .take(400)
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        );
        return bound_chars(&format!("{head}… ({} bytes)", trimmed.len()), 400);
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        return summarize_json_output(&value);
    }
    let flat = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    bound_chars(&redact_inline(&flat), 400)
}

fn summarize_json_output(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut parts = Vec::new();
            for key in [
                "error",
                "message",
                "detail",
                "summary",
                "status",
                "ok",
                "success",
                "successful",
                "count",
                "total",
            ] {
                if let Some(field) = map.get(key) {
                    if !field.is_null() && !field.is_object() && !field.is_array() {
                        let shown = summarize_value(field, 120);
                        if !shown.is_empty() {
                            parts.push(format!("{key}: {shown}"));
                        }
                    }
                }
            }
            for key in [
                "items", "results", "data", "messages", "emails", "files", "records",
            ] {
                if let Some(Value::Array(items)) = map.get(key) {
                    parts.push(format!("{key}: {} items", items.len()));
                }
            }
            if parts.is_empty() {
                for (key, field) in map {
                    if parts.len() >= 4 {
                        break;
                    }
                    if is_secret_key(key) {
                        continue;
                    }
                    if field.is_object() || field.is_array() {
                        continue;
                    }
                    let shown = summarize_value(field, 80);
                    if !shown.is_empty() {
                        parts.push(format!("{key}: {shown}"));
                    }
                }
            }
            if parts.is_empty() {
                format!("JSON object ({} fields)", map.len())
            } else {
                bound_chars(&parts.join(" · "), 400)
            }
        }
        Value::Array(items) => format!("{} items", items.len()),
        Value::String(text) => {
            let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
            bound_chars(&redact_inline(&flat), 400)
        }
        other => bound_chars(&redact_inline(&other.to_string()), 400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(name: &str, input: Value, state: ToolState) -> ToolCall {
        let mut call = ToolCall::new("call-1", name);
        call.input = input.to_string();
        call.state = state;
        call
    }

    fn composio(slug: &str, state: ToolState) -> ToolCall {
        call(
            "connectors_execute",
            json!({"tool_slug": slug, "arguments": {"query": "from:boss", "limit": 5}}),
            state,
        )
    }

    #[test]
    fn verbs_at_the_end_and_nameless_actions_still_read_as_phrases() {
        let title = |name: &str, state: ToolState| {
            call(name, json!({}), state)
                .presentation()
                .connector
                .unwrap()
                .title
        };
        for (name, state, expected) in [
            (
                "mcp__github__issue_write",
                ToolState::Running,
                "Updating issue",
            ),
            (
                "mcp__github__issue_write",
                ToolState::Failed,
                "Couldn't update issue",
            ),
            (
                "mcp__github__pull_request_read",
                ToolState::Completed,
                "Read pull request",
            ),
            (
                "mcp__github__get_file_contents",
                ToolState::Running,
                "Reading file contents",
            ),
            (
                "mcp__slack__team_profile",
                ToolState::Completed,
                "Checked team profile",
            ),
        ] {
            assert_eq!(title(name, state), expected, "{name}");
        }
    }

    #[test]
    fn looking_up_actions_is_not_connector_work() {
        for name in [
            "connectors_search",
            "mcp__native_code_connectors__connectors_search",
            "native_code_connectors.connectors_list",
            "native_code_connectors:connectors_docs",
        ] {
            assert!(is_lookup(name), "{name}");
            let lookup = call(name, json!({"query": "mail"}), ToolState::Completed);
            assert!(lookup.is_connector_lookup() && lookup.connector().is_none());
        }
        assert!(!is_lookup(
            "mcp__native_code_connectors__connectors_execute"
        ));
        assert!(!is_lookup("search"));
    }

    #[test]
    fn gmail_slug_reads_as_searching_mails_in_every_state() {
        let running = composio("GMAIL_FETCH_EMAILS", ToolState::Running)
            .presentation()
            .connector
            .unwrap();
        assert_eq!(running.app_id, "gmail");
        assert_eq!(running.app_name, "Gmail");
        assert_eq!(running.monogram, "GM");
        assert_eq!(running.title, "Searching mail");
        assert_eq!(running.slug, "GMAIL_FETCH_EMAILS");
        assert!(running.arguments_summary.contains("query: from:boss"));
        let completed = composio("GMAIL_FETCH_EMAILS", ToolState::Completed)
            .presentation()
            .connector
            .unwrap();
        assert_eq!(completed.title, "Searched mail");
        let failed = composio("GMAIL_FETCH_EMAILS", ToolState::Failed)
            .presentation()
            .connector
            .unwrap();
        assert_eq!(failed.title, "Couldn't search mail");
        let cancelled = composio("GMAIL_FETCH_EMAILS", ToolState::Cancelled)
            .presentation()
            .connector
            .unwrap();
        assert_eq!(cancelled.title, "Stopped searching mail");
    }

    #[test]
    fn execute_presentation_carries_optional_account_label() {
        let with_account = call(
            "connectors_execute",
            json!({
                "tool_slug": "SLACK_POST_MESSAGE",
                "arguments": {"channel": "C1"},
                "account": "Trabajo"
            }),
            ToolState::Running,
        )
        .presentation()
        .connector
        .unwrap();
        assert_eq!(with_account.account.as_deref(), Some("Trabajo"));
        let without = composio("SLACK_POST_MESSAGE", ToolState::Running)
            .presentation()
            .connector
            .unwrap();
        assert!(without.account.is_none());
    }

    #[test]
    fn slack_and_github_slugs_map_to_their_apps_and_actions() {
        let slack = composio("SLACK_POST_MESSAGE", ToolState::Running)
            .presentation()
            .connector
            .unwrap();
        assert_eq!(
            (
                slack.app_id.as_str(),
                slack.app_name.as_str(),
                slack.title.as_str()
            ),
            ("slack", "Slack", "Posting message")
        );
        let github = composio("GITHUB_CREATE_AN_ISSUE", ToolState::Completed)
            .presentation()
            .connector
            .unwrap();
        assert_eq!(
            (
                github.app_id.as_str(),
                github.app_name.as_str(),
                github.title.as_str()
            ),
            ("github", "GitHub", "Created issue")
        );
        let gmail_send = composio("GMAIL_SEND_EMAIL", ToolState::Completed)
            .presentation()
            .connector
            .unwrap();
        assert_eq!(gmail_send.title, "Sent mail");
    }

    #[test]
    fn direct_mcp_tools_use_the_same_brand_and_state_titles() {
        let github = call(
            "mcp__github__search_repositories",
            json!({"query": "native-code"}),
            ToolState::Running,
        )
        .presentation()
        .connector
        .unwrap();
        assert_eq!(
            (github.app_id.as_str(), github.title.as_str()),
            ("github", "Searching repositories")
        );
        let github_short = call(
            "github__create_issue",
            json!({"title": "Bug"}),
            ToolState::Completed,
        )
        .presentation()
        .connector
        .unwrap();
        assert_eq!(github_short.title, "Created issue");
        let cloudflare = call(
            "mcp__cloudflare__zones_list",
            json!({}),
            ToolState::Completed,
        )
        .presentation()
        .connector
        .unwrap();
        assert_eq!(
            (
                cloudflare.app_id.as_str(),
                cloudflare.app_name.as_str(),
                cloudflare.title.as_str()
            ),
            ("cloudflare", "Cloudflare", "Listed zones")
        );
        let gmail = call(
            "mcp__google_workspace__gmail_search_messages",
            json!({"query": "invoice"}),
            ToolState::Completed,
        )
        .presentation()
        .connector
        .unwrap();
        assert_eq!(
            (
                gmail.app_id.as_str(),
                gmail.app_name.as_str(),
                gmail.title.as_str()
            ),
            ("gmail", "Gmail", "Searched mail")
        );
        let drive = call(
            "google_workspace_search_drive_files",
            json!({"query": "report"}),
            ToolState::Running,
        )
        .presentation()
        .connector
        .unwrap();
        assert_eq!(
            (drive.app_id.as_str(), drive.title.as_str()),
            ("googledrive", "Searching files")
        );
    }

    #[test]
    fn unknown_toolkit_falls_back_to_a_neutral_monogram_brand() {
        let shown = composio("ACME_DO_THING", ToolState::Running)
            .presentation()
            .connector
            .unwrap();
        assert_eq!(shown.app_id, "acme");
        assert_eq!(shown.app_name, "Acme");
        assert_eq!(shown.monogram, "AC");
        assert_eq!(shown.accent, NEUTRAL_ACCENT);
        assert_eq!(shown.title, "Doing thing");
    }

    #[test]
    fn arguments_and_output_summaries_are_bounded_and_redact_secrets() {
        let mut tool = call(
            "connectors_execute",
            json!({
                "tool_slug": "GITHUB_CREATE_AN_ISSUE",
                "arguments": {
                    "title": "Fix login",
                    "token": "ghp_supersecretvalue",
                    "body": "x".repeat(500),
                    "labels": ["bug", "urgent"],
                }
            }),
            ToolState::Failed,
        );
        tool.output = json!({
            "access_token": "ya29.secret-token-value",
            "error": "permission denied",
            "items": [1, 2, 3]
        })
        .to_string();
        let shown = tool.presentation().connector.unwrap();
        assert!(shown.arguments_summary.contains("title: Fix login"));
        assert!(shown.arguments_summary.contains("token: [redacted]"));
        assert!(!shown.arguments_summary.contains("ghp_supersecret"));
        assert!(shown.arguments_summary.chars().count() <= 240);
        assert!(shown.output_summary.contains("error: permission denied"));
        assert!(shown.output_summary.contains("items: 3 items"));
        assert!(!shown.output_summary.contains("ya29.secret"));
        assert!(shown.output_summary.chars().count() <= 400);
        assert_eq!(
            tool.output,
            json!({
                "access_token": "ya29.secret-token-value",
                "error": "permission denied",
                "items": [1, 2, 3]
            })
            .to_string()
        );
    }

    #[test]
    fn plain_text_output_is_flattened_redacted_and_bounded() {
        let mut tool = call(
            "connectors_execute",
            json!({"tool_slug": "SLACK_POST_MESSAGE", "arguments": {}}),
            ToolState::Failed,
        );
        let token = ["xox", "b-", "secret-test-token"].concat();
        tool.output = format!("Authorization: Bearer {token}\n{}", "line ".repeat(400));
        let shown = tool.presentation().connector.unwrap();
        assert!(!shown.output_summary.contains(&token));
        assert!(shown.output_summary.contains("[redacted]"));
        assert!(shown.output_summary.chars().count() <= 400);
        assert!(!shown.output_summary.contains('\n'));
    }

    #[test]
    fn oversized_json_output_never_leaks_a_secret_prefix() {
        let mut tool = call(
            "connectors_execute",
            json!({"tool_slug": "GMAIL_FETCH_EMAILS", "arguments": {}}),
            ToolState::Failed,
        );
        tool.output = format!(
            "{{\"access_token\":\"ya29.super-secret\",\"body\":\"{}\"}}",
            "x".repeat(20_000)
        );
        let shown = tool.presentation().connector.unwrap();
        assert!(!shown.output_summary.contains("ya29.super-secret"));
        assert!(shown.output_summary.contains("[redacted]"));
        assert!(shown.output_summary.chars().count() <= 400);
    }
}
