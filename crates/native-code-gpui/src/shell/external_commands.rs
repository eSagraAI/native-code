//! User-level external app actions, reached through the MCP grant server
//! (`native-code mcp serve`). Calls arrive as session 0, which no real thread
//! ever has, so the shared receipt maps never collide with an Operator thread's
//! bookkeeping. Bot actions are forwarded to `Bots`, which keeps its own
//! receipts; everything here reuses the Operator dispatch's helpers and store
//! methods rather than duplicating business logic.
use super::app_commands::{session_id, worktree_json};
use super::*;
use native_code_core::{
    agent::Settings, app_access as app, bot::bridge::Call, external_bridge as external,
    provider::Kind, store::Session,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc,
    time::Duration,
};

#[cfg(test)]
mod tests;

/// Read-only external actions skip the receipt machinery; everything else is
/// deduplicated by request ID like the Operator actions are.
fn external_mutating(action: &str) -> bool {
    !matches!(
        action,
        "ping"
            | "projects.list"
            | "sessions.list"
            | "sessions.read"
            | "sessions.notes.list"
            | "worktrees.list"
            | "automations.read"
            | "inbox.list"
    )
}

fn automation_run_view(run: &native_code_core::automations::AutomationRun) -> Value {
    json!({
        "id": run.id,
        "automationId": run.automation_id,
        "trigger": run.trigger,
        "status": run.status,
        "createdAt": run.created_at,
        "startedAt": run.started_at,
        "completedAt": run.completed_at,
        "sessionId": run.session_id,
        "error": run.error,
    })
}

enum ExternalEffect {
    None,
    Start(Box<(Session, Settings, bool)>),
    Archive(i64),
    Automation(Box<native_code_core::automations::DueAutomationRun>),
}

impl Shell {
    /// Starts the loopback grant server and writes its grant file next to the
    /// database. Skipped in tests, for in-memory stores, and when the user opted
    /// out with NATIVE_CODE_DISABLE_EXTERNAL_ACCESS.
    pub(super) fn init_external_bridge(&mut self, cx: &mut Context<Self>) {
        if cx.is_test() || std::env::var_os("NATIVE_CODE_DISABLE_EXTERNAL_ACCESS").is_some() {
            return;
        }
        let grant = locked(&self.store)
            .ok()
            .and_then(|db| db.data_dir().map(|dir| dir.join(external::GRANT_FILE)));
        let Some(grant) = grant else { return };
        match external::Server::start(&grant) {
            Ok((server, calls)) => {
                self.external_bridge = Some(server);
                cx.spawn(async move |this, cx| {
                    while let Ok(call) = calls.recv().await {
                        if this
                            .update_in(cx, |this, window, cx| {
                                this.handle_external_call(call, window, cx)
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(error) => {
                log::error!("External app access unavailable: {error}");
                eprintln!("External app access unavailable: {error}");
            }
        }
    }

    /// The projects an external client may address: opened projects plus every
    /// project with a known session or saved groups.
    pub(crate) fn known_projects(&self) -> Vec<String> {
        let mut projects = self.workspace.projects.clone();
        let mut seen: HashSet<String> = projects
            .iter()
            .map(|p| native_code_core::files::path_key(p))
            .collect();
        for cwd in self
            .session_summaries
            .values()
            .map(|s| s.cwd.clone())
            .chain(self.groups.keys().cloned())
        {
            if seen.insert(native_code_core::files::path_key(&cwd)) {
                projects.push(cwd);
            }
        }
        projects
    }

    /// Feeds session changes to the external event waiters (events.wait).
    pub(super) fn external_session_changed(&self, id: i64, cx: &App) {
        let Some(server) = &self.external_bridge else {
            return;
        };
        let metadata = self.session_metadata(id, cx);
        server.session_changed(id, metadata.busy, &metadata.summary.title);
    }

    fn finish_external_call(
        &mut self,
        call: Call,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if !external_mutating(&call.action) {
            self.app_pending
                .remove(&(call.session, call.request_id.clone()));
            let _ = call.reply.send(result);
            return;
        }
        let fingerprint = app::fingerprint(&call.action, &call.input);
        if self.app_results.len() >= 256
            && let Some(key) = self.app_results.keys().next().cloned()
        {
            self.app_results.remove(&key);
        }
        self.app_results.insert(
            (call.session, call.request_id.clone()),
            (fingerprint.clone(), result.clone()),
        );
        let store = self.store.clone();
        let key = app::receipt_key(call.session, &call.request_id);
        let receipt = json!([fingerprint, result]).to_string();
        // A successful reply is sent only after its receipt reaches durable storage.
        let saved = cx
            .background_executor()
            .spawn(async move { locked(&store)?.save_setting(&key, &receipt) });
        cx.spawn(async move |this, cx| {
            let saved = saved.await;
            let _ = this.update(cx, |this, _| {
                this.app_pending
                    .remove(&(call.session, call.request_id.clone()));
            });
            let _ = call.reply.send(saved.and(result));
        })
        .detach();
    }

    fn external_background<F>(&mut self, call: Call, work: F, cx: &mut Context<Self>)
    where
        F: FnOnce(Database) -> Result<(Value, ExternalEffect), String> + Send + 'static,
    {
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move { work(store) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let result = result.map(|(value, effect)| {
                    match effect {
                        ExternalEffect::None => (),
                        ExternalEffect::Start(start) => {
                            let (summary, settings, draft) = *start;
                            let id = summary.id;
                            this.draft_sessions.insert(id);
                            this.sidebar_hidden_sessions.remove(&id);
                            this.session_worktrees
                                .insert(id, settings.worktree_cwd.clone());
                            this.add(summary, cx);
                            if let Some(view) = this.sessions.get(&id) {
                                view.update(cx, |v, cx| v.install_app_launch(settings, !draft, cx));
                            }
                        }
                        ExternalEffect::Archive(id) => {
                            if let Some(summary) = this.session_summaries.get_mut(&id) {
                                summary.archived = true;
                            }
                            if let Some(view) = this.sessions.get(&id) {
                                view.update(cx, |v, _| v.summary.archived = true);
                            }
                            this.refresh_session_mark(id, cx);
                            if this.workspace.tab_of(id).is_some() {
                                this.close_pane(id, window, cx);
                            }
                        }
                        ExternalEffect::Automation(due) => {
                            this.launch_automation(*due, false, cx);
                        }
                    }
                    this.invalidate_chrome(cx);
                    cx.notify();
                    value
                });
                this.finish_external_call(call, result, cx);
            });
        })
        .detach();
    }

    fn handle_external_call(&mut self, call: Call, window: &mut Window, cx: &mut Context<Self>) {
        debug_assert_eq!(call.session, external::EXTERNAL_SESSION);
        if let Err(error) = external::validate(&call.action, &call.input) {
            let _ = call.reply.send(Err(error));
            return;
        }
        if call.action.starts_with("bots.") {
            // Bot actions keep their own receipt bookkeeping inside Bots.
            let Some(bots) = self.bots.clone() else {
                let _ = call
                    .reply
                    .send(Err("Bots are unavailable in this window".into()));
                return;
            };
            bots.update(cx, |bots, cx| bots.external_call(call, cx));
            return;
        }
        if call.action == "events.wait" {
            // Long-polling never enters the pending/receipt maps.
            self.dispatch_external_call(call, window, cx);
            return;
        }
        if call.request_id.is_empty()
            || call.request_id.len() > 128
            || !call
                .request_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            let _ = call.reply.send(Err(
                "request ID must use letters, digits, underscores or hyphens".into(),
            ));
            return;
        }
        let key = (call.session, call.request_id.clone());
        let fingerprint = app::fingerprint(&call.action, &call.input);
        if let Some((hash, result)) = self.app_results.get(&key) {
            let _ = call.reply.send(if *hash == fingerprint {
                result.clone()
            } else {
                Err("Request ID was already used with different input".into())
            });
            return;
        }
        if !self.app_pending.insert(key) {
            let _ = call.reply.send(Err(
                "Request is still running; retry with the same request ID.".into(),
            ));
            return;
        }
        if !external_mutating(&call.action) {
            self.dispatch_external_call(call, window, cx);
            return;
        }
        let receipt_key = app::receipt_key(call.session, &call.request_id);
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            locked(&store)?
                .setting(&receipt_key)?
                .map(|raw| {
                    serde_json::from_str::<(String, Result<Value, String>)>(&raw)
                        .map_err(|e| e.to_string())
                })
                .transpose()
        });
        cx.spawn(async move |this, cx| {
            let saved = work.await;
            let _ = this.update_in(cx, |this, window, cx| match saved {
                Ok(Some((hash, result))) => {
                    this.app_pending
                        .remove(&(call.session, call.request_id.clone()));
                    let _ = call.reply.send(if hash == fingerprint {
                        result
                    } else {
                        Err("Request ID was already used with different input".into())
                    });
                }
                Ok(None) => this.dispatch_external_call(call, window, cx),
                Err(error) => this.finish_external_call(call, Err(error), cx),
            });
        })
        .detach();
    }

    /// Resolves a session ID and makes sure the shell has loaded it, so live
    /// state (busy, drafts) is available. Bot chat sessions are rejected: their
    /// tools are the bots_* ones.
    fn external_target(&mut self, input: &Value, cx: &mut Context<Self>) -> Result<i64, String> {
        let id = session_id(input, "sessionId", &self.store)?;
        if self
            .bots
            .as_ref()
            .is_some_and(|m| m.read(cx).roster.of_session(id).is_some())
        {
            return Err(
                "This is a Bot's chat; use the bots_send, bots_chat and bots_archive tools for it"
                    .into(),
            );
        }
        if !self.session_summaries.contains_key(&id) {
            let summary = locked(&self.store)
                .ok()
                .and_then(|db| db.sessions().ok())
                .and_then(|all| all.into_iter().find(|s| s.id == id));
            let Some(summary) = summary else {
                return Err("Session not found".into());
            };
            self.add_loaded(summary, cx);
        }
        Ok(id)
    }

    fn dispatch_external_call(&mut self, call: Call, window: &mut Window, cx: &mut Context<Self>) {
        let action = call.action.clone();
        let input = call.input.clone();
        let result: Result<Value, String> = match action.as_str() {
            "inbox.list" | "inbox.resolve" => self.needs_you_api(call.session, &action, &input, cx),
            "ping" => Ok(
                json!({"app":"native-code","version":env!("CARGO_PKG_VERSION"),"pid":std::process::id()}),
            ),
            "projects.list" => {
                let open = self.workspace.projects.clone();
                self.external_background(
                    call,
                    move |store| {
                        let db = locked(&store)?;
                        let mut projects: Vec<(String, usize)> = Vec::new();
                        let mut index: HashMap<String, usize> = HashMap::new();
                        for session in db.sessions()? {
                            let key = native_code_core::files::path_key(&session.cwd);
                            match index.get(&key) {
                                Some(&i) => projects[i].1 += 1,
                                None => {
                                    index.insert(key, projects.len());
                                    projects.push((session.cwd.clone(), 1));
                                }
                            }
                        }
                        for project in &open {
                            let key = native_code_core::files::path_key(project);
                            if let std::collections::hash_map::Entry::Vacant(slot) = index.entry(key) {
                                slot.insert(projects.len());
                                projects.push((project.clone(), 0));
                            }
                        }
                        let value = json!({"projects":projects.iter().map(|(path,sessions)|{
                            let open = open.iter().any(|p| native_code_core::files::path_key(p)==native_code_core::files::path_key(path));
                            json!({"path":path,"sessions":sessions,"open":open})
                        }).collect::<Vec<_>>()});
                        Ok((value, ExternalEffect::None))
                    },
                    cx,
                );
                return;
            }
            "sessions.list" => {
                let mut busy: HashMap<i64, bool> = HashMap::new();
                for id in self.session_summaries.keys() {
                    busy.insert(*id, self.session_metadata(*id, cx).busy);
                }
                let (chats, owners, hidden): (HashSet<i64>, HashMap<i64, String>, HashSet<i64>) =
                    self.bots
                        .as_ref()
                        .map(|m| {
                            let m = m.read(cx);
                            let chats = m
                                .roster
                                .bots
                                .iter()
                                .flat_map(|m| m.thread_sessions())
                                .collect();
                            let mut owners = HashMap::new();
                            for bot in &m.roster.bots {
                                for id in bot
                                    .launches
                                    .iter()
                                    .map(|l| l.session_id)
                                    .chain(bot.habit_sessions.iter().cloned())
                                {
                                    owners.insert(id, bot.id.clone());
                                }
                            }
                            let hidden = m.roster.hidden_sessions.iter().cloned().collect();
                            (chats, owners, hidden)
                        })
                        .unwrap_or_default();
                let project = input
                    .get("project")
                    .and_then(Value::as_str)
                    .map(native_code_core::files::path_key);
                let include_archived = input["includeArchived"].as_bool().unwrap_or(false);
                self.external_background(
                    call,
                    move |store| {
                        let db = locked(&store)?;
                        let drafts = db.draft_sessions()?;
                        let metadata = db.mobile_session_metadata()?;
                        let mut sessions = Vec::new();
                        for s in db.sessions()? {
                            // Bot chats are conversations, read with bots_chat.
                            if chats.contains(&s.id) {
                                continue;
                            }
                            if !include_archived && s.archived {
                                continue;
                            }
                            if let Some(key) = &project
                                && native_code_core::files::path_key(&s.cwd) != *key
                            {
                                continue;
                            }
                            sessions.push(json!({
                                "id":s.id,
                                "sessionId":s.id,
                                "title":s.title,
                                "harness":s.provider,
                                "model":metadata.get(&s.id).and_then(|m| m.model.clone()),
                                "project":s.cwd,
                                "busy":busy.get(&s.id).copied().unwrap_or(false),
                                "hasDraft":drafts.contains(&s.id),
                                "archived":s.archived,
                                "hidden":hidden.contains(&s.id),
                                "bot":owners.get(&s.id),
                            }));
                        }
                        Ok((json!({"sessions":sessions}), ExternalEffect::None))
                    },
                    cx,
                );
                return;
            }
            "sessions.read" => match self.external_target(&input, cx) {
                Err(e) => Err(e),
                Ok(id) => {
                    let busy = self.session_metadata(id, cx).busy;
                    let draft = self
                        .sessions
                        .get(&id)
                        .is_some_and(|v| v.read(cx).has_saved_draft())
                        || self.draft_sessions.contains(&id);
                    self.external_background(
                        call,
                        move |store| {
                            Ok((
                                locked(&store)?.app_conversation(id, &input, busy, draft)?,
                                ExternalEffect::None,
                            ))
                        },
                        cx,
                    );
                    return;
                }
            },
            "sessions.start" => {
                let parsed = (|| {
                    let prompt = app::prompt(&input)?;
                    let project = app::text(&input, "project", 4096)?;
                    if !std::path::Path::new(&project).is_dir() {
                        return Err(format!("Project directory does not exist: {project}"));
                    }
                    let provider = input["harness"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| self.workspace.preferences.default_provider.clone())
                        .unwrap_or_else(|| "codex".into());
                    if !native_code_core::engines::provider_known(&provider) {
                        return Err(
                            "Unknown harness; check the app's model list for exact IDs".into()
                        );
                    }
                    let account = Kind::parse(&provider)
                        .and_then(|kind| {
                            crate::accounts::get(cx)
                                .map(|center| center.read(cx).selected(kind, &project))
                        })
                        .unwrap_or_default();
                    let settings = Settings {
                        account,
                        model: self
                            .workspace
                            .preferences
                            .default_models
                            .get(&provider)
                            .cloned(),
                        ..Default::default()
                    };
                    Ok::<_, String>((prompt, project, provider, settings))
                })();
                let (prompt, project, provider, settings) = match parsed {
                    Ok(parsed) => parsed,
                    Err(error) => {
                        self.finish_external_call(call, Err(error), cx);
                        return;
                    }
                };
                let request = call.request_id.clone();
                let fingerprint = app::fingerprint(&action, &input);
                let draft = input["draft"].as_bool().unwrap_or(false);
                self.external_background(
                    call,
                    move |store| {
                        let explicit = input.get("model").is_some()
                            || input.get("modelSettings").is_some()
                            || input.get("effort").is_some();
                        let models = native_code_core::catalog::launch_models_for(
                            &provider,
                            &settings.account,
                            explicit,
                        )?;
                        let mut settings = app::launch_settings_for(
                            &input, &provider, settings, &provider, &models,
                        )?;
                        settings.revision = 0;
                        let title = app::optional_text(&input, "title", 160)?
                            .unwrap_or_else(|| prompt.chars().take(160).collect());
                        let mut store = locked(&store)?;
                        let (mut summary, fresh) = store.create_external_session(
                            &request,
                            &fingerprint,
                            &provider,
                            &project,
                        )?;
                        if fresh {
                            if let Err(error) =
                                app::launch_checkout(&input, &project, summary.id, &mut settings)
                            {
                                let _ = store.delete(summary.id);
                                return Err(error);
                            }
                            store.title(summary.id, &title)?;
                            summary.title = title;
                            store.configure_agent(summary.id, &provider, &settings)?;
                            store.prepare_app_prompt(summary.id, &request, &prompt)?;
                            summary.has_messages = true;
                        }
                        let value = json!({
                            "id":summary.id,
                            "sessionId":summary.id,
                            "cwd":project,
                            "harness":provider,
                            "model":settings.model,
                            "title":summary.title,
                            "submitted":!draft,
                            "draft":draft,
                            "accepted":true
                        });
                        Ok((
                            value,
                            if fresh {
                                ExternalEffect::Start(Box::new((summary, settings, draft)))
                            } else {
                                ExternalEffect::None
                            },
                        ))
                    },
                    cx,
                );
                return;
            }
            "sessions.send" | "sessions.stop" | "sessions.archive" | "sessions.delete" => {
                match self.external_target(&input, cx) {
                    Err(e) => Err(e),
                    Ok(id) => {
                        if action == "sessions.delete" {
                            self.delete_session(id, window, cx);
                            if !self.deleting.contains(&id) {
                                self.finish_external_call(
                                    call,
                                    Err(self
                                        .error
                                        .clone()
                                        .unwrap_or("Could not delete session".into())),
                                    cx,
                                );
                                return;
                            }
                            let deleting = self.group_writes.take();
                            let store = self.store.clone();
                            self.group_writes = Some(cx.spawn(async move |this, cx| {
                                if let Some(deleting) = deleting {
                                    deleting.await;
                                }
                                let result = cx
                                    .background_executor()
                                    .spawn(async move {
                                        if locked(&store)?.sessions()?.iter().any(|s| s.id == id) {
                                            Err("Could not delete session; its data was preserved"
                                                .into())
                                        } else {
                                            Ok(json!({"sessionId":id,"deleted":true}))
                                        }
                                    })
                                    .await;
                                let _ = this.update(cx, |this, cx| {
                                    this.finish_external_call(call, result, cx)
                                });
                            }));
                            return;
                        }
                        match self.ensure_session(id, cx) {
                            None => Err("Session not found".into()),
                            Some(view) => {
                                if action == "sessions.archive" {
                                    view.update(cx, |v, cx| v.stop_app_session(cx));
                                    self.external_background(
                                        call,
                                        move |store| {
                                            locked(&store)?.set_archived(id, true)?;
                                            Ok((
                                                json!({"sessionId":id,"archived":true}),
                                                ExternalEffect::Archive(id),
                                            ))
                                        },
                                        cx,
                                    );
                                    return;
                                }
                                if action == "sessions.stop" {
                                    view.update(cx, |v, cx| v.stop_app_session(cx));
                                    Ok(json!({"sessionId":id,"stopped":true}))
                                } else {
                                    view.update(cx, |v, cx| v.load(cx));
                                    match app::prompt(&input) {
                                        Err(e) => Err(e),
                                        Ok(prompt) => {
                                            match native_code_core::delivery::mode_from_input(
                                                &input,
                                            ) {
                                                Err(e) => Err(e),
                                                Ok(mode) => {
                                                    let message_id = format!(
                                                        "ext-send-{}",
                                                        &native_code_core::bot::files::content_hash(
                                                            &format!(
                                                                "external-session-send:{}:{}",
                                                                id, call.request_id
                                                            )
                                                        )[..32]
                                                    );
                                                    match view.update(cx, |v, cx| {
                                                        v.deliver_external_message(
                                                            message_id, prompt, mode, cx,
                                                        )
                                                    }) {
                                                        Ok(outcome) => Ok(json!({
                                                            "sessionId": id,
                                                            "submitted": true,
                                                            "messageId": outcome.message_id,
                                                            "status": outcome.status.id(),
                                                            "mode": outcome.mode.id(),
                                                            "duplicate": outcome.duplicate,
                                                            "steered": outcome.status == native_code_core::delivery::DeliveryStatus::Steered,
                                                            "queued": outcome.status == native_code_core::delivery::DeliveryStatus::Queued,
                                                            "delivered": outcome.status == native_code_core::delivery::DeliveryStatus::Delivered,
                                                            "steerUnavailable": outcome.steer_unavailable,
                                                        })),
                                                        Err(e) => Err(e),
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            "sessions.notes.list"
            | "sessions.notes.add"
            | "sessions.notes.update"
            | "sessions.notes.delete" => match self.external_target(&input, cx) {
                Err(error) => Err(error),
                Ok(id) => {
                    self.external_background(
                        call,
                        move |store| {
                            Ok((
                                app::thread_notes_action(&*locked(&store)?, id, &action, &input)?,
                                ExternalEffect::None,
                            ))
                        },
                        cx,
                    );
                    return;
                }
            },
            "worktrees.list" => {
                let project = match app::text(&input, "project", 4096) {
                    Ok(project) => project,
                    Err(error) => {
                        self.finish_external_call(call, Err(error), cx);
                        return;
                    }
                };
                if !std::path::Path::new(&project).is_dir() {
                    self.finish_external_call(
                        call,
                        Err(format!("Project directory does not exist: {project}")),
                        cx,
                    );
                    return;
                }
                self.external_background(
                    call,
                    move |_| {
                        let snapshot =
                            native_code_core::git::snapshot(std::path::Path::new(&project))?;
                        Ok((
                            json!({
                                "worktrees":snapshot.worktrees.iter().map(worktree_json).collect::<Vec<_>>(),
                                "branches":snapshot.branches.iter().map(|b|json!({"name":b.name,"remote":b.remote})).collect::<Vec<_>>()
                            }),
                            ExternalEffect::None,
                        ))
                    },
                    cx,
                );
                return;
            }
            "automations.read" | "automations.run" => {
                let id = match input.get("id").and_then(Value::as_str) {
                    Some(id) if !id.trim().is_empty() => id.trim().to_owned(),
                    _ => {
                        self.finish_external_call(call, Err("Provide an automation id".into()), cx);
                        return;
                    }
                };
                let run = action == "automations.run";
                self.external_background(
                    call,
                    move |store| {
                        let path = locked(&store)?.database_path().to_path_buf();
                        let mut service = native_code_core::automations::Service::open(&path)?;
                        let automation = service
                            .get(&id)?
                            .ok_or_else(|| "Automation not found".to_string())?;
                        if !run {
                            let runs: Vec<Value> = service
                                .runs(&id)?
                                .into_iter()
                                .take(10)
                                .map(|run| automation_run_view(&run))
                                .collect();
                            return Ok((
                                json!({
                                    "automation": native_code_core::bot::automations::view(&automation),
                                    "runs": runs,
                                }),
                                ExternalEffect::None,
                            ));
                        }
                        if let Some(active) = service.runs(&id)?.into_iter().find(|run| {
                            matches!(run.status.as_str(), "pending" | "running")
                        }) {
                            return Ok((
                                json!({
                                    "accepted": false,
                                    "alreadyRunning": true,
                                    "runId": active.id,
                                    "automationId": id,
                                    "automation": native_code_core::bot::automations::view(&automation),
                                }),
                                ExternalEffect::None,
                            ));
                        }
                        let run = service.run_now(&id, native_code_core::time::now_ms() as i64)?;
                        let updated = service.get(&id)?.unwrap_or(automation);
                        let value = json!({
                            "accepted": true,
                            "alreadyRunning": false,
                            "runId": run.id,
                            "automationId": id,
                            "automation": native_code_core::bot::automations::view(&updated),
                        });
                        Ok((
                            value,
                            ExternalEffect::Automation(Box::new(
                                native_code_core::automations::DueAutomationRun {
                                    automation: updated,
                                    run,
                                },
                            )),
                        ))
                    },
                    cx,
                );
                return;
            }
            "events.wait" => {
                let id = match session_id(&input, "sessionId", &self.store) {
                    Ok(id) => id,
                    Err(error) => {
                        let _ = call.reply.send(Err(error));
                        return;
                    }
                };
                if !self.session_summaries.contains_key(&id) {
                    let _ = call.reply.send(Err("Session not found".into()));
                    return;
                }
                let Some(server) = &self.external_bridge else {
                    let _ = call
                        .reply
                        .send(Err("External events are unavailable".into()));
                    return;
                };
                let metadata = self.session_metadata(id, cx);
                let rx = server.waiter(id, metadata.busy, &metadata.summary.title);
                let timeout = input["timeoutMs"]
                    .as_u64()
                    .unwrap_or(50_000)
                    .clamp(1_000, 55_000);
                let reply = call.reply.clone();
                // The wait blocks, so it runs on the background executor.
                cx.background_executor()
                    .spawn(async move {
                        let value = match rx.recv_timeout(Duration::from_millis(timeout)) {
                            Ok(event) => Ok(json!({"event":event})),
                            Err(mpsc::RecvTimeoutError::Timeout) => Ok(json!({"timeout":true})),
                            Err(mpsc::RecvTimeoutError::Disconnected) => Err("App closed".into()),
                        };
                        let _ = reply.send(value);
                    })
                    .detach();
                return;
            }
            _ => Err("Unknown external action".into()),
        };
        self.finish_external_call(call, result, cx);
    }
}
