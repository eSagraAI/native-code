//! Operator's project actions. Bots share the launch/request helpers but keep
//! their own project grants, visibility preference and completion bookkeeping.
use super::*;
use native_code_core::{
    agent::Settings,
    app_access as app,
    bot::bridge::{Call, Server},
};
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

type Placement = Option<(i64, Edge)>;
enum Effect {
    None,
    Start(Box<(Session, Settings, bool, bool, Placement)>),
    Groups(String, native_code_core::session_groups::Groups),
    Archive(i64),
    Todos,
    Webhooks,
    Telegram,
    Budgets,
}
impl Shell {
    pub(super) fn init_app_bridge(&mut self, cx: &mut Context<Self>) {
        if cx.is_test() {
            return;
        }
        match Server::start() {
            Ok((server, calls)) => {
                self.app_bridge = Some(server);
                cx.spawn(async move |this, cx| {
                    while let Ok(call) = calls.recv().await {
                        if this
                            .update_in(cx, |this, window, cx| {
                                this.handle_app_call(call, window, cx)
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
                log::error!("Operator app access unavailable: {error}");
                self.error = Some(format!("Operator app access: {error}"));
            }
        }
    }
    fn finish_app_call(
        &mut self,
        call: Call,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if !mutating(&call.action) {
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
    fn app_background<F>(&mut self, call: Call, work: F, cx: &mut Context<Self>)
    where
        F: FnOnce(Database) -> Result<(Value, Effect), String> + Send + 'static,
    {
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move { work(store) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let result = result.map(|(value, effect)| {
                    match effect {
                        Effect::None => (),
                        Effect::Start(start) => {
                            let (summary, settings, draft, reveal, placement) = *start;
                            let id = summary.id;
                            this.draft_sessions.insert(id);
                            this.sidebar_hidden_sessions.remove(&id);
                            this.session_worktrees
                                .insert(id, settings.worktree_cwd.clone());
                            this.add(summary, cx);
                            this.started_by.insert(id, call.session);
                            if let Some(view) = this.sessions.get(&id) {
                                view.update(cx, |v, cx| v.install_app_launch(settings, !draft, cx));
                            }
                            this.app_place_launch(id, placement, reveal, window, cx);
                        }
                        Effect::Groups(project, groups) => {
                            this.groups.insert(project, groups);
                        }
                        Effect::Archive(id) => {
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
                        Effect::Todos => this.todos_changed(cx),
                        Effect::Webhooks => {
                            this.sync_webhook_server(false, cx);
                            this.sync_settings(cx);
                        }
                        Effect::Telegram => {
                            this.sync_telegram_runtime(true, cx);
                            this.sync_settings(cx);
                        }
                        Effect::Budgets => this.budgets_changed(cx),
                    }
                    this.invalidate_chrome(cx);
                    cx.notify();
                    value
                });
                this.finish_app_call(call, result, cx);
            });
        })
        .detach();
    }
    fn authorize_app_call(&self, call: &Call, cx: &App) -> Result<(), String> {
        app::validate_operator(&call.action, &call.input)?;
        if call.request_id.is_empty()
            || call.request_id.len() > 128
            || !call
                .request_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("request ID must use letters, digits, underscores or hyphens".into());
        }
        let caller = self
            .sessions
            .get(&call.session)
            .map(|v| v.read(cx))
            .filter(|v| v.settings.operator_enabled)
            .ok_or("Operator is not enabled for this thread.")?;
        if caller.summary.cwd.starts_with("remote://") {
            return Err("Operator is not available on remote projects".into());
        }
        if call
            .input
            .get("project")
            .and_then(Value::as_str)
            .is_some_and(|p| {
                native_code_core::files::path_key(p)
                    != native_code_core::files::path_key(&caller.summary.cwd)
            })
        {
            return Err("Operator can only access this thread's project.".into());
        }
        if (caller.app_read_only
            || caller.settings.plan
            || caller.settings.access == native_code_core::agent::AccessMode::ReadOnly)
            && !matches!(
                call.action.as_str(),
                "logs.path"
                    | "models.list"
                    | "sessions.list"
                    | "sessions.read"
                    | "folders.list"
                    | "notes.list"
                    | "notes.read"
                    | "todos.list"
                    | "todos.read"
                    | "inbox.list"
                    | "worktrees.list"
                    | "webhooks.list"
                    | "webhooks.read"
                    | "webhooks.deliveries"
                    | "telegram.status"
                    | "telegram.chats"
                    | "mcp.list"
                    | "mcp.test"
                    | "budgets.list"
                    | "backup.inspect"
                    | "proactivity.list"
            )
        {
            return Err("This thread's access policy allows read-only app actions.".into());
        }
        Ok(())
    }
    fn handle_app_call(&mut self, call: Call, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.authorize_app_call(&call, cx) {
            let _ = call.reply.send(Err(error));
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
        if !mutating(&call.action) {
            self.dispatch_app_call(call, window, cx);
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
                Ok(None) => this.dispatch_app_call(call, window, cx),
                Err(error) => this.finish_app_call(call, Err(error), cx),
            });
        })
        .detach();
        let _ = window;
    }
    fn app_target(
        &self,
        input: &Value,
        caller: i64,
        project: &str,
        manage: bool,
        cx: &App,
    ) -> Result<i64, String> {
        let id = session_id(input, "sessionId", &self.store)?;
        let summary = self
            .session_summaries
            .get(&id)
            .ok_or("Session was not found in this project")?;
        if native_code_core::files::path_key(&summary.cwd)
            != native_code_core::files::path_key(project)
        {
            return Err("Session is outside this project.".into());
        }
        if manage
            && (id == caller
                || self.orchestration_worker(id)
                || self
                    .bots
                    .as_ref()
                    .is_some_and(|m| m.read(cx).is_bot_session(id)))
        {
            return Err("Only other regular project sessions can be managed here".into());
        }
        Ok(id)
    }
    pub(crate) fn app_placement(
        &self,
        input: &Value,
        caller: i64,
        project: &str,
        cx: &App,
    ) -> Result<Placement, String> {
        let edge = match input["placement"].as_str().unwrap_or("tab") {
            "tab" => return Ok(None),
            "right" => Edge::Right,
            "down" => Edge::Bottom,
            _ => return Err("placement must be tab, right or down".into()),
        };
        let id = if input.get("besideSessionId").is_some() {
            session_id(input, "besideSessionId", &self.store)?
        } else {
            caller
        };
        if self.workspace.tab_of(id).is_none()
            || self.session_metadata(id, cx).summary.cwd != project
        {
            return Err("besideSessionId must be an open session pane in this project".into());
        }
        Ok(Some((id, edge)))
    }
    pub(crate) fn app_place_launch(
        &mut self,
        id: i64,
        placement: Placement,
        reveal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((target, edge)) =
            placement.filter(|(target, _)| self.workspace.tab_of(*target).is_some())
        {
            self.open(target, window, cx);
            let before = self.active_leaves();
            self.workspace.place(id, target, edge);
            self.begin_pane_motion(before, cx);
            self.fit_sidebar(cx);
            self.activate_session(id, window, cx);
        } else if reveal {
            self.open(id, window, cx);
        }
        self.persist(cx);
    }
    fn dispatch_app_call(&mut self, call: Call, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.authorize_app_call(&call, cx) {
            self.finish_app_call(call, Err(error), cx);
            return;
        }
        let caller = self.sessions[&call.session].read(cx);
        let project = caller.summary.cwd.clone();
        let provider = caller.summary.provider.clone();
        let inherited = caller.settings.clone();
        let input = call.input.clone();
        let action = call.action.clone();
        if matches!(action.as_str(), "sessions.start" | "sessions.send") {
            let draft = action == "sessions.start"
                && input.get("draft").and_then(Value::as_bool).unwrap_or(false);
            if !draft && let Some(message) = self.global_budget_block(cx) {
                self.finish_app_call(call, Err(message), cx);
                return;
            }
        }
        let result: Result<Value, String> = match action.as_str() {
            "proactivity.list" => Ok(self
                .bots
                .as_ref()
                .map(|manager| {
                    let bots = manager.read(cx);
                    json!({
                        "settings": bots.proactivity_settings(),
                        "pending": bots.proactivity_board().pending,
                        "history": bots.proactivity_board().history,
                    })
                })
                .unwrap_or_else(|| {
                    json!({
                        "settings": native_code_core::proactivity::Settings::default(),
                        "pending": [],
                        "history": [],
                    })
                })),
            "proactivity.propose" => {
                let Some(manager) = self.bots.clone() else {
                    self.finish_app_call(call, Err("Bots are not available.".into()), cx);
                    return;
                };
                let result = manager.update(cx, |bots, cx| bots.propose_followup(&input, None, cx));
                self.sync_settings(cx);
                self.finish_app_call(call, result, cx);
                return;
            }
            "proactivity.complete" | "proactivity.dismiss" => {
                let Some(manager) = self.bots.clone() else {
                    self.finish_app_call(call, Err("Bots are not available.".into()), cx);
                    return;
                };
                let id = input["id"].as_str().unwrap_or_default().to_owned();
                let action = if action == "proactivity.complete" {
                    crate::bots::ProactivityAction::Complete(id)
                } else {
                    crate::bots::ProactivityAction::Dismiss(id)
                };
                let board = manager.update(cx, |bots, cx| {
                    bots.proactivity_action(action, cx);
                    bots.proactivity_board().clone()
                });
                self.sync_settings(cx);
                self.finish_app_call(
                    call,
                    Ok(json!({"pending": board.pending, "history": board.history})),
                    cx,
                );
                return;
            }
            "proactivity.clear" => {
                let Some(manager) = self.bots.clone() else {
                    self.finish_app_call(call, Err("Bots are not available.".into()), cx);
                    return;
                };
                let clear = crate::bots::ProactivityAction::Clear {
                    agent: input
                        .get("agent")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                        .map(str::to_owned),
                    pending: input
                        .get("pending")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    history: input
                        .get("history")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                };
                let board = manager.update(cx, |bots, cx| {
                    bots.proactivity_action(clear, cx);
                    bots.proactivity_board().clone()
                });
                self.sync_settings(cx);
                self.finish_app_call(
                    call,
                    Ok(json!({"pending": board.pending, "history": board.history})),
                    cx,
                );
                return;
            }
            "logs.path" => Ok(json!({
                "path": crate::app_log::log_dir().to_string_lossy(),
                "file": crate::app_log::current_log_path().to_string_lossy(),
            })),
            "sessions.list" => Ok(
                json!({"cwd":project,"sessions":self.order.iter().filter_map(|id|{
                let metadata=self.session_metadata(*id,cx);
                if metadata.summary.cwd!=project || self.bots.as_ref().is_some_and(|m|m.read(cx).hidden_session(*id)) || self.orchestration_worker(*id){return None;}
                let live=self.sessions.get(id).map(|v|v.read(cx));
                Some(json!({"id":id,"sessionId":id,"title":metadata.summary.title,"harness":metadata.summary.provider,"model":live.and_then(|v|v.settings.model.clone()).or_else(||self.session_details.get(id).and_then(|m|m.model.clone())),"busy":metadata.busy,"hasDraft":live.is_some_and(|v|v.has_saved_draft() || !v.input.read(cx).content.is_empty()) || self.draft_sessions.contains(id),"archived":metadata.summary.archived}))
            }).collect::<Vec<_>>()}),
            ),
            "models.list" => {
                let profiles: Vec<_> = Kind::ALL
                    .into_iter()
                    .map(|kind| {
                        let profile = if kind.id() == provider {
                            inherited.account.clone()
                        } else {
                            crate::accounts::get(cx)
                                .map(|center| center.read(cx).selected(kind, &project))
                                .unwrap_or_default()
                        };
                        (kind, profile)
                    })
                    .collect();
                self.app_background(
                    call,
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
            "sessions.start" => {
                let parsed = (|| {
                    let prompt = app::prompt(&input)?;
                    let harness = input["harness"].as_str().unwrap_or(&provider).to_owned();
                    if !native_code_core::engines::provider_known(&harness) {
                        return Err("Unknown harness".into());
                    }
                    let placement = self.app_placement(&input, call.session, &project, cx)?;
                    let mut settings = inherited;
                    if harness != provider {
                        settings.account = Kind::parse(&harness)
                            .and_then(|kind| {
                                crate::accounts::get(cx)
                                    .map(|center| center.read(cx).selected(kind, &project))
                            })
                            .unwrap_or_default();
                    }
                    Ok::<_, String>((prompt, harness, placement, settings))
                })();
                let (prompt, harness, placement, settings) = match parsed {
                    Ok(p) => p,
                    Err(e) => {
                        self.finish_app_call(call, Err(e), cx);
                        return;
                    }
                };
                let caller = call.session;
                let request = call.request_id.clone();
                let fingerprint = app::fingerprint(&action, &input);
                let source_provider = provider;
                self.app_background(call,move|store| {
                    let explicit = input.get("model").is_some() || input.get("modelSettings").is_some() || input.get("effort").is_some();
                    let models = native_code_core::catalog::launch_models_for(&harness, &settings.account, explicit)?;
                    let mut settings=app::launch_settings_for(&input,&source_provider,settings,&harness,&models)?;
                    settings.revision=0;
                    let title=app::optional_text(&input,"title",160)?.unwrap_or_else(||prompt.chars().take(160).collect());
                    let mut store=locked(&store)?;
                    let (mut summary,fresh)=store.create_app_session(caller,&request,&fingerprint,&harness,&project)?;
                    if fresh {
                        if let Err(error)=app::launch_checkout(&input,&project,summary.id,&mut settings) {let _=store.delete(summary.id);return Err(error);}
                        store.title(summary.id,&title)?;summary.title=title;
                        store.configure_agent(summary.id,&harness,&settings)?;
                        store.save_started_link(summary.id,caller)?;
                        store.prepare_app_prompt(summary.id,&request,&prompt)?;
                        summary.has_messages=true;
                    }
                    let draft=input["draft"].as_bool().unwrap_or(false);let reveal=input["reveal"].as_bool().unwrap_or(false);
                    let value=json!({"id":summary.id,"sessionId":summary.id,"cwd":project,"harness":harness,"model":settings.model,"submitted":!draft,"draft":draft,"accepted":true});
                    Ok((value,if fresh {Effect::Start(Box::new((summary,settings,draft,reveal,placement)))}else{Effect::None}))
                },cx);
                return;
            }
            "sessions.read" => match self.app_target(&input, call.session, &project, false, cx) {
                Ok(id) => {
                    let busy = self.session_metadata(id, cx).busy;
                    let draft = self
                        .sessions
                        .get(&id)
                        .is_some_and(|v| v.read(cx).has_saved_draft())
                        || self.draft_sessions.contains(&id);
                    self.app_background(
                        call,
                        move |store| {
                            Ok((
                                locked(&store)?.app_conversation(id, &input, busy, draft)?,
                                Effect::None,
                            ))
                        },
                        cx,
                    );
                    return;
                }
                Err(e) => Err(e),
            },
            "sessions.send" | "sessions.draft" | "sessions.stop" | "sessions.archive"
            | "sessions.delete" => {
                match self
                    .app_target(&input, call.session, &project, true, cx)
                    .and_then(|id| {
                        self.ensure_session(id, cx)
                            .map(|view| (id, view))
                            .ok_or("Session not found".into())
                    }) {
                    Err(e) => Err(e),
                    Ok((id, view)) => {
                        if action == "sessions.delete" {
                            self.delete_session(id, window, cx);
                            if !self.deleting.contains(&id) {
                                self.finish_app_call(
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
                                let _ = this
                                    .update(cx, |this, cx| this.finish_app_call(call, result, cx));
                            }));
                            return;
                        } else if action == "sessions.archive" {
                            view.update(cx, |v, cx| v.stop_app_session(cx));
                            self.app_background(
                                call,
                                move |store| {
                                    locked(&store)?.set_archived(id, true)?;
                                    Ok((
                                        json!({"sessionId":id,"archived":true}),
                                        Effect::Archive(id),
                                    ))
                                },
                                cx,
                            );
                            return;
                        } else if action == "sessions.stop" {
                            view.update(cx, |v, cx| v.stop_app_session(cx));
                            Ok(json!({"sessionId":id,"stopped":true}))
                        } else {
                            view.update(cx, |v, cx| v.load(cx));
                            match app::prompt(&input) {
                                Err(e) => Err(e),
                                Ok(prompt) => {
                                    if action == "sessions.draft" {
                                        if !view.read(cx).ready_for_external(cx)
                                            || view.read(cx).has_saved_draft()
                                        {
                                            Err("Session is busy, loading, or has an unsent draft. Its draft was preserved.".into())
                                        } else {
                                            view.update(cx, |v, cx| v.save_app_draft(prompt, cx));
                                            Ok(
                                                json!({"sessionId":id,"submitted":false,"saved":true}),
                                            )
                                        }
                                    } else {
                                        match native_code_core::delivery::mode_from_input(&input) {
                                            Err(e) => Err(e),
                                            Ok(mode) => {
                                                let message_id = format!(
                                                    "app-send-{}",
                                                    &native_code_core::bot::files::content_hash(
                                                        &format!(
                                                            "operator-session-send:{}:{}:{}",
                                                            call.session, id, call.request_id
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
            "notes.list" | "notes.read" | "notes.write" => {
                let caller = call.session;
                let request = call.request_id.clone();
                self.app_background(
                    call,
                    move |store| {
                        Ok((
                            app::notes_action(
                                &*locked(&store)?,
                                caller,
                                &request,
                                &action,
                                &input,
                                &[project],
                            )?,
                            Effect::None,
                        ))
                    },
                    cx,
                );
                return;
            }
            "todos.list" | "todos.read" | "todos.create" | "todos.update" | "todos.complete"
            | "todos.delete" => {
                let caller = call.session;
                let request = call.request_id.clone();
                let mutate = !matches!(action.as_str(), "todos.list" | "todos.read");
                let scope = project.clone();
                self.app_background(
                    call,
                    move |store| {
                        Ok((
                            app::todos_action(
                                &*locked(&store)?,
                                caller,
                                &request,
                                &action,
                                &input,
                                &[scope],
                            )?,
                            if mutate { Effect::Todos } else { Effect::None },
                        ))
                    },
                    cx,
                );
                return;
            }
            "telegram.status"
            | "telegram.connect"
            | "telegram.disconnect"
            | "telegram.chats"
            | "telegram.unlink_chat"
            | "telegram.regenerate_code" => {
                let Some(telegram_service) = native_code_core::telegram::global() else {
                    self.finish_app_call(
                        call,
                        Err("Telegram is unavailable in this window.".into()),
                        cx,
                    );
                    return;
                };
                let bot_ids: Vec<String> = self
                    .bots
                    .as_ref()
                    .map(|bots| {
                        bots.read(cx)
                            .roster
                            .bots
                            .iter()
                            .filter(|bot| !bot.archived)
                            .filter(|bot| {
                                bot.projects.iter().any(|path| {
                                    native_code_core::files::path_key(path)
                                        == native_code_core::files::path_key(&project)
                                })
                            })
                            .map(|bot| bot.id.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                let action_name = action.clone();
                let input = input.clone();
                let mutate = !matches!(action_name.as_str(), "telegram.status" | "telegram.chats");
                self.app_background(
                    call,
                    move |_store| {
                        let scope =
                            native_code_core::telegram::tools::ToolScope::for_operator(bot_ids);
                        let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
                        Ok((
                            native_code_core::telegram::tools::action(
                                &telegram_service,
                                &action_name,
                                &input,
                                &scope,
                                now,
                            )?,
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
                let Some(service) = native_code_core::webhooks::global() else {
                    self.finish_app_call(
                        call,
                        Err("Incoming webhooks are unavailable in this window.".into()),
                        cx,
                    );
                    return;
                };
                let bot_ids: Vec<String> = self
                    .bots
                    .as_ref()
                    .map(|bots| {
                        bots.read(cx)
                            .roster
                            .bots
                            .iter()
                            .filter(|bot| !bot.archived)
                            .filter(|bot| {
                                bot.projects.iter().any(|path| {
                                    native_code_core::files::path_key(path)
                                        == native_code_core::files::path_key(&project)
                                })
                            })
                            .map(|bot| bot.id.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                let scope_project = project.clone();
                let action_name = action.clone();
                let input = input.clone();
                let mutate = !matches!(
                    action_name.as_str(),
                    "webhooks.list" | "webhooks.read" | "webhooks.deliveries"
                );
                let project_for_events = project.clone();
                self.app_background(
                    call,
                    move |store| {
                        let path = locked(&store)?.database_path().to_path_buf();
                        let mut automations = native_code_core::automations::Service::open(&path)?;
                        let events = native_code_core::webhooks::tools::event_names_for_projects(
                            &mut automations,
                            std::slice::from_ref(&project_for_events),
                        )?;
                        let scope = native_code_core::webhooks::tools::ToolScope {
                            bot_ids,
                            events,
                            projects: vec![scope_project],
                        };
                        let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
                        Ok((
                            native_code_core::webhooks::tools::action(
                                &service,
                                &action_name,
                                &input,
                                &scope,
                                now,
                            )?,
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
            "mcp.list" | "mcp.add" | "mcp.update" | "mcp.remove" | "mcp.test" | "mcp.import" => {
                let cwd = project.clone();
                let action_name = action.clone();
                let input = input.clone();
                self.app_background(
                    call,
                    move |store| {
                        let db = locked(&store)?;
                        let data_dir = db
                            .data_dir()
                            .ok_or("MCP registry is unavailable without app data")?
                            .to_path_buf();
                        drop(db);
                        let path = native_code_core::mcp_registry::path_for_data(&data_dir);
                        Ok((
                            native_code_core::mcp_registry::app_action(
                                &path,
                                &cwd,
                                &action_name,
                                &input,
                            )?,
                            Effect::None,
                        ))
                    },
                    cx,
                );
                return;
            }
            "folders.list" => Ok(
                json!({"cwd":project,"folders":self.groups.get(&project).cloned().unwrap_or_default().folders.iter().map(|f|json!({"id":f.id,"name":f.name,"sessionIds":f.session_ids})).collect::<Vec<_>>()}),
            ),
            "folders.move" => match self.app_target(&input, call.session, &project, false, cx) {
                Err(e) => Err(e),
                Ok(id) => {
                    let mut groups = self.groups.get(&project).cloned().unwrap_or_default();
                    let folder = app::optional_text(&input, "folderId", 256);
                    let name = app::optional_text(&input, "newFolderName", 100);
                    match folder.and_then(|f| name.map(|n| (f, n))) {
                        Err(e) => Err(e),
                        Ok((folder, name)) => {
                            if folder.is_some() == name.is_some() {
                                Err("Supply exactly one of folderId or newFolderName".into())
                            } else {
                                let folder = if let Some(name) = name {
                                    let folder = groups
                                        .create_folder(&[id], native_code_core::bot::new_id())
                                        .unwrap();
                                    groups.rename_folder(&folder, &name);
                                    folder
                                } else {
                                    folder.unwrap()
                                };
                                if groups.folder(&folder).is_none() {
                                    Err("Folder not found".into())
                                } else {
                                    groups.add_to_folder(&folder, id);
                                    let name = groups.folder(&folder).unwrap().name.clone();
                                    self.app_background(call,move|store|{locked(&store)?.save_groups(&project,&groups)?;Ok((json!({"sessionId":id,"folderId":folder,"folderName":name}),Effect::Groups(project,groups)))},cx);
                                    return;
                                }
                            }
                        }
                    }
                }
            },
            "worktrees.list" | "worktrees.create" => {
                self.app_background(
                    call,
                    move |_| {
                        let root = std::path::Path::new(&project);
                        let value = if action == "worktrees.list" {
                            let snapshot = native_code_core::git::snapshot(root)?;
                            json!({"worktrees":snapshot.worktrees.iter().map(worktree_json).collect::<Vec<_>>(),"branches":snapshot.branches.iter().map(|b|json!({"name":b.name,"remote":b.remote})).collect::<Vec<_>>()})
                        } else {
                            let branch = app::text(&input, "branch", 400)?;
                            let base = app::optional_text(&input, "base", 400)?;
                            let existing = input["existing"].as_bool().unwrap_or(false);
                            if existing && base.is_some() {
                                return Err("base cannot be set for an existing branch".into());
                            }
                            worktree_json(&native_code_core::git::create_project_worktree(
                                root,
                                &branch,
                                base.as_deref(),
                                existing
                            )?)
                        };
                        Ok((value, Effect::None))
                    },
                    cx,
                );
                return;
            }
            "budgets.list" | "budgets.set" => {
                let bots: Vec<(String, String)> = self
                    .bots
                    .as_ref()
                    .map(|bots| {
                        bots.read(cx)
                            .roster
                            .bots
                            .iter()
                            .map(|bot| (bot.id.clone(), bot.label()))
                            .collect()
                    })
                    .unwrap_or_default();
                let action_name = action.clone();
                let input = input.clone();
                self.app_background(
                    call,
                    move |store| {
                        let now = native_code_core::time::now_ms().min(i64::MAX as u64) as i64;
                        let db = locked(&store)?;
                        if action_name == "budgets.list" {
                            let overview = db.usage_budget_overview(&bots, now)?;
                            Ok((
                                json!({"budgets": budget_overview_json(&overview)}),
                                Effect::None,
                            ))
                        } else {
                            let result = apply_budget_action(&db, &input, &bots, now)?;
                            Ok((result, Effect::Budgets))
                        }
                    },
                    cx,
                );
                return;
            }
            "inbox.list" | "inbox.resolve" => self.needs_you_api(call.session, &action, &input, cx),
            "backup.inspect" | "backup.export" | "backup.restore" => {
                let action_name = action.clone();
                let input = input.clone();
                self.app_background(
                    call,
                    move |store| {
                        let data_dir = {
                            let db = locked(&store)?;
                            db.data_dir()
                                .ok_or("Backup requires an app data folder")?
                                .to_path_buf()
                        };
                        let path_text = input["path"]
                            .as_str()
                            .map(str::trim)
                            .filter(|path| !path.is_empty())
                            .ok_or("Provide an absolute .ncbak file path")?;
                        let path = std::path::PathBuf::from(path_text);
                        if !path.is_absolute() {
                            return Err("Provide an absolute .ncbak file path".into());
                        }
                        let passphrase = input["passphrase"].as_str().unwrap_or_default();
                        match action_name.as_str() {
                            "backup.inspect" => {
                                let info = native_code_core::backup::inspect(&path)?;
                                Ok((
                                    serde_json::to_value(info)
                                        .map_err(|error| error.to_string())?,
                                    Effect::None,
                                ))
                            }
                            "backup.export" => {
                                let vault = native_code_core::vault::global()
                                    .ok_or_else(native_code_core::backup::vault_not_ready_error)?;
                                let report = native_code_core::backup::export_with_vault(
                                    &data_dir, &path, &vault,
                                )?;
                                Ok((
                                    serde_json::to_value(report)
                                        .map_err(|error| error.to_string())?,
                                    Effect::None,
                                ))
                            }
                            "backup.restore" => {
                                let report = native_code_core::backup::stage_restore(
                                    &data_dir, &path, passphrase,
                                )?;
                                Ok((
                                    json!({
                                        "staged": true,
                                        "requiresRestart": report.requires_restart,
                                        "info": report.info,
                                    }),
                                    Effect::None,
                                ))
                            }
                            _ => Err("Unknown Operator action".into()),
                        }
                    },
                    cx,
                );
                return;
            }
            _ => Err("Unknown Operator action".into()),
        };
        self.finish_app_call(call, result, cx);
    }
}
fn mutating(action: &str) -> bool {
    !matches!(
        action,
        "logs.path"
            | "models.list"
            | "sessions.list"
            | "sessions.read"
            | "folders.list"
            | "notes.list"
            | "notes.read"
            | "todos.list"
            | "todos.read"
            | "inbox.list"
            | "worktrees.list"
            | "webhooks.list"
            | "webhooks.read"
            | "webhooks.deliveries"
            | "telegram.status"
            | "telegram.chats"
            | "mcp.list"
            | "mcp.test"
            | "budgets.list"
            | "backup.inspect"
    )
}
fn budget_target_from_input(
    input: &Value,
    bots: &[(String, String)],
) -> Result<native_code_core::usage_ledger::BudgetTarget, String> {
    match input.get("scope").and_then(Value::as_str) {
        Some("global") => Ok(native_code_core::usage_ledger::BudgetTarget::Global),
        Some("bot") => {
            let id = input
                .get("botId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .ok_or("budgets.set with scope bot needs botId")?
                .to_owned();
            let name = input
                .get("botName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    bots.iter()
                        .find(|(bot, _)| bot == &id)
                        .map(|(_, name)| name.clone())
                })
                .unwrap_or_default();
            Ok(native_code_core::usage_ledger::BudgetTarget::bot(id, name))
        }
        _ => Err("budgets.set scope must be global or bot".into()),
    }
}

fn budget_overview_json(overview: &native_code_core::usage_ledger::BudgetOverview) -> Value {
    let bots: Vec<Value> = overview
        .bot_effective
        .values()
        .map(|view| {
            let block = view.block();
            json!({
                "id": view.id,
                "name": view.name,
                "override": view.override_status.as_ref().map(|status| serde_json::to_value(status).unwrap_or(Value::Null)),
                "effectiveState": if block.is_some() { "paused" } else { "active" },
                "blockedBy": block.as_ref().map(|block| match &block.target {
                    native_code_core::usage_ledger::BudgetTarget::Global => "global",
                    native_code_core::usage_ledger::BudgetTarget::Bot { .. } => "bot",
                }),
                "global": view.global_status.as_ref().map(|status| serde_json::to_value(status).unwrap_or(Value::Null)),
            })
        })
        .collect();
    json!({
        "global": overview.global.as_ref().map(|status| serde_json::to_value(status).unwrap_or(Value::Null)),
        "bots": bots,
    })
}

fn apply_budget_action(
    store: &native_code_core::store::Store,
    input: &Value,
    bots: &[(String, String)],
    now: i64,
) -> Result<Value, String> {
    use native_code_core::usage_ledger::{
        BudgetPeriod, BudgetRule, BudgetTarget, DEFAULT_WARNING_PERCENT,
    };
    let target = budget_target_from_input(input, bots)?;
    let remove = input.get("remove").and_then(Value::as_bool) == Some(true);
    let resume = input.get("resume").and_then(Value::as_bool) == Some(true);
    if remove {
        store.set_usage_budget(&target, None)?;
    } else if resume {
        store.resume_usage_budget(&target, now)?;
    } else {
        let period = input
            .get("period")
            .and_then(Value::as_str)
            .and_then(BudgetPeriod::parse)
            .unwrap_or_default();
        let amount = input
            .get("amountUsd")
            .and_then(Value::as_f64)
            .ok_or("budgets.set needs amountUsd")?;
        let warning = input
            .get("warningPercent")
            .and_then(Value::as_f64)
            .unwrap_or(DEFAULT_WARNING_PERCENT);
        let rule = BudgetRule::new(period, amount, warning);
        rule.validate()?;
        store.set_usage_budget(&target, Some(rule))?;
    }
    let overview = store.usage_budget_overview(bots, now)?;
    let status = match &target {
        BudgetTarget::Global => overview.global.clone(),
        BudgetTarget::Bot { id, .. } => overview
            .bot_effective
            .get(id)
            .and_then(|view| view.override_status.clone()),
    };
    Ok(json!({
        "target": target,
        "status": status,
        "budgets": budget_overview_json(&overview),
    }))
}
pub(super) fn worktree_json(tree: &native_code_core::git::Worktree) -> Value {
    json!({"path":tree.path,"branch":tree.branch,"head":tree.head,"main":tree.main,"missing":tree.missing})
}
pub(super) fn session_id(input: &Value, key: &str, store: &Database) -> Result<i64, String> {
    match input.get(key) {
        Some(Value::String(id)) => locked(store)?.resolve_session_id(id),
        Some(value) => value.as_i64().ok_or_else(|| format!("Provide {key}")),
        None => Err(format!("Provide {key}")),
    }
}
