//! One provider run, from the prompt it reads to the blocks it leaves behind.
//! Output is stored as it arrives and in small batches, so whatever a desktop
//! last saw it can continue from.
use crate::{
    engine::{Engine, native_model, paths},
    policy::Policy,
    store::{Changes, Session, Status, Store},
    tools::{self, Tools},
};
use native_code_core::{
    agent::{AccessMode, Control, Question, Settings, TurnMetrics},
    bot::{self, Bot},
    context,
    provider::{self, Event, Kind, Request},
    remote::protocol,
    store::Store as Desktop,
    time::now_ms,
    tool::{ToolCall, ToolState},
    transcript::{Interjection, Row, Transcript, hidden_marker},
    usage::Limit,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const FLUSH_EVERY: Duration = Duration::from_millis(120);
const HISTORY_BYTES: usize = 32_000;
const INTERRUPTED: &str = "No completion result was received before the turn ended.";

pub struct Job {
    pub session: Session,
    pub run: String,
    pub device: String,
    pub first: bool,
    pub text: String,
    pub files: Vec<Value>,
    pub user: Value,
    pub history: Vec<Value>,
    pub policy: Policy,
    pub send: crate::command::Send,
    pub cancel: Arc<AtomicBool>,
    pub controls: mpsc::Receiver<Control>,
}

fn approval_id(run: &str, request: i64) -> String {
    format!("approval-{run}-{request}")
}

pub(crate) fn decide(
    store: &Store,
    session: &mut Session,
    request: i64,
    decision: &str,
) -> Result<(), String> {
    session.private.approvals.retain(|id| *id != request);
    let run = session.run_id.clone().unwrap_or_default();
    if let Some(mut block) = store.block(&session.session.id, &approval_id(&run, request))? {
        block["approval"]["decided"] = decision.into();
        store.save(session, Changes::put(&block))?;
    }
    Ok(())
}

pub(crate) fn question((request, question): &(i64, Question)) -> Value {
    json!({
        "requestId": request,
        "title": question.title,
        "autoResolveAt": question.auto_resolve_at,
        "questions": question.items.iter().map(|item| json!({
            "id": item.id,
            "prompt": item.prompt,
            "multiSelect": item.multiple,
            "allowCustom": item.allow_custom,
            "options": item.options.iter().map(|option| json!({
                "id": option.id,
                "label": option.label,
                "description": option.description,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

fn notice(text: &str) -> Value {
    json!({
        "id": uuid::Uuid::new_v4().to_string(),
        "role": "system",
        "notice": "error",
        "text": text,
        "sentAt": now_ms(),
    })
}

fn settle_session(session: &mut Session, status: Status) {
    session.status = status;
    session.run_id = None;
    session.session.busy = false;
    session.session.pending_question = None;
    session.private.approvals.clear();
}

/// Closes a turn nobody is running any more.
pub(crate) fn interrupt(store: &Store, session: &mut Session, text: &str) -> Result<(), String> {
    store.transaction(|_| {
        for request in session.private.approvals.clone() {
            decide(store, session, request, "cancelled")?;
        }
        let mut changed: Vec<Value> = store
            .blocks(&session.session.id)?
            .into_iter()
            .filter_map(|mut block| {
                if block["tool"]["status"] == "in_progress" {
                    block["tool"]["status"] = "cancelled".into();
                } else if block["plan"]["status"] == "building" {
                    block["plan"]["status"] = "ready".into();
                } else {
                    return None;
                }
                Some(block)
            })
            .collect();
        changed.push(notice(text));
        let put = changed
            .iter()
            .map(|block| (block["id"].as_str().unwrap_or_default(), block.to_string()))
            .collect();
        settle_session(session, Status::Interrupted);
        store.save(
            session,
            Changes {
                put,
                ..Default::default()
            },
        )
    })
}

fn fingerprint(block: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    block.hash(&mut hasher);
    hasher.finish()
}

type Patch = Box<dyn FnOnce(&mut Session)>;

/// The turn's own messages, as display rows and as the blocks they are saved
/// in. The database stays the truth for everything else in the session.
struct Live<'a> {
    engine: &'a Engine,
    session: String,
    run: String,
    blocks: Vec<Value>,
    transcript: Transcript,
    changed: Option<usize>,
    saved: HashMap<String, u64>,
    patches: Vec<Patch>,
    flushed: Instant,
    cost: Duration,
}

impl<'a> Live<'a> {
    fn new(engine: &'a Engine, job: &Job) -> Result<Self, String> {
        let blocks = vec![job.user.clone()];
        let saved = HashMap::from([(
            job.user["id"].as_str().unwrap_or_default().to_owned(),
            fingerprint(&job.user.to_string()),
        )]);
        Ok(Self {
            engine,
            session: job.session.session.id.clone(),
            run: job.run.clone(),
            transcript: Transcript {
                rows: Desktop::remote_rows(&blocks)?,
            },
            blocks,
            changed: None,
            saved,
            patches: Vec::new(),
            flushed: Instant::now(),
            cost: Duration::ZERO,
        })
    }

    fn touch(&mut self, row: usize) {
        self.changed = Some(self.changed.map_or(row, |at| at.min(row)));
    }

    fn patch(&mut self, patch: impl FnOnce(&mut Session) + 'static) {
        self.patches.push(Box::new(patch));
    }

    /// Adds a row of its own, such as a card.
    fn push(&mut self, role: &str, text: &str) {
        let at = self.transcript.begin(role);
        self.transcript.rows[at].text = text.into();
        self.touch(at);
    }

    fn write(&mut self, role: &str, text: &str) {
        let at = if self
            .transcript
            .rows
            .last()
            .is_none_or(|row| row.role != role)
        {
            self.transcript.begin(role)
        } else {
            self.transcript.rows.len()
        };
        self.touch(at.min(self.transcript.rows.len() - 1));
        let at = self.transcript.append(text);
        self.touch(at);
    }

    /// Adds a message that already is a block, such as an accepted steer.
    fn push_block(&mut self, block: Value) -> Result<(), String> {
        self.merge()?;
        self.transcript
            .rows
            .extend(Desktop::remote_rows(std::slice::from_ref(&block))?);
        self.blocks.push(block);
        Ok(())
    }

    fn user(&mut self) -> &mut Value {
        &mut self.blocks[0]
    }

    fn merge(&mut self) -> Result<(), String> {
        if let Some(start) = self.changed.take() {
            self.blocks = Desktop::merge_remote_rows(
                std::mem::take(&mut self.blocks),
                start,
                &self.transcript.rows[start..],
            )?;
        }
        Ok(())
    }

    fn dirty(&self) -> bool {
        self.changed.is_some() || !self.patches.is_empty()
    }

    /// Long replies are rewritten whole, so slow writes are spaced out.
    fn due(&self) -> bool {
        self.dirty() && self.flushed.elapsed() >= FLUSH_EVERY.max(self.cost * 10)
    }

    fn flush(&mut self) -> Result<(), String> {
        self.commit(|_, _| Ok(()))
    }

    /// Stores what changed, together with whatever `with` adds.
    fn commit(
        &mut self,
        with: impl FnOnce(&Store, &mut Session) -> Result<(), String>,
    ) -> Result<(), String> {
        let started = Instant::now();
        self.merge()?;
        let changed: Vec<(String, u64, String)> = self
            .blocks
            .iter()
            .filter_map(|block| {
                let id = block["id"].as_str()?;
                let text = block.to_string();
                let hash = fingerprint(&text);
                (self.saved.get(id) != Some(&hash)).then(|| (id.to_owned(), hash, text))
            })
            .collect();
        let patches = std::mem::take(&mut self.patches);
        let store = self.engine.store();
        store.transaction(|_| {
            let mut session = store.session(&self.session)?;
            if session.run_id.as_deref() != Some(&self.run) {
                return Err("This turn was replaced".into());
            }
            for patch in patches {
                patch(&mut session);
            }
            with(&store, &mut session)?;
            store.save(
                &mut session,
                Changes {
                    put: changed
                        .iter()
                        .map(|(id, _, text)| (id.as_str(), text.clone()))
                        .collect(),
                    ..Default::default()
                },
            )
        })?;
        drop(store);
        self.saved
            .extend(changed.into_iter().map(|(id, hash, _)| (id, hash)));
        self.flushed = Instant::now();
        self.cost = started.elapsed();
        Ok(())
    }
}

/// What one attempt learned that outlives its events.
#[derive(Default)]
struct Outcome {
    tool_rows: HashMap<String, usize>,
    provider_id: Option<String>,
    limit: Option<Limit>,
    usage: context::Usage,
}

pub(crate) fn run(engine: &Arc<Engine>, mut job: Job) {
    let _awake = crate::machine::stay_awake();
    let session = job.session.session.id.clone();
    let result = Live::new(engine, &job).and_then(|mut live| {
        let result = attempt(engine, &mut job, &mut live);
        finish(&mut live, &job, result)
    });
    // Later commands must find the turn over before they can start another.
    engine.proxy.end(|id, _| id == session);
    if let Err(error) = result {
        crate::log::write(&format!("A turn could not be saved: {error}"));
        let store = engine.store();
        if let Ok(mut session) = store.session(&session)
            && session.status == Status::Running
        {
            let _ = interrupt(
                &store,
                &mut session,
                &format!("This turn could not be saved: {error}"),
            );
        }
    }
    engine.active().remove(&session);
}

struct Target {
    kind: Kind,
    model: String,
    settings: HashMap<String, String>,
    effort: Option<String>,
    fallback: bool,
}

fn attempt(engine: &Arc<Engine>, job: &mut Job, live: &mut Live) -> Result<(), String> {
    let chat = &job.session.session;
    let own = Target {
        kind: Kind::from_id(&chat.harness),
        model: chat.model.clone(),
        settings: chat.model_settings.clone().into_iter().collect(),
        effort: None,
        fallback: false,
    };
    let fallback = job
        .send
        .bot
        .as_ref()
        .and_then(|bot| bot.fallback.clone())
        .and_then(native_code_core::agent::FallbackTarget::normalized)
        .and_then(|target| {
            Some(Target {
                kind: Kind::parse(&target.harness)?,
                model: target.model,
                settings: target.model_settings,
                effort: target.effort,
                fallback: true,
            })
        })
        .filter(|target| {
            target.kind != own.kind || target.model != native_model(own.kind, &own.model)
        });
    let (idle, unused) = mpsc::channel();
    let controls = std::mem::replace(&mut job.controls, unused);
    drop(idle);
    let mut outcome = Outcome {
        usage: chat
            .context
            .clone()
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default(),
        provider_id: chat.provider_session_id.clone(),
        ..Default::default()
    };
    let result = provide(engine, job, live, &own, Some(controls), &mut outcome);
    let limited = outcome.limit.is_some()
        || result
            .as_ref()
            .is_err_and(|error| Limit::from_error(error).is_some());
    let Some(target) =
        fallback.filter(|_| result.is_err() && limited && !job.cancel.load(Ordering::Acquire))
    else {
        return result;
    };
    let name = |target: &Target| {
        let model = native_model(target.kind, &target.model);
        native_code_core::catalog::cached_name(target.kind, &model)
            .unwrap_or_else(|| format!("{} {model}", target.kind.label()))
    };
    let note = Interjection {
        text: format!(
            "Usage limit reached on {}; using {} as fallback for this turn.",
            name(&own),
            name(&target)
        ),
        custom_type: "custom".into(),
        severity: None,
    };
    live.push("interjection", &json!(note).to_string());
    live.user()["turnModel"] = json!({
        "harness": target.kind.id(),
        "id": format!("{}:{}", target.kind.id(), target.model),
        "name": name(&target),
    });
    live.flush()?;
    outcome.tool_rows.clear();
    outcome.limit = None;
    if target.kind != own.kind {
        outcome.provider_id = None;
    }
    provide(engine, job, live, &target, None, &mut outcome)
}

/// A Bot as the provider layer knows it, rooted in this machine's folders.
fn bot_runtime(engine: &Engine, job: &Job) -> Option<native_code_core::agent::BotRuntime> {
    let turn = job.send.bot.as_ref()?;
    Some(native_code_core::agent::BotRuntime {
        bot: Bot {
            id: turn.id.clone(),
            name: turn.name.clone(),
            projects: turn.projects.clone(),
            disabled_skills: turn.disabled_skills.clone(),
            proactivity: turn.proactivity,
            notes_per_turn: turn.notes_per_turn,
            ..Default::default()
        },
        root: engine.home.bots.clone(),
        executable: engine.home.executable.clone(),
    })
}

fn history(blocks: &[Value]) -> String {
    let mut history = String::new();
    for block in blocks.iter().rev() {
        let (Some(role @ ("user" | "assistant" | "plan")), Some(text)) =
            (block["role"].as_str(), block["text"].as_str())
        else {
            continue;
        };
        if history.len() + text.len() > HISTORY_BYTES {
            break;
        }
        if !text.is_empty() {
            history = format!("{role}: {text}\n\n{history}");
        }
    }
    history
}

fn provide(
    engine: &Arc<Engine>,
    job: &Job,
    live: &mut Live,
    target: &Target,
    controls: Option<mpsc::Receiver<Control>>,
    outcome: &mut Outcome,
) -> Result<(), String> {
    let chat = &job.session.session;
    let kind = target.kind;
    let binary = engine
        .agents
        .resolve(kind)
        .ok_or_else(|| format!("{} is not available on this host", kind.label()))?;
    let model = native_model(kind, &target.model);
    let mut settings = Settings {
        access: AccessMode::from_id(&chat.runtime_mode),
        plan: job.send.plans(),
        effort: target.effort.clone(),
        attachments: paths(&job.files),
        bot: bot_runtime(engine, job),
        unattended: job.send.bot.as_ref().is_some_and(|bot| bot.unattended),
        ..Default::default()
    };
    protocol::apply_wire_settings(kind.id(), &target.settings, &mut settings);
    settings.model = (model != "default").then_some(model);

    let base = job.send.prepared.as_deref().unwrap_or(&job.text);
    let raw = job.send.compact
        || (matches!(kind, Kind::Omp | Kind::Devin | Kind::MistralVibe)
            && provider::native_prompt(kind, base)
                .trim_start()
                .starts_with('/'));
    let mut provider_id = outcome.provider_id.clone();
    let mut receipt = None;
    let mut prompt = base.to_owned();
    if raw {
    } else if let Some(turn) = &job.send.bot {
        let runtime = settings.bot.as_ref().expect("a Bot turn has its runtime");
        let rotate_at = context::CompactionPolicy::for_kind(kind).enter;
        if provider_id.is_some()
            && outcome
                .usage
                .ratio()
                .is_some_and(|ratio| ratio >= rotate_at)
        {
            provider_id = None;
        }
        let rules = bot::instructions(&runtime.bot, &runtime.root, &runtime.executable);
        let rules_hash = bot::files::content_hash(&rules);
        let mut intro = format!("{}\n\n{}", tools::machine_note(job), turn.context);
        if !bot::rules_in_system(
            kind,
            provider_id.is_some(),
            job.session.private.bot_rules.as_deref(),
            &rules_hash,
        ) {
            intro = format!("{rules}\n\n{intro}");
        }
        let context_hash = bot::files::content_hash(&intro);
        let known = provider_id.is_some()
            && job.session.private.bot_context.as_deref() == Some(&context_hash)
            && job.session.private.bot_rules.as_deref() == Some(&rules_hash);
        let brief = if provider_id.is_none() && !job.history.is_empty() {
            bot::rotation_brief(&Desktop::remote_rows(&job.history)?)
        } else {
            String::new()
        };
        let mut parts = Vec::new();
        if !known {
            parts.push(intro);
        }
        if !brief.is_empty() {
            parts.push(brief);
        }
        parts.push(format!(
            "<local_time>{}</local_time>\n{prompt}",
            chrono::Local::now().format("%A %-d %B %Y, %H:%M")
        ));
        prompt = parts.join("\n\n");
        receipt = (!target.fallback).then_some((context_hash, rules_hash));
    } else if provider_id.is_none() && !job.history.is_empty() {
        prompt = format!(
            "Continue this conversation, using the prior messages as context.\n\n{}\nCurrent user message:\n{prompt}",
            history(&job.history)
        );
    }
    let disabled = job
        .send
        .bot
        .as_ref()
        .map_or(&[][..], |bot| &bot.disabled_skills);
    if !raw {
        settings.control = Some(native_code_core::control::prepare_turn(
            kind, &chat.cwd, disabled, false,
        ));
    }
    let mut prompt =
        provider::prepare_prompt_for(kind, &prompt, &chat.cwd, &settings.attachments, disabled)?;
    let bridges = if raw {
        Tools::default()
    } else {
        Tools::start(engine, job, kind, provider_id.is_some(), &mut settings)?
    };
    for hint in &bridges.hints {
        prompt = format!("{hint}\n\n{prompt}");
    }
    let request = Request {
        kind,
        binary,
        cwd: PathBuf::from(&chat.cwd),
        prompt,
        provider_id,
        model: settings.model.clone(),
        settings,
    };
    let result = native_code_core::process::owned_by(tools::handle(&chat.id), || {
        let mut emit = |events| {
            if job.cancel.load(Ordering::Acquire) {
                return Err("Stopped".into());
            }
            for note in bridges.notes.drain() {
                live.push("bot-card", &note.to_string());
            }
            let mut urgent = false;
            for event in events {
                urgent |= apply(live, target, outcome, event)?;
            }
            let published = bridges.publish(live)?;
            if urgent || !published.is_empty() || live.due() {
                let saved = live.flush();
                // A tool succeeds only once its card is stored.
                for (reply, value) in published {
                    let _ = reply.send(saved.clone().map(|()| value));
                }
                saved?;
            }
            Ok(())
        };
        let cancel = job.cancel.clone();
        if job.send.compact {
            engine.agents.compact(request, cancel, &mut emit)
        } else {
            engine.agents.run(request, cancel, controls, &mut emit)
        }
    });
    for note in bridges.notes.close() {
        live.push("bot-card", &note.to_string());
    }
    if result.is_ok()
        && let Some((context, rules)) = receipt
    {
        live.patch(move |session| {
            session.private.bot_context = Some(context);
            session.private.bot_rules = Some(rules);
        });
    }
    result
}

impl Tools {
    /// Cards the agent published since the last look, with who waits for them.
    #[allow(clippy::type_complexity)]
    fn publish(
        &self,
        live: &mut Live,
    ) -> Result<Vec<(mpsc::Sender<Result<Value, String>>, Value)>, String> {
        let mut done = Vec::new();
        for card in self.cards() {
            live.push(card.role, &card.text);
            done.push((card.reply, card.value));
        }
        Ok(done)
    }
}

/// Folds one provider event into the turn. True when it should be stored now.
fn apply(
    live: &mut Live,
    target: &Target,
    outcome: &mut Outcome,
    event: Event,
) -> Result<bool, String> {
    match event {
        Event::Ready | Event::Commands(_) | Event::Status(_) | Event::Background(_) => {}
        Event::Done => return Ok(true),
        Event::TurnId(id) => {
            live.user()["providerTurnId"] = id.into();
            live.patch(|_| {});
        }
        Event::FollowUp(message) => {
            let mut block = json!({
                "id": message.id,
                "role": "user",
                "text": message.text,
                "sentAt": message.sent_at.unwrap_or_else(now_ms),
                "turnModel": live.blocks[0]["turnModel"],
            });
            if !message.attachments.is_empty() {
                block["attachments"] =
                    native_code_core::transcript::attachments::from_paths(&message.attachments);
            }
            live.push_block(block)?;
            return Ok(true);
        }
        Event::FollowUpFailed { id, error } => {
            live.patch(move |session| {
                session.refused_steers.push(json!({"id":id,"error":error}));
            });
            return Ok(true);
        }
        Event::BeginAssistant => {
            if live
                .transcript
                .rows
                .last()
                .is_none_or(|row| row.role != "assistant" || !row.text.is_empty())
            {
                let at = live.transcript.begin("assistant");
                live.touch(at);
            }
        }
        Event::Text(text) => live.write("assistant", &text),
        Event::Reasoning(text) => {
            if !text.is_empty() {
                live.write("reasoning", &text);
            }
        }
        Event::Tool(tool) => {
            let at = match outcome.tool_rows.get(&tool.id) {
                Some(at) => *at,
                None => {
                    let at = live.transcript.begin("tool");
                    outcome.tool_rows.insert(tool.id.clone(), at);
                    at
                }
            };
            live.transcript.rows[at].text = json!(tool).to_string();
            live.touch(at);
        }
        Event::SessionId(id) => {
            if !target.fallback && outcome.provider_id.as_ref() != Some(&id) {
                outcome.provider_id = Some(id.clone());
                live.patch(move |session| session.session.provider_session_id = Some(id));
            }
        }
        Event::Model(id) => {
            let name = native_code_core::catalog::cached_name(target.kind, &id)
                .unwrap_or_else(|| id.clone());
            live.user()["turnModel"]["id"] = format!("{}:{id}", target.kind.id()).into();
            live.user()["turnModel"]["name"] = name.into();
            live.patch(|_| {});
        }
        Event::ConfigChanged {
            model,
            model_settings,
        } => {
            if !target.fallback {
                let provider = target.kind.id();
                live.patch(move |session| {
                    if let Some(model) = model {
                        session.session.model = format!("{provider}:{model}");
                    }
                    session.session.model_settings.extend(model_settings);
                });
            }
        }
        Event::Interjection {
            text,
            custom_type,
            severity,
        } => {
            if !hidden_marker(&custom_type) {
                let note = Interjection {
                    text,
                    custom_type,
                    severity,
                };
                live.push("interjection", &json!(note).to_string());
                return Ok(true);
            }
        }
        Event::Metrics(reading) => {
            live.user()["turnMetrics"] = metrics(reading);
            live.patch(|_| {});
        }
        Event::Context { used, window } => {
            outcome.usage.merge(used, window);
            let usage = json!(outcome.usage);
            live.patch(move |session| session.session.context = Some(usage));
        }
        Event::Approval(approval) => {
            let engine = live.engine;
            let id = live.session.clone();
            let run = live.run.clone();
            live.commit(|store, session| {
                let mut active = engine.active();
                let active = active.get_mut(&id).ok_or("This turn is over")?;
                let request = active.next_request;
                active.next_request += 1;
                active.approvals.insert(request, approval.id);
                session.private.approvals.push(request);
                let block = json!({
                    "id": approval_id(&run, request),
                    "role": "system",
                    "internal": true,
                    "text": "",
                    "approval": {"requestId": request},
                    "tool": {"title": approval.title, "preview": {"title": approval.detail}},
                });
                store.save(session, Changes::put(&block))
            })?;
        }
        Event::ApprovalResolved(provider_id) => {
            let engine = live.engine;
            let id = live.session.clone();
            live.commit(|store, session| {
                let request = engine.active().get_mut(&id).and_then(|active| {
                    let request = *active
                        .approvals
                        .iter()
                        .find(|(_, held)| **held == provider_id)?
                        .0;
                    active.approvals.remove(&request);
                    Some(request)
                });
                match request {
                    Some(request) => decide(store, session, request, "resolved"),
                    None => Ok(()),
                }
            })?;
        }
        Event::Question(asked) => change_questions(live, |active| {
            let request = active.next_request;
            active.next_request += 1;
            active.questions.push((request, asked));
        })?,
        Event::QuestionResolved(id) => {
            change_questions(live, |active| active.questions.retain(|(_, q)| q.id != id))?;
        }
        Event::UsageLimited(limit) => outcome.limit = Some(limit),
    }
    Ok(false)
}

fn change_questions(
    live: &mut Live,
    change: impl FnOnce(&mut crate::engine::Active),
) -> Result<(), String> {
    let engine = live.engine;
    let id = live.session.clone();
    live.commit(|_, session| {
        if let Some(active) = engine.active().get_mut(&id) {
            change(active);
            session.session.pending_question = active.questions.first().map(question);
        }
        Ok(())
    })
}

fn metrics(reading: TurnMetrics) -> Value {
    json!({
        "inputTokens": reading.input_tokens,
        "outputTokens": reading.output_tokens,
        "cacheReadTokens": reading.cache_read_tokens,
        "cacheWriteTokens": reading.cache_write_tokens,
        "cacheHitPercent": reading.cache_hit_percent,
    })
}

fn close_tools(rows: &mut [Row], state: ToolState, output: &str) -> Option<usize> {
    let mut first = None;
    for (at, row) in rows.iter_mut().enumerate() {
        if row.role != "tool" {
            continue;
        }
        if let Ok(mut tool) = serde_json::from_str::<ToolCall>(&row.text)
            && tool.state == ToolState::Running
        {
            tool.state = state.clone();
            if tool.output.is_empty() {
                tool.output = output.into();
            }
            row.text = json!(tool).to_string();
            first.get_or_insert(at);
        }
    }
    first
}

fn finish(live: &mut Live, job: &Job, result: Result<(), String>) -> Result<(), String> {
    let stopping = live.engine.closing.load(Ordering::Acquire);
    let stopped = job.cancel.load(Ordering::Acquire);
    let (state, output) = match &result {
        _ if stopped => (ToolState::Cancelled, "Cancelled"),
        Err(error) => (ToolState::Failed, error.as_str()),
        Ok(()) => (ToolState::Failed, INTERRUPTED),
    };
    if let Some(at) = close_tools(&mut live.transcript.rows, state, output) {
        live.touch(at);
    }
    if stopping {
        live.push("error", "The host stopped and this turn was interrupted.");
    } else if let Err(error) = &result
        && !stopped
    {
        live.push("error", error);
    }
    live.merge()?;
    let now = now_ms();
    let user = live.user();
    let started = user["startedAt"].as_u64().unwrap_or(now);
    user["durationMs"] = now.saturating_sub(started).into();
    if stopped {
        user["nativeStopped"] = true.into();
    }
    if job.send.plans()
        && result.is_ok()
        && !stopped
        && let Some(plan) = live.blocks.iter_mut().rev().find(|block| {
            block["role"] == "assistant"
                && block["text"]
                    .as_str()
                    .is_some_and(|text| !text.trim().is_empty())
        })
    {
        plan["role"] = "plan".into();
        plan["plan"] = json!({"status":"ready"});
    }
    let built = result.is_ok() && !stopped;
    live.commit(|store, session| {
        for request in session.private.approvals.clone() {
            decide(store, session, request, "cancelled")?;
        }
        if let Some(id) = &job.send.plan
            && let Some(mut plan) = store.block(&session.session.id, id)?
        {
            plan["plan"]["status"] = if built { "built" } else { "ready" }.into();
            store.save(session, Changes::put(&plan))?;
        }
        settle_session(
            session,
            if stopping {
                Status::Interrupted
            } else {
                Status::Idle
            },
        );
        Ok(())
    })
}

/// The calls a desktop collected for turns that still run.
pub(crate) fn call_ids(value: &Value) -> HashSet<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .take(256)
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect()
}
