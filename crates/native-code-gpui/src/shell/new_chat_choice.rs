//! The provider and model a new conversation starts with. One resolver, so
//! every way of starting a chat agrees.
//!
//! Order: project default, Settings default, last choice (`recent_models[0]`),
//! then Codex (or the first allowed provider). A step is skipped when its
//! provider is hidden. Hidden providers are ignored for remote projects, as
//! the model picker ignores them there.
use super::*;
use crate::settings::Preferences;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NewChatChoice {
    /// Harness id: a built-in provider or `custom:<slug>`.
    pub kind: String,
    pub model: Option<String>,
}

impl NewChatChoice {
    /// A provider picked by the caller: the model follows project then Settings.
    pub(crate) fn explicit(prefs: &Preferences, cwd: &str, kind: Kind) -> Self {
        let id = kind.id().to_owned();
        let model = default_model(prefs, cwd, &id);
        Self::of(id, model)
    }
    fn of(kind: String, model: Option<String>) -> Self {
        Self { kind, model }
    }
}

/// The project's model for the provider, else the Settings default.
fn default_model(prefs: &Preferences, cwd: &str, provider: &str) -> Option<String> {
    prefs
        .project_providers
        .get(cwd)
        .and_then(|p| p.models.get(provider))
        .or(prefs.default_models.get(provider))
        .cloned()
}

fn allowed(prefs: &Preferences, cwd: &str, provider: &str) -> bool {
    native_code_core::remote::parse_remote_path(cwd).is_some()
        || !prefs.hidden_for(cwd).iter().any(|id| id == provider)
}

fn known_provider(id: &str) -> bool {
    Kind::parse(id).is_some() || native_code_core::engines::is_custom_harness(id)
}

pub(crate) fn resolve(prefs: &Preferences, cwd: &str) -> NewChatChoice {
    // 1. The project's provider.
    // 2. The Settings provider.
    for id in [
        prefs
            .project_providers
            .get(cwd)
            .and_then(|p| p.provider.as_deref()),
        prefs.default_provider.as_deref(),
    ] {
        if let Some(id) = id.filter(|id| known_provider(id) && allowed(prefs, cwd, id)) {
            return NewChatChoice::of(id.to_owned(), default_model(prefs, cwd, id));
        }
    }
    // 3. The last model picked anywhere.
    if let Some(recent) = prefs.recent_models.first()
        && known_provider(&recent.provider)
        && allowed(prefs, cwd, &recent.provider)
    {
        return NewChatChoice::of(
            recent.provider.clone(),
            default_model(prefs, cwd, &recent.provider).or_else(|| recent.model.clone()),
        );
    }
    // 4. Codex, or the first provider left.
    let kind = [Kind::Codex]
        .into_iter()
        .chain(Kind::ALL)
        .find(|k| allowed(prefs, cwd, k.id()))
        .unwrap_or(Kind::Codex);
    NewChatChoice::of(kind.id().to_owned(), default_model(prefs, cwd, kind.id()))
}

impl Shell {
    /// The choice for a new conversation in `cwd`.
    pub(super) fn new_chat_choice(&self, cwd: &str) -> NewChatChoice {
        resolve(&self.workspace.preferences, cwd)
    }
    /// A new chat in the current project.
    pub(super) fn default_choice(&self) -> NewChatChoice {
        self.new_chat_choice(&self.workspace.project)
    }
    /// A caller-picked provider in the current project.
    pub(super) fn explicit_choice(&self, kind: Kind) -> NewChatChoice {
        NewChatChoice::explicit(&self.workspace.preferences, &self.workspace.project, kind)
    }
}
