//! Provider-neutral tool presentation, persisted as a native `tool` row.
use serde::{Deserialize, Serialize};
mod connectors;
mod presentation;
pub mod tasks;
pub use connectors::{connector_app_ids, ConnectorPresentation};
pub use presentation::{
    app_activity, app_cli_action, app_tool, image_activity, image_cli_action, image_tool,
    visual_tool, web_activity, web_cli_action, web_tool, CommandStep, ImageStep, ToolPresentation,
    VisualStep, WebStep,
};

/// The app's own step while a conversation carries over from another model.
pub const HANDOFF: &str = "providerHandoff";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolState {
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: String,
    pub output: String,
    pub state: ToolState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<tasks::Panel>,
    /// Descriptive provider/desktop metadata, separate from actual arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<serde_json::Value>,
}
impl ToolCall {
    pub fn new(id: &str, name: &str) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            input: String::new(),
            output: String::new(),
            state: ToolState::Running,
            panel: None,
            display: None,
        }
    }
    pub fn is_compaction(&self) -> bool {
        self.name == "contextCompaction"
    }
    pub fn is_handoff(&self) -> bool {
        self.name == HANDOFF
    }
    /// Session milestones read as a status line rather than a tool step.
    pub fn is_milestone(&self) -> bool {
        self.is_compaction() || self.is_handoff()
    }
    pub fn append_output(&mut self, delta: &str) {
        self.output.push_str(delta);
        self.bound_output();
    }
    pub fn bound_output(&mut self) {
        // Keep a useful tail without retaining unbounded command output in the UI.
        // Web results are parsed as one JSON document by the native card; a
        // maximal web_fetch window (50k characters plus JSON escaping) can
        // exceed 64 KiB and must keep its head or the card cannot read it.
        const LIMIT: usize = 64 * 1024;
        let limit = if matches!(self.web_step(), Some(WebStep::Search | WebStep::Fetch)) {
            160 * 1024
        } else {
            LIMIT
        };
        if self.output.len() > limit {
            let mut at = self.output.len() - limit;
            while !self.output.is_char_boundary(at) {
                at += 1;
            }
            self.output = format!("… earlier output omitted …\n{}", &self.output[at..]);
        }
    }
    /// One of Native Code's own visual tools, under any provider's naming.
    pub fn visual_step(&self) -> Option<VisualStep> {
        visual_tool(&self.name)
    }
    /// One of Native Code's image tools, directly or through the CLI fallback
    /// from a shell call (`native-code image generate|edit …`).
    pub fn image_step(&self) -> Option<ImageStep> {
        if let Some(step) = image_tool(&self.name) {
            return Some(step);
        }
        image_cli_action(&command_from_input(&self.input)?)
    }
    /// One of Native Code's built-in web tools, directly or through the CLI
    /// fallback from a shell call (`native-code web search|fetch …`).
    pub fn web_step(&self) -> Option<WebStep> {
        if let Some(step) = web_tool(&self.name) {
            return Some(step);
        }
        web_cli_action(&command_from_input(&self.input)?)
    }
    pub fn summary(&self) -> (String, String) {
        match self.panel() {
            Some(tasks::Panel::Tasks(list)) => return ("Tasks".into(), list.progress()),
            Some(tasks::Panel::Agent(run)) => return ("Agent".into(), run.title().into()),
            None => {}
        }
        let shown = self.presentation();
        (shown.action, shown.target)
    }
}

fn command_from_input(input: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(input).ok()?;
    let raw = value
        .get("rawInput")
        .filter(|raw| raw.is_object())
        .unwrap_or(&value);
    for source in [Some(raw), value.get("__desktop")] {
        let Some(source) = source else { continue };
        for key in ["command", "cmd", "script"] {
            match source.get(key) {
                Some(serde_json::Value::String(command)) => return Some(command.clone()),
                Some(serde_json::Value::Array(parts)) => {
                    let parts: Vec<&str> = parts.iter().filter_map(|p| p.as_str()).collect();
                    if !parts.is_empty() {
                        return Some(parts.join(" "));
                    }
                }
                _ => {}
            }
        }
    }
    None
}

impl ToolCall {
    /// Provider metadata affects display only. The persisted arguments stay intact.
    pub fn presentation(&self) -> ToolPresentation {
        presentation::present(self, None)
    }
    pub fn presentation_in(&self, cwd: Option<&str>) -> ToolPresentation {
        presentation::present(self, cwd)
    }
    /// Connector app, human action title and safe summaries, when this call
    /// reaches an external app through Composio or a direct MCP server.
    pub fn connector(&self) -> Option<ConnectorPresentation> {
        connectors::resolve(self)
    }
    /// Whether this call only looks up what connected apps can do.
    pub fn is_connector_lookup(&self) -> bool {
        connectors::is_lookup(&self.name)
    }
    /// Show the provider's actual input rather than the desktop adapter envelope.
    pub fn input_detail(&self) -> String {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&self.input) else {
            return self.input.clone();
        };
        let raw = if value["__desktop"].is_object() {
            value
                .get("rawInput")
                .filter(|raw| !raw.is_null())
                .unwrap_or(&value["__desktop"])
        } else {
            &value
        };
        raw.as_str().map(str::to_owned).unwrap_or_else(|| {
            serde_json::to_string_pretty(raw).unwrap_or_else(|_| self.input.clone())
        })
    }
}

/// Strip a recognized shell launcher for display without executing its script.
pub fn shell_command(command: &str) -> String {
    presentation::shell_command(command)
}
