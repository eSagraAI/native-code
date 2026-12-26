//! "Needs you": everything that waits for the user's answer, across threads and
//! Bots, as one queryable model.
//!
//! The sources stay where they are (provider approvals and questions live in
//! their conversation, `ask_user` and Vault requests in their brokers,
//! `chat.card` choices in the Bot's transcript). The app turns each of them into
//! an [`Item`], keeps them in a [`Board`] and resolves them through the same path
//! the conversation's own card uses. This module holds what is independent of
//! the UI: the model, the live store and the rules for who may resolve what.
use crate::{
    agent::{Approval, Question},
    interact::{AskKind, PendingAskView},
    transcript::Row,
    vault::PendingRequestView,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

/// Longest context text an item carries; the thread holds the rest.
pub const MAX_SUMMARY: usize = 4_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Permission to run a tool, command or edit.
    Approval,
    /// A question from the agent: confirm, choice, text or form.
    Question,
    /// Replies a Bot suggested in its chat.
    Choice,
    /// A credential the Vault is waiting for.
    Secret,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Approval, Self::Question, Self::Choice, Self::Secret];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Approval => "approval",
            Self::Question => "question",
            Self::Choice => "choice",
            Self::Secret => "secret",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Approval => "Approval",
            Self::Question => "Question",
            Self::Choice => "Suggested replies",
            Self::Secret => "Secret",
        }
    }

    pub fn from_id(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == value)
    }
}

/// Which surface raised the item, so it can be resolved where it lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The harness's own permission or question request.
    Provider,
    /// `interact.ask_user`.
    AskUser,
    /// `vault_request`.
    Vault,
    /// A `chat.card` of choices.
    ChatCard,
}

impl Source {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Provider => "provider",
            Self::AskUser => "ask_user",
            Self::Vault => "vault",
            Self::ChatCard => "chat_card",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BotRef {
    pub id: String,
    pub name: String,
}

/// The thread or Bot chat that is waiting.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Origin {
    pub session: i64,
    pub title: String,
    pub project: String,
    pub provider: String,
    pub bot: Option<BotRef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reply {
    pub label: String,
    pub description: String,
}

/// One question of an item. Without replies it takes free text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub id: String,
    pub prompt: String,
    pub description: String,
    pub options: Vec<Reply>,
    pub multiple: bool,
    pub allow_custom: bool,
    pub required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Stable while the request is pending: `source:session:request`.
    pub id: String,
    pub kind: Kind,
    pub source: Source,
    /// The source's own id for the request.
    pub request_id: String,
    pub origin: Origin,
    /// What is being asked.
    pub title: String,
    /// The context needed to decide.
    pub summary: String,
    pub prompts: Vec<Prompt>,
    /// Whether an approval can be remembered for the session.
    pub can_remember: bool,
    /// When it started waiting. Zero until the board first sees it.
    pub since_ms: u64,
}

fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

pub fn item_id(source: Source, session: i64, request: &str) -> String {
    format!("{}:{session}:{request}", source.id())
}

impl Item {
    #[allow(clippy::too_many_arguments)]
    fn new(
        source: Source,
        kind: Kind,
        request_id: &str,
        origin: Origin,
        title: &str,
        summary: &str,
        prompts: Vec<Prompt>,
        since_ms: u64,
    ) -> Self {
        Self {
            id: item_id(source, origin.session, request_id),
            kind,
            source,
            request_id: request_id.to_owned(),
            title: clip(title, 300),
            summary: clip(summary, MAX_SUMMARY),
            origin,
            prompts,
            can_remember: false,
            since_ms,
        }
    }

    pub fn approval(origin: Origin, approval: &Approval) -> Self {
        let mut item = Self::new(
            Source::Provider,
            Kind::Approval,
            &approval.id,
            origin,
            &approval.title,
            &approval.detail,
            Vec::new(),
            0,
        );
        item.can_remember = approval.can_remember;
        item
    }

    pub fn question(origin: Origin, question: &Question) -> Self {
        let prompts: Vec<Prompt> = question
            .items
            .iter()
            .enumerate()
            .map(|(ix, item)| Prompt {
                id: if item.id.is_empty() {
                    format!("q{}", ix + 1)
                } else {
                    item.id.clone()
                },
                prompt: item.prompt.clone(),
                description: String::new(),
                options: item
                    .options
                    .iter()
                    .map(|option| Reply {
                        label: option.label.clone(),
                        description: option.description.clone(),
                    })
                    .collect(),
                multiple: item.multiple,
                allow_custom: item.allow_custom || item.options.is_empty(),
                required: false,
            })
            .collect();
        let first = prompts
            .first()
            .map(|prompt| prompt.prompt.clone())
            .unwrap_or_default();
        let title = if question.title.is_empty() {
            &first
        } else {
            &question.title
        };
        let summary = prompts
            .iter()
            .map(|prompt| prompt.prompt.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        Self::new(
            Source::Provider,
            Kind::Question,
            &question.id,
            origin,
            title,
            &summary,
            prompts,
            0,
        )
    }

    pub fn ask(origin: Origin, view: &PendingAskView) -> Self {
        let prompts: Vec<Prompt> = view
            .items
            .iter()
            .map(|item| Prompt {
                id: item.id.clone(),
                prompt: item.prompt.clone(),
                description: item.description.clone(),
                options: item
                    .options
                    .iter()
                    .map(|option| Reply {
                        label: option.label.clone(),
                        description: option.description.clone(),
                    })
                    .collect(),
                multiple: item.multiple || item.kind == AskKind::MultiSelect,
                allow_custom: item.allow_custom || item.kind == AskKind::Text,
                required: item.required,
            })
            .collect();
        // The tool's default title says nothing about what is asked.
        let title = match prompts.first() {
            Some(prompt) if view.title == "The agent has a question" => prompt.prompt.clone(),
            _ => view.title.clone(),
        };
        let summary = if view.description.is_empty() {
            prompts
                .iter()
                .map(|prompt| prompt.prompt.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            view.description.clone()
        };
        Self::new(
            Source::AskUser,
            Kind::Question,
            &view.id,
            origin,
            &title,
            &summary,
            prompts,
            view.created_ms.max(0) as u64,
        )
    }

    /// Only what the user needs to decide; a request never carries a value.
    pub fn secret(origin: Origin, view: &PendingRequestView) -> Self {
        let summary = if view.description.is_empty() {
            view.reason.clone()
        } else {
            format!("{}\n\nReason: {}", view.description, view.reason)
        };
        Self::new(
            Source::Vault,
            Kind::Secret,
            &view.id,
            origin,
            &view.name,
            &summary,
            Vec::new(),
            view.created_ms.max(0) as u64,
        )
    }

    pub fn card(origin: Origin, card: &PendingCard) -> Self {
        let title = card
            .context
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("Suggested replies");
        let prompts = vec![Prompt {
            id: "reply".into(),
            prompt: title.to_owned(),
            description: String::new(),
            options: card
                .options
                .iter()
                .map(|label| Reply {
                    label: label.clone(),
                    description: String::new(),
                })
                .collect(),
            multiple: false,
            allow_custom: false,
            required: true,
        }];
        Self::new(
            Source::ChatCard,
            Kind::Choice,
            &card.id,
            origin,
            title,
            &card.context,
            prompts,
            card.sent_at.unwrap_or(0),
        )
    }

    /// The thread or Bot the item is listed under.
    pub fn group_key(&self) -> String {
        match &self.origin.bot {
            Some(bot) => format!("bot:{}", bot.id),
            None => format!("thread:{}", self.origin.session),
        }
    }

    pub fn group_label(&self) -> &str {
        match &self.origin.bot {
            Some(bot) => &bot.name,
            None => &self.origin.title,
        }
    }

    pub fn to_json(&self, actor: Actor, now_ms: u64) -> Value {
        json!({
            "id": self.id,
            "kind": self.kind.id(),
            "source": self.source.id(),
            "sessionId": self.origin.session,
            "thread": self.origin.title,
            "project": self.origin.project,
            "bot": self.origin.bot,
            "group": {"key": self.group_key(), "label": self.group_label()},
            "title": self.title,
            "summary": self.summary,
            "questions": self.prompts,
            "since": self.since_ms,
            "ageSeconds": now_ms.saturating_sub(self.since_ms) / 1000,
            "age": age_label(self.since_ms, now_ms),
            "actions": actions_for(self, actor),
        })
    }
}

/// A `chat.card` of choices the user has not answered or dismissed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingCard {
    pub id: String,
    pub options: Vec<String>,
    /// The Bot's message above the card, which says what it asks.
    pub context: String,
    pub sent_at: Option<u64>,
}

/// The choices still open in a Bot's chat: those below the user's last reply.
pub fn pending_cards(rows: &[Row]) -> Vec<PendingCard> {
    let start = rows
        .iter()
        .rposition(crate::bot::cards::answers_choices)
        .map_or(0, |index| index + 1);
    let mut context = String::new();
    let mut sent_at = None;
    let mut cards = Vec::new();
    for row in &rows[start..] {
        match row.role.as_str() {
            "assistant" => {
                context = row.text.clone();
                sent_at = row.sent_at.or(sent_at);
            }
            "bot-card" => {
                let Ok(card) = serde_json::from_str::<Value>(&row.text) else {
                    continue;
                };
                if card["type"] != "choices" || card["dismissed"] == true {
                    continue;
                }
                let Some(id) = card["id"].as_str() else {
                    continue;
                };
                let options: Vec<String> = card["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|option| option.as_str().map(str::to_owned))
                    .collect();
                if options.is_empty() {
                    continue;
                }
                cards.push(PendingCard {
                    id: id.to_owned(),
                    options,
                    context: clip(&context, MAX_SUMMARY),
                    sent_at: row.sent_at.or(sent_at),
                });
            }
            _ => {}
        }
    }
    cards
}

/// Items of one Bot or thread, oldest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group<'a> {
    pub key: String,
    pub label: &'a str,
    pub bot: Option<&'a BotRef>,
    pub items: Vec<&'a Item>,
}

/// What one [`Board::sync`] changed.
#[derive(Debug, Default)]
pub struct Delta {
    /// Ids that started waiting.
    pub added: Vec<String>,
    /// Ids that stopped waiting.
    pub removed: Vec<String>,
    /// Whether anything a view shows changed.
    pub changed: bool,
}

/// The live store: every pending item, longest waiting first.
#[derive(Debug, Default)]
pub struct Board {
    items: Vec<Item>,
    first_seen: HashMap<String, u64>,
    /// Resolved here but still reported by a source that has not caught up.
    resolved: HashSet<String>,
    revision: u64,
    ready: bool,
}

impl Board {
    /// Replaces the board with what the sources report now.
    pub fn sync(&mut self, mut found: Vec<Item>, now_ms: u64) -> Delta {
        let live: HashSet<&str> = found.iter().map(|item| item.id.as_str()).collect();
        self.resolved.retain(|id| live.contains(id.as_str()));
        self.first_seen.retain(|id, _| live.contains(id.as_str()));
        let mut ids = HashSet::new();
        found.retain(|item| !self.resolved.contains(&item.id) && ids.insert(item.id.clone()));
        for item in &mut found {
            if item.since_ms == 0 {
                item.since_ms = *self.first_seen.entry(item.id.clone()).or_insert(now_ms);
            }
        }
        found.sort_by(|a, b| a.since_ms.cmp(&b.since_ms).then_with(|| a.id.cmp(&b.id)));
        let previous: HashSet<&str> = self.items.iter().map(|item| item.id.as_str()).collect();
        let delta = Delta {
            added: found
                .iter()
                .filter(|item| !previous.contains(item.id.as_str()))
                .map(|item| item.id.clone())
                .collect(),
            removed: self
                .items
                .iter()
                .filter(|item| !ids.contains(&item.id) || self.resolved.contains(&item.id))
                .map(|item| item.id.clone())
                .collect(),
            changed: !self.ready || self.items != found,
        };
        self.items = found;
        self.ready = true;
        if delta.changed {
            self.revision += 1;
        }
        delta
    }

    /// Drops an item as soon as it is answered, ahead of its source.
    pub fn resolve(&mut self, id: &str) {
        let before = self.items.len();
        self.items.retain(|item| item.id != id);
        if self.items.len() != before {
            self.resolved.insert(id.to_owned());
            self.revision += 1;
        }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn get(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|item| item.id == id)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Whether the sources have been read at least once.
    pub fn ready(&self) -> bool {
        self.ready
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Grouped by Bot or thread, the group waiting longest first.
    pub fn groups(&self) -> Vec<Group<'_>> {
        let mut groups: Vec<Group<'_>> = Vec::new();
        for item in &self.items {
            let key = item.group_key();
            match groups.iter_mut().find(|group| group.key == key) {
                Some(group) => group.items.push(item),
                None => groups.push(Group {
                    key,
                    label: item.group_label(),
                    bot: item.origin.bot.as_ref(),
                    items: vec![item],
                }),
            }
        }
        groups
    }

    /// The items in the order a grouped list shows them.
    pub fn ordered(&self) -> Vec<&Item> {
        self.groups()
            .into_iter()
            .flat_map(|group| group.items)
            .collect()
    }
}

/// Who is resolving an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Actor {
    /// The user, in the app.
    User,
    /// An agent, Bot, MCP client or the CLI. `session` is zero outside a chat.
    /// `may_grant` is the user's opt-in to let them answer and approve.
    Agent { session: i64, may_grant: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Allow,
    AllowSession,
    Deny,
    /// One list of values per prompt, in order.
    Answer(Vec<Vec<String>>),
    /// One of a card's suggested replies.
    Choose(String),
    /// Cancel a question, or drop a card without replying.
    Dismiss,
}

impl Action {
    pub const fn id(&self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::AllowSession => "allow_session",
            Self::Deny => "deny",
            Self::Answer(_) => "answer",
            Self::Choose(_) => "choose",
            Self::Dismiss => "dismiss",
        }
    }
}

/// The actions that apply to an item's kind.
fn applicable(item: &Item) -> &'static [&'static str] {
    match item.kind {
        Kind::Approval if item.can_remember => &["allow", "allow_session", "deny"],
        Kind::Approval => &["allow", "deny"],
        Kind::Question => &["answer", "dismiss"],
        Kind::Choice => &["choose", "dismiss"],
        // A value is only ever typed into the Vault card.
        Kind::Secret => &["deny"],
    }
}

fn permitted(item: &Item, action: &str, actor: Actor) -> Result<(), String> {
    let Actor::Agent { session, may_grant } = actor else {
        return Ok(());
    };
    if session != 0 && session == item.origin.session {
        return Err("An agent cannot resolve its own request; only the user can.".into());
    }
    match action {
        "allow_session" => Err("Only the user can allow something for a whole session.".into()),
        "allow" | "answer" if !may_grant => Err(format!(
            "Only the user can {action} this. It is waiting in Needs you; the user can let agents and the CLI answer and approve in Settings → General."
        )),
        _ => Ok(()),
    }
}

/// What `actor` may do with `item`.
pub fn actions_for(item: &Item, actor: Actor) -> Vec<&'static str> {
    applicable(item)
        .iter()
        .copied()
        .filter(|action| permitted(item, action, actor).is_ok())
        .collect()
}

/// Checks that `actor` may take `action` on `item`, and that answers fit it.
pub fn authorize(item: &Item, action: &Action, actor: Actor) -> Result<(), String> {
    if !applicable(item).contains(&action.id()) {
        if item.kind == Kind::Secret {
            return Err("A secret can only be entered by the user in the Vault card; the request can be denied.".into());
        }
        return Err(format!(
            "{} does not apply to this {} item; use {}.",
            action.id(),
            item.kind.id(),
            applicable(item).join(", ")
        ));
    }
    permitted(item, action.id(), actor)?;
    match action {
        Action::Answer(answers) => check_answers(item, answers),
        Action::Choose(reply) => {
            if item
                .prompts
                .iter()
                .any(|prompt| prompt.options.iter().any(|option| &option.label == reply))
            {
                Ok(())
            } else {
                Err("option must be one of the card's suggested replies".into())
            }
        }
        _ => Ok(()),
    }
}

fn check_answers(item: &Item, answers: &[Vec<String>]) -> Result<(), String> {
    if answers.len() > item.prompts.len() {
        return Err("There are more answers than questions".into());
    }
    let mut any = false;
    for (ix, prompt) in item.prompts.iter().enumerate() {
        let values = answers.get(ix).map(Vec::as_slice).unwrap_or_default();
        if values.iter().any(|value| value.trim().is_empty()) {
            return Err("Answers cannot be empty".into());
        }
        if values.is_empty() {
            if prompt.required {
                return Err(format!("Answer the required question \"{}\"", prompt.id));
            }
            continue;
        }
        any = true;
        if values.len() > 1 && !prompt.multiple {
            return Err(format!("\"{}\" takes a single answer", prompt.id));
        }
        let unknown = values
            .iter()
            .find(|value| !prompt.options.iter().any(|option| &option.label == *value));
        if let Some(value) = unknown.filter(|_| !prompt.allow_custom) {
            return Err(format!("\"{value}\" is not an option of \"{}\"", prompt.id));
        }
    }
    if any {
        Ok(())
    } else {
        Err("Provide at least one answer".into())
    }
}

fn values(value: &Value) -> Result<Vec<String>, String> {
    match value {
        Value::String(text) => Ok(vec![text.clone()]),
        Value::Array(list) => list
            .iter()
            .map(|entry| {
                entry
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| "Each answer must be text".to_owned())
            })
            .collect(),
        Value::Null => Ok(Vec::new()),
        _ => Err("Each answer must be text or a list of texts".into()),
    }
}

/// Reads `inbox.resolve`'s `action`, `answers` and `option` fields.
pub fn parse_action(item: &Item, input: &Value) -> Result<Action, String> {
    let action = input["action"].as_str().ok_or("Provide action")?;
    Ok(match action {
        "allow" | "approve" => Action::Allow,
        "allow_session" => Action::AllowSession,
        "deny" => Action::Deny,
        "dismiss" => Action::Dismiss,
        "choose" => Action::Choose(
            input["option"]
                .as_str()
                .ok_or("Provide option, one of the card's suggested replies")?
                .to_owned(),
        ),
        "answer" => {
            let answers = &input["answers"];
            let single = item.prompts.len() == 1;
            Action::Answer(match answers {
                Value::Object(map) => keyed_answers(item, map)?,
                // A list of texts answers the only question, else one each.
                Value::Array(list) if single && list.iter().all(Value::is_string) => {
                    vec![values(answers)?]
                }
                Value::Array(list) => list.iter().map(values).collect::<Result<_, _>>()?,
                Value::String(_) if single => vec![values(answers)?],
                _ => {
                    return Err(
                        "Provide answers: text, a list, or an object keyed by question id".into(),
                    )
                }
            })
        }
        _ => return Err("action must be allow, deny, answer, choose or dismiss".into()),
    })
}

fn keyed_answers(item: &Item, map: &Map<String, Value>) -> Result<Vec<Vec<String>>, String> {
    if let Some(unknown) = map
        .keys()
        .find(|key| !item.prompts.iter().any(|prompt| &prompt.id == *key))
    {
        return Err(format!("There is no question \"{unknown}\""));
    }
    item.prompts
        .iter()
        .map(|prompt| values(map.get(&prompt.id).unwrap_or(&Value::Null)))
        .collect()
}

/// The `inbox.list` filters.
#[derive(Debug, Default)]
pub struct Filter {
    pub kind: Option<Kind>,
    pub bot: Option<String>,
    pub session: Option<i64>,
    pub limit: usize,
}

impl Filter {
    pub fn parse(input: &Value) -> Result<Self, String> {
        let kind = match input.get("kind").and_then(Value::as_str) {
            Some(value) => Some(
                Kind::from_id(value).ok_or("kind must be approval, question, choice or secret")?,
            ),
            None => None,
        };
        Ok(Self {
            kind,
            bot: input
                .get("botId")
                .and_then(Value::as_str)
                .map(str::to_owned),
            session: match input.get("sessionId") {
                Some(value) => Some(
                    value
                        .as_i64()
                        .or_else(|| value.as_str()?.parse().ok())
                        .ok_or("sessionId must be a number")?,
                ),
                None => None,
            },
            limit: input
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(100)
                .clamp(1, 200) as usize,
        })
    }

    fn matches(&self, item: &Item) -> bool {
        self.kind.is_none_or(|kind| kind == item.kind)
            && self
                .bot
                .as_deref()
                .is_none_or(|id| item.origin.bot.as_ref().is_some_and(|bot| bot.id == id))
            && self
                .session
                .is_none_or(|session| session == item.origin.session)
    }
}

/// The `inbox.list` result. `visible` narrows it to the caller's scope and
/// `actor` says who is asking, which for its own items changes what it may do.
pub fn list_json(
    board: &Board,
    filter: &Filter,
    actor: impl Fn(&Item) -> Actor,
    now_ms: u64,
    visible: impl Fn(&Item) -> bool,
) -> Value {
    let matching: Vec<&Item> = board
        .ordered()
        .into_iter()
        .filter(|item| visible(item) && filter.matches(item))
        .collect();
    json!({
        "revision": board.revision(),
        "total": matching.len(),
        "items": matching
            .iter()
            .take(filter.limit)
            .map(|item| item.to_json(actor(item), now_ms))
            .collect::<Vec<_>>(),
    })
}

/// "now", "4m", "2h", "3d".
pub fn age_label(since_ms: u64, now_ms: u64) -> String {
    let seconds = now_ms.saturating_sub(since_ms) / 1000;
    match seconds {
        0..60 => "now".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}

#[cfg(test)]
mod tests;
