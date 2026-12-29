//! Visual-only tool captions shared by restored desktop blocks and live tools.
use super::{
    connectors::{self, ConnectorPresentation},
    ToolCall, ToolState,
};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolPresentation {
    pub action: String,
    pub target: String,
    /// Original path, before shortening it against the working directory.
    pub file_path: Option<String>,
    pub start_line: Option<u64>,
    /// Readable script, even when the caption describes a Read/Find/List.
    pub command: Option<String>,
    /// The model's own one-line explanation of a shell command, when it gave one.
    pub description: Option<String>,
    /// Top-level `&&`/`||`/`;` steps of an opaque chained command. Empty unless
    /// the command really chains two or more steps.
    pub steps: Vec<CommandStep>,
    /// A connector action (Composio `connectors_execute` or direct MCP tool),
    /// when this call reaches an external app.
    pub connector: Option<ConnectorPresentation>,
}

/// One step of a chained shell command, captioned like a standalone command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandStep {
    /// Operator joining this step to the previous one; `None` for the first.
    pub op: Option<&'static str>,
    pub command: String,
    pub action: &'static str,
    pub target: String,
    pub file_path: Option<String>,
    pub start_line: Option<u64>,
}

impl ToolPresentation {
    /// Only separate simple regex alternatives; preserve literal and complex queries.
    pub fn search_patterns(&self) -> Vec<&str> {
        let query = self.target.as_str();
        let single = || vec![query];
        if self.action != "Find" || query.contains(['\\', '[', ']', '(', ')']) {
            return single();
        }
        if let Some(command) = &self.command {
            let Some(args) = shlex::split(command) else {
                return single();
            };
            let binary = args.first().and_then(|arg| arg.rsplit('/').next());
            let extended = matches!(binary, Some("rg" | "ag" | "ack" | "egrep"))
                || (binary == Some("grep")
                    && args.iter().any(|arg| {
                        arg == "--extended-regexp"
                            || (arg.starts_with('-') && !arg.starts_with("--") && arg.contains('E'))
                    }));
            let literal_or_basic = args.iter().any(|arg| {
                matches!(arg.as_str(), "--fixed-strings" | "--basic-regexp")
                    || (arg.starts_with('-')
                        && !arg.starts_with("--")
                        && (arg.contains('F') || arg.contains('G')))
            });
            if !extended || literal_or_basic {
                return single();
            }
        }
        let patterns: Vec<_> = query.split('|').collect();
        if patterns.iter().any(|pattern| pattern.is_empty()) {
            single()
        } else {
            patterns
        }
    }
}

pub(super) fn present(call: &ToolCall, fallback_cwd: Option<&str>) -> ToolPresentation {
    if call.is_compaction() {
        return ToolPresentation {
            action: match call.state {
                ToolState::Running => "Compacting context…",
                ToolState::Completed => "Context compacted",
                ToolState::Failed => "Context compaction failed",
                ToolState::Cancelled => "Context compaction cancelled",
            }
            .into(),
            target: String::new(),
            file_path: None,
            start_line: None,
            command: None,
            description: None,
            steps: Vec::new(),
            connector: None,
        };
    }
    if call.is_handoff() {
        let input = serde_json::from_str::<Value>(&call.input).unwrap_or(Value::Null);
        let from = input["from"].as_str().unwrap_or("the previous model");
        return ToolPresentation {
            action: match call.state {
                ToolState::Running => format!("Transferring from {from}"),
                ToolState::Completed => format!("Transferred from {from}"),
                ToolState::Failed => format!("Transfer from {from} failed"),
                ToolState::Cancelled => format!("Transfer from {from} cancelled"),
            },
            target: String::new(),
            file_path: None,
            start_line: None,
            command: None,
            description: None,
            steps: Vec::new(),
            connector: None,
        };
    }
    if let Some(connector) = connectors::resolve(call) {
        return ToolPresentation {
            action: connector.app_name.clone(),
            target: connector.title.clone(),
            file_path: None,
            start_line: None,
            command: None,
            description: None,
            steps: Vec::new(),
            connector: Some(connector),
        };
    }
    if connectors::is_lookup(&call.name) {
        let input = serde_json::from_str::<Value>(&call.input).unwrap_or(Value::Null);
        return ToolPresentation {
            action: if call.state == ToolState::Running {
                "Looking up"
            } else {
                "Looked up"
            }
            .into(),
            target: string(&input, &["app", "query"]).unwrap_or_else(|| "connected apps".into()),
            file_path: None,
            start_line: None,
            command: None,
            description: None,
            steps: Vec::new(),
            connector: None,
        };
    }
    if let Some(step) = visual_tool(&call.name) {
        let running = call.state == ToolState::Running;
        let input = serde_json::from_str::<Value>(&call.input).unwrap_or(Value::Null);
        let fallback = if matches!(
            step,
            VisualStep::ArtifactDocs | VisualStep::ArtifactPublish | VisualStep::ArtifactUpdate
        ) {
            "an artifact"
        } else {
            "a chart"
        };
        let title = string(&input, &["title"]).unwrap_or_else(|| fallback.into());
        let (action, target) = match step {
            VisualStep::Docs => (
                if running { "Planning" } else { "Planned" },
                "a chart".into(),
            ),
            VisualStep::Check => (
                if running { "Checking" } else { "Checked" },
                "a chart".into(),
            ),
            VisualStep::Show => (if running { "Drawing" } else { "Drew" }, title),
            VisualStep::ArtifactDocs => (
                if running { "Planning" } else { "Planned" },
                "an artifact".into(),
            ),
            VisualStep::ArtifactPublish => {
                (if running { "Publishing" } else { "Published" }, title)
            }
            VisualStep::ArtifactUpdate => (if running { "Updating" } else { "Updated" }, title),
        };
        return ToolPresentation {
            action: action.into(),
            target,
            file_path: None,
            start_line: None,
            command: None,
            description: None,
            steps: Vec::new(),
            connector: None,
        };
    }
    if let Some(step) = image_tool(&call.name) {
        let (action, target) = image_activity(step, call.state.clone());
        return ToolPresentation {
            action: action.into(),
            target: target.into(),
            file_path: None,
            start_line: None,
            command: None,
            description: None,
            steps: Vec::new(),
            connector: None,
        };
    }
    if let Some(step) = web_tool(&call.name) {
        let (action, fallback_target) = web_activity(step, call.state.clone());
        let input = serde_json::from_str::<Value>(&call.input).unwrap_or(Value::Null);
        let target = web_step_target(step, &input).unwrap_or_else(|| fallback_target.to_owned());
        return ToolPresentation {
            action: action.into(),
            target,
            file_path: None,
            start_line: None,
            command: None,
            description: None,
            steps: Vec::new(),
            connector: None,
        };
    }
    if app_tool(&call.name) {
        let input = serde_json::from_str::<Value>(&call.input).unwrap_or(Value::Null);
        let (action, target) = app_activity(
            input["action"].as_str().unwrap_or(""),
            call.state == ToolState::Running,
        );
        return ToolPresentation {
            action: action.into(),
            target: target.into(),
            file_path: None,
            start_line: None,
            command: None,
            description: None,
            steps: Vec::new(),
            connector: None,
        };
    }
    let mut input = serde_json::from_str::<Value>(&call.input).unwrap_or(Value::Null);
    normalize_inputs(&mut input, 0);
    let desktop = call.display.as_ref().unwrap_or(&input["__desktop"]);
    let preview = &desktop["preview"];
    let mut records = Vec::new();
    inputs(&input, 0, &mut records);
    inputs(desktop, 0, &mut records);
    let field = |keys: &[&str]| -> Option<String> { records.iter().find_map(|v| string(v, keys)) };
    let cwd = field(&["cwd", "workingDirectory", "working_directory"])
        .or_else(|| fallback_cwd.map(str::to_owned));
    let path = field(&[
        "file_path",
        "path",
        "filePath",
        "targetFile",
        "target_file",
        "relative_workspace_path",
        "relativeWorkspacePath",
        "absolutePath",
        "uri",
        "file",
    ])
    .or_else(|| string(preview, &["path", "fileName"]))
    .or_else(|| location(desktop).and_then(|v| string(v, &["path", "filePath", "uri", "file"])));
    let query = field(&[
        "pattern",
        "query",
        "glob",
        "glob_pattern",
        "search_term",
        "regex",
    ])
    .or_else(|| string(preview, &["query"]));
    let start_line = records
        .iter()
        .find_map(|v| number(v, &["line", "offset", "startLine"]))
        .or_else(|| number(preview, &["startLine"]))
        .or_else(|| location(desktop).and_then(|v| number(v, &["line"])));
    let title = string(desktop, &["title"]).unwrap_or_else(|| call.name.clone());
    let kind = string(desktop, &["kind"])
        .filter(|kind| kind != "other")
        .or_else(|| string(preview, &["kind"]))
        .unwrap_or_default();
    let name = call.name.to_lowercase();
    let execute = matches!(
        name.as_str(),
        "bash" | "commandexecution" | "shell" | "execute" | "exec_command"
    ) || matches!(kind.as_str(), "execute" | "shell" | "bash");
    let raw_command = records
        .iter()
        .find_map(|v| {
            ["command", "cmd", "script"]
                .iter()
                .find_map(|key| command_value(&v[*key]))
        })
        .or_else(|| string(&input, &["__command"]))
        .or_else(|| execute.then(|| string(preview, &["title"])).flatten())
        .or_else(|| (execute && !input.is_object()).then(|| call.input.clone()));
    let command = raw_command
        .as_deref()
        .map(shell_command)
        .filter(|s| !s.is_empty());
    let mut shown = ToolPresentation {
        action: match name.as_str() {
            "read" => "Read",
            "write" => "Write",
            "edit" | "filechange" => "Edit",
            "grep" => "Find",
            "glob" => "List",
            "websearch" => "Search",
            _ => "",
        }
        .into(),
        target: String::new(),
        file_path: path.clone(),
        start_line,
        command,
        description: None,
        steps: Vec::new(),
        connector: None,
    };
    if execute {
        shown.description = field(&["description"]).map(|d| d.lines().next().unwrap_or("").into());
        // Trust the provider's parsed stages; skip unknown pipeline filters.
        for key in ["commandActions", "parsed_cmd", "parsedCmd"] {
            for action in records
                .iter()
                .filter_map(|v| v[key].as_array())
                .flatten()
                .rev()
            {
                let path = string(action, &["path"]);
                let verb = match action["type"].as_str() {
                    Some("read") if path.is_some() => "Read",
                    Some("listFiles" | "list_files") if path.is_some() => "List",
                    Some("search") if string(action, &["query"]).is_some() => "Find",
                    _ => continue,
                };
                shown.action = verb.into();
                shown.target = if verb == "Find" {
                    string(action, &["query"]).unwrap()
                } else {
                    display_path(path.as_deref().unwrap(), cwd.as_deref())
                };
                shown.file_path = path;
                return shown;
            }
        }
        if let Some((action, target)) = readable_title(&title) {
            shown.action = action.into();
            shown.target = if action == "Find" {
                query.unwrap_or_else(|| target.into())
            } else {
                display_path(path.as_deref().unwrap_or(target), cwd.as_deref())
            };
            if action != "Find" && shown.file_path.is_none() && looks_path(target) {
                shown.file_path = Some(target.into());
            }
            return shown;
        }
        if let Some(action) = shown.command.as_deref().and_then(app_cli_action) {
            let (action, target) = app_activity(action, call.state == ToolState::Running);
            shown.action = action.into();
            shown.target = target.into();
            return shown;
        }
        if let Some(step) = shown.command.as_deref().and_then(image_cli_action) {
            let (action, target) = image_activity(step, call.state.clone());
            shown.action = action.into();
            shown.target = target.into();
            return shown;
        }
        if let Some(step) = shown.command.as_deref().and_then(web_cli_action) {
            let (action, fallback) = web_activity(step, call.state.clone());
            shown.action = action.into();
            shown.target = shown
                .command
                .as_deref()
                .and_then(|command| web_cli_target(step, command))
                .unwrap_or_else(|| fallback.into());
            return shown;
        }
        if let Some(intent) = shown.command.as_deref().and_then(shell_intent) {
            shown.action = intent.action.into();
            shown.target = if intent.action == "Find" {
                intent.target
            } else {
                display_path(&intent.target, cwd.as_deref())
            };
            shown.file_path = intent.path;
            shown.start_line = shown.start_line.or(intent.line);
            return shown;
        }
        shown.action = "Run".into();
        shown.steps = shown
            .command
            .as_deref()
            .map(|command| command_steps(command, cwd.as_deref()))
            .unwrap_or_default();
        shown.target = shown
            .command
            .as_deref()
            .unwrap_or(&title)
            .lines()
            .next()
            .unwrap_or("")
            .into();
        // An execution working directory is never a file target.
        shown.file_path = None;
        return shown;
    }
    if let Some((action, target)) = readable_title(&title) {
        shown.action = action.into();
        shown.target = target.into();
    }
    if shown.action.is_empty() {
        shown.action = match kind.as_str() {
            "read" => "Read",
            "write" => "Write",
            "edit" => "Edit",
            "search" => "Find",
            _ => &call.name,
        }
        .into();
    }
    if matches!(shown.action.as_str(), "Read" | "Write" | "Edit" | "List") {
        shown.target = display_path(path.as_deref().unwrap_or(&shown.target), cwd.as_deref());
        if shown.file_path.is_none() && looks_path(&shown.target) {
            shown.file_path = Some(shown.target.clone());
        }
    } else if matches!(shown.action.as_str(), "Find" | "Search") {
        shown.target = query.clone().unwrap_or_else(|| shown.target.clone());
        if shown.target.is_empty() && !input.is_object() {
            shown.target = call.input.clone();
        }
    }
    if shown.target.is_empty() {
        shown.target = path.or(query).unwrap_or_else(|| {
            if title != call.name {
                title
            } else if input.is_object() {
                String::new()
            } else {
                call.input.clone()
            }
        });
    }
    shown.target = shown.target.lines().next().unwrap_or("").into();
    if shown.action == call.name {
        if let Some((server, tool)) = mcp_words(&call.name) {
            shown.action = tool;
            if shown.target.is_empty() {
                shown.target = server;
            }
        }
    }
    shown
}
/// Reads `mcp__issue-tracker__list_open` as ("issue tracker", "List open").
fn mcp_words(name: &str) -> Option<(String, String)> {
    let (server, tool) = name.strip_prefix("mcp__")?.split_once("__")?;
    let words = |text: &str| {
        text.split(['_', '-', '.'])
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let server = words(server);
    if server.is_empty() {
        return None;
    }
    let tool = words(tool);
    let mut chars = tool.chars();
    let first = chars.next()?;
    Some((server, first.to_uppercase().chain(chars).collect()))
}
/// A step of Native Code's own visual and artifact tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisualStep {
    Docs,
    Check,
    Show,
    ArtifactDocs,
    ArtifactPublish,
    ArtifactUpdate,
}

/// Recognizes Native Code's visual tools however a provider names an MCP tool:
/// `visual_show`, `native_code_visual:visual_show`,
/// `mcp__native_code_visual__visual_show` or `native_code_visual.visual_show`.
pub fn visual_tool(name: &str) -> Option<VisualStep> {
    let (server, tool) = name
        .rsplit_once("__")
        .or_else(|| name.rsplit_once(':'))
        .or_else(|| name.rsplit_once('.'))
        .unwrap_or(("", name));
    if !server.is_empty() && !server.contains("native_code_visual") {
        return None;
    }
    match tool {
        "visual_docs" => Some(VisualStep::Docs),
        "visual_check" => Some(VisualStep::Check),
        "visual_show" => Some(VisualStep::Show),
        "artifact_docs" => Some(VisualStep::ArtifactDocs),
        "artifact_publish" => Some(VisualStep::ArtifactPublish),
        "artifact_update" => Some(VisualStep::ArtifactUpdate),
        _ => None,
    }
}

/// A step of Native Code's image generation tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageStep {
    Docs,
    Generate,
    Edit,
}

/// Recognizes Native Code's image tools however a provider names an MCP tool:
/// `generate_image`, `native_code_image:generate_image`,
/// `mcp__native_code_image__generate_image` or
/// `native_code_image.generate_image`.
pub fn image_tool(name: &str) -> Option<ImageStep> {
    let (server, tool) = name
        .rsplit_once("__")
        .or_else(|| name.rsplit_once(':'))
        .or_else(|| name.rsplit_once('.'))
        .unwrap_or(("", name));
    if !server.is_empty() && !server.contains("native_code_image") {
        return None;
    }
    match tool {
        "image_docs" => Some(ImageStep::Docs),
        "generate_image" => Some(ImageStep::Generate),
        "edit_image" => Some(ImageStep::Edit),
        _ => None,
    }
}

/// The image action of a CLI fallback call in a shell command:
/// `native-code image generate --json …` or `.../native-code.exe image edit …`.
pub fn image_cli_action(command: &str) -> Option<ImageStep> {
    let parts: Vec<String> = shlex::split(command)
        .unwrap_or_else(|| command.split_whitespace().map(str::to_owned).collect());
    parts.windows(3).find_map(|window| {
        let binary = window[0].trim_matches(|c| c == '\'' || c == '"');
        let name = binary
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(binary)
            .to_ascii_lowercase();
        if !(name.starts_with("native-code") || name == "native-code.exe") || window[1] != "image" {
            return None;
        }
        match window[2].trim_matches(|c| c == '\'' || c == '"') {
            "generate" | "generate_image" => Some(ImageStep::Generate),
            "edit" | "edit_image" => Some(ImageStep::Edit),
            _ => None,
        }
    })
}

/// Caption for an image action: what it is doing, and its state-aware result.
pub fn image_activity(step: ImageStep, state: ToolState) -> (&'static str, &'static str) {
    let running = state == ToolState::Running;
    match step {
        ImageStep::Docs => (if running { "Planning" } else { "Planned" }, "an image"),
        ImageStep::Generate => match state {
            ToolState::Running => ("Generating", "an image"),
            ToolState::Completed => ("Generated", "an image"),
            ToolState::Failed => ("Image generation failed", ""),
            ToolState::Cancelled => ("Image generation cancelled", ""),
        },
        ImageStep::Edit => match state {
            ToolState::Running => ("Editing", "an image"),
            ToolState::Completed => ("Edited", "an image"),
            ToolState::Failed => ("Image edit failed", ""),
            ToolState::Cancelled => ("Image edit cancelled", ""),
        },
    }
}

/// A step of Native Code's built-in web search/reading tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebStep {
    Docs,
    Search,
    Fetch,
}

/// Recognizes Native Code's web tools however a provider names an MCP tool:
/// `web_search`, `native_code_web:web_search`,
/// `mcp__native_code_web__web_search` or `native_code_web.web_search`.
pub fn web_tool(name: &str) -> Option<WebStep> {
    let (server, tool) = name
        .rsplit_once("__")
        .or_else(|| name.rsplit_once(':'))
        .or_else(|| name.rsplit_once('.'))
        .unwrap_or(("", name));
    if !server.is_empty() && !server.contains("native_code_web") {
        return None;
    }
    match tool {
        "web_docs" => Some(WebStep::Docs),
        "web_search" => Some(WebStep::Search),
        "web_fetch" => Some(WebStep::Fetch),
        _ => None,
    }
}

/// The web action of a CLI fallback call in a shell command:
/// `native-code web search --json …` or `.../native-code.exe web fetch …`.
pub fn web_cli_action(command: &str) -> Option<WebStep> {
    let parts: Vec<String> = shlex::split(command)
        .unwrap_or_else(|| command.split_whitespace().map(str::to_owned).collect());
    parts.windows(3).find_map(|window| {
        let binary = window[0].trim_matches(|c| c == '\'' || c == '"');
        let name = binary
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(binary)
            .to_ascii_lowercase();
        if !(name.starts_with("native-code") || name == "native-code.exe") || window[1] != "web" {
            return None;
        }
        match window[2].trim_matches(|c| c == '\'' || c == '"') {
            "search" | "web_search" => Some(WebStep::Search),
            "fetch" | "web_fetch" => Some(WebStep::Fetch),
            "docs" | "web_docs" => Some(WebStep::Docs),
            _ => None,
        }
    })
}

/// Caption for a web action: what it is doing, and its state-aware result.
pub fn web_activity(step: WebStep, state: ToolState) -> (&'static str, &'static str) {
    match step {
        WebStep::Docs => match state {
            ToolState::Running => ("Planning", "web use"),
            ToolState::Completed => ("Planned", "web use"),
            ToolState::Failed => ("Web tool check failed", ""),
            ToolState::Cancelled => ("Web tool check cancelled", ""),
        },
        WebStep::Search => match state {
            ToolState::Running => ("Searching the web", "the web"),
            ToolState::Completed => ("Searched the web", "the web"),
            ToolState::Failed => ("Web search failed", "the web"),
            ToolState::Cancelled => ("Web search cancelled", "the web"),
        },
        WebStep::Fetch => match state {
            ToolState::Running => ("Reading", "a web page"),
            ToolState::Completed => ("Read", "a web page"),
            ToolState::Failed => ("Page read failed", "a web page"),
            ToolState::Cancelled => ("Page read cancelled", "a web page"),
        },
    }
}

fn collapse_single_line(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > max_chars {
        let mut out: String = collapsed
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect();
        out.push('…');
        out
    } else {
        collapsed
    }
}

fn web_step_target(step: WebStep, input: &Value) -> Option<String> {
    match step {
        WebStep::Search => input
            .get("query")
            .and_then(Value::as_str)
            .map(|query| collapse_single_line(query, 120))
            .filter(|query| !query.is_empty()),
        WebStep::Fetch => input
            .get("url")
            .and_then(Value::as_str)
            .map(|url| collapse_single_line(url, 200))
            .filter(|url| !url.is_empty()),
        WebStep::Docs => None,
    }
}

fn web_cli_target(step: WebStep, command: &str) -> Option<String> {
    let parts: Vec<String> = shlex::split(command)
        .unwrap_or_else(|| command.split_whitespace().map(str::to_owned).collect());
    let mut input: Option<Value> = None;
    let mut index = 0usize;
    while index < parts.len() {
        let part = parts[index].as_str();
        if part == "--json" || part == "--input" {
            if let Some(raw) = parts
                .get(index + 1)
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            {
                input = Some(raw);
            }
            index += 2;
            continue;
        }
        if part.starts_with('{') {
            if let Ok(value) = serde_json::from_str::<Value>(part) {
                input = Some(value);
            }
        } else if part == "--query" || part == "--url" {
            if let Some(value) = parts.get(index + 1) {
                let key = if part == "--query" { "query" } else { "url" };
                let mut map = input.take().unwrap_or_else(|| serde_json::json!({}));
                if !map.is_object() {
                    map = serde_json::json!({});
                }
                map[key] = Value::String(value.clone());
                input = Some(map);
            }
            index += 2;
            continue;
        }
        index += 1;
    }
    input
        .as_ref()
        .and_then(|input| web_step_target(step, input))
}

/// A Bot's app tool however a provider names it: `mcp__native_code_app__app`,
/// `native_code_app.app` or `native_code_app:app`.
pub fn app_tool(name: &str) -> bool {
    name.rsplit_once("__")
        .or_else(|| name.rsplit_once(':'))
        .or_else(|| name.rsplit_once('.'))
        .is_some_and(|(server, tool)| server.contains("native_code_app") && tool == "app")
}

/// The action of a Bot's app CLI call in a shell command:
/// `'/Applications/Native Code.app/…/native-code' app memory.add --json …`.
pub fn app_cli_action(command: &str) -> Option<&str> {
    let words: Vec<&str> = command.split_whitespace().collect();
    words.windows(3).find_map(|w| {
        let binary = w[0].trim_matches(|c| c == '\'' || c == '"');
        let name = binary.rsplit('/').next().unwrap_or(binary);
        (w[1] == "app"
            && name.to_ascii_lowercase().starts_with("native-code")
            && w[2].contains('.'))
        .then_some(w[2])
    })
}

/// A caption for an app action: what it is doing while running, what it did
/// once done, and what to.
pub fn app_activity(action: &str, running: bool) -> (&'static str, &'static str) {
    let (doing, done, target) = match action {
        "memory.add" | "memory.replace" | "memory.remove" => ("Remembering", "Remembered", "that"),
        "memory.read" | "memory.search" => ("Checking", "Checked", "memory"),
        "memory.pin" => ("Pinning", "Pinned", "memory"),
        "memory.fit" => ("Consolidating", "Consolidated", "memory"),
        "sessions.start" => ("Starting", "Started", "a session"),
        "sessions.send" | "sessions.draft" => ("Messaging", "Messaged", "a session"),
        "sessions.list" | "sessions.read" => ("Checking", "Checked", "sessions"),
        "sessions.stop" | "sessions.archive" | "sessions.delete" => {
            ("Updating", "Updated", "a session")
        }
        "artifacts.write" => ("Writing", "Wrote", "a document"),
        "artifacts.list" | "artifacts.read" => ("Reading", "Read", "documents"),
        "notes.write" => ("Writing", "Wrote", "a note"),
        "notes.list" | "notes.read" => ("Reading", "Read", "notes"),
        "todos.create" => ("Adding", "Added", "a to-do"),
        "todos.update" | "todos.complete" | "todos.delete" => ("Updating", "Updated", "a to-do"),
        "todos.list" | "todos.read" => ("Reading", "Read", "to-dos"),
        "inbox.list" => ("Checking", "Checked", "what needs you"),
        "inbox.resolve" => ("Resolving", "Resolved", "a pending request"),
        "habits.list" => ("Checking", "Checked", "habits"),
        "habits.run" => ("Running", "Ran", "a habit"),
        a if a.starts_with("habits.") => ("Updating", "Updated", "habits"),
        "automations.list" | "automations.read" => ("Checking", "Checked", "automations"),
        "automations.create" => ("Creating", "Created", "an automation"),
        "automations.update" => ("Updating", "Updated", "an automation"),
        "automations.pause" => ("Pausing", "Paused", "an automation"),
        "automations.resume" => ("Resuming", "Resumed", "an automation"),
        "automations.run" => ("Running", "Ran", "an automation"),
        "automations.delete" => ("Deleting", "Deleted", "an automation"),
        "automations.undo" => ("Restoring", "Restored", "an automation"),
        "soul.update" => ("Updating", "Updated", "instructions"),
        "soul.read" => ("Checking", "Checked", "instructions"),
        "models.list" => ("Checking", "Checked", "models"),
        "chat.note" => ("Noting", "Noted", "progress"),
        "chat.card" => ("Preparing", "Prepared", "a card"),
        a if a.starts_with("worktrees.") || a.starts_with("folders.") => {
            ("Organizing", "Organized", "the project")
        }
        _ => ("Using", "Used", "the app"),
    };
    (if running { doing } else { done }, target)
}

fn location(value: &Value) -> Option<&Value> {
    let locations = value.get("locations").or_else(|| value.get("location"))?;
    locations
        .as_array()
        .and_then(|items| items.iter().find(|item| item.is_object()))
        .or_else(|| locations.is_object().then_some(locations))
}
// Parse nested argument bags on the disposable display copy only. Raw input
// stays byte-for-byte available through ToolCall::input_detail.
fn normalize_inputs(value: &mut Value, depth: usize) {
    if depth > 5 {
        return;
    }
    if let Some(text) = value.as_str() {
        if let Ok(parsed) = serde_json::from_str::<Value>(text) {
            if parsed.is_object() || parsed.is_array() {
                *value = parsed;
            }
        }
    }
    if let Some(items) = value.as_array_mut() {
        for item in items {
            normalize_inputs(item, depth + 1);
        }
    } else if let Some(object) = value.as_object_mut() {
        for key in [
            "arguments",
            "args",
            "params",
            "input",
            "rawInput",
            "raw_input",
            "__desktop",
        ] {
            if let Some(nested) = object.get_mut(key) {
                normalize_inputs(nested, depth + 1);
            }
        }
    }
}
fn inputs<'a>(value: &'a Value, depth: usize, out: &mut Vec<&'a Value>) {
    if depth > 5 {
        return;
    }
    if let Some(items) = value.as_array() {
        for item in items {
            inputs(item, depth + 1, out);
        }
        return;
    }
    if !value.is_object() {
        return;
    }
    out.push(value);
    for key in [
        "arguments",
        "args",
        "params",
        "input",
        "rawInput",
        "raw_input",
        "__desktop",
    ] {
        inputs(&value[key], depth + 1, out);
    }
}
fn string(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        value[*key]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    })
}
fn number(value: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter()
        .find_map(|key| {
            value[*key]
                .as_u64()
                .or_else(|| value[*key].as_str()?.parse().ok())
        })
        .filter(|n| *n > 0)
}
fn readable_title(title: &str) -> Option<(&'static str, &str)> {
    ["Read", "Find", "List", "Edit", "Write", "Search"]
        .into_iter()
        .find_map(|action| {
            title
                .strip_prefix(action)?
                .strip_prefix(' ')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|target| (action, target))
        })
}
fn looks_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\n', '\r'])
        && (path.starts_with('/')
            || path.contains('/')
            || path.contains('\\')
            || (!path.contains(char::is_whitespace) && path.contains('.')))
}
fn display_path(path: &str, cwd: Option<&str>) -> String {
    let path = path.strip_prefix("file://").unwrap_or(path);
    cwd.and_then(|cwd| path.strip_prefix(cwd.trim_end_matches(['/', '\\'])))
        .and_then(|rest| rest.strip_prefix('/').or_else(|| rest.strip_prefix('\\')))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(path)
        .into()
}
/// Render argv faithfully enough to preserve quoted filenames in details.
fn command_value(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        return Some(text.into());
    }
    let args: Vec<_> = value
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<_>>()?;
    shlex::try_join(args).ok()
}
pub(super) fn shell_command(command: &str) -> String {
    let mut current = command.trim().to_owned();
    for _ in 0..2 {
        let Some(parts) = shlex::split(&current) else {
            break;
        };
        let Some(binary) = parts.first().and_then(|s| s.rsplit(['/', '\\']).next()) else {
            break;
        };
        let unix = matches!(binary, "sh" | "bash" | "zsh" | "dash" | "ksh");
        let powershell = matches!(
            binary.to_lowercase().as_str(),
            "powershell" | "powershell.exe" | "pwsh" | "pwsh.exe"
        );
        let cmd = matches!(binary.to_lowercase().as_str(), "cmd" | "cmd.exe");
        let flag = parts.iter().enumerate().skip(1).find(|(_, part)| {
            if unix {
                part.as_str() == "--command"
                    || (part.starts_with('-') && !part.starts_with("--") && part.contains('c'))
            } else if powershell {
                matches!(
                    part.to_lowercase().as_str(),
                    "-command" | "-c" | "-file" | "-f"
                )
            } else {
                cmd && part.eq_ignore_ascii_case("/c")
            }
        });
        let Some((at, flag)) = flag else { break };
        if powershell && matches!(flag.to_lowercase().as_str(), "-file" | "-f") {
            break;
        }
        let Some(script) = parts.get(at + 1) else {
            break;
        };
        current = if (powershell || cmd) && parts.len() > at + 2 {
            parts[at + 1..].join(" ")
        } else {
            script.trim().into()
        };
    }
    current
}
struct Intent {
    action: &'static str,
    target: String,
    path: Option<String>,
    line: Option<u64>,
}
fn intent(action: &'static str, target: String, line: Option<u64>) -> Intent {
    Intent {
        action,
        path: (action != "Find").then(|| target.clone()),
        target,
        line,
    }
}
/// Split only at top-level `&&`, `||`, `;` and newlines. Pipelines stay one step,
/// and anything opaque (substitution, subshells, heredocs) keeps the raw command.
fn command_steps(command: &str, cwd: Option<&str>) -> Vec<CommandStep> {
    if command.len() > 4000 || command.contains("<<") {
        return Vec::new();
    }
    let bytes = command.as_bytes();
    let mut parts: Vec<(Option<&'static str>, &str)> = Vec::new();
    let mut op = None;
    let mut start = 0;
    let mut quote = None;
    let mut escaped = false;
    let mut at = 0;
    while at < bytes.len() {
        let ch = bytes[at];
        if escaped {
            escaped = false;
        } else if ch == b'\\' && quote != Some(b'\'') {
            escaped = true;
        } else if matches!(ch, b'\'' | b'"') {
            if quote == Some(ch) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(ch);
            }
        } else if ch == b'`' || (ch == b'$' && quote != Some(b'\'')) {
            return Vec::new();
        } else if quote.is_none() {
            if matches!(ch, b'(' | b')' | b'{' | b'}') {
                return Vec::new();
            }
            let next = bytes.get(at + 1).copied();
            let joined = match (ch, next) {
                (b'&', Some(b'&')) => Some(("&&", 2)),
                (b'|', Some(b'|')) => Some(("||", 2)),
                (b';', _) => Some((";", 1)),
                (b'\n', _) => Some((";", 1)),
                _ => None,
            };
            if let Some((sep, len)) = joined {
                let part = command[start..at].trim();
                if !part.is_empty() {
                    parts.push((op, part));
                    op = Some(sep);
                }
                at += len;
                start = at;
                continue;
            }
        }
        at += 1;
    }
    if quote.is_some() {
        return Vec::new();
    }
    let rest = command[start..].trim();
    if !rest.is_empty() {
        parts.push((op, rest));
    }
    if parts.len() < 2 {
        return Vec::new();
    }
    parts
        .into_iter()
        .enumerate()
        .map(|(index, (op, part))| {
            let intent = shell_intent(part);
            CommandStep {
                op: (index > 0).then_some(op.unwrap_or(";")),
                command: part.into(),
                action: intent.as_ref().map_or("Run", |i| i.action),
                target: intent.as_ref().map_or_else(
                    || part.into(),
                    |i| {
                        if i.action == "Find" {
                            i.target.clone()
                        } else {
                            display_path(&i.target, cwd)
                        }
                    },
                ),
                file_path: intent.as_ref().and_then(|i| i.path.clone()),
                start_line: intent.and_then(|i| i.line),
            }
        })
        .collect()
}
/// Deliberately conservative fallback: reject substitution, redirects and opaque
/// stages. A command that happens to mention `cat` must never become a Read.
fn shell_intent(command: &str) -> Option<Intent> {
    if command.len() > 2000 {
        return None;
    }
    let mut stages = Vec::new();
    let mut start = 0;
    let mut quote = None;
    let mut escaped = false;
    for (at, ch) in command.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if matches!(ch, '\'' | '"') {
            if quote == Some(ch) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(ch);
            }
            continue;
        }
        if ch == '`' || (ch == '$' && quote != Some('\'')) {
            return None;
        }
        if quote.is_some() {
            continue;
        }
        if matches!(ch, '<' | '>' | '(' | ')') {
            return None;
        }
        if matches!(ch, ';' | '|' | '&' | '\n') {
            if !command[start..at].trim().is_empty() {
                stages.push(command[start..at].trim());
            }
            start = at + ch.len_utf8();
        }
    }
    if quote.is_some() {
        return None;
    }
    if !command[start..].trim().is_empty() {
        stages.push(command[start..].trim());
    }
    let mut last = None;
    for stage in stages {
        let args = shlex::split(stage)?;
        let bin = args.first()?.rsplit('/').next()?;
        let value_flags: &[&str] = match bin {
            "head" | "tail" => &["-n", "-c", "--lines", "--bytes"],
            "rg" | "grep" | "ag" | "ack" | "egrep" | "fgrep" => &[
                "-g",
                "--glob",
                "-t",
                "--type",
                "-A",
                "-B",
                "-C",
                "-m",
                "--max-count",
                "--context",
            ],
            "bat" | "batcat" => &["--style", "--theme", "--language", "-l"],
            _ => &[],
        };
        let mut positional = Vec::new();
        let mut skip = false;
        let mut literal = false;
        for arg in args.iter().skip(1) {
            if skip {
                skip = false;
                continue;
            }
            if arg == "--" {
                literal = true;
                continue;
            }
            if !literal && value_flags.contains(&arg.as_str()) {
                skip = true;
                continue;
            }
            if literal || !arg.starts_with('-') {
                positional.push(arg.clone());
            }
        }
        last = match bin {
            "cd" | "pwd" | "echo" | "printf" | "true" | "wc" => last,
            "cat" | "bat" | "batcat" | "nl" | "less" | "more" | "tac" | "head" | "tail" => {
                // Multiple files need their real command, not a misleading single-file caption.
                if positional.len() != 1 {
                    return None;
                }
                Some(intent("Read", positional[0].clone(), None))
            }
            "sed" => {
                // Only a print-address script is known to be a read. Never sed -i.
                if args
                    .iter()
                    .any(|a| a == "-i" || a.starts_with("-i") || a.starts_with("--in-place"))
                    || positional.len() != 2
                {
                    return None;
                }
                let script = positional[0].strip_suffix('p')?;
                if !script
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, ',' | '$'))
                {
                    return None;
                }
                let line = script.split(',').next()?.parse().ok();
                Some(intent("Read", positional[1].clone(), line))
            }
            "rg" if args.iter().any(|a| a == "--files") => {
                Some(intent("Find", "files".into(), None))
            }
            "rg" | "grep" | "egrep" | "fgrep" | "ag" | "ack" => {
                // Pattern files and replacement/preprocessor modes aren't simple searches.
                if args
                    .iter()
                    .any(|a| matches!(a.as_str(), "-f" | "--file" | "--pre" | "--replace" | "-r"))
                {
                    return None;
                }
                let query = args
                    .windows(2)
                    .find(|pair| matches!(pair[0].as_str(), "-e" | "--regexp"))
                    .map(|pair| pair[1].clone())
                    .or_else(|| positional.first().cloned())?;
                Some(intent("Find", query, None))
            }
            "ls" | "tree" if positional.len() == 1 => {
                Some(intent("List", positional[0].clone(), None))
            }
            _ => return None,
        };
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn call(name: &str, input: Value) -> ToolCall {
        let mut call = ToolCall::new("one", name);
        call.input = input.to_string();
        call
    }

    #[test]
    fn mcp_display_names_need_both_server_and_tool() {
        assert_eq!(
            mcp_words("mcp__issue-tracker__list_open"),
            Some(("issue tracker".into(), "List open".into()))
        );
        assert_eq!(mcp_words("mcp____list_open"), None);
        assert_eq!(mcp_words("mcp__issue-tracker__"), None);
        assert_eq!(mcp_words("mcp__---____list_open"), None);
    }

    #[test]
    fn bot_app_calls_read_as_what_they_do() {
        assert!(app_tool("mcp__native_code_app__app"));
        assert!(app_tool("native_code_app.app"));
        assert!(!app_tool("mcp__other__app"));
        assert!(!app_tool("mcp__native_code_visual__visual_show"));
        assert_eq!(
            app_cli_action(
                r#"'/Applications/Native Code.app/Contents/MacOS/native-code' app memory.add --json '{"fact":"x"}'"#
            ),
            Some("memory.add")
        );
        assert_eq!(app_cli_action("git log app memory.add"), None);
        assert_eq!(app_cli_action("native-code app help"), None);

        let running = call(
            "mcp__native_code_app__app",
            json!({"action":"sessions.start","input":{"prompt":"x"}}),
        );
        let shown = running.presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Starting", "a session")
        );
        let mut done = call(
            "Bash",
            json!({"command":"/opt/native-code app memory.add --json '{\"fact\":\"x\"}'"}),
        );
        done.state = ToolState::Completed;
        let shown = done.presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Remembered", "that")
        );
    }

    #[test]
    fn search_pills_separate_simple_regex_alternatives() {
        for (name, input) in [
            (
                "Grep",
                json!({"pattern":"model_settings_menu|render_model_settings|self.models|models.clone"}),
            ),
            (
                "Bash",
                json!({"command":"rg -n 'model_settings_menu|render_model_settings|self.models|models.clone' src"}),
            ),
        ] {
            let shown = call(name, input).presentation();
            assert_eq!(
                shown.search_patterns(),
                [
                    "model_settings_menu",
                    "render_model_settings",
                    "self.models",
                    "models.clone"
                ]
            );
        }
    }

    #[test]
    fn search_pills_preserve_regex_structure_and_literal_searches() {
        for query in [
            r"foo\|bar",
            "[a|b]",
            "(foo|bar)|baz",
            "(?i)foo|bar",
            "foo||bar",
            "|foo",
            "foo|",
        ] {
            let shown = call("Grep", json!({"pattern":query})).presentation();
            assert_eq!(shown.search_patterns(), [query]);
        }
        for command in [
            "rg -F 'foo|bar' src",
            "rg -nF 'foo|bar' src",
            "rg --fixed-strings 'foo|bar' src",
            "grep 'foo|bar' src/a.rs",
            "fgrep 'foo|bar' src/a.rs",
        ] {
            let shown = call("Bash", json!({"command":command})).presentation();
            assert_eq!(shown.search_patterns(), ["foo|bar"], "{command}");
        }
        let shown = call("WebSearch", json!({"query":"foo|bar"})).presentation();
        assert_eq!(shown.search_patterns(), ["foo|bar"]);
    }
    #[test]
    fn live_codex_uses_last_meaningful_stage_and_cwd_boundary() {
        let call = call(
            "commandExecution",
            json!({"command":"cat /repo/src/a.rs | rg needle", "cwd":"/repo", "commandActions":[{"type":"read", "path":"/repo/src/a.rs"},{"type":"search","query":"needle","path":"/repo/src/a.rs"},{"type":"unknown"}]}),
        );
        let shown = call.presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Find", "needle")
        );
        assert_eq!(shown.file_path.as_deref(), Some("/repo/src/a.rs"));
        assert_eq!(
            display_path("/repository/file", Some("/repo")),
            "/repository/file"
        );
    }
    #[test]
    fn read_supports_nested_arguments_and_line() {
        let call = call(
            "Read",
            json!({"arguments":{"file_path":"/repo/src/lib.rs","offset":42},"cwd":"/repo"}),
        );
        let shown = call.presentation();
        assert_eq!(shown.target, "src/lib.rs");
        assert_eq!(shown.file_path.as_deref(), Some("/repo/src/lib.rs"));
        assert_eq!(shown.start_line, Some(42));
    }
    #[test]
    fn scripts_are_unwrapped_only_for_display() {
        let input =
            json!({"command":["/bin/zsh","-lc","sed -n '12,30p' 'src/my file.rs'"], "cwd":"/repo"});
        let call = call("commandExecution", input.clone());
        let shown = call.presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Read", "src/my file.rs")
        );
        assert_eq!(shown.start_line, Some(12));
        assert_eq!(
            shown.command.as_deref(),
            Some("sed -n '12,30p' 'src/my file.rs'")
        );
        assert_eq!(call.input, input.to_string());
    }
    #[test]
    fn opaque_or_mutating_commands_stay_commands() {
        for command in [
            "npm run cat",
            "python -c 'print(1)'",
            "cat x; cargo test",
            "sed -i '1,5p' file.rs",
            "cat x > y",
            "cat $(touch x)",
            "rg --pre script needle src",
            "head -n 20",
        ] {
            let shown = call("Bash", json!({"command":command})).presentation();
            assert_eq!(shown.action, "Run", "{command}");
            assert_eq!(shown.target, command);
            assert_eq!(shown.file_path, None);
        }
    }
    #[test]
    fn old_rollout_actions_and_pathless_file_lists_are_readable() {
        let shown = call(
            "commandExecution",
            json!({"command":"rg --files -g AGENTS.md", "parsed_cmd":[{"type":"listFiles"}]}),
        )
        .presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Find", "files")
        );
        let shown = call("commandExecution", json!({"command":"opaque", "parsed_cmd":[{"type":"read","path":"/repo/a.rs"}], "cwd":"/repo"})).presentation();
        assert_eq!(shown.target, "a.rs");
    }
    #[test]
    fn encoded_arguments_and_worktree_base_are_display_only() {
        let input =
            json!({"arguments":"{ \"filePath\": \"/repo/feature/src/main.rs\", \"line\": 9 }"});
        let call = call("Read", input.clone());
        let shown = call.presentation_in(Some("/repo/feature"));
        assert_eq!(shown.target, "src/main.rs");
        assert_eq!(
            shown.file_path.as_deref(),
            Some("/repo/feature/src/main.rs")
        );
        assert_eq!(shown.start_line, Some(9));
        assert_eq!(call.input, input.to_string());
        assert_eq!(
            serde_json::from_str::<Value>(&call.input_detail()).unwrap(),
            input
        );
    }
    #[test]
    fn chained_commands_split_into_captioned_steps() {
        let shown = call(
            "Bash",
            json!({"command":"git status --short && cat package.json && sed -n '1,260p' /repo/scripts/build.mjs; npm test || true", "cwd":"/repo", "description":"Inspect build scripts\nmore"}),
        )
        .presentation();
        assert_eq!(shown.action, "Run");
        assert_eq!(shown.description.as_deref(), Some("Inspect build scripts"));
        let steps: Vec<_> = shown
            .steps
            .iter()
            .map(|s| (s.op, s.action, s.target.as_str()))
            .collect();
        assert_eq!(
            steps,
            [
                (None, "Run", "git status --short"),
                (Some("&&"), "Read", "package.json"),
                (Some("&&"), "Read", "scripts/build.mjs"),
                (Some(";"), "Run", "npm test"),
                (Some("||"), "Run", "true"),
            ]
        );
        assert_eq!(shown.steps[2].start_line, Some(1));
        assert_eq!(
            shown.steps[2].file_path.as_deref(),
            Some("/repo/scripts/build.mjs")
        );
    }
    #[test]
    fn opaque_or_single_commands_have_no_steps() {
        for command in [
            "cargo test",
            "rg foo src | head",
            "echo 'a && b'",
            "cd $(pwd) && ls",
            "(cd x && make) && ls",
            "cat <<EOF && ls\nx\nEOF",
            "cargo build 2>&1 | tail",
        ] {
            let shown = call("Bash", json!({"command":command})).presentation();
            assert!(shown.steps.is_empty(), "{command}");
        }
        let shown = call("Bash", json!({"command":"cd src && cat a.rs"})).presentation();
        assert_eq!(shown.action, "Read");
        assert!(shown.steps.is_empty());
    }
}

#[cfg(test)]
mod visual_tests {
    use super::*;

    #[test]
    fn visual_tools_read_as_chart_steps_under_every_provider_name() {
        for name in [
            "visual_show",
            "native_code_visual:visual_show",
            "mcp__native_code_visual__visual_show",
            "native_code_visual.visual_show",
        ] {
            assert_eq!(visual_tool(name), Some(VisualStep::Show), "{name}");
        }
        assert_eq!(visual_tool("other_server:visual_show"), None);
        assert_eq!(visual_tool("visual_publish"), None);
        let mut call = ToolCall::new("1", "native_code_visual:visual_show");
        call.input = r#"{"title":"Stars per week","source":"return () => null"}"#.into();
        call.state = ToolState::Completed;
        let shown = call.presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Drew", "Stars per week")
        );
    }

    #[test]
    fn web_tools_and_cli_fallback_read_as_web_steps_under_every_name() {
        for name in [
            "web_search",
            "native_code_web:web_search",
            "mcp__native_code_web__web_search",
            "native_code_web.web_search",
        ] {
            assert_eq!(web_tool(name), Some(WebStep::Search), "{name}");
        }
        for name in ["web_fetch", "mcp__native_code_web__web_fetch"] {
            assert_eq!(web_tool(name), Some(WebStep::Fetch), "{name}");
        }
        assert_eq!(web_tool("web_docs"), Some(WebStep::Docs));
        // Other MCP servers keep their own web_search/web_fetch tools.
        assert_eq!(web_tool("mcp__searxng__web_search"), None);
        assert_eq!(web_tool("other_server:web_fetch"), None);
        assert_eq!(web_tool("web_scrape"), None);

        let mut call = ToolCall::new("1", "mcp__native_code_web__web_search");
        call.input = r#"{"query":"rust programming language","limit":5}"#.into();
        call.state = ToolState::Running;
        assert_eq!(call.web_step(), Some(WebStep::Search));
        let shown = call.presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Searching the web", "rust programming language")
        );
        call.state = ToolState::Completed;
        let shown = call.presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Searched the web", "rust programming language")
        );
        call.state = ToolState::Failed;
        assert_eq!(call.presentation().action, "Web search failed");
        call.state = ToolState::Cancelled;
        assert_eq!(call.presentation().action, "Web search cancelled");

        let mut fetch = ToolCall::new("2", "native_code_web:web_fetch");
        fetch.input = r#"{"url":"https://example.com/docs"}"#.into();
        fetch.state = ToolState::Running;
        assert_eq!(fetch.web_step(), Some(WebStep::Fetch));
        let shown = fetch.presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Reading", "https://example.com/docs")
        );
        fetch.state = ToolState::Completed;
        assert_eq!(fetch.presentation().action, "Read");
        fetch.state = ToolState::Failed;
        assert_eq!(fetch.presentation().action, "Page read failed");
        let mut docs = ToolCall::new("3", "web_docs");
        docs.state = ToolState::Running;
        assert_eq!(
            web_activity(WebStep::Docs, ToolState::Running).0,
            "Planning"
        );
        assert_eq!(docs.presentation().target, "web use");

        // CLI fallback inside a shell call keeps the same web presentation
        // and reads the query/url from --json or --query/--url.
        let mut shell = ToolCall::new("4", "Bash");
        shell.input = serde_json::json!({
            "command": "'C:/Program Files/Native Code/native-code.exe' web search --json '{\"query\":\"rust news\"}'"
        })
        .to_string();
        shell.state = ToolState::Running;
        assert_eq!(shell.web_step(), Some(WebStep::Search));
        let shown = shell.presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Searching the web", "rust news")
        );
        shell.input = serde_json::json!({
            "command": "native-code web fetch --url https://example.com/ --max-chars 500"
        })
        .to_string();
        shell.state = ToolState::Completed;
        assert_eq!(shell.web_step(), Some(WebStep::Fetch));
        let shown = shell.presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Read", "https://example.com/")
        );
        assert_eq!(web_cli_action("native-code web docs"), Some(WebStep::Docs));
        // Unrelated binaries and subcommands are ignored.
        assert_eq!(web_cli_action("other-tool web search"), None);
        assert_eq!(web_cli_action("native-code image generate"), None);
    }

    #[test]
    fn image_tools_and_cli_fallback_read_as_image_steps_under_every_name() {
        for name in [
            "generate_image",
            "native_code_image:generate_image",
            "mcp__native_code_image__generate_image",
            "native_code_image.generate_image",
        ] {
            assert_eq!(image_tool(name), Some(ImageStep::Generate), "{name}");
        }
        for name in [
            "edit_image",
            "mcp__native_code_image__edit_image",
            "native_code_image:edit_image",
        ] {
            assert_eq!(image_tool(name), Some(ImageStep::Edit), "{name}");
        }
        assert_eq!(image_tool("image_docs"), Some(ImageStep::Docs));
        assert_eq!(image_tool("other_server:generate_image"), None);
        assert_eq!(image_tool("image_publish"), None);

        let mut call = ToolCall::new("1", "mcp__native_code_image__generate_image");
        call.input = r#"{"prompt":"a desk","size":"1024x1024"}"#.into();
        call.state = ToolState::Running;
        assert_eq!(call.image_step(), Some(ImageStep::Generate));
        let shown = call.presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Generating", "an image")
        );
        call.state = ToolState::Completed;
        assert_eq!(call.presentation().action, "Generated");

        call.name = "mcp__native_code_image__edit_image".into();
        call.state = ToolState::Failed;
        assert_eq!(call.presentation().action, "Image edit failed");

        // CLI fallback inside a shell call keeps the same card presentation.
        let mut shell = ToolCall::new("2", "Bash");
        shell.input = serde_json::json!({
            "command": "'C:/Program Files/Native Code/native-code.exe' image edit --artifact painted --prompt 'add a lamp'"
        })
        .to_string();
        shell.state = ToolState::Running;
        assert_eq!(shell.image_step(), Some(ImageStep::Edit));
        let shown = shell.presentation();
        assert_eq!(
            (shown.action.as_str(), shown.target.as_str()),
            ("Editing", "an image")
        );
        assert_eq!(image_cli_action("native-code image docs"), None);
    }
}
