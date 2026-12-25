//! External (MCP grant) Bot actions. Calls arrive with session 0, which no Bot
//! chat ever has, so the shared receipt maps and receipt keys never collide
//! with a Bot's own app-access bookkeeping. Project allowlists come from the
//! user's known projects, not from a caller Bot's assignments.
use super::host::{
    Effect, apply_mono_fields, bounded, categories_view, category_view, fingerprint,
    input_category, mono_view, text,
};
use super::*;
use native_code_core::{
    external_bridge as external,
    mono::{bridge::Call, cards, diary, files, habits},
};
use serde_json::{Value, json};

/// Validates requested projects against the user's known projects and resolves
/// them to their canonical paths. A new Bot starts without projects unless the
/// caller assigns them explicitly.
fn external_projects(input: &Value, known: &[String]) -> Result<Vec<String>, String> {
    let Some(requested) = input.get("projects").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut chosen = Vec::new();
    for path in requested {
        let requested = path.as_str().ok_or("projects must be project paths")?;
        let allowed = known
            .iter()
            .find(|p| native_code_core::files::path_key(p) == native_code_core::files::path_key(requested))
            .ok_or_else(|| {
                format!("Project is not a known Native Code project; open it in the app first: {requested}")
            })?;
        chosen.push(allowed.clone());
    }
    Ok(chosen)
}

impl Monos {
    #[cfg(test)]
    pub(crate) fn external_chat_view(&self, id: &str) -> Option<Entity<Conversation>> {
        self.chats.get(id).cloned()
    }

    fn known_projects(&self, cx: &App) -> Vec<String> {
        self.owner
            .upgrade()
            .map(|owner| owner.read(cx).known_projects())
            .unwrap_or_default()
    }

    /// Entry point for external `bots.*` calls, forwarded by the Shell. Mirrors
    /// `app_call`'s receipt flow without a Bot caller authorization.
    pub(crate) fn external_call(&mut self, call: Call, cx: &mut Context<Self>) {
        debug_assert_eq!(call.session, external::EXTERNAL_SESSION);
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
            "mono-app-receipt:{}:{}",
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
            let _ = this.update_in(cx, |this, window, cx| match stored {
                Ok(None) => this.external_dispatch(call, window, cx),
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
            });
        })
        .detach();
    }

    fn external_dispatch(&mut self, call: Call, _window: &mut Window, cx: &mut Context<Self>) {
        let action = call.action.clone();
        let input = call.input.clone();
        let known = self.known_projects(cx);
        let bot_id = || input["id"].as_str().unwrap_or_default().to_owned();
        let result: Result<Value, String> = match action.as_str() {
            "bots.list" => {
                let include = input["includeArchived"].as_bool().unwrap_or(false);
                let monos: Vec<_> = self
                    .roster
                    .monos
                    .iter()
                    .filter(|m| include || !m.archived)
                    .map(|m| {
                        let mut view = mono_view(m, &self.roster);
                        let busy = self.bot_busy(&m.id, cx);
                        view["busy"] = json!(busy);
                        view
                    })
                    .collect();
                Ok(json!({
                    "count": monos.len(),
                    "monos": monos,
                    "categories": categories_view(&self.roster),
                }))
            }
            "bots.read" => self
                .roster
                .get(&bot_id())
                .map(|m| mono_view(m, &self.roster))
                .ok_or_else(|| "Bot not found".into()),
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
                // The id derives from the request ID, so a retry after a lost
                // receipt returns the same Bot instead of creating a duplicate.
                let id = files::content_hash(&format!("mono-create:external:{}", call.request_id))
                    [..32]
                    .to_owned();
                if let Some(existing) = self.roster.get(&id) {
                    let view = mono_view(existing, &self.roster);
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
                let projects = match external_projects(&input, &known) {
                    Ok(projects) => projects,
                    Err(error) => {
                        self.finish_call(call, Err(error), cx);
                        return;
                    }
                };
                let index = self.roster.monos.len();
                self.roster.create(projects);
                let mut created = self.roster.monos[index].clone();
                created.id = id.clone();
                if let Err(error) = apply_mono_fields(&mut created, &input, &known, category) {
                    self.roster.monos.pop();
                    self.finish_call(call, Err(error), cx);
                    return;
                }
                self.roster.monos[index] = created;
                let view = mono_view(&self.roster.monos[index], &self.roster);
                self.save(cx);
                self.ensure_chat(&id, cx);
                self.finish_call(call, Ok(view), cx);
                return;
            }
            "bots.update" => {
                let target_id = bot_id();
                let Some(existing) = self.roster.get(&target_id).cloned() else {
                    self.finish_call(call, Err("Bot not found".into()), cx);
                    return;
                };
                if input.get("projects").is_some()
                    && let Err(error) = external_projects(&input, &known)
                {
                    self.finish_call(call, Err(error), cx);
                    return;
                }
                let category = match input_category(&self.roster, &input) {
                    Ok(category) => category,
                    Err(error) => {
                        self.finish_call(call, Err(error), cx);
                        return;
                    }
                };
                let mut updated = existing;
                if let Err(error) = apply_mono_fields(&mut updated, &input, &known, category) {
                    self.finish_call(call, Err(error), cx);
                    return;
                }
                if let Some(slot) = self.roster.get_mut(&target_id) {
                    *slot = updated;
                }
                let view = self
                    .roster
                    .get(&target_id)
                    .map(|m| mono_view(m, &self.roster))
                    .unwrap_or(Value::Null);
                self.save(cx);
                self.configure_chat(&target_id, cx);
                self.finish_call(call, Ok(view), cx);
                return;
            }
            "bots.archive" | "bots.restore" => {
                let target_id = bot_id();
                if self.roster.get(&target_id).is_none() {
                    self.finish_call(call, Err("Bot not found".into()), cx);
                    return;
                }
                self.archive_mono(&target_id, action == "bots.archive", cx);
                let view = self
                    .roster
                    .get(&target_id)
                    .map(|m| mono_view(m, &self.roster))
                    .unwrap_or(Value::Null);
                self.finish_call(call, Ok(view), cx);
                return;
            }
            "bots.send" => {
                let id = bot_id();
                let Some(mono) = self.roster.get(&id).cloned() else {
                    self.finish_call(call, Err("Bot not found".into()), cx);
                    return;
                };
                if mono.archived {
                    self.finish_call(
                        call,
                        Err("This Bot is archived; restore it before messaging it".into()),
                        cx,
                    );
                    return;
                }
                if let Some(block) = self.budget_block_for(Some(&id)) {
                    self.finish_call(call, Err(block.message), cx);
                    return;
                }
                let body = match text(&input, "text", 240_000) {
                    Ok(body) => body,
                    Err(error) => {
                        self.finish_call(call, Err(error), cx);
                        return;
                    }
                };
                self.enqueue_from(&id, body, Vec::new(), false, true, cx);
                self.ensure_chat(&id, cx);
                self.finish_call(call, Ok(json!({"id": id, "queued": true})), cx);
                return;
            }
            "bots.chat" => {
                let id = bot_id();
                let Some(mono) = self.roster.get(&id).cloned() else {
                    self.finish_call(call, Err("Bot not found".into()), cx);
                    return;
                };
                let Some(session) = mono.session_id else {
                    self.finish_call(
                        call,
                        Err("This Bot has no conversation yet; send it a message with bots_send first".into()),
                        cx,
                    );
                    return;
                };
                let view = self.chats.get(&id).cloned();
                let busy = view.as_ref().is_some_and(|v| v.read(cx).busy);
                let draft = view.as_ref().is_some_and(|v| v.read(cx).has_saved_draft());
                self.call_work(
                    call,
                    id,
                    move |store| {
                        let value =
                            locked(&store)?.app_conversation(session, &input, busy, draft)?;
                        Ok((value, Effect::None))
                    },
                    cx,
                );
                return;
            }
            "bots.cards.list" => {
                let id = bot_id();
                let Some(mono) = self.roster.get(&id).cloned() else {
                    self.finish_call(call, Err("Bot not found".into()), cx);
                    return;
                };
                let Some(session) = mono.session_id else {
                    self.finish_call(call, Ok(json!({"cards": []})), cx);
                    return;
                };
                let limit = bounded(&input, "limit", 30, 1, 100);
                let root = self.root.clone();
                let owner = id.clone();
                self.call_work(
                    call,
                    id,
                    move |store| {
                        let db = locked(&store)?;
                        let rows = db.load(session)?.rows;
                        let started: HashSet<String> = habits::load(&root, &owner)
                            .unwrap_or_default()
                            .into_iter()
                            .map(|h| h.id)
                            .collect();
                        let cards = cards::list_from_rows(&rows, &started, limit);
                        Ok((json!({"cards": cards}), Effect::None))
                    },
                    cx,
                );
                return;
            }
            "bots.cards.dismiss" => {
                let id = bot_id();
                let Some(mono) = self.roster.get(&id).cloned() else {
                    self.finish_call(call, Err("Bot not found".into()), cx);
                    return;
                };
                let Some(session) = mono.session_id else {
                    self.finish_call(call, Err("This Bot has no conversation yet".into()), cx);
                    return;
                };
                let card_id = input["cardId"].as_str().unwrap_or_default().to_owned();
                self.call_work(
                    call,
                    id,
                    move |store| {
                        let mut db = locked(&store)?;
                        let rows = db.load(session)?.rows;
                        match cards::dismiss_row(&rows, &card_id)? {
                            cards::CardDismiss::AlreadyDismissed => {
                                Ok((json!({"id": card_id, "dismissed": true}), Effect::None))
                            }
                            cards::CardDismiss::Dismissed { index, value } => {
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
                            if let Ok(mut db) = locked(&self.store) {
                                let _ = db.delete(session);
                            }
                        }
                        if self.active_room.as_deref() == Some(group.id.as_str()) {
                            self.active_room = None;
                            self.room_rows = None;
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
            "bots.diary.read" => {
                let id = bot_id();
                if self.roster.get(&id).is_none() {
                    self.finish_call(call, Err("Bot not found".into()), cx);
                    return;
                }
                let limit = bounded(&input, "limit", 20, 1, 50);
                let root = self.root.clone();
                let owner = id.clone();
                self.call_work(
                    call,
                    id,
                    move |_| {
                        let entries = diary::recent(&root, &owner, limit)?;
                        Ok((json!({"entries": entries}), Effect::None))
                    },
                    cx,
                );
                return;
            }
            _ => Err("Unknown external action".into()),
        };
        self.finish_call(call, result, cx);
    }
}
