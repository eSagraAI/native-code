//! Capability-checked app actions used by Bot provider subprocesses.
use super::*;
use native_code_core::bot::template as bot_template;
use native_code_core::bot::{Document, Launch, bridge::Call, diary, files, memory};
use native_code_core::remote::REMOTE_PATH_PREFIX;
use native_code_core::skills::library;
use native_code_core::{
    app_access as app, automations::DueAutomationRun, session_groups::Groups, time::now_ms,
};
use serde_json::{Value, json};
use std::path::Path;
pub(super) enum Effect {
    Card(Value),
    CardDismissed {
        index: usize,
        id: String,
        value: Value,
    },
    None,
    Start(
        Session,
        Box<Settings>,
        String,
        bool,
        Option<(i64, crate::pane_layout::Edge)>,
    ),
    Groups(String, Groups),
    Todos,
    Automation {
        card: Option<Value>,
        launch: Option<Box<DueAutomationRun>>,
    },
    Webhooks,
    Telegram,
}
pub(super) fn bounded(v: &Value, key: &str, default: usize, min: usize, max: usize) -> usize {
    v.get(key)
        .and_then(Value::as_u64)
        .map_or(default, |n| n as usize)
        .clamp(min, max)
}
/// Defers a Shell update until the current `Bots` update ends: Shell reads
/// the roster, so updating it re-entrantly would panic on the live Bots lease.
fn defer_shell(
    owner: &WeakEntity<Shell>,
    cx: &mut App,
    update: impl FnOnce(&mut Shell, &mut Context<Shell>) + 'static,
) {
    let owner = owner.clone();
    cx.defer(move |cx| {
        let _ = owner.update(cx, update);
    });
}
/// A Bot as the app actions report it: enough to identify and manage it
/// without returning every queued outbox entry or document body.
pub(super) fn bot_view(bot: &Bot, roster: &bot::Roster) -> Value {
    json!({
        "id": bot.id,
        "name": bot.name,
        "role": bot.role,
        "label": bot.label(),
        "mascot": bot.mascot,
        "color": format!("#{:06x}", bot.color),
        "archived": bot.archived,
        "pinned": bot.pinned,
        "category": roster.category_name(bot.category.as_deref()),
        "categoryId": bot.category,
        "projects": bot.projects,
        "proactivity": bot.proactivity,
        "notesPerTurn": bot.notes_per_turn,
        "quietHours": bot.quiet_hours,
        "heartbeatMinutes": bot.heartbeat_minutes,
        "maxActiveSessions": bot.max_active_sessions,
        "showStartedSessionsInSidebar": bot.show_started_sessions_in_sidebar,
        "useSidebarFolders": bot.use_sidebar_folders,
        "subsessions": bot.subsessions,
        "fallback": bot.fallback,
        "sessionId": bot.session_id,
        "threads": bot.live_threads().count(),
        "launches": bot.launches.len(),
        "capabilities": bot.capabilities,
        // Read-only: where a Bot works and what it may do here is the user's call.
        "workplace": bot.workplace,
        "machine": bot.machine.as_ref().map(|machine| &machine.name),
    })
}
pub(super) fn category_view(roster: &bot::Roster, category: &bot::BotCategory) -> Value {
    let count = roster
        .bots
        .iter()
        .filter(|bot| !bot.archived && bot.category.as_deref() == Some(category.id.as_str()))
        .count();
    json!({
        "id": category.id,
        "name": category.name,
        "collapsed": category.collapsed,
        "count": count,
    })
}
pub(super) fn categories_view(roster: &bot::Roster) -> Value {
    json!(
        roster
            .categories
            .iter()
            .map(|category| category_view(roster, category))
            .collect::<Vec<_>>()
    )
}
pub(super) fn input_category(
    roster: &bot::Roster,
    input: &Value,
) -> Result<Option<Option<String>>, String> {
    if !input
        .as_object()
        .is_some_and(|object| object.contains_key("category"))
    {
        return Ok(None);
    }
    Ok(Some(roster.resolve_category(
        input.get("category").and_then(Value::as_str),
    )?))
}
fn parse_color(value: &str) -> Result<u32, String> {
    let hex = value.trim().strip_prefix('#').unwrap_or(value);
    u32::from_str_radix(hex, 16)
        .ok()
        .filter(|color| hex.len() == 6 && *color <= 0xffffff)
        .ok_or_else(|| "color must be a hex color like #4f8ef7".into())
}
/// Applies create/update fields, keeping assigned projects inside the caller's
/// own project list so a Bot can never widen its scope through another Bot.
/// A new Bot starts without assigned projects and works in its own workspace.
pub(super) fn apply_bot_fields(
    bot: &mut Bot,
    input: &Value,
    caller_projects: &[String],
    category: Option<Option<String>>,
) -> Result<(), String> {
    if let Some(name) = input.get("name").and_then(Value::as_str) {
        bot.name = name.trim().chars().take(40).collect();
    }
    if let Some(role) = input.get("role").and_then(Value::as_str) {
        bot.role = role
            .trim()
            .chars()
            .take(native_code_core::bot::MAX_ROLE_CHARS)
            .collect();
    }
    if let Some(mascot) = input.get("mascot").and_then(Value::as_str) {
        bot.mascot = native_code_core::project_appearance::resolve_mascot(mascot)
            .ok_or("Unknown mascot")?
            .into();
    }
    if let Some(color) = input.get("color").and_then(Value::as_str) {
        bot.color = parse_color(color)?;
    }
    if let Some(projects) = input.get("projects").and_then(Value::as_array) {
        let mut chosen = Vec::new();
        for path in projects {
            let requested = path.as_str().ok_or("projects must be project paths")?;
            let allowed = caller_projects
                .iter()
                .find(|p| {
                    native_code_core::files::path_key(p)
                        == native_code_core::files::path_key(requested)
                })
                .ok_or_else(|| {
                    format!("Project is outside this Bot's assigned projects: {requested}")
                })?;
            chosen.push(allowed.clone());
        }
        bot.projects = chosen;
    }
    if let Some(level) = input.get("proactivity").and_then(Value::as_str) {
        bot.proactivity = bot::Proactivity::parse(level)
            .ok_or("proactivity must be off, milestones or narrated")?;
    }
    if let Some(notes) = input.get("notesPerTurn").and_then(Value::as_u64) {
        bot.notes_per_turn = notes as u32;
    }
    if let Some(window) = input.get("quietHours") {
        bot.quiet_hours = if window.is_null() {
            None
        } else {
            Some(bot::QuietHours::from_json(window)?)
        };
    }
    if let Some(minutes) = input.get("heartbeatMinutes").and_then(Value::as_u64) {
        bot.heartbeat_minutes = minutes as u32;
    }
    if let Some(max) = input.get("maxActiveSessions").and_then(Value::as_u64) {
        bot.max_active_sessions = max as u32;
    }
    if let Some(pinned) = input.get("pinned").and_then(Value::as_bool) {
        bot.pinned = pinned;
    }
    if let Some(category) = category {
        bot.category = category;
    }
    if let Some(show) = input
        .get("showStartedSessionsInSidebar")
        .and_then(Value::as_bool)
    {
        bot.show_started_sessions_in_sidebar = show;
    }
    if let Some(folders) = input.get("useSidebarFolders").and_then(Value::as_bool) {
        bot.use_sidebar_folders = folders;
    }
    if let Some(value) = input.get("subsessions") {
        bot.subsessions = if value.is_null() {
            None
        } else {
            let next: bot::Subsessions =
                serde_json::from_value(value.clone()).map_err(|_| "Unknown model settings")?;
            if let Some(harness) = &next.harness {
                Kind::parse(harness).ok_or("Unknown provider")?;
            }
            if let Some(model) = &next.model
                && model.len() > 256
            {
                return Err("Unknown model".into());
            }
            if let Some(effort) = &next.effort
                && effort.len() > 64
            {
                return Err("Unknown effort".into());
            }
            next.normalized()
        };
    }
    if let Some(value) = input.get("fallback") {
        let next = native_code_core::agent::fallback_from_json(value)?;
        if let Some(target) = &next {
            let kind = Kind::parse(&target.harness).ok_or("Unknown provider")?;
            let models = native_code_core::catalog::cached_models_for(kind, &Default::default());
            target.validate_against(models.as_deref())?;
        }
        bot.fallback = next;
    }
    bot.normalize();
    Ok(())
}
pub(super) fn text(v: &Value, key: &str, max: usize) -> Result<String, String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.len() <= max)
        .map(str::to_owned)
        .ok_or_else(|| format!("Provide {key} (up to {max} bytes)"))
}
fn session_id(store: &Database, v: &Value, key: &str) -> Result<i64, String> {
    match v.get(key) {
        Some(Value::String(raw)) => raw
            .parse::<i64>()
            .ok()
            .or_else(|| locked(store).ok()?.resolve_session_id(raw).ok())
            .filter(|id| *id != 0)
            .ok_or_else(|| format!("Provide {key}")),
        Some(value) => value
            .as_i64()
            .filter(|id| *id != 0)
            .ok_or_else(|| format!("Provide {key}")),
        None => Err(format!("Provide {key}")),
    }
}
/// Whether a Bot already has the maximum number of running sub-agents.
fn launch_limit_reached(bot: &Bot, views: &[crate::shell::bots::BotSession]) -> Result<(), String> {
    let limit = bot.max_active_sessions.clamp(1, bot::MAX_ACTIVE_SESSIONS) as usize;
    let active = bot
        .launches
        .iter()
        .filter(|launch| {
            views
                .iter()
                .any(|view| view.id == launch.session_id && view.busy)
        })
        .count();
    if active >= limit {
        return Err(format!(
            "This Bot already has {active} active sub-agents (limit {limit}). Wait for a completion report or stop one with sessions.stop before starting another."
        ));
    }
    Ok(())
}
fn flag(v: &Value, key: &str, default: bool) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(default)
}
/// Parses the optional structured-metadata fields of memory.add/replace.
/// `api::validate` has already checked shapes and enum values; this maps them
/// onto the core patch type.
fn meta_patch(input: &Value) -> Result<memory::MetaPatch, String> {
    let mut patch = memory::MetaPatch::default();
    if let Some(kind) = input.get("kind").and_then(Value::as_str) {
        patch.kind = Some(
            memory::Kind::parse(kind)
                .ok_or("kind must be fact, preference, decision, project or procedure")?,
        );
    }
    if let Some(scope) = input.get("scope").and_then(Value::as_str) {
        patch.scope =
            Some(memory::Scope::parse(scope).ok_or("scope must be bot, project or topic")?);
    }
    if let Some(source) = input.get("source").and_then(Value::as_str) {
        patch.source = Some(
            memory::Source::parse(source)
                .ok_or("source must be user, bot, file, web, email or system")?,
        );
    }
    if let Some(tags) = input.get("tags").and_then(Value::as_array) {
        let mut parsed = Vec::new();
        for tag in tags {
            let tag = tag
                .as_str()
                .ok_or("tags must be an array of short strings")?;
            parsed.push(
                memory::meta::normalize_tag(tag).ok_or("tags must be short non-empty strings")?,
            );
        }
        patch.tags = Some(parsed);
    }
    if let Some(importance) = input.get("importance").and_then(Value::as_u64) {
        patch.importance = Some(importance.min(10) as u8);
    }
    if let Some(pin) = input.get("pin").and_then(Value::as_bool) {
        patch.pinned = Some(pin);
    }
    Ok(patch)
}
pub(super) fn fingerprint(call: &Call) -> String {
    files::content_hash(&format!("{}:{}", call.action, call.input))
}
fn install_action_json(action: &library::InstallAction) -> (&'static str, Option<&str>) {
    match action {
        library::InstallAction::Install => ("install", None),
        library::InstallAction::Update { from } => ("update", Some(from.as_str())),
        library::InstallAction::Unchanged => ("unchanged", None),
    }
}

fn template_preview_json(preview: &bot_template::ImportPreview) -> Value {
    let bots: Vec<Value> = preview
        .bots
        .iter()
        .map(|bot| {
            let (kind, target) = match &bot.action {
                bot_template::BotImportAction::Create => ("create", None),
                bot_template::BotImportAction::Rename { name, .. } => {
                    ("rename", Some(name.as_str()))
                }
                bot_template::BotImportAction::Replace { existing_id, .. } => {
                    ("replace", Some(existing_id.as_str()))
                }
            };
            json!({
                "index": bot.index,
                "name": bot.final_name,
                "templateName": bot.template_name,
                "role": bot.role,
                "mascot": bot.mascot,
                "color": bot.color,
                "action": kind,
                "target": target,
                "soulBytes": bot.soul_bytes,
                "seedCount": bot.seed_count,
                "habitCount": bot.habit_count,
                "skillCount": bot.skill_count,
                "disabledSkillCount": bot.disabled_skill_count,
            })
        })
        .collect();
    let skills: Vec<Value> = preview
        .skills
        .iter()
        .map(|skill| {
            let (action, from) = install_action_json(&skill.action);
            json!({
                "name": skill.name,
                "version": skill.version,
                "embedded": skill.embedded,
                "action": action,
                "from": from,
            })
        })
        .collect();
    json!({
        "template": preview.template_name,
        "description": preview.description,
        "version": preview.version,
        "bots": bots,
        "skills": skills,
        "unresolvedSkills": preview.unresolved_skills,
        "habitsPaused": preview.habits_paused,
        "replaceCount": preview.replace_count,
        "requiresOverwriteConfirmation": preview.replace_count > 0,
    })
}

fn import_outcome_json(outcome: &bot_template::ImportOutcome) -> Value {
    let bots: Vec<Value> = outcome
        .bots
        .iter()
        .map(|bot| {
            json!({
                "id": bot.id,
                "name": bot.name,
                "replaced": bot.replaced,
                "renamedFrom": bot.renamed_from,
            })
        })
        .collect();
    json!({
        "template": outcome.template_name,
        "bots": bots,
        "skills": outcome.skills,
        "unresolvedSkills": outcome.unresolved_skills,
        "habitsPaused": outcome.habits_paused,
    })
}

fn skill_metadata_json(skill: &library::InstalledSkill) -> Value {
    let def = &skill.definition;
    json!({
        "name": def.name,
        "description": def.description,
        "version": def.version,
        "tags": def.tags,
        "author": def.author,
        "source": def.source,
        "entry": def.entry,
        "resources": def.resources.iter().map(|r| r.path.clone()).collect::<Vec<_>>(),
        "installedAt": skill.installed_at,
        "updatedAt": skill.updated_at,
    })
}

impl Bots {
    fn app_caller(&self, call: &Call) -> Result<Bot, String> {
        let bot = self
            .roster
            .of_session(call.session)
            .or_else(|| {
                self.running
                    .get(&call.session)
                    .and_then(|r| self.roster.get(&r.bot))
            })
            .cloned()
            .ok_or("This Bot no longer owns an active app capability")?;
        if bot.archived {
            return Err("This Bot is archived; restore it before using app actions".into());
        }
        if self.running.contains_key(&call.session) {
            if call.action.starts_with("habits.") && call.action != "habits.list" {
                return Err("A habit run cannot schedule more runs".into());
            }
            if call.action.starts_with("automations.")
                && !matches!(
                    call.action.as_str(),
                    "automations.list" | "automations.read"
                )
            {
                return Err("A scheduled run cannot change automations".into());
            }
        }
        Ok(bot)
    }
    /// The Bot's effective run permission: its loaded chat settings, or the
    /// persisted conversation settings when the chat is not open yet.
    fn effective_access(
        &self,
        bot: &Bot,
        source: Option<&Entity<Conversation>>,
        cx: &App,
    ) -> AccessMode {
        if let Some(view) = source {
            return view.read(cx).settings.access;
        }
        bot.session_id
            .and_then(|session| {
                locked(&self.store)
                    .ok()?
                    .agent_settings(session)
                    .ok()
                    .flatten()
                    .map(|settings| settings.access)
            })
            .unwrap_or_default()
    }
    pub(super) fn finish_call(
        &mut self,
        call: Call,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let key = (call.session, call.request_id.clone());
        self.app_pending.remove(&key);
        if self.app_results.len() > 1024
            && let Some(key) = self.app_results.keys().next().cloned()
        {
            self.app_results.remove(&key);
        }
        self.app_results
            .insert(key, (fingerprint(&call), result.clone()));
        let store = self.store.clone();
        let receipt_key = format!(
            "bot-app-receipt:{}:{}",
            call.session,
            files::content_hash(&call.request_id)
        );
        let receipt =
            serde_json::to_string(&(fingerprint(&call), result.clone())).unwrap_or_default();
        let previous = self.writes.take();
        self.writes = Some(cx.spawn(async move |_, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let work = cx
                .background_executor()
                .spawn(async move { locked(&store)?.save_setting(&receipt_key, &receipt) });
            let reply = work
                .await
                .map(|_| ())
                .map_err(|e| format!("Could not persist app result: {e}"));
            let _ = call.reply.send(reply.and(result));
        }));
    }
    pub(super) fn call_work(
        &mut self,
        call: Call,
        bot_id: String,
        work: impl FnOnce(Database) -> Result<(Value, Effect), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move { work(store) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let result = result.map(|(value, effect)| {
                    match effect {
                        Effect::None => (),
                        Effect::Card(value) => {
                            this.hold_card(call.session, &bot_id, value);
                            this.save(cx);
                        }
                        Effect::CardDismissed { index, id, value } => {
                            let key = this.caller_key(&bot_id, call.session);
                            if let Some(chat) = this.chats.get(&key).cloned() {
                                let _ = chat.update(cx, |chat, cx| {
                                    chat.bot_patch_card(index, &id, value, cx)
                                });
                            }
                        }
                        // Every Shell update is deferred until this Bots update
                        // ends: Shell reads the roster (Projects & threads,
                        // sidebar, capabilities) and updating it re-entrantly
                        // would panic on the live Bots lease.
                        Effect::Groups(project, groups) => {
                            defer_shell(&this.owner, cx, move |owner, cx| {
                                owner.bot_apply_groups(project, groups, cx);
                            })
                        }
                        Effect::Todos => {
                            defer_shell(&this.owner, cx, |owner, cx| owner.todos_changed(cx))
                        }
                        Effect::Webhooks => defer_shell(&this.owner, cx, |owner, cx| {
                            owner.sync_webhook_server(false, cx);
                        }),
                        Effect::Telegram => defer_shell(&this.owner, cx, |owner, cx| {
                            owner.sync_telegram_runtime(true, cx);
                            owner.sync_settings(cx);
                        }),
                        Effect::Automation { card, launch } => {
                            if let Some(card) = card {
                                let key = this.caller_key(&bot_id, call.session);
                                this.upsert_automation_card(Some(call.session), &key, card, cx);
                            }
                            if let Some(due) = launch
                                && this.owner.upgrade().is_some()
                            {
                                defer_shell(&this.owner, cx, move |owner, cx| {
                                    owner.launch_automation_from_bot(*due, cx);
                                });
                            }
                        }
                        Effect::Start(summary, settings, prompt, draft, placement) => {
                            let id = summary.id;
                            let caller = call.session;
                            let origin = this
                                .chats
                                .values()
                                .chain(this.running.values().map(|r| &r.view))
                                .find(|v| v.read(cx).summary.id == caller)
                                .map(|v| v.read(cx).bot_turn)
                                .unwrap_or(0);
                            if let Some(bot) = this.roster.get_mut(&bot_id) {
                                let thread = bot.thread_of_session(caller).and_then(stored_thread);
                                bot.launches.push(Launch {
                                    thread,
                                    session_id: id,
                                    cwd: summary.cwd.clone(),
                                    title: summary.title.clone(),
                                    harness: summary.provider.clone(),
                                    model: settings.model.clone(),
                                    origin_turn: ((caller as u64) << 32) | origin,
                                    notify_on_complete: flag(
                                        &call.input,
                                        "notifyOnComplete",
                                        !draft,
                                    ),
                                    completed: false,
                                    dismissed: false,
                                    started_at: now_ms(),
                                    completed_at: None,
                                    failed: false,
                                    error: None,
                                });
                            }
                            let owner = this.owner.clone();
                            let settings = *settings;
                            window.defer(cx, move |window, cx| {
                                let _ = owner.update(cx, |shell, cx| {
                                    shell.bot_install_app(summary, settings, prompt, draft, cx);
                                    // Like Tauri, Bot launches stay in the
                                    // background even if the agent asks to
                                    // reveal a tab. Only an explicit split
                                    // places a new session in the workspace.
                                    if let Some(placement) = placement {
                                        shell.app_place_launch(
                                            id,
                                            Some(placement),
                                            true,
                                            window,
                                            cx,
                                        );
                                    }
                                });
                            });
                            this.save(cx);
                            this.group_launch(&bot_id, id, cx);
                        }
                    }
                    this.reload_files(&bot_id, cx);
                    this.refresh_cards(cx);
                    this.changed(cx);
                    value
                });
                this.finish_call(call, result, cx);
            });
        })
        .detach();
    }
    pub(super) fn app_call(&mut self, call: Call, _window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.app_caller(&call) {
            let _ = call.reply.send(Err(error));
            return;
        }
        if let Err(error) = bot::api::validate(&call.action, &call.input) {
            let _ = call.reply.send(Err(error));
            return;
        }
        let key = (call.session, call.request_id.clone());
        if let Some((hash, result)) = self.app_results.get(&key) {
            let _ = call.reply.send(if hash == &fingerprint(&call) {
                result.clone()
            } else {
                Err("Request ID was already used with different input".into())
            });
            return;
        }
        if !self.app_pending.insert(key.clone()) {
            let _ = call.reply.send(Err(
                "Request is still running; retry with the same request ID".into(),
            ));
            return;
        }
        let receipt_key = format!(
            "bot-app-receipt:{}:{}",
            call.session,
            files::content_hash(&call.request_id)
        );
        let store = self.store.clone();
        let lookup = cx.background_executor().spawn(async move {
            locked(&store)?
                .setting(&receipt_key)?
                .map(|raw| {
                    serde_json::from_str::<(String, Result<Value, String>)>(&raw)
                        .map_err(|error| error.to_string())
                })
                .transpose()
        });
        cx.spawn(async move |this, cx| {
            let stored = lookup.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Capabilities may have been revoked while storage was busy.
                let bot = match this.app_caller(&call) {
                    Ok(bot) => bot,
                    Err(error) => {
                        this.app_pending.remove(&key);
                        let _ = call.reply.send(Err(error));
                        return;
                    }
                };
                match stored {
                    Ok(None) => {
                        this.app_call_ready(call, bot, window, cx);
                    }
                    Ok(Some((hash, result))) => {
                        this.app_pending.remove(&key);
                        let _ = call.reply.send(if hash == fingerprint(&call) {
                            result
                        } else {
                            Err("Request ID was already used with different input".into())
                        });
                    }
                    Err(error) => {
                        this.app_pending.remove(&key);
                        // A failed read is not a missing receipt: replaying the
                        // action could repeat a mutation that already committed.
                        let _ = call
                            .reply
                            .send(Err(format!("Could not read app result: {error}")));
                    }
                }
            });
        })
        .detach();
    }
    fn app_call_ready(
        &mut self,
        call: Call,
        bot: Bot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !call.input.is_object() {
            self.finish_call(call, Err("Input must be a JSON object".into()), cx);
            return;
        }
        let mut input = call.input.clone();
        let action = call.action.clone();
        // A session it starts without naming a model takes the one set for
        // its sessions, if any; the receipt still keys on what it sent.
        if action == "sessions.start"
            && let Some(subsessions) = &bot.subsessions
        {
            subsessions.fill(&mut input);
        }
        let root = self.root.clone();
        let target = bot.id.clone();
        // Session-specific actions can infer their project from the session
        // they address; creates and listings choose among assigned projects.
        let project = if matches!(
            action.as_str(),
            "sessions.start"
                | "sessions.list"
                | "folders.list"
                | "worktrees.list"
                | "worktrees.create"
        ) {
            match bot.project(&root, input.get("project").and_then(Value::as_str)) {
                Ok(p) => p,
                Err(e) => {
                    self.finish_call(call, Err(e), cx);
                    return;
                }
            }
        } else {
            String::new()
        };
        if matches!(action.as_str(), "sessions.start" | "sessions.send") {
            let draft = action == "sessions.start" && flag(&input, "draft", false);
            if !draft && let Some(block) = self.budget_block_for(Some(&bot.id)) {
                self.finish_call(call, Err(block.message), cx);
                return;
            }
        }
        let hidden = self.roster.hidden_sessions.clone();
        let caller_thread = bot
            .thread_of_session(call.session)
            .unwrap_or(MAIN_THREAD)
            .to_owned();
        let source = self
            .chats
            .get(&chat_key(&bot.id, &caller_thread))
            .or_else(|| self.running.get(&call.session).map(|r| &r.view))
            .cloned();
        let result = match action.as_str() {
            "proactivity.list" => {
                let value = json!({
                    "settings": self.proactivity,
                    "pending": self.proactivity_board.pending,
                    "history": self.proactivity_board.history,
                });
                self.finish_call(call, Ok(value), cx);
                return;
            }
            "proactivity.propose" => {
                let fallback = bot.id.clone();
                let result = self.propose_followup(&input, Some(&fallback), cx);
                self.finish_call(call, result, cx);
                return;
            }
            "proactivity.complete" | "proactivity.dismiss" => {
                let Some(id) = input
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
                else {
                    self.finish_call(call, Err(format!("{action} needs id (a follow-up ID)")), cx);
                    return;
                };
                let action = if action == "proactivity.complete" {
                    crate::bots::ProactivityAction::Complete(id)
                } else {
                    crate::bots::ProactivityAction::Dismiss(id)
                };
                self.proactivity_action(action, cx);
                let value = json!({
                    "pending": self.proactivity_board.pending,
                    "history": self.proactivity_board.history,
                });
                self.finish_call(call, Ok(value), cx);
                return;
            }
            "proactivity.clear" => {
                let action = crate::bots::ProactivityAction::Clear {
                    agent: input
                        .get("agent")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                        .map(str::to_owned),
                    pending: flag(&input, "pending", false),
                    history: flag(&input, "history", false),
                };
                self.proactivity_action(action, cx);
                let value = json!({
                    "pending": self.proactivity_board.pending,
                    "history": self.proactivity_board.history,
                });
                self.finish_call(call, Ok(value), cx);
                return;
            }
            "logs.path" => Ok(json!({
                "path": crate::app_log::log_dir().to_string_lossy(),
                "file": crate::app_log::current_log_path().to_string_lossy(),
            })),
            "models.list" => {
                let profiles = Kind::ALL
                    .into_iter()
                    .map(|kind| {
                        let profile = source
                            .as_ref()
                            .filter(|s| s.read(cx).summary.provider == kind.id())
                            .map(|s| s.read(cx).settings.account.clone())
                            .unwrap_or_else(|| {
                                crate::accounts::get(cx)
                                    .map(|center| center.read(cx).selected(kind, &project))
                                    .unwrap_or_default()
                            });
                        (kind, profile)
                    })
                    .collect();
                self.call_work(
                    call,
                    target,
                    move |_| {
                        let engines = native_code_core::engines::catalog().unwrap_or_default();
                        Ok((
                            app::models_catalog_with_engines(profiles, &engines)?,
                            Effect::None,
                        ))
                    },
                    cx,
                );
                return;
            }
            "automations.list" | "automations.read" | "automations.create"
            | "automations.update" | "automations.pause" | "automations.resume"
            | "automations.run" | "automations.delete" | "automations.undo" => {
                let (default_harness, default_model) = match source.as_ref() {
                    Some(view) => {
                        let chat = view.read(cx);
                        (chat.summary.provider.clone(), chat.bot_model())
                    }
                    None => (
                        self.prefs
                            .default_provider
                            .clone()
                            .filter(|provider| Kind::parse(provider).is_some())
                            .unwrap_or_else(|| "codex".into()),
                        None,
                    ),
                };
                let access = self.effective_access(&bot, source.as_ref(), cx);
                let new_id = format!(
                    "app-{}-{}",
                    call.session,
                    &files::content_hash(&format!(
                        "automation:{}:{}",
                        call.session, call.request_id
                    ))[..16]
                );
                let bot = bot.clone();
                let automation_root = root.clone();
                let automation_action = action.clone();
                let automation_input = input.clone();
                self.call_work(
                    call,
                    target,
                    move |store| {
                        let path = {
                            let db = locked(&store)?;
                            db.database_path().to_path_buf()
                        };
                        let mut service = native_code_core::automations::Service::open(&path)?;
                        let context = native_code_core::bot::automations::BotContext {
                            bot: &bot,
                            root: &automation_root,
                            access,
                            default_harness: &default_harness,
                            default_model: default_model.as_deref(),
                            new_id: &new_id,
                            now: now_ms() as i64,
                        };
                        let result = native_code_core::bot::automations::action(
                            &mut service,
                            &context,
                            &automation_action,
                            &automation_input,
                        )?;
                        if !matches!(
                            automation_action.as_str(),
                            "automations.list" | "automations.read"
                        ) && let Some(connectors) = native_code_core::connectors::global()
                        {
                            let _ = native_code_core::app_events::sync_service(
                                &mut service,
                                &*connectors,
                                now_ms() as i64,
                                false,
                            );
                        }
                        let effect = Effect::Automation {
                            card: result.card,
                            launch: result.launch.map(Box::new),
                        };
                        Ok((result.value, effect))
                    },
                    cx,
                );
                return;
            }
            "sessions.start" => {
                let views = self
                    .owner
                    .upgrade()
                    .map(|owner| owner.read(cx).bot_session_views(cx))
                    .unwrap_or_default();
                if let Err(error) = launch_limit_reached(&bot, &views) {
                    self.finish_call(call, Err(error), cx);
                    return;
                }
                let parsed = (|| {
                    let prompt = app::prompt(&input)?;
                    let provider = input["harness"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| source.as_ref().map(|v| v.read(cx).summary.provider.clone()))
                        .unwrap_or_else(|| "codex".into());
                    if !native_code_core::engines::provider_known(&provider) {
                        return Err("Unknown provider".into());
                    }
                    let source_provider = source
                        .as_ref()
                        .map(|v| v.read(cx).summary.provider.clone())
                        .unwrap_or_else(|| provider.clone());
                    let mut settings = source
                        .as_ref()
                        .map(|v| v.read(cx).settings.clone())
                        .unwrap_or_default();
                    if source
                        .as_ref()
                        .is_none_or(|v| v.read(cx).summary.cwd != project)
                    {
                        settings.worktree_cwd = None;
                    }
                    if source_provider != provider {
                        settings.account = Kind::parse(&provider)
                            .and_then(|kind| {
                                crate::accounts::get(cx)
                                    .map(|center| center.read(cx).selected(kind, &project))
                            })
                            .unwrap_or_default();
                    }
                    let placement = self
                        .owner
                        .update(cx, |owner, cx| {
                            owner.app_placement(&input, call.session, &project, cx)
                        })
                        .map_err(|e| e.to_string())??;
                    Ok::<_, String>((prompt, provider, source_provider, settings, placement))
                })();
                let (prompt, provider, source_provider, settings, placement) = match parsed {
                    Ok(value) => value,
                    Err(error) => {
                        self.finish_call(call, Err(error), cx);
                        return;
                    }
                };
                let draft = flag(&input, "draft", false);
                let request = call.request_id.clone();
                let workspace_root = root.clone();
                let workspace_id = bot.id.clone();
                self.call_work(
                    call,
                    target,
                    move |store| {
                        let remote = project.starts_with(REMOTE_PATH_PREFIX);
                        if !remote {
                            bot::ensure_workspace(&workspace_root, &workspace_id)?;
                        }
                        let explicit = input.get("model").is_some()
                            || input.get("modelSettings").is_some()
                            || input.get("effort").is_some();
                        let models = if remote {
                            native_code_core::catalog::remote_models(&project, &provider)?
                        } else {
                            native_code_core::catalog::launch_models_for(
                                &provider,
                                &settings.account,
                                explicit,
                            )?
                        };
                        let mut settings = app::launch_settings_for(
                            &input,
                            &source_provider,
                            settings,
                            &provider,
                            &models,
                        )?;
                        settings.revision = 0;
                        let mut summary = locked(&store)?.create(&provider, &project)?;
                        app::launch_checkout(&input, &project, summary.id, &mut settings)?;
                        summary.title = app::optional_text(&input, "title", 160)?
                            .unwrap_or_else(|| prompt.chars().take(160).collect());
                        // Worktree creation can run git; do not hold the
                        // application store lock while that command runs.
                        let db = locked(&store)?;
                        db.title(summary.id, &summary.title)?;
                        db.configure_agent(summary.id, &provider, &settings)?;
                        if !remote {
                            db.prepare_app_prompt(summary.id, &request, &prompt)?;
                        }
                        summary.has_messages = true;
                        let model = settings.model.clone();
                        Ok((
                            json!({
                                "sessionId": summary.id,
                                "accepted": true,
                                "project": project,
                                "title": summary.title,
                                "cwd": project,
                                "harness": provider,
                                "model": model,
                            }),
                            Effect::Start(summary, Box::new(settings), prompt, draft, placement),
                        ))
                    },
                    cx,
                );
                return;
            }
            "sessions.list" => {
                let views = self
                    .owner
                    .upgrade()
                    .map(|owner| owner.read(cx).bot_session_views(cx))
                    .unwrap_or_default();
                let bot = bot.clone();
                let scope_root = root.clone();
                self.call_work(
                    call,
                    target,
                    move |store| {
                        let db = locked(&store)?;
                        let all = db.sessions()?;
                        let key = native_code_core::files::path_key(&project);
                        let sessions: Vec<_> = all
                            .iter()
                            .filter(|s| {
                                !hidden.contains(&s.id)
                                    && bot.works_on(&scope_root, &s.cwd)
                                    && native_code_core::files::path_key(&s.cwd) == key
                            })
                            .collect();
                        let drafts = db.draft_sessions()?;
                        let metadata = db.mobile_session_metadata()?;
                        let value = json!({
                            "cwd": project,
                            "sessions": sessions.iter().map(|s| json!({
                                "id": s.id,
                                "sessionId": s.id,
                                "title": s.title,
                                "harness": s.provider,
                                "model": metadata.get(&s.id).and_then(|m| m.model.clone()),
                                "busy": views.iter().any(|v| v.id == s.id && v.busy),
                                "hasDraft": drafts.contains(&s.id),
                                "archived": s.archived
                            })).collect::<Vec<_>>()
                        });
                        Ok((value, Effect::None))
                    },
                    cx,
                );
                return;
            }
            "sessions.read" => {
                let views = self
                    .owner
                    .upgrade()
                    .map(|owner| owner.read(cx).bot_session_views(cx))
                    .unwrap_or_default();
                let bot = bot.clone();
                let scope_root = root.clone();
                self.call_work(
                    call,
                    target,
                    move |store| {
                        let mut db = locked(&store)?;
                        let session = match input["sessionId"].as_str() {
                            Some(raw) => raw
                                .parse::<i64>()
                                .ok()
                                .or_else(|| db.resolve_session_id(raw).ok()),
                            None => input["sessionId"].as_i64(),
                        }
                        .filter(|id| *id != 0)
                        .ok_or("Provide sessionId")?;
                        let summary = db
                            .sessions()?
                            .into_iter()
                            .find(|s| s.id == session)
                            .ok_or("Session not found in the assigned projects")?;
                        if hidden.contains(&session) || !bot.works_on(&scope_root, &summary.cwd) {
                            return Err("Session is outside the assigned projects".into());
                        }
                        if let Some(requested) = input.get("project").and_then(Value::as_str) {
                            let chosen = bot.project(&scope_root, Some(requested))?;
                            if native_code_core::files::path_key(&chosen)
                                != native_code_core::files::path_key(&summary.cwd)
                            {
                                return Err("Session is outside the chosen project".into());
                            }
                        }
                        let busy = views.iter().any(|v| v.id == session && v.busy);
                        let draft = db.draft_sessions()?.contains(&session);
                        if let Some(remote) = db.remote_session(session)? {
                            // The machine is asked without holding the store.
                            drop(db);
                            let snapshot = remote.snapshot()?.unwrap_or_default();
                            let blocks = snapshot["session"]["blocks"]
                                .as_array()
                                .cloned()
                                .unwrap_or_default();
                            db = locked(&store)?;
                            let value = db.app_blocks(session, &blocks, &input, busy, draft)?;
                            return Ok((value, Effect::None));
                        }
                        let value = db.app_conversation(session, &input, busy, draft)?;
                        Ok((value, Effect::None))
                    },
                    cx,
                );
                return;
            }
            "sessions.send" | "sessions.draft" | "sessions.stop" | "sessions.archive"
            | "sessions.delete" => {
                let session = match session_id(&self.store, &input, "sessionId") {
                    Ok(id) => id,
                    Err(e) => {
                        self.finish_call(call, Err(e), cx);
                        return;
                    }
                };
                let view = self
                    .owner
                    .upgrade()
                    .and_then(|owner| {
                        owner.update(cx, |owner, cx| owner.bot_ensure_session(session, cx))
                    })
                    .filter(|v| {
                        let cwd = &v.read(cx).summary.cwd;
                        if !bot.works_on(&self.root, cwd) {
                            return false;
                        }
                        input
                            .get("project")
                            .and_then(Value::as_str)
                            .is_none_or(|requested| {
                                bot.project(&self.root, Some(requested))
                                    .is_ok_and(|chosen| {
                                        native_code_core::files::path_key(&chosen)
                                            == native_code_core::files::path_key(cwd)
                                    })
                            })
                    });
                let Some(view) = view else {
                    self.finish_call(
                        call,
                        Err("Session is outside the assigned projects".into()),
                        cx,
                    );
                    return;
                };
                if action == "sessions.send" || action == "sessions.draft" {
                    if action == "sessions.draft"
                        && (view.read(cx).busy
                            || view.read(cx).bot_external_pending()
                            || !view.read(cx).input.read(cx).content.trim().is_empty())
                    {
                        self.finish_call(
                            call,
                            Err("Session is busy or has an unsent draft".into()),
                            cx,
                        );
                        return;
                    }
                    match app::prompt(&input) {
                        Ok(prompt) => {
                            let sent = if action == "sessions.draft" {
                                view.update(cx, |v, cx| v.bot_external_send(prompt, true, cx))
                                    .map(|()| None)
                            } else {
                                let mode = match native_code_core::delivery::mode_from_input(&input)
                                {
                                    Ok(mode) => mode,
                                    Err(error) => {
                                        self.finish_call(call, Err(error), cx);
                                        return;
                                    }
                                };
                                let message_id = format!(
                                    "app-send-{}",
                                    &files::content_hash(&format!(
                                        "bot-session-send:{}:{}:{}",
                                        call.session, session, call.request_id
                                    ))[..32]
                                );
                                view.update(cx, |v, cx| {
                                    v.deliver_external_message(message_id, prompt, mode, cx)
                                })
                                .map(Some)
                            };
                            let outcome = match sent {
                                Ok(outcome) => outcome,
                                Err(e) => {
                                    self.finish_call(call, Err(e), cx);
                                    return;
                                }
                            };
                            if flag(&input, "notifyOnComplete", false) {
                                if let Some(m) = self.roster.get_mut(&bot.id) {
                                    let origin = source.map(|v| v.read(cx).bot_turn).unwrap_or(0);
                                    let thread = stored_thread(&caller_thread);
                                    if let Some(launch) =
                                        m.launches.iter_mut().find(|l| l.session_id == session)
                                    {
                                        launch.thread = thread;
                                        launch.completed = false;
                                        launch.completed_at = None;
                                        launch.failed = false;
                                        launch.error = None;
                                        launch.dismissed = false;
                                        launch.notify_on_complete = true;
                                        launch.started_at = now_ms();
                                        launch.origin_turn = ((call.session as u64) << 32) | origin;
                                    } else {
                                        let summary = &view.read(cx).summary;
                                        m.launches.push(Launch {
                                            thread,
                                            session_id: session,
                                            cwd: summary.cwd.clone(),
                                            title: summary.title.clone(),
                                            harness: summary.provider.clone(),
                                            model: view.read(cx).bot_model(),
                                            origin_turn: ((call.session as u64) << 32) | origin,
                                            notify_on_complete: true,
                                            completed: false,
                                            dismissed: false,
                                            started_at: now_ms(),
                                            completed_at: None,
                                            failed: false,
                                            error: None,
                                        });
                                    }
                                }
                                self.save(cx);
                            }
                            match outcome {
                                Some(outcome) => Ok(json!({
                                    "accepted": true,
                                    "submitted": true,
                                    "sessionId": session,
                                    "messageId": outcome.message_id,
                                    "status": outcome.status.id(),
                                    "mode": outcome.mode.id(),
                                    "duplicate": outcome.duplicate,
                                    "steered": outcome.status == native_code_core::delivery::DeliveryStatus::Steered,
                                    "queued": outcome.status == native_code_core::delivery::DeliveryStatus::Queued,
                                    "delivered": outcome.status == native_code_core::delivery::DeliveryStatus::Delivered,
                                    "steerUnavailable": outcome.steer_unavailable,
                                })),
                                None => Ok(
                                    json!({"accepted": true, "submitted": false, "saved": true, "sessionId": session}),
                                ),
                            }
                        }
                        Err(e) => Err(e),
                    }
                } else {
                    for m in &mut self.roster.bots {
                        for launch in &mut m.launches {
                            if launch.session_id == session {
                                launch.dismissed = true;
                            }
                        }
                    }
                    self.save(cx);
                    if action == "sessions.stop" {
                        view.update(cx, |v, cx| v.stop_if_busy(cx));
                    } else {
                        let delete = action == "sessions.delete";
                        let owner = self.owner.clone();
                        let handle = window.window_handle();
                        let app: &mut App = cx;
                        app.defer(move |cx| {
                            let _ = handle.update(cx, |_, window, cx| {
                                let _ = owner.update(cx, |owner, cx| {
                                    owner.bot_remove(session, delete, window, cx)
                                });
                            });
                        });
                    }
                    Ok(json!({"accepted":true}))
                }
            }
            "folders.list" => Ok(json!(
                self.owner
                    .upgrade()
                    .map(|o| o.read(cx).bot_groups(&project))
                    .unwrap_or_default()
                    .folders
            )),
            "folders.move" => {
                let session = match session_id(&self.store, &input, "sessionId") {
                    Ok(id) => id,
                    Err(e) => {
                        self.finish_call(call, Err(e), cx);
                        return;
                    }
                };
                let view = self.owner.upgrade().and_then(|owner| {
                    owner.update(cx, |owner, cx| owner.bot_ensure_session(session, cx))
                });
                let Some(view) = view else {
                    self.finish_call(
                        call,
                        Err("Session not found in assigned projects".into()),
                        cx,
                    );
                    return;
                };
                let cwd = view.read(cx).summary.cwd.clone();
                let assigned = bot
                    .reachable_projects()
                    .find(|p| {
                        native_code_core::files::path_key(p)
                            == native_code_core::files::path_key(&cwd)
                    })
                    .cloned()
                    .or_else(|| {
                        bot.project(&self.root, Some(&cwd)).ok().filter(|chosen| {
                            native_code_core::files::path_key(chosen)
                                == native_code_core::files::path_key(&cwd)
                        })
                    });
                let project = match (input.get("project").and_then(Value::as_str), assigned) {
                    (Some(requested), Some(assigned)) => {
                        match bot.project(&self.root, Some(requested)) {
                            Ok(chosen)
                                if native_code_core::files::path_key(&chosen)
                                    == native_code_core::files::path_key(&assigned) =>
                            {
                                assigned
                            }
                            Ok(_) => {
                                self.finish_call(
                                    call,
                                    Err("Session is outside the chosen project".into()),
                                    cx,
                                );
                                return;
                            }
                            Err(e) => {
                                self.finish_call(call, Err(e), cx);
                                return;
                            }
                        }
                    }
                    (None, Some(assigned)) => assigned,
                    _ => {
                        self.finish_call(
                            call,
                            Err("Session is outside the assigned projects".into()),
                            cx,
                        );
                        return;
                    }
                };
                let mut groups = self
                    .owner
                    .upgrade()
                    .map(|o| o.read(cx).bot_groups(&project))
                    .unwrap_or_default();
                if let Some(name) = input.get("newFolderName").and_then(Value::as_str) {
                    if let Some(folder) = groups.create_folder(&[session], bot::new_id()) {
                        groups.rename_folder(&folder, name);
                    }
                } else if let Some(folder) = input.get("folderId").and_then(Value::as_str) {
                    if groups.folder(folder).is_none() {
                        self.finish_call(call, Err("Folder not found".into()), cx);
                        return;
                    }
                    groups.add_to_folder(folder, session);
                } else {
                    groups.remove_sessions(&[session]);
                }
                self.call_work(
                    call,
                    target,
                    move |store| {
                        locked(&store)?.save_groups(&project, &groups)?;
                        Ok((json!({"moved":true}), Effect::Groups(project, groups)))
                    },
                    cx,
                );
                return;
            }
            "artifacts.list" => Ok(json!(
                bot.documents
                    .iter()
                    .filter(|d| input
                        .get("kind")
                        .and_then(Value::as_str)
                        .is_none_or(|k| k == d.kind))
                    .skip(input.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize)
                    .take(
                        input
                            .get("limit")
                            .and_then(Value::as_u64)
                            .unwrap_or(50)
                            .min(200) as usize
                    )
                    .collect::<Vec<_>>()
            )),
            "artifacts.read" => input
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| bot.documents.iter().find(|d| d.id == id))
                .map(|d| json!(d))
                .ok_or("Document not found".into()),
            "chat.note" => self.post_note(call.session, &bot, &input, cx),
            "chat.card" => {
                let mut card = match bot::cards::parse(&input) {
                    Ok(c) => c,
                    Err(e) => {
                        self.finish_call(call, Err(e), cx);
                        return;
                    }
                };
                card["id"] = json!(bot::new_id());
                if card["type"] == "session" {
                    let session = card["sessionId"].as_i64().unwrap();
                    let view = self
                        .owner
                        .upgrade()
                        .and_then(|o| {
                            o.update(cx, |owner, cx| owner.bot_ensure_session(session, cx))
                        })
                        .filter(|v| bot.works_on(&root, &v.read(cx).summary.cwd));
                    let Some(view) = view else {
                        self.finish_call(
                            call,
                            Err("Session is outside assigned projects".into()),
                            cx,
                        );
                        return;
                    };
                    card["title"] = json!(view.read(cx).summary.title);
                    card["state"] = json!(if view.read(cx).busy {
                        "Working"
                    } else {
                        "Saved"
                    });
                }
                if card["type"] == "pr" {
                    let cwd = machine::local_folder(&bot, &root);
                    self.call_work(
                        call,
                        target,
                        move |_| {
                            let metadata = bot::cards::pull_request(
                                &cwd,
                                card["repo"].as_str(),
                                card["number"].as_u64().unwrap(),
                            )?;
                            for key in
                                ["title", "state", "url", "isDraft", "additions", "deletions"]
                            {
                                card[key] = metadata[key].clone();
                            }
                            Ok((card.clone(), Effect::Card(card)))
                        },
                        cx,
                    );
                    return;
                }
                self.hold_card(call.session, &bot.id, card.clone());
                self.save(cx);
                Ok(card)
            }
            "artifacts.write" => {
                let kind = input
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("document");
                if kind == "html" {
                    Err("HTML artifacts are no longer supported. Write kind document, and show charts or visuals with visual_show in your reply.".into())
                } else if !["document", "markdown"].contains(&kind) {
                    Err("Use kind document".into())
                } else {
                    match text(&input, "title", 512)
                        .and_then(|title| Ok((title, text(&input, "body", 512 * 1024)?)))
                    {
                        Err(e) => Err(e),
                        Ok((title, body)) => {
                            let id = input
                                .get("id")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                                .unwrap_or_else(bot::new_id);
                            let now = now_ms();
                            let document = Document {
                                id: id.clone(),
                                kind: kind.into(),
                                title,
                                summary: input
                                    .get("summary")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .chars()
                                    .take(4000)
                                    .collect(),
                                body,
                                created_at: bot
                                    .documents
                                    .iter()
                                    .find(|d| d.id == id)
                                    .map(|d| d.created_at)
                                    .unwrap_or(now),
                                updated_at: now,
                            };
                            if let Some(m) = self.roster.get_mut(&bot.id) {
                                if let Some(old) = m.documents.iter_mut().find(|d| d.id == id) {
                                    *old = document.clone();
                                } else {
                                    m.documents.push(document.clone());
                                }
                            }
                            self.documents.remove(&id);
                            self.html_documents.remove(&id);
                            self.hold_card(call.session,&bot.id,json!({"id":bot::new_id(),"type":"document","documentId":id,"title":document.title,"summary":document.summary}));
                            self.save(cx);
                            Ok(json!(document))
                        }
                    }
                }
            }
            "inbox.list" | "inbox.resolve" => {
                if action == "inbox.resolve"
                    && self.effective_access(&bot, source.as_ref(), cx) == AccessMode::ReadOnly
                {
                    self.finish_call(
                        call,
                        Err("This Bot's access policy allows read-only app actions.".into()),
                        cx,
                    );
                    return;
                }
                // The store reads this entity, so it answers after this update.
                let owner = self.owner.clone();
                let caller = call.session;
                cx.spawn(async move |this, cx| {
                    let result = owner
                        .update(cx, |shell, cx| {
                            shell.needs_you_api(caller, &action, &input, cx)
                        })
                        .unwrap_or_else(|error| Err(error.to_string()));
                    let _ = this.update(cx, |this, cx| this.finish_call(call, result, cx));
                })
                .detach();
                return;
            }
            "bots.list" => {
                let include = flag(&input, "includeArchived", false);
                let bots: Vec<_> = self
                    .roster
                    .bots
                    .iter()
                    .filter(|m| include || !m.archived)
                    .map(|m| bot_view(m, &self.roster))
                    .collect();
                Ok(json!({
                    "count": bots.len(),
                    "bots": bots,
                    "categories": categories_view(&self.roster),
                }))
            }
            "bots.read" => {
                let id = input["id"].as_str().unwrap_or_default();
                self.roster
                    .get(id)
                    .map(|m| bot_view(m, &self.roster))
                    .ok_or_else(|| "Bot not found".into())
            }
            "bots.groups.list" => Ok(json!({
                "count": self.roster.groups.len(),
                "groups": super::rooms::groups_view(&self.roster),
            })),
            "bots.groups.read" => {
                let target = input
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.trim().is_empty())
                    .or_else(|| input.get("name").and_then(Value::as_str))
                    .unwrap_or_default()
                    .to_owned();
                self.roster
                    .group(&target)
                    .map(|group| super::rooms::group_view(&self.roster, group))
                    .ok_or_else(|| "Room not found".into())
            }
            "bots.groups.create" => {
                let result = super::rooms::create_group_from_input(&mut self.roster, &input)
                    .map(|group| super::rooms::group_view(&self.roster, &group));
                if result.is_ok() {
                    self.save(cx);
                    self.changed(cx);
                }
                self.finish_call(call, result, cx);
                return;
            }
            "bots.groups.update" => {
                let result = super::rooms::update_group_from_input(&mut self.roster, &input)
                    .map(|group| super::rooms::group_view(&self.roster, &group));
                if result.is_ok() {
                    if let Some(active) = self.active_room.clone()
                        && self.roster.group(&active).is_some()
                    {
                        self.sync_room_cards(&active, cx);
                    }
                    self.save(cx);
                    self.changed(cx);
                }
                self.finish_call(call, result, cx);
                return;
            }
            "bots.groups.delete" => {
                let target = input
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.trim().is_empty())
                    .or_else(|| input.get("name").and_then(Value::as_str))
                    .unwrap_or_default()
                    .to_owned();
                match self.roster.delete_group(&target) {
                    Ok(group) => {
                        super::rooms::purge_room_outbox(&mut self.roster, &group.id);
                        if let Some(session) = group.session_id {
                            self.roster.hidden_sessions.retain(|id| *id != session);
                            let store = self.store.clone();
                            cx.spawn(async move |this, cx| {
                                let deleted = cx
                                    .background_executor()
                                    .spawn(async move {
                                        let mut db = locked(&store)?;
                                        db.delete(session)
                                    })
                                    .await;
                                if let Err(error) = deleted {
                                    let message = format!("Could not delete room session: {error}");
                                    let _ = this.update(cx, |this, cx| {
                                        if !this.roster.hidden_sessions.contains(&session) {
                                            this.roster.hidden_sessions.push(session);
                                        }
                                        this.error = Some(message);
                                        cx.notify();
                                    });
                                }
                            })
                            .detach();
                        }
                        if self.active_room.as_deref() == Some(group.id.as_str()) {
                            self.active_room = None;
                            self.room_rows = None;
                            self.room_loading = None;
                            self.room_editor = None;
                            self.room_delete = None;
                        }
                        let view = json!({
                            "deleted": true,
                            "id": group.id,
                            "name": group.name,
                            "groups": super::rooms::groups_view(&self.roster),
                        });
                        self.save(cx);
                        self.changed(cx);
                        self.finish_call(call, Ok(view), cx);
                    }
                    Err(error) => self.finish_call(call, Err(error), cx),
                }
                return;
            }
            "bots.categories.list" => Ok(json!({"categories": categories_view(&self.roster)})),
            "bots.categories.create" => {
                let name = input["name"].as_str().unwrap_or_default().to_owned();
                match self.roster.create_category(&name) {
                    Ok(category) => {
                        let view = category_view(&self.roster, &category);
                        self.save(cx);
                        self.finish_call(call, Ok(view), cx);
                    }
                    Err(error) => self.finish_call(call, Err(error), cx),
                }
                return;
            }
            "bots.categories.rename" => {
                let target = input["id"]
                    .as_str()
                    .or_else(|| input["name"].as_str())
                    .unwrap_or_default()
                    .to_owned();
                let new_name = input["newName"].as_str().unwrap_or_default().to_owned();
                match self.roster.rename_category(&target, &new_name) {
                    Ok(category) => {
                        let view = category_view(&self.roster, &category);
                        self.save(cx);
                        self.finish_call(call, Ok(view), cx);
                    }
                    Err(error) => self.finish_call(call, Err(error), cx),
                }
                return;
            }
            "bots.categories.delete" => {
                let target = input["id"]
                    .as_str()
                    .or_else(|| input["name"].as_str())
                    .unwrap_or_default()
                    .to_owned();
                match self.roster.delete_category(&target) {
                    Ok((category, unassigned)) => {
                        let view = json!({
                            "deleted": true,
                            "id": category.id,
                            "name": category.name,
                            "unassigned": unassigned,
                            "categories": categories_view(&self.roster),
                        });
                        self.save(cx);
                        self.finish_call(call, Ok(view), cx);
                    }
                    Err(error) => self.finish_call(call, Err(error), cx),
                }
                return;
            }
            "bots.categories.reorder" => {
                let order: Vec<String> = input["order"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                match self.roster.reorder_categories(&order) {
                    Ok(()) => {
                        let view = json!({"categories": categories_view(&self.roster)});
                        self.save(cx);
                        self.finish_call(call, Ok(view), cx);
                    }
                    Err(error) => self.finish_call(call, Err(error), cx),
                }
                return;
            }
            "bots.create" => {
                // The id is derived from the caller and request ID, so a retry
                // after a lost receipt still returns the same Bot instead of
                // creating a duplicate.
                let id = files::content_hash(&format!(
                    "bot-create:{}:{}",
                    call.session, call.request_id
                ))[..32]
                    .to_owned();
                if let Some(existing) = self.roster.get(&id) {
                    let view = bot_view(existing, &self.roster);
                    self.finish_call(call, Ok(view), cx);
                    return;
                }
                let category = match input_category(&self.roster, &input) {
                    Ok(category) => category,
                    Err(error) => {
                        self.finish_call(call, Err(error), cx);
                        return;
                    }
                };
                let index = self.roster.bots.len();
                self.roster.create(Vec::new());
                let mut created = self.roster.bots[index].clone();
                created.id = id.clone();
                if let Err(error) = apply_bot_fields(&mut created, &input, &bot.projects, category)
                {
                    self.roster.bots.pop();
                    self.finish_call(call, Err(error), cx);
                    return;
                }
                self.roster.bots[index] = created;
                let view = bot_view(&self.roster.bots[index], &self.roster);
                self.save(cx);
                self.ensure_chat(&id, cx);
                self.finish_call(call, Ok(view), cx);
                return;
            }
            "bots.update" => {
                let target_id = input["id"].as_str().unwrap_or_default().to_owned();
                let Some(existing) = self.roster.get(&target_id).cloned() else {
                    self.finish_call(call, Err("Bot not found".into()), cx);
                    return;
                };
                let category = match input_category(&self.roster, &input) {
                    Ok(category) => category,
                    Err(error) => {
                        self.finish_call(call, Err(error), cx);
                        return;
                    }
                };
                let mut updated = existing;
                if let Err(error) = apply_bot_fields(&mut updated, &input, &bot.projects, category)
                {
                    self.finish_call(call, Err(error), cx);
                    return;
                }
                if let Some(slot) = self.roster.get_mut(&target_id) {
                    *slot = updated;
                }
                if target_id == bot.id {
                    self.configure_chat(&target_id, cx);
                }
                let view = self
                    .roster
                    .get(&target_id)
                    .map(|m| bot_view(m, &self.roster))
                    .unwrap_or(Value::Null);
                self.save(cx);
                self.finish_call(call, Ok(view), cx);
                return;
            }
            "bots.archive" | "bots.restore" => {
                let target_id = input["id"].as_str().unwrap_or_default().to_owned();
                let archived = action == "bots.archive";
                if archived && target_id == bot.id {
                    self.finish_call(
                        call,
                        Err(
                            "A Bot cannot archive itself; ask the user or manage it from the app."
                                .into(),
                        ),
                        cx,
                    );
                    return;
                }
                if self.roster.get(&target_id).is_none() {
                    self.finish_call(call, Err("Bot not found".into()), cx);
                    return;
                }
                self.archive_bot(&target_id, archived, cx);
                let view = self
                    .roster
                    .get(&target_id)
                    .map(|m| bot_view(m, &self.roster))
                    .unwrap_or(Value::Null);
                self.finish_call(call, Ok(view), cx);
                return;
            }
            "bots.send" => {
                let caller_id = bot.id.clone();
                let request = call.request_id.clone();
                let result = self.send_delegation(&caller_id, &caller_thread, &input, &request, cx);
                self.finish_call(call, result, cx);
                return;
            }
            "bots.threads.list"
            | "bots.threads.create"
            | "bots.threads.rename"
            | "bots.threads.archive"
            | "bots.threads.move"
            | "bots.threads.folders.list"
            | "bots.threads.folders.create"
            | "bots.threads.folders.rename"
            | "bots.threads.folders.delete" => {
                let result = self.thread_action(
                    &bot.id,
                    &caller_thread,
                    action.trim_start_matches("bots.threads."),
                    &input,
                    cx,
                );
                self.changed(cx);
                self.finish_call(call, result, cx);
                return;
            }
            "bots.export_template" => {
                let ids: Vec<String> = if let Some(ids) = input.get("ids").and_then(Value::as_array)
                {
                    ids.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                } else if let Some(id) = input.get("id").and_then(Value::as_str) {
                    vec![id.to_owned()]
                } else {
                    vec![bot.id.clone()]
                };
                let options = bot_template::ExportOptions {
                    name: input
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    description: input
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    seeds: Default::default(),
                };
                let result = (|| -> Result<Value, String> {
                    let template =
                        bot_template::export_template(&self.root, &self.roster, &ids, &options)?;
                    let mut value = json!({"template": template});
                    if flag(&input, "markdown", false) {
                        value["markdown"] =
                            json!(template.to_markdown().map_err(|error| error.to_string())?);
                    }
                    Ok(value)
                })();
                self.finish_call(call, result, cx);
                return;
            }
            "bots.import_template" => {
                let parsed = match input.get("template") {
                    Some(Value::String(text)) => {
                        bot_template::parse(text).map_err(|error| error.to_string())
                    }
                    Some(value) => {
                        bot_template::parse_value(value.clone()).map_err(|error| error.to_string())
                    }
                    None => Err("template is required".into()),
                };
                let template = match parsed {
                    Ok(template) => template,
                    Err(error) => {
                        self.finish_call(call, Err(error), cx);
                        return;
                    }
                };
                let options = bot_template::ImportOptions {
                    overwrite: flag(&input, "overwrite", false),
                    import_skills: flag(&input, "importSkills", true),
                };
                if flag(&input, "preview", true) {
                    let result =
                        bot_template::preview_import(&self.roster, &template, &options, &self.root)
                            .map(|preview| template_preview_json(&preview));
                    self.finish_call(call, result, cx);
                    return;
                }
                let root = self.root.clone();
                match bot_template::apply_import(&root, &mut self.roster, &template, &options) {
                    Ok(outcome) => {
                        self.save(cx);
                        self.refresh_skill_library();
                        if let Some(active) = self.active.clone() {
                            self.reload_files(&active, cx);
                            self.configure_chat(&active, cx);
                        }
                        self.changed(cx);
                        self.finish_call(call, Ok(import_outcome_json(&outcome)), cx);
                    }
                    Err(error) => self.finish_call(call, Err(error), cx),
                }
                return;
            }
            "mcp.list" | "mcp.add" | "mcp.update" | "mcp.remove" | "mcp.test" | "mcp.import" => {
                let data_dir = self.root.parent().unwrap_or(&self.root).to_path_buf();
                let path = native_code_core::mcp_registry::path_for_data(&data_dir);
                let cwd = self
                    .active
                    .as_ref()
                    .and_then(|id| self.roster.get(id))
                    .and_then(|bot| bot.projects.first().cloned())
                    .or_else(|| {
                        std::env::current_dir()
                            .ok()
                            .map(|dir| dir.to_string_lossy().into_owned())
                    })
                    .unwrap_or_else(|| self.root.to_string_lossy().into_owned());
                let result =
                    native_code_core::mcp_registry::app_action(&path, &cwd, &action, &input);
                self.finish_call(call, result, cx);
                return;
            }
            "skills.list" => {
                let root = self.skills_library_root();
                let result = library::list(&root).map(|items| {
                    json!({"skills": items.iter().map(skill_metadata_json).collect::<Vec<_>>()})
                });
                self.finish_call(call, result, cx);
                return;
            }
            "skills.preview" | "skills.install" => {
                let parsed =
                    serde_json::from_value::<library::SkillDefinition>(input["definition"].clone())
                        .map_err(|error| format!("Invalid skill definition: {error}"))
                        .and_then(library::normalize_definition);
                let def = match parsed {
                    Ok(def) => def,
                    Err(error) => {
                        self.finish_call(call, Err(error), cx);
                        return;
                    }
                };
                let root = self.skills_library_root();
                let result = if action == "skills.preview" {
                    library::list(&root).map(|installed| {
                        let (install_action, warnings) = match installed
                            .iter()
                            .find(|item| item.definition.name == def.name)
                        {
                            None => (library::InstallAction::Install, Vec::new()),
                            Some(existing) if existing.definition.version == def.version => (
                                library::InstallAction::Unchanged,
                                if existing.definition == def {
                                    Vec::new()
                                } else {
                                    vec![format!(
                                        "{} {} is already installed with different content; bump its version to update it",
                                        def.name, def.version
                                    )]
                                },
                            ),
                            Some(existing) => (
                                library::InstallAction::Update {
                                    from: existing.definition.version.clone(),
                                },
                                Vec::new(),
                            ),
                        };
                        let (kind, from) = install_action_json(&install_action);
                        json!({
                            "definition": def,
                            "action": kind,
                            "from": from,
                            "warnings": warnings,
                        })
                    })
                } else {
                    library::install(&root, std::slice::from_ref(&def), now_ms())
                        .map(|report| json!(report))
                };
                self.finish_call(call, result, cx);
                return;
            }
            "skills.remove" => {
                let name = input["name"].as_str().unwrap_or_default().to_owned();
                let root = self.skills_library_root();
                let result = library::uninstall(&root, &name)
                    .map(|()| json!({"removed": true, "name": name}));
                self.finish_call(call, result, cx);
                return;
            }
            "skills.assign" => {
                let bot_ref = input["bot"].as_str().unwrap_or_default().trim().to_owned();
                let skill = input["skill"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                let enabled = flag(&input, "enabled", true);
                let root = self.skills_library_root();
                let result = (|| -> Result<Value, String> {
                    let target_id = if let Some(found) = self.roster.get(&bot_ref) {
                        found.id.clone()
                    } else {
                        let lower = bot_ref.to_lowercase();
                        let found: Vec<_> = self
                            .roster
                            .bots
                            .iter()
                            .filter(|bot| bot.label().to_lowercase() == lower)
                            .collect();
                        match found.as_slice() {
                            [one] => one.id.clone(),
                            [] => return Err(format!("Bot not found: {bot_ref}")),
                            _ => {
                                return Err(format!(
                                    "More than one Bot is named {bot_ref}; use its id"
                                ));
                            }
                        }
                    };
                    if library::get(&root, &skill)?.is_none() {
                        return Err(format!("Skill not installed: {skill}"));
                    }
                    let Some(target_bot) = self.roster.get_mut(&target_id) else {
                        return Err("Bot not found".into());
                    };
                    target_bot.disabled_skills.retain(|name| name != &skill);
                    if !enabled {
                        target_bot.disabled_skills.push(skill.clone());
                    }
                    target_bot.normalize();
                    Ok(json!({"bot": target_id, "skill": skill, "enabled": enabled}))
                })();
                match result {
                    Ok(value) => {
                        if let Some(id) = value["bot"].as_str() {
                            self.configure_chat(id, cx);
                        }
                        self.save(cx);
                        self.changed(cx);
                        self.finish_call(call, Ok(value), cx);
                    }
                    Err(error) => self.finish_call(call, Err(error), cx),
                }
                return;
            }
            "cards.list" => {
                let Some(session) = bot.thread_session(&caller_thread) else {
                    self.finish_call(call, Ok(json!({"cards": []})), cx);
                    return;
                };
                let limit = bounded(&input, "limit", 30, 1, 100);
                let root = root.clone();
                let owner = target.clone();
                self.call_work(
                    call,
                    target,
                    move |store| {
                        let db = locked(&store)?;
                        let rows = db.load(session)?.rows;
                        let started: HashSet<String> = habits::load(&root, &owner)
                            .unwrap_or_default()
                            .into_iter()
                            .map(|h| h.id)
                            .collect();
                        let cards = bot::cards::list_from_rows(&rows, &started, limit);
                        Ok((json!({"cards": cards}), Effect::None))
                    },
                    cx,
                );
                return;
            }
            "cards.dismiss" => {
                let Some(session) = bot.thread_session(&caller_thread) else {
                    self.finish_call(call, Err("This Bot has no conversation yet".into()), cx);
                    return;
                };
                let card_id = input["id"].as_str().unwrap_or_default().to_owned();
                self.call_work(
                    call,
                    target,
                    move |store| {
                        let mut db = locked(&store)?;
                        let rows = db.load(session)?.rows;
                        match bot::cards::dismiss_row(&rows, &card_id)? {
                            bot::cards::CardDismiss::AlreadyDismissed => {
                                Ok((json!({"id": card_id, "dismissed": true}), Effect::None))
                            }
                            bot::cards::CardDismiss::Dismissed { index, value } => {
                                let mut row = rows[index].clone();
                                row.text = value.to_string();
                                db.write_rows(session, index, std::slice::from_ref(&row))?;
                                Ok((
                                    json!({"id": card_id, "dismissed": true}),
                                    Effect::CardDismissed {
                                        index,
                                        id: card_id,
                                        value,
                                    },
                                ))
                            }
                        }
                    },
                    cx,
                );
                return;
            }
            "diary.read" => {
                let limit = bounded(&input, "limit", 20, 1, 50);
                let root = root.clone();
                let owner = target.clone();
                self.call_work(
                    call,
                    target,
                    move |_| {
                        let entries = diary::recent(&root, &owner, limit)?;
                        Ok((json!({"entries": entries}), Effect::None))
                    },
                    cx,
                );
                return;
            }
            "diary.add" => {
                let body = input["text"].as_str().unwrap_or_default().to_owned();
                let root = root.clone();
                let owner = target.clone();
                self.call_work(
                    call,
                    target,
                    move |_| {
                        let entry = diary::append(&root, &owner, &body)?;
                        Ok((json!({"entry": entry}), Effect::None))
                    },
                    cx,
                );
                return;
            }
            "soul.read"
            | "soul.update"
            | "memory.read"
            | "memory.search"
            | "memory.add"
            | "memory.replace"
            | "memory.remove"
            | "memory.pin"
            | "memory.fit"
            | "memory.history"
            | "memory.show_revision"
            | "memory.diff"
            | "memory.revert"
            | "habits.list"
            | "habits.add"
            | "habits.update"
            | "habits.run"
            | "habits.remove"
            | "notes.list"
            | "notes.read"
            | "notes.write"
            | "todos.list"
            | "todos.read"
            | "todos.create"
            | "todos.update"
            | "todos.complete"
            | "todos.delete"
            | "worktrees.list"
            | "worktrees.create" => {
                let caller = call.session;
                let request = call.request_id.clone();
                let projects = bot.projects.clone();
                let home = bot.home(&self.root);
                let todos_mutation = action.starts_with("todos.")
                    && !matches!(action.as_str(), "todos.list" | "todos.read");
                self.call_work(call,target.clone(),move|store|{
                    let in_workspace = home.is_some_and(|home| {
                        native_code_core::files::path_key(&project)
                            == native_code_core::files::path_key(&home)
                    });
                    if action.starts_with("worktrees.")
                        && in_workspace
                        && !project.starts_with(REMOTE_PATH_PREFIX)
                    {
                        std::fs::create_dir_all(&project)
                            .map_err(|e| format!("Cannot create Bot workspace: {e}"))?;
                    }
                    let value=match action.as_str(){
                        "soul.read"=>json!(files::read(&root,&target,None,"SOUL.md")?),
                        "soul.update"=>{let body=input.get("text").and_then(Value::as_str).filter(|t|t.len()<=128*1024).ok_or("Provide text")?;let expected=text(&input,"expectedHash",128)?;json!({"hash":files::save(&root,&target,None,"SOUL.md",body,Some(&expected))?})},
                        "memory.read"=>json!(memory::read(&root,&target,input.get("topic").and_then(Value::as_str))?),
                        "memory.search"=>{let limit=bounded(&input,"limit",20,1,50);json!(memory::search_with_limit(&root,&target,&text(&input,"query",4000)?,input.get("since").and_then(Value::as_str),limit)?)},
                        "memory.add"=>{let patch=meta_patch(&input)?;let outcome=memory::add_fact(&root,&target,input.get("topic").and_then(Value::as_str),&text(&input,"fact",4000)?,input.get("until").and_then(Value::as_str),patch,memory::Origin::Agent)?;json!(outcome)},
                        "memory.replace"=>{let patch=meta_patch(&input)?;let find=input.get("find").and_then(Value::as_str).unwrap_or_default();let outcome=memory::replace_fact(&root,&target,input.get("topic").and_then(Value::as_str),find,&text(&input,"fact",4000)?,input.get("until").and_then(Value::as_str),patch,memory::Origin::Agent)?;json!(outcome)},
                        "memory.remove"=>{let find=input.get("find").and_then(Value::as_str).unwrap_or_default();let hash=memory::remove_fact(&root,&target,input.get("topic").and_then(Value::as_str),find,memory::Origin::Agent)?;json!({"hash":hash,"removed":true})},
                        "memory.pin"=>{let find=input.get("find").and_then(Value::as_str).unwrap_or_default();let pinned=flag(&input,"pin",true);let (hash,pinned)=memory::set_pinned(&root,&target,input.get("topic").and_then(Value::as_str),find,pinned,memory::Origin::Agent)?;json!({"hash":hash,"pinned":pinned})},
                        "memory.fit"=>{let outcome=memory::fit_file(&root,&target,input.get("topic").and_then(Value::as_str),memory::Origin::Agent)?;json!(outcome)},
                        "memory.history"=>{let limit=bounded(&input,"limit",30,1,200);json!(memory::history(&root,&target,input.get("topic").and_then(Value::as_str),limit)?)},
                        "memory.show_revision"=>json!(memory::show_revision(&root,&target,&text(&input,"id",128)?)?),
                        "memory.diff"=>json!(memory::diff_revision(&root,&target,&text(&input,"id",128)?)?),
                        "memory.revert"=>{let id=text(&input,"id",128)?;json!(memory::revert_revision(&root,&target,&id,memory::Origin::Agent)?)},
                        "habits.list"=>json!(habits::load(&root,&target)?),
                        "habits.add"=>{let schedule:habits::Schedule=serde_json::from_value(input.get("schedule").cloned().ok_or("Provide schedule")?).map_err(|e|e.to_string())?;let h=Habit::new(text(&input,"name",480)?,text(&input,"instructions",32000)?,schedule,now_ms())?;habits::update(&root,&target,|all|{all.push(h.clone());Ok(())})?;json!(h)},
                        "habits.update"|"habits.run"|"habits.remove"=>{let id=text(&input,"id",128)?;habits::update(&root,&target,|all|{let index=all.iter().position(|h|h.id==id).ok_or("Habit not found")?;if action=="habits.remove"{all.remove(index);return Ok(json!({"removed":true}));}let h=&mut all[index];if action=="habits.run"{if h.running_since.is_some(){return Ok(json!({"id":h.id,"running":true,"alreadyRunning":true}));}h.run_requested=true;}else{if let Some(name)=input.get("name").and_then(Value::as_str){if name.trim().is_empty()||name.chars().count()>120{return Err("Invalid habit name".into());}h.name=name.trim().into();}
if let Some(instructions)=input.get("instructions").and_then(Value::as_str){if instructions.trim().is_empty()||instructions.len()>32000{return Err("Invalid habit instructions".into());}h.instructions=instructions.into();}
if let Some(schedule)=input.get("schedule"){h.schedule=serde_json::from_value(schedule.clone()).map_err(|e|e.to_string())?;h.schedule.validate()?;h.next_run_at=h.schedule.next(now_ms())?;}
if let Some(enabled)=input.get("enabled").and_then(Value::as_bool){h.enabled=enabled;if enabled{h.next_run_at=h.schedule.next(now_ms())?;}}}Ok(json!(h))})?},
                        "notes.list"|"notes.read"|"notes.write"=>app::notes_action(&*locked(&store)?,caller,&request,&action,&input,&projects)?,
                        "todos.list"|"todos.read"|"todos.create"|"todos.update"|"todos.complete"|"todos.delete"=>app::todos_action(&*locked(&store)?,caller,&request,&action,&input,&projects)?,
                        "worktrees.list"=>match native_code_core::git::snapshot(Path::new(&project)){Ok(snapshot)=>json!(snapshot.worktrees.iter().map(|w|json!({"path":w.path,"branch":w.branch,"head":w.head,"main":w.main})).collect::<Vec<_>>()),Err(_) if in_workspace=>json!([]),Err(e)=>return Err(e)},
                        "worktrees.create"=>{let branch=text(&input,"branch",240)?;let tree=native_code_core::git::create_project_worktree(Path::new(&project),&branch,input.get("base").and_then(Value::as_str),flag(&input,"existing",false))?;json!({"path":tree.path,"branch":tree.branch})},
                        _=>unreachable!(),
                    };Ok((value,if todos_mutation {Effect::Todos}else{Effect::None}))
                },cx);
                return;
            }
            "telegram.status"
            | "telegram.connect"
            | "telegram.disconnect"
            | "telegram.chats"
            | "telegram.unlink_chat"
            | "telegram.regenerate_code" => {
                let Some(telegram_service) = native_code_core::telegram::global() else {
                    self.finish_call(
                        call,
                        Err("Telegram is unavailable in this window.".into()),
                        cx,
                    );
                    return;
                };
                let action_name = action.clone();
                let input = input.clone();
                let scope = native_code_core::telegram::tools::ToolScope::for_bot(&bot.id);
                let mutate = !matches!(action_name.as_str(), "telegram.status" | "telegram.chats");
                self.call_work(
                    call,
                    target,
                    move |_store| {
                        let value = native_code_core::telegram::tools::action(
                            &telegram_service,
                            &action_name,
                            &input,
                            &scope,
                            now_ms().min(i64::MAX as u64) as i64,
                        )?;
                        Ok((
                            value,
                            if mutate {
                                Effect::Telegram
                            } else {
                                Effect::None
                            },
                        ))
                    },
                    cx,
                );
                return;
            }
            "webhooks.list"
            | "webhooks.read"
            | "webhooks.create"
            | "webhooks.update"
            | "webhooks.delete"
            | "webhooks.rotate_secret"
            | "webhooks.test"
            | "webhooks.deliveries" => {
                let Some(webhook_service) = native_code_core::webhooks::global() else {
                    self.finish_call(
                        call,
                        Err("Incoming webhooks are unavailable in this window.".into()),
                        cx,
                    );
                    return;
                };
                let action_name = action.clone();
                let input = input.clone();
                let scope_bot_id = bot.id.clone();
                let workspace = native_code_core::bot::workspace(&root, &bot.id)
                    .to_string_lossy()
                    .into_owned();
                let mut projects = bot.projects.clone();
                projects.push(workspace);
                let mutate = !matches!(
                    action_name.as_str(),
                    "webhooks.list" | "webhooks.read" | "webhooks.deliveries"
                );
                self.call_work(
                    call,
                    target,
                    move |store| {
                        let path = locked(&store)?.database_path().to_path_buf();
                        let mut automations = native_code_core::automations::Service::open(&path)?;
                        let events = native_code_core::webhooks::tools::event_names_for_projects(
                            &mut automations,
                            &projects,
                        )?;
                        let scope = native_code_core::webhooks::tools::ToolScope::for_bot(
                            &scope_bot_id,
                            events,
                            projects,
                        );
                        let value = native_code_core::webhooks::tools::action(
                            &webhook_service,
                            &action_name,
                            &input,
                            &scope,
                            now_ms().min(i64::MAX as u64) as i64,
                        )?;
                        Ok((
                            value,
                            if mutate {
                                Effect::Webhooks
                            } else {
                                Effect::None
                            },
                        ))
                    },
                    cx,
                );
                return;
            }
            _ => Err("Unknown action. Run app help to see supported actions".into()),
        };
        self.finish_call(call, result, cx);
    }
    /// Keeps one live card per automation in a Bot's chat (or in the report
    /// list of the hidden run that produced it).
    pub(super) fn upsert_automation_card(
        &mut self,
        source: Option<i64>,
        key: &str,
        card: Value,
        cx: &mut Context<Self>,
    ) {
        let Some(card_id) = card["id"].as_str().map(str::to_owned) else {
            return;
        };
        if let Some(run) = source.and_then(|session| self.running.get_mut(&session)) {
            if let Some(existing) = run
                .cards
                .iter_mut()
                .find(|existing| existing["id"].as_str() == Some(card_id.as_str()))
            {
                *existing = card;
            } else {
                run.cards.push(card);
            }
            return;
        }
        if let Some(chat) = self.chats.get(key).cloned() {
            // A finished run posts the card again, so every copy is updated:
            // an older one would keep offering controls that no longer apply.
            let existing: Vec<usize> = chat
                .read(cx)
                .bot_rows(cx)
                .iter()
                .enumerate()
                .filter(|(_, row)| row.role == "bot-card")
                .filter(|(_, row)| {
                    serde_json::from_str::<Value>(&row.text)
                        .is_ok_and(|value| value["id"].as_str() == Some(card_id.as_str()))
                })
                .map(|(index, _)| index)
                .collect();
            let mut patched = false;
            for index in existing {
                patched |= chat
                    .update(cx, |view, cx| {
                        view.bot_patch_card(index, &card_id, card.clone(), cx)
                    })
                    .is_ok();
            }
            if patched {
                self.save(cx);
                return;
            }
        }
        let report = format!("bot-card:{card}");
        let (bot, thread) = split_key(key);
        if let Some(bot) = self.roster.get_mut(bot) {
            let thread = bot.route_thread(Some(thread)).to_owned();
            let reports = bot.thread_reports_mut(&thread);
            let previous = reports.iter_mut().find(|report| {
                report
                    .strip_prefix("bot-card:")
                    .and_then(|text| serde_json::from_str::<Value>(text).ok())
                    .is_some_and(|value| value["id"].as_str() == Some(card_id.as_str()))
            });
            if let Some(previous) = previous {
                *previous = report;
            } else {
                reports.push(report);
            }
        }
        self.save(cx);
        self.dispatch(key, cx);
    }

    fn open_automation_card(&mut self, id: String, cx: &mut Context<Self>) {
        defer_shell(&self.owner, cx, move |shell, cx| {
            shell.open_automation_view(id, cx);
        });
    }

    /// Runs a real control from a live automation card in a Bot's chat.
    pub(super) fn automation_card_action(
        &mut self,
        key: &str,
        value: &Value,
        cx: &mut Context<Self>,
    ) {
        let action = value["action"].as_str().unwrap_or_default().to_string();
        let automation_id = value["automationId"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if automation_id.trim().is_empty() {
            return;
        }
        if action == "edit" {
            self.open_automation_card(automation_id, cx);
            return;
        }
        let Some(bot) = self.roster.get(split_key(key).0).cloned() else {
            return;
        };
        if bot.archived {
            return;
        }
        let source = self.chats.get(key).cloned();
        let source_session = source.as_ref().map(|view| view.read(cx).summary.id);
        let default_harness = source
            .as_ref()
            .map(|view| view.read(cx).summary.provider.clone())
            .unwrap_or_else(|| "codex".into());
        let access = self.effective_access(&bot, source.as_ref(), cx);
        let root = self.root.clone();
        let store = self.store.clone();
        let target = key.to_string();
        let work = cx.background_executor().spawn(async move {
            let path = {
                let db = locked(&store)?;
                db.database_path().to_path_buf()
            };
            let mut service = native_code_core::automations::Service::open(&path)?;
            let context = native_code_core::bot::automations::BotContext {
                bot: &bot,
                root: &root,
                access,
                default_harness: &default_harness,
                default_model: None,
                new_id: "",
                now: now_ms() as i64,
            };
            let result = native_code_core::bot::automations::card_action(
                &mut service,
                &context,
                &action,
                &automation_id,
            )?;
            if matches!(action.as_str(), "toggle" | "pause" | "resume" | "delete")
                && let Some(connectors) = native_code_core::connectors::global()
            {
                let _ = native_code_core::app_events::sync_service(
                    &mut service,
                    &*connectors,
                    now_ms() as i64,
                    false,
                );
            }
            Ok::<_, String>(result)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(result) => {
                        if let Some(card) = result.card {
                            this.upsert_automation_card(source_session, &target, card, cx);
                        }
                        if let Some(due) = result.launch
                            && this.owner.upgrade().is_some()
                        {
                            defer_shell(&this.owner, cx, move |owner, cx| {
                                owner.launch_automation_from_bot(due, cx);
                            });
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
                this.changed(cx);
            });
        })
        .detach();
    }
    pub(super) fn group_launch(&mut self, id: &str, session: i64, cx: &mut Context<Self>) {
        let Some(bot) = self
            .roster
            .get(id)
            .filter(|m| m.show_started_sessions_in_sidebar && m.use_sidebar_folders)
            .cloned()
        else {
            return;
        };
        let Some(launch) = bot.launches.iter().find(|l| l.session_id == session) else {
            return;
        };
        let project = launch.cwd.clone();
        let mut groups = self
            .owner
            .upgrade()
            .map(|o| o.read(cx).bot_groups(&project))
            .unwrap_or_default();
        let folder = groups
            .folders
            .iter()
            .find(|f| f.name == bot.label())
            .map(|f| f.id.clone())
            .or_else(|| groups.create_folder(&[session], bot::new_id()));
        if let Some(folder) = folder {
            groups.rename_folder(&folder, &bot.label());
            // A bot's folder takes its color only while a color palette is
            // active; the strictly monochrome default keeps the sidebar
            // chrome neutral (the avatar keeps the bot's color).
            let color = if crate::theme::accent_is_neutral() {
                None
            } else {
                bot::COLORS_BOT
                    .iter()
                    .position(|c| *c == bot.color)
                    .map(|n| if n == 8 { 6 } else { n + 1 })
            };
            groups.set_color(&folder, color);
            groups.add_to_folder(&folder, session);
        }
        let applied = groups.clone();
        let deferred_project = project.clone();
        defer_shell(&self.owner, cx, move |o, cx| {
            o.bot_apply_groups(deferred_project, applied, cx);
        });
        let store = self.store.clone();
        cx.background_executor()
            .spawn(async move {
                let _ = locked(&store).and_then(|db| db.save_groups(&project, &groups));
            })
            .detach();
    }
    pub(super) fn check_completions(&mut self, cx: &mut Context<Self>) {
        let views = self
            .owner
            .upgrade()
            .map(|o| o.read(cx).bot_session_views(cx))
            .unwrap_or_default();
        let workspace_root = self.root.clone();
        let mut ready = Vec::new();
        for bot in &self.roster.bots {
            if bot.archived {
                continue;
            }
            let groups: HashSet<_> = bot
                .launches
                .iter()
                .filter(|l| l.notify_on_complete && !l.completed && !l.dismissed)
                .map(|l| l.origin_turn)
                .collect();
            for group in groups {
                let source = (group >> 32) as i64;
                if self
                    .chats
                    .values()
                    .chain(self.running.values().map(|r| &r.view))
                    .any(|v| v.read(cx).summary.id == source && v.read(cx).busy)
                {
                    continue;
                }
                let children: Vec<_> = bot
                    .launches
                    .iter()
                    .filter(|l| {
                        l.origin_turn == group
                            && l.notify_on_complete
                            && !l.completed
                            && !l.dismissed
                    })
                    .collect();
                if !children.is_empty()
                    && children.iter().all(|l| {
                        views
                            .iter()
                            .find(|v| v.id == l.session_id)
                            .is_none_or(|v| !v.busy && v.has_messages)
                    })
                    && !self.completion_work.contains(&(bot.id.clone(), group))
                {
                    // The update goes back to the thread that started them.
                    let thread =
                        bot.route_thread(children.first().and_then(|l| l.thread.as_deref()));
                    ready.push((
                        bot.id.clone(),
                        chat_key(&bot.id, thread),
                        group,
                        children
                            .iter()
                            .map(|l| {
                                let project = bot.session_project(&workspace_root, &l.cwd);
                                // Any turn started or settled since bumps updated_at.
                                let generation = views
                                    .iter()
                                    .find(|v| v.id == l.session_id)
                                    .map(|v| v.updated_at);
                                (
                                    l.session_id,
                                    l.title.clone(),
                                    native_code_core::response::read_call(
                                        l.session_id,
                                        project.as_deref(),
                                    ),
                                    generation,
                                )
                            })
                            .collect::<Vec<_>>(),
                    ));
                }
            }
        }
        for (id, key, group, children) in ready {
            self.completion_work.insert((id.clone(), group));
            let generations: Vec<(i64, Option<u64>)> =
                children.iter().map(|c| (c.0, c.3)).collect();
            let store = self.store.clone();
            let work = cx.background_executor().spawn(async move {
                children
                    .into_iter()
                    .map(|(id, title, read, _)| {
                        let report = locked(&store)
                            .and_then(|db| {
                                let rows = db.load(id)?.rows;
                                let turns = db.agent_settings(id)?.unwrap_or_default().turns;
                                Ok(native_code_core::response::completion_report(
                                    &rows,
                                    native_code_core::response::turn_end(&rows, &turns),
                                    read.as_ref(),
                                    12000,
                                ))
                            })
                            .unwrap_or_else(|_: String| "Session was removed".into());
                        format!("Session {id}: {title}\n{report}")
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n")
            });
            cx.spawn(async move |this,cx| {
                let report=work.await;
                let _=this.update(cx,|this,cx|{
                    this.completion_work.remove(&(id.clone(),group));
                    // The report describes the turns seen at the readiness check. If one
                    // is running, or a newer turn ran meanwhile, drop it: the next
                    // check rebuilds it from that turn once it settles.
                    let views=this.owner.upgrade().map(|o|o.read(cx).bot_session_views(cx)).unwrap_or_default();
                    if generations.iter().any(|(s,seen)|views.iter().find(|v|v.id==*s).is_some_and(|v|v.busy||Some(v.updated_at)!=*seen)){return;}
                    if let Some(bot)=this.roster.get_mut(&id){for launch in &mut bot.launches{if launch.origin_turn==group{launch.completed=true;}}}
                    let message=format!("[Delegated work completed]\nAll sessions in this group have stopped. Inspect their results and give an integrated update.\n\n{report}");
                    let source=(group>>32) as i64;
                    if let Some(run)=this.running.get_mut(&source){run.mailbox.push(message);this.save(cx);this.habit_changed(source,cx);}else{this.enqueue(&key,message,Vec::new(),true,cx);this.ensure_chat(&key,cx);}
                });
            }).detach();
        }
    }
}
