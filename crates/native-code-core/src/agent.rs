//! Composer settings and approval decisions shared by the native view and transports.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AccessMode {
    ReadOnly,
    #[default]
    Supervised,
    AutoAcceptEdits,
    Auto,
    FullAccess,
}
impl AccessMode {
    pub fn id(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Supervised => "supervised",
            Self::AutoAcceptEdits => "auto-accept-edits",
            Self::Auto => "auto",
            Self::FullAccess => "full-access",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "Read-only",
            Self::Supervised => "Supervised",
            Self::AutoAcceptEdits => "Auto-accept edits",
            Self::Auto => "Auto",
            Self::FullAccess => "Full access",
        }
    }
    pub fn from_id(id: &str) -> Self {
        match id {
            "read-only" => Self::ReadOnly,
            "auto-accept-edits" => Self::AutoAcceptEdits,
            "auto" => Self::Auto,
            "full-access" => Self::FullAccess,
            _ => Self::Supervised,
        }
    }
    /// codexProtocol.ts::runtimeModeToCodexConfig.
    pub fn codex(self) -> (Value, &'static str, Value, &'static str) {
        match self {
            Self::ReadOnly => (
                json!("never"),
                "read-only",
                json!({"type":"readOnly"}),
                "user",
            ),
            Self::Supervised => (
                json!("untrusted"),
                "read-only",
                json!({"type":"readOnly"}),
                "user",
            ),
            Self::AutoAcceptEdits => (
                json!("on-request"),
                "workspace-write",
                json!({"type":"workspaceWrite"}),
                "user",
            ),
            Self::Auto => (
                json!("on-request"),
                "workspace-write",
                json!({"type":"workspaceWrite"}),
                "auto_review",
            ),
            Self::FullAccess => (
                json!("on-request"),
                "danger-full-access",
                json!({"type":"dangerFullAccess"}),
                "user",
            ),
        }
    }
    pub fn claude(self) -> &'static str {
        match self {
            Self::ReadOnly => "plan",
            Self::Supervised => "default",
            Self::AutoAcceptEdits => "acceptEdits",
            Self::Auto => "auto",
            Self::FullAccess => "bypassPermissions",
        }
    }
}
/// One prior conversation turn carried to stateless providers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Native remote control invocation, never saved as provider configuration.
    #[serde(skip)]
    pub remote_action: Option<serde_json::Value>,
    pub account: crate::accounts::Profile,
    pub usage_limit: Option<crate::usage::Limit>,
    /// One-shot target used when the provider reports exhausted quota.
    pub fallback: Option<FallbackTarget>,
    /// Isolated background text jobs; never persisted as conversation settings.
    #[serde(skip)]
    pub text_only: bool,
    /// Transport-only context (for example selected MCP servers). The raw user
    /// message remains the transcript and queue label.
    #[serde(skip)]
    pub prepared_prompt: Option<String>,
    /// Immutable identity captured for this newly submitted turn.
    #[serde(skip)]
    pub turn_model: Option<TurnInfo>,
    #[serde(skip)]
    pub disable_claude_hooks: bool,
    #[serde(skip)]
    pub environment: std::collections::HashMap<String, String>,
    #[serde(skip)]
    pub bot: Option<BotRuntime>,
    /// Native Code's per-turn control payload (effective MCP registry servers,
    /// unified skills and instructions). Transport-only; never persisted.
    #[serde(skip)]
    pub control: Option<crate::control::TurnControl>,
    /// Custom engine configuration for this turn (transport-only; loaded from
    /// `engines.json` by the caller, never persisted with conversation settings).
    #[serde(skip)]
    pub engine: Option<std::sync::Arc<crate::engines::Engine>>,
    /// Prior conversation turns (oldest first) for stateless custom engines that
    /// receive the full history in the request body instead of a provider session.
    #[serde(skip)]
    pub history: Vec<ChatMessage>,
    #[serde(skip)]
    pub bot_message_id: Option<String>,
    #[serde(skip)]
    pub bot_sent_at: Option<u64>,
    #[serde(skip)]
    pub internal_message: bool,
    /// The Bot a scheduled run works for, when the thread is not its own chat.
    #[serde(skip)]
    pub bot_owner: Option<String>,
    /// Nobody is in front of this turn, even though its message shows as one
    /// from the user (automations, messages other apps send to a Bot).
    #[serde(skip)]
    pub unattended: bool,
    /// Progress notes queued for this turn (transport-only).
    #[serde(skip)]
    pub notes: Option<crate::bot::proactivity::NoteInbox>,
    #[serde(skip)]
    pub attachments: Vec<std::path::PathBuf>,
    pub revision: u64,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub access: AccessMode,
    /// The cloud sandbox this thread's sandbox tools target by default.
    pub sandbox: Option<crate::sandbox::Binding>,
    pub fast: bool,
    pub service_tier: Option<String>,
    pub thinking: Option<bool>,
    /// Provider-advertised controls beyond the common effort/speed switches.
    pub model_settings: std::collections::HashMap<String, String>,
    pub plan: bool,
    pub operator: bool,
    /// A submitted /operator grants this thread access independently of its next draft.
    pub operator_enabled: bool,
    pub orchestrator: bool,
    pub new_worktree: bool,
    pub worktree_base: Option<String>,
    pub worktree_cwd: Option<String>,
    pub worktree_removed: bool,
    pub handoff: Option<Handoff>,
    pub pending_provider_switch: Option<ProviderSwitch>,
    pub turns: std::collections::HashMap<usize, TurnInfo>,
}
/// The model/effort a turn retries with once its provider reports exhausted
/// quota. A fallback only applies to that turn; the selected model is preserved.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FallbackTarget {
    pub harness: String,
    pub model: String,
    #[serde(
        alias = "modelSettings",
        skip_serializing_if = "std::collections::HashMap::is_empty"
    )]
    pub model_settings: std::collections::HashMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}
impl FallbackTarget {
    /// Trims and bounds persisted input. None when the target cannot name an
    /// existing harness and model.
    pub fn normalized(mut self) -> Option<Self> {
        self.harness = self.harness.trim().to_ascii_lowercase();
        self.model = self.model.trim().to_owned();
        self.effort = self
            .effort
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        self.model_settings
            .retain(|key, value| !key.trim().is_empty() && key.len() <= 64 && value.len() <= 256);
        if self.model_settings.len() > 32 {
            return None;
        }
        let kind = crate::provider::Kind::parse(&self.harness)?;
        self.harness = kind.id().to_owned();
        if self.model.is_empty() || self.model.len() > 256 {
            return None;
        }
        if self.effort.as_ref().is_some_and(|value| value.len() > 64) {
            return None;
        }
        Some(self)
    }
    /// Validates the target against a discovered catalog when one is available.
    pub fn validate_against(&self, models: Option<&[crate::catalog::Model]>) -> Result<(), String> {
        let target = self
            .clone()
            .normalized()
            .ok_or("Fallback needs a known harness and a model")?;
        let Some(models) = models else {
            return Ok(());
        };
        let Some(model) = models.iter().find(|model| model.id == target.model) else {
            return Err(format!(
                "Unknown fallback model {} for {}",
                target.model, target.harness
            ));
        };
        if let Some(effort) = target.effort.as_deref() {
            let choices = crate::app_access::effort_choices(
                crate::provider::Kind::parse(&target.harness).unwrap(),
                model,
            );
            if !choices.is_empty() && !choices.iter().any(|(value, _)| value == effort) {
                return Err(format!(
                    "Unknown fallback effort {effort} for {}",
                    target.model
                ));
            }
        }
        Ok(())
    }
}

/// Parses the `fallback` field accepted by Bot/session APIs. `null` clears it.
pub fn fallback_from_json(value: &Value) -> Result<Option<FallbackTarget>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let object = value.as_object().ok_or(
        "fallback must be null or an object with harness, model, model_settings and effort",
    )?;
    for (key, item) in object {
        match key.as_str() {
            "harness" | "model" | "effort" => {
                if !item.is_null()
                    && item
                        .as_str()
                        .is_none_or(|text| text.trim().is_empty() || text.len() > 256)
                {
                    return Err(
                        "fallback harness, model and effort must be single-line text".into(),
                    );
                }
            }
            "model_settings" | "modelSettings" => {
                let valid = item.as_object().is_some_and(|settings| {
                    settings.len() <= 32
                        && settings.iter().all(|(key, value)| {
                            !key.trim().is_empty()
                                && key.len() <= 64
                                && value.as_str().is_some_and(|text| text.len() <= 256)
                        })
                });
                if !item.is_null() && !valid {
                    return Err("fallback model_settings must be an object of string values".into());
                }
            }
            _ => {
                return Err(
                    "fallback must be null or an object with harness, model, model_settings and effort"
                        .into(),
                );
            }
        }
    }
    let target: FallbackTarget =
        serde_json::from_value(value.clone()).map_err(|_| "Invalid fallback target")?;
    match target.normalized() {
        Some(target) => Ok(Some(target)),
        None => Err("fallback needs a known harness and an existing model".into()),
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSwitch {
    pub from: String,
    /// The outgoing model's display name, for the transfer status.
    pub model_label: String,
    pub cwd: String,
    pub model: Option<String>,
    pub model_settings: std::collections::HashMap<String, String>,
    pub effort: Option<String>,
    pub fast: bool,
    pub service_tier: Option<String>,
    pub thinking: Option<bool>,
    pub skip_outgoing_recap: bool,
    pub account: crate::accounts::Profile,
    pub provider_id: Option<String>,
}
#[derive(Clone, Debug)]
pub struct BotRuntime {
    pub bot: crate::bot::Bot,
    pub root: std::path::PathBuf,
    pub executable: std::path::PathBuf,
}
#[cfg(test)]
mod fallback_tests {
    use super::*;

    #[test]
    fn fallback_normalizes_and_validates_against_a_catalog() {
        let target = FallbackTarget {
            harness: " CLAUDE ".into(),
            model: " claude-sonnet-5 ".into(),
            model_settings: std::collections::HashMap::from([(
                "modelSettings".into(),
                "ignored".into(),
            )]),
            effort: Some(" high ".into()),
        }
        .normalized()
        .unwrap();
        assert_eq!(target.harness, "claude");
        assert_eq!(target.model, "claude-sonnet-5");
        assert_eq!(target.effort.as_deref(), Some("high"));
        assert!(FallbackTarget {
            harness: "unknown".into(),
            model: "m".into(),
            ..Default::default()
        }
        .normalized()
        .is_none());
        let model = crate::catalog::Model {
            id: "claude-sonnet-5".into(),
            name: "Claude Sonnet 5".into(),
            alias_target: None,
            efforts: vec!["high".into(), "low".into()],
            default_effort: Some("high".into()),
            fast: false,
            thinking: false,
            default: true,
            tiers: Vec::new(),
            controls: Vec::new(),
        };
        target
            .validate_against(Some(std::slice::from_ref(&model)))
            .unwrap();
        let mut wrong = target.clone();
        wrong.model = "missing".into();
        assert!(wrong
            .validate_against(Some(std::slice::from_ref(&model)))
            .is_err());
        let mut wrong = target.clone();
        wrong.effort = Some("xhigh".into());
        assert!(wrong.validate_against(Some(&[model])).is_err());
    }

    #[test]
    fn fallback_json_accepts_snake_and_camel_case_and_rejects_unknown_keys() {
        let target = fallback_from_json(&serde_json::json!({
            "harness": "codex",
            "model": "gpt-6",
            "modelSettings": {"reasoningEffort": "high"},
            "effort": "high"
        }))
        .unwrap()
        .unwrap();
        assert_eq!(target.model_settings["reasoningEffort"], "high");
        assert!(fallback_from_json(&serde_json::json!({
            "harness": "codex",
            "model": "gpt-6",
            "account": "secret"
        }))
        .is_err());
        assert!(fallback_from_json(&serde_json::Value::Null)
            .unwrap()
            .is_none());
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnInfo {
    /// An accepted steer belongs to the provider run that opened this receipt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joined_turn: Option<usize>,
    pub provider_turn_id: Option<String>,
    pub provider: String,
    pub model: String,
    pub model_id: Option<String>,
    pub duration_ms: u64,
    /// Distinguishes a measured zero from a legacy turn without timing.
    pub duration_known: bool,
    pub started_at: Option<u64>,
    pub completed_at: Option<u64>,
    pub metrics: Option<TurnMetrics>,
    /// The user or a Bot stopped this turn. Native stops leave no transcript
    /// row, so completion reports read this after a reload or restart.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
    /// A quota fallback replaced the turn's initial provider/model. The shared
    /// schema may then update the block's turnModel once to the responder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub responder_changed: bool,
}
impl TurnInfo {
    pub fn has_duration(&self) -> bool {
        self.duration_known || self.duration_ms > 0
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Handoff {
    pub from: String,
    pub brief: String,
    /// Attachments from a message the incoming provider never accepted; they
    /// travel with the next turn until the handoff is accepted.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<std::path::PathBuf>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnMetrics {
    #[serde(alias = "inputTokens")]
    pub input_tokens: u64,
    #[serde(alias = "outputTokens")]
    pub output_tokens: u64,
    #[serde(alias = "cacheReadTokens")]
    pub cache_read_tokens: u64,
    #[serde(alias = "cacheWriteTokens")]
    pub cache_write_tokens: u64,
    #[serde(alias = "cacheHitPercent")]
    pub cache_hit_percent: Option<f64>,
}
impl TurnMetrics {
    pub fn reported(self) -> bool {
        self.input_tokens > 0
            || self.output_tokens > 0
            || self.cache_read_tokens > 0
            || self.cache_write_tokens > 0
            || self.cache_hit_percent.is_some()
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Approval {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub can_remember: bool,
}
#[derive(Clone, Debug)]
pub enum Decision {
    Steer(crate::follow_up::Message),
    Allow,
    Session,
    Deny,
    Answer(Vec<Vec<String>>),
    KeepOpen,
}
#[derive(Clone, Debug, PartialEq)]
pub struct QuestionOption {
    pub id: String,
    pub label: String,
    pub description: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct QuestionItem {
    pub id: String,
    pub prompt: String,
    pub multiple: bool,
    pub allow_custom: bool,
    pub options: Vec<QuestionOption>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub id: String,
    pub title: String,
    pub items: Vec<QuestionItem>,
    pub auto_resolve_at: Option<u64>,
}
pub struct Control {
    pub id: String,
    pub decision: Decision,
}
