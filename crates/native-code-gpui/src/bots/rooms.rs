//! Bot rooms: shared conversations with several Bots and the user. Rooms live
//! in the sidebar next to the Bots, keep a hidden transcript session, route
//! messages to the mentioned Bots or the leader, and attribute every reply to
//! its Bot with a Bloub avatar, name and colour.
use super::*;
use native_code_core::{
    bot::{
        BotGroup, Message, MessageRoom, RoomRequest, RoomRequestStatus, Roster, files,
        room::{self, MAX_GROUP_INSTRUCTIONS_CHARS, MAX_GROUP_MEMBERS},
    },
    time::now_ms,
    transcript::Row,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub(super) struct RoomEditor {
    pub(super) editing: Option<String>,
    pub(super) name: Entity<Input>,
    pub(super) instructions: Entity<Input>,
    pub(super) members: Vec<String>,
    pub(super) lead: Option<String>,
    pub(super) error: Option<String>,
    _subs: Vec<Subscription>,
}

fn parse_color(value: &str) -> Result<u32, String> {
    let hex = value.trim().strip_prefix('#').unwrap_or(value);
    u32::from_str_radix(hex, 16)
        .ok()
        .filter(|color| hex.len() == 6 && *color <= 0xffffff)
        .ok_or_else(|| "color must be a hex color like #4f8ef7".into())
}

/// A room as the app actions report it: identity, members, leader, shared
/// instructions and transcript handle, without dumping full request history.
pub(super) fn group_view(roster: &Roster, group: &BotGroup) -> Value {
    let members: Vec<Value> = group
        .members(roster)
        .iter()
        .map(|bot| {
            json!({
                "id": bot.id,
                "name": bot.name,
                "label": bot.label(),
                "mascot": bot.mascot,
                "color": format!("#{:06x}", bot.color),
                "lead": group.lead_bot_id.as_deref() == Some(bot.id.as_str()),
            })
        })
        .collect();
    json!({
        "id": group.id,
        "name": group.name,
        "mascot": group.mascot,
        "color": format!("#{:06x}", group.color),
        "botIds": group.bot_ids,
        "members": members,
        "leadBotId": group.lead_bot_id,
        "instructions": group.instructions,
        "sessionId": group.session_id,
        "createdAt": group.created_at,
        "activeRequests": group.requests.iter().filter(|r| r.active()).count(),
    })
}

/// Drops queued room turns when a room is deleted; replies in flight simply
/// find no room request and are ignored.
pub(super) fn purge_room_outbox(roster: &mut Roster, room_id: &str) {
    for bot in &mut roster.bots {
        bot.outbox.retain(|message| {
            message
                .room
                .as_ref()
                .is_none_or(|room| room.room_id != room_id)
        });
    }
}

pub(super) fn groups_view(roster: &Roster) -> Value {
    json!(
        roster
            .groups
            .iter()
            .map(|group| group_view(roster, group))
            .collect::<Vec<_>>()
    )
}

fn input_bot_ids(input: &Value) -> Vec<String> {
    input
        .get("botIds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn input_instructions(input: &Value) -> String {
    input
        .get("instructions")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn input_mascot(input: &Value) -> Option<&str> {
    input.get("mascot").and_then(Value::as_str)
}

fn input_color(input: &Value) -> Result<Option<u32>, String> {
    input
        .get("color")
        .and_then(Value::as_str)
        .map(parse_color)
        .transpose()
}

pub(super) fn create_group_from_input(
    roster: &mut Roster,
    input: &Value,
) -> Result<BotGroup, String> {
    let name = input["name"].as_str().unwrap_or_default();
    let bot_ids = input_bot_ids(input);
    let lead = input
        .get("leadBotId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|lead| !lead.is_empty());
    let mut group = roster.create_group(
        name,
        &bot_ids,
        lead,
        &input_instructions(input),
        input_mascot(input),
        input_color(input)?,
    )?;
    // A room's Bloub avatar borrows the first member's look unless chosen.
    let needs_mascot = input.get("mascot").is_none();
    let needs_color = input.get("color").is_none();
    if needs_mascot || needs_color {
        let look = group
            .bot_ids
            .first()
            .and_then(|id| roster.get(id))
            .map(|first| (first.mascot.clone(), first.color));
        if let Some((mascot, color)) = look {
            if needs_mascot {
                group.mascot = mascot;
            }
            if needs_color {
                group.color = color;
            }
            if let Some(slot) = roster.group_mut(&group.id) {
                slot.mascot = group.mascot.clone();
                slot.color = group.color;
            }
        }
    }
    Ok(group)
}

pub(super) fn update_group_from_input(
    roster: &mut Roster,
    input: &Value,
) -> Result<BotGroup, String> {
    let target = input
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .or_else(|| input.get("name").and_then(Value::as_str))
        .ok_or("bots.groups.update needs id or name")?
        .to_owned();
    let name = input.get("name").and_then(Value::as_str);
    let bot_ids: Option<Vec<String>> = input
        .get("botIds")
        .and_then(Value::as_array)
        .map(|_| input_bot_ids(input));
    let lead = input.get("leadBotId").map(|value| {
        value
            .as_str()
            .map(str::trim)
            .filter(|lead| !lead.is_empty())
    });
    let instructions = input
        .get("instructions")
        .and_then(Value::as_str)
        .map(str::trim);
    roster.update_group(
        &target,
        name,
        bot_ids.as_deref(),
        lead,
        instructions,
        input_mascot(input),
        input_color(input)?,
    )
}

fn peer_look(value: &Value) -> (String, String, u32) {
    (
        value["from"]["name"].as_str().unwrap_or("Bot").to_owned(),
        value["from"]["mascot"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        value["from"]["color"].as_u64().unwrap_or(0) as u32,
    )
}

fn status_label(status: &str, delivery: &str) -> &'static str {
    match status {
        "working" if delivery == "steered" => "Steered",
        "working" => "Working",
        "replied" => "Replied",
        "failed" => "Failed",
        "stopped" => "Stopped",
        _ if delivery == "steered" => "Steered",
        _ if delivery == "failed" => "Failed",
        _ => "Queued",
    }
}

fn status_chip(status: &str, delivery: &str, card_id: &str, reduced: bool) -> AnyElement {
    let label = status_label(status, delivery);
    let display = if status == "working" && delivery == "steered" {
        "steered"
    } else if status == "queued" && delivery == "failed" {
        "failed"
    } else {
        status
    };
    let semantic = crate::status::State::from_status_slug(display);
    let wrapper = card_id.to_owned();
    let slug = display.to_owned();
    div()
        .debug_selector(move || format!("room-card-status-{wrapper}-{slug}"))
        .flex_shrink_0()
        .child(
            crate::status::chip_labeled(
                SharedString::from(format!("room-status-dot-{card_id}")),
                semantic,
                label,
                reduced,
            )
            .text_size(px(10.))
            .font_weight(gpui::FontWeight::SEMIBOLD),
        )
        .into_any_element()
}

fn live_reply_text(rows: &[Row]) -> Option<String> {
    let start = rows
        .iter()
        .rposition(Row::is_prompt)
        .map_or(0, |index| index + 1);
    let mut text = String::new();
    for row in &rows[start..] {
        if row.role != "assistant" {
            continue;
        }
        if row.first && !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&row.text);
    }
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.chars().take(4000).collect())
}

/// Reconciles every request of `group` against `rows` in memory, returning
/// the card rows that changed (or were appended) so they can be written in
/// order through the session's write queue.
fn reconcile_room_cards(rows: &mut Vec<Row>, group: &BotGroup) -> Vec<(usize, Row)> {
    let mut cards: HashMap<String, usize> = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        if row.role != "bot-card" {
            continue;
        }
        let id = serde_json::from_str::<Value>(&row.text)
            .ok()
            .and_then(|value| value["id"].as_str().map(str::to_owned));
        if let Some(id) = id {
            cards.entry(id).or_insert(index);
        }
    }
    let mut writes = Vec::new();
    for request in &group.requests {
        let card = request.card_value(&group.name);
        let Some(id) = card["id"].as_str().map(str::to_owned) else {
            continue;
        };
        let row = Row {
            role: "bot-card".into(),
            text: card.to_string(),
            first: true,
            sent_at: card["sentAt"].as_u64(),
        };
        match cards.get(&id).copied() {
            Some(index) => {
                let current: Option<Value> = serde_json::from_str(&rows[index].text).ok();
                if current.as_ref() != Some(&card) {
                    rows[index] = row.clone();
                    writes.push((index, row));
                }
            }
            None => {
                let start = rows.len();
                rows.push(row.clone());
                cards.insert(id, start);
                writes.push((start, row));
            }
        }
    }
    writes
}

impl Bots {
    /// Public entry from the sidebar: shows the room in the main pane.
    pub(crate) fn open_room(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(group) = self.roster.group(id).cloned() else {
            return;
        };
        self.settings = None;
        self.route = None;
        self.profile = None;
        self.picker = None;
        self.menu = None;
        self.room_editor = None;
        self.room_delete = None;
        self.room_error = None;
        if self.active_room.as_deref() != Some(group.id.as_str()) {
            self.room_rows = None;
            self.room_loading = None;
        }
        self.active_room = Some(group.id.clone());
        self.ensure_room_session(&group.id, cx);
        self.sync_room_cards(&group.id, cx);
        self.reconcile_room_requests(&group.id, cx);
        self.load_room_rows(&group.id, cx);
        for bot in &group.bot_ids {
            self.ensure_chat(bot, cx);
        }
        window.focus(&self.room_composer.focus_handle(cx), cx);
        self.changed(cx);
    }

    /// Creates the hidden transcript session lazily, on first use. Creation
    /// runs off the UI thread; while it is pending this returns `None`.
    pub(super) fn ensure_room_session(
        &mut self,
        room_id: &str,
        cx: &mut Context<Self>,
    ) -> Option<i64> {
        let group = self.roster.group(room_id).cloned()?;
        if let Some(session) = group.session_id {
            if !self.roster.hidden_sessions.contains(&session) {
                self.roster.hidden_sessions.push(session);
            }
            return Some(session);
        }
        if self.room_creating.as_deref() == Some(room_id) {
            return None;
        }
        let cwd = self.root.join("rooms").join(&group.id).join("workspace");
        if let Err(error) = std::fs::create_dir_all(&cwd) {
            let message = format!("Cannot create room workspace: {error}");
            self.error = Some(message.clone());
            if self.active_room.as_deref() == Some(room_id) {
                self.room_error = Some(message);
            }
            return None;
        }
        let provider = self
            .prefs
            .default_provider
            .as_deref()
            .and_then(Kind::parse)
            .unwrap_or(Kind::Codex);
        let cwd = cwd.to_string_lossy().into_owned();
        let name = group.name.clone();
        let store = self.store.clone();
        let cleanup_store = self.store.clone();
        self.room_creating = Some(room_id.to_owned());
        let created = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            let session = db.create(provider.id(), &cwd)?;
            db.title(session.id, &name)?;
            Ok::<_, String>(session.id)
        });
        let room = room_id.to_owned();
        cx.spawn(async move |this, cx| {
            let result = created.await;
            let mut orphan = None;
            let _ = this.update(cx, |this, cx| {
                if this.room_creating.as_deref() == Some(room.as_str()) {
                    this.room_creating = None;
                }
                match result {
                    Ok(session) => {
                        if this.roster.group(&room).is_none() {
                            orphan = Some(session);
                            if this.active_room.as_deref() == Some(room.as_str()) {
                                this.active_room = None;
                                this.room_rows = None;
                                this.room_loading = None;
                            }
                            return;
                        }
                        if let Some(slot) = this.roster.group_mut(&room) {
                            slot.session_id = Some(session);
                        }
                        if !this.roster.hidden_sessions.contains(&session) {
                            this.roster.hidden_sessions.push(session);
                        }
                        this.save(cx);
                        this.sync_room_cards(&room, cx);
                        if this.active_room.as_deref() == Some(room.as_str()) {
                            this.load_room_rows(&room, cx);
                        }
                    }
                    Err(error) => {
                        this.error = Some(error.clone());
                        if this.active_room.as_deref() == Some(room.as_str()) {
                            this.room_error = Some(error);
                        }
                        cx.notify();
                    }
                }
            });
            if let Some(session) = orphan {
                let deleted = cx
                    .background_executor()
                    .spawn(async move {
                        let mut db = locked(&cleanup_store)?;
                        db.delete(session)
                    })
                    .await;
                if let Err(error) = deleted {
                    let message = format!("Could not clean up room session: {error}");
                    let _ = this.update(cx, |this, cx| {
                        this.error = Some(message.clone());
                        if this.active_room.as_deref() == Some(room.as_str()) {
                            this.room_error = Some(message);
                        }
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        None
    }
    fn load_room_rows(&mut self, room_id: &str, cx: &mut Context<Self>) {
        let Some(session) = self
            .roster
            .group(room_id)
            .and_then(|group| group.session_id)
        else {
            return;
        };
        if self.room_rows.as_ref().is_some_and(|(id, _)| id == room_id)
            || self.room_loading.as_deref() == Some(room_id)
        {
            return;
        }
        self.room_loading = Some(room_id.to_owned());
        let slot: Arc<Mutex<Option<Result<Vec<Row>, String>>>> = Arc::new(Mutex::new(None));
        let filled = slot.clone();
        let queue = self.room_writers.queue(session);
        queue.enqueue(move |db| {
            let loaded = db.load(session).map(|transcript| transcript.rows);
            if let Ok(mut slot) = filled.lock() {
                *slot = Some(loaded);
            }
            Ok(())
        });
        let room = room_id.to_owned();
        let waiting = room_id.to_owned();
        queue.drive(cx, move |this, result, will_retry, cx| {
            if let Err(error) = result {
                if this.room_loading.as_deref() != Some(waiting.as_str()) || will_retry {
                    return;
                }
                this.room_loading = None;
                this.error = Some(error.to_owned());
                if this.active_room.as_deref() == Some(waiting.as_str()) {
                    this.room_rows = Some((waiting.clone(), Vec::new()));
                }
                cx.notify();
                return;
            }
            let loaded = slot.lock().ok().and_then(|mut slot| slot.take());
            let Some(loaded) = loaded else {
                return;
            };
            if this.room_loading.as_deref() != Some(room.as_str()) {
                return;
            }
            this.room_loading = None;
            if this.active_room.as_deref() != Some(room.as_str()) {
                return;
            }
            match loaded {
                Ok(rows) => {
                    this.room_rows = Some((room.clone(), rows));
                    this.sync_room_cards(&room, cx);
                }
                Err(error) => {
                    this.error = Some(error);
                    this.room_rows = Some((room.clone(), Vec::new()));
                }
            }
            cx.notify();
        });
    }
    fn append_room_row(
        &mut self,
        room_id: &str,
        row: Row,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let session = self
            .roster
            .group(room_id)
            .and_then(|group| group.session_id)
            .ok_or("Room transcript is unavailable")?;
        let Some((_, rows)) = self.room_rows.as_mut().filter(|(id, _)| id == room_id) else {
            return Err("The room history is still loading; try again in a moment".into());
        };
        let start = rows.len();
        rows.push(row.clone());
        self.queue_room_rows(session, vec![(start, row)], cx);
        cx.notify();
        Ok(())
    }
    /// Queues row writes for one room session and reports failures on the room.
    fn queue_room_rows(&mut self, session: i64, writes: Vec<(usize, Row)>, cx: &mut Context<Self>) {
        if writes.is_empty() {
            return;
        }
        let queue = self.room_writers.queue(session);
        for (index, row) in writes {
            queue.write_rows(session, index, vec![row]);
        }
        self.drive_room_writes(queue, cx);
    }
    fn drive_room_writes(&mut self, queue: crate::runtime::RowWriteQueue, cx: &mut Context<Self>) {
        queue.drive(cx, |this, result, _, cx| match result {
            Ok(()) => {
                if this
                    .room_error
                    .as_deref()
                    .is_some_and(|error| error.starts_with("Could not save the room: "))
                {
                    this.room_error = None;
                    cx.notify();
                }
            }
            Err(error) => {
                let message = format!("Could not save the room: {error}");
                if this.active_room.is_some() {
                    if this.room_error.as_deref() != Some(message.as_str()) {
                        this.room_error = Some(message);
                        cx.notify();
                    }
                } else if this.error.as_deref() != Some(message.as_str()) {
                    this.error = Some(message);
                }
            }
        });
    }
    /// Reconciles every persisted room request with its transcript card. Missing
    /// cards are appended and changed statuses/replies are patched, so the
    /// shared transcript converges after reloads and retries.
    pub(super) fn sync_room_cards(&mut self, room_id: &str, cx: &mut Context<Self>) {
        let Some(group) = self.roster.group(room_id).cloned() else {
            return;
        };
        let Some(session) = group.session_id else {
            return;
        };
        if self.active_room.as_deref() == Some(room_id) {
            if let Some((_, rows)) = self.room_rows.as_mut().filter(|(id, _)| id == room_id) {
                let writes = reconcile_room_cards(rows, &group);
                if !writes.is_empty() {
                    self.queue_room_rows(session, writes, cx);
                    cx.notify();
                }
                return;
            }
            // Rows are still loading; the load completion reconciles the cards.
            return;
        }
        // Rooms that are not shown keep the stored transcript as their source
        // of truth and reconcile on the session's own write queue.
        let queue = self.room_writers.queue(session);
        queue.enqueue(move |db| {
            let mut rows = db.load(session)?.rows;
            for (index, row) in reconcile_room_cards(&mut rows, &group) {
                db.write_rows(session, index, std::slice::from_ref(&row))?;
            }
            Ok(())
        });
        self.drive_room_writes(queue, cx);
    }
    /// A Working request with no turn in flight after load belongs to an
    /// interrupted run: settle it instead of leaving the room waiting forever.
    fn reconcile_room_requests(&mut self, room_id: &str, cx: &mut Context<Self>) {
        let Some(group) = self.roster.group(room_id).cloned() else {
            return;
        };
        let stale: Vec<(String, String)> = group
            .requests
            .iter()
            .filter(|request| request.status == RoomRequestStatus::Working)
            .filter(|request| {
                !self.inflight.contains_key(&request.bot_id)
                    && self
                        .chats
                        .get(&request.bot_id)
                        .is_none_or(|chat| !chat.read(cx).busy)
            })
            .map(|request| (request.message_id.clone(), request.bot_id.clone()))
            .collect();
        if stale.is_empty() {
            return;
        }
        let now = now_ms();
        if let Some(slot) = self.roster.group_mut(room_id) {
            for (message_id, bot_id) in &stale {
                if let Some(request) = slot.request_for_mut(message_id, bot_id) {
                    request.status = RoomRequestStatus::Failed;
                    request.error = Some("The Bot stopped before replying to the room.".into());
                    request.replied_at = Some(now);
                }
            }
            room::trim_group_requests(slot);
        }
        self.save(cx);
        self.sync_room_cards(room_id, cx);
    }
    fn set_room_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.room_error = error;
        cx.notify();
    }

    /// Sends the composer text to the room: persists the user's message in the
    /// room transcript, routes it to the mentioned Bots or the leader and
    /// queues one internal turn per recipient with the room instructions.
    pub(super) fn submit_room_message(&mut self, cx: &mut Context<Self>) {
        let Some(room_id) = self.active_room.clone() else {
            return;
        };
        let text = self.room_composer.read(cx).content.trim().to_owned();
        if text.is_empty() {
            return;
        }
        let Some(group) = self.roster.group(&room_id).cloned() else {
            return;
        };
        if self.ensure_room_session(&room_id, cx).is_none() {
            self.set_room_error(
                Some("The room is opening; try again in a moment".into()),
                cx,
            );
            return;
        }
        let route = match room::route_message(&group, &self.roster, &text) {
            Ok(route) => route,
            Err(error) => {
                self.set_room_error(Some(error), cx);
                return;
            }
        };
        let mut budget_errors = Vec::new();
        let allowed_targets: Vec<String> = route
            .targets
            .iter()
            .filter(|bot_id| match self.budget_block_for(Some(bot_id)) {
                Some(block) => {
                    budget_errors.push(block.message);
                    false
                }
                None => true,
            })
            .cloned()
            .collect();
        if allowed_targets.is_empty() && !budget_errors.is_empty() {
            self.set_room_error(Some(budget_errors.remove(0)), cx);
            return;
        }
        let mut room_errors = Vec::new();
        if !route.unknown.is_empty() {
            room_errors.push(format!(
                "Ignored unknown mentions: {}",
                route
                    .unknown
                    .iter()
                    .map(|name| format!("@{name}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        room_errors.extend(budget_errors);
        self.room_error = (!room_errors.is_empty()).then(|| room_errors.join(" · "));
        let now = now_ms();
        let message_id = bot::new_id();
        let member_names: Vec<String> = group
            .members(&self.roster)
            .iter()
            .map(|bot| bot.label())
            .collect();
        let instructions = group.instructions.clone();
        let user_row = Row {
            role: "user".into(),
            text: text.clone(),
            first: true,
            sent_at: Some(now),
        };
        if let Err(error) = self.append_room_row(&room_id, user_row, cx) {
            self.set_room_error(Some(error), cx);
            return;
        }
        self.room_composer
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        let mode = if self.room_steer {
            native_code_core::delivery::SendMode::Steer
        } else {
            native_code_core::delivery::SendMode::Queue
        };
        let mut targets = Vec::new();
        for bot_id in &allowed_targets {
            let Some(bot) = self.roster.get(bot_id).cloned() else {
                continue;
            };
            if bot.archived {
                continue;
            }
            self.ensure_chat(bot_id, cx);
            let outbox_id = format!(
                "room-{}",
                &files::content_hash(&format!(
                    "room-message:{}:{}:{}",
                    room_id, message_id, bot_id
                ))[..32]
            );
            let message = Message {
                id: outbox_id,
                text: text.clone(),
                sent_at: Some(now),
                internal: true,
                unattended: false,
                error: None,
                attachments: Vec::new(),
                delegation: None,
                room: Some(MessageRoom {
                    room_id: room_id.clone(),
                    room_name: group.name.clone(),
                    message_id: message_id.clone(),
                    hop: 1,
                    instructions: instructions.clone(),
                    members: member_names.clone(),
                }),
                thread: None,
                mode,
                delivery: native_code_core::delivery::DeliveryStatus::Queued,
                telegram: None,
            };
            let (planned, _) = self.plan_bot_delivery(bot_id, MAIN_THREAD, &message, cx);
            let request = RoomRequest {
                room_id: room_id.clone(),
                message_id: message_id.clone(),
                bot_id: bot_id.clone(),
                from: native_code_core::bot::delegation::DelegationPeer::of(&bot),
                text: text.clone(),
                status: RoomRequestStatus::Queued,
                reply: None,
                error: None,
                hop: 1,
                sent_at: now,
                started_at: None,
                replied_at: None,
                mode,
                delivery: planned,
            };
            if let Some(slot) = self.roster.group_mut(&room_id) {
                slot.requests.push(request);
                room::trim_group_requests(slot);
            }
            if let Some(slot) = self.roster.get_mut(bot_id) {
                slot.outbox.push(message);
            }
            self.configure_chat(bot_id, cx);
            targets.push(bot_id.clone());
        }
        self.sync_room_cards(&room_id, cx);
        self.save(cx);
        for target in targets {
            self.dispatch(&target, cx);
        }
        self.room_scroll.scroll_to_bottom();
        cx.notify();
    }

    /// Marks a room request working as its Bot's turn starts or steers.
    pub(super) fn mark_room_dispatched(
        &mut self,
        bot_id: &str,
        message: &Message,
        delivery: native_code_core::delivery::DeliveryStatus,
        cx: &mut Context<Self>,
    ) {
        let Some(room) = &message.room else {
            return;
        };
        let room_id = room.room_id.clone();
        let message_id = room.message_id.clone();
        let now = now_ms();
        let mut changed = false;
        if let Some(group) = self.roster.group_mut(&room_id)
            && let Some(request) = group.request_for_mut(&message_id, bot_id)
        {
            request.status = RoomRequestStatus::Working;
            request.started_at.get_or_insert(now);
            request.error = None;
            request.replied_at = None;
            request.delivery = delivery;
            request.mode = message.mode;
            changed = true;
        }
        if changed {
            self.save(cx);
            self.sync_room_cards(&room_id, cx);
        }
    }
    /// A steered room message replaces this Bot's still-working request in the
    /// same room so only the newest message receives the final reply.
    pub(super) fn supersede_room(
        &mut self,
        bot_id: &str,
        message: &Message,
        cx: &mut Context<Self>,
    ) {
        let Some(room) = &message.room else {
            return;
        };
        let now = now_ms();
        let mut changed = false;
        if let Some(group) = self.roster.group_mut(&room.room_id) {
            for request in &mut group.requests {
                if request.bot_id == bot_id
                    && request.status == RoomRequestStatus::Working
                    && request.message_id != room.message_id
                {
                    request.status = RoomRequestStatus::Stopped;
                    request.delivery = native_code_core::delivery::DeliveryStatus::Failed;
                    request.error = Some("Superseded by a newer steered message.".into());
                    request.replied_at = Some(now);
                    changed = true;
                }
            }
        }
        if changed {
            self.save(cx);
            self.sync_room_cards(&room.room_id, cx);
        }
    }

    /// Rejects a room message that exceeds the finite hop bound instead of
    /// dispatching it. Automatic room replies never enqueue another turn.
    pub(super) fn reject_room_hop(
        &mut self,
        bot_id: &str,
        message: &Message,
        cx: &mut Context<Self>,
    ) {
        let Some(room) = &message.room else {
            return;
        };
        if room::hop_allowed(room.hop) {
            return;
        }
        let room_id = room.room_id.clone();
        let message_id = room.message_id.clone();
        let now = now_ms();
        if let Some(bot) = self.roster.get_mut(bot_id) {
            bot.outbox.retain(|queued| queued.id != message.id);
        }
        if let Some(group) = self.roster.group_mut(&room_id)
            && let Some(request) = group.request_for_mut(&message_id, bot_id)
        {
            request.status = RoomRequestStatus::Failed;
            request.delivery = native_code_core::delivery::DeliveryStatus::Failed;
            request.error = Some(format!(
                "Room chain limit reached ({} hops)",
                room::MAX_ROOM_HOPS
            ));
            request.replied_at = Some(now);
        }
        self.save(cx);
        self.sync_room_cards(&room_id, cx);
        self.changed(cx);
    }

    /// Called when a Bot's turn settles: posts its answer into the room
    /// transcript as a room-message card attributed to that Bot. Never wakes
    /// or re-dispatches another Bot, so automatic replies cannot loop.
    pub(super) fn finish_room_turn(
        &mut self,
        bot_id: &str,
        had_inflight: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((room_id, message_id)) = self.roster.groups.iter().find_map(|group| {
            group
                .requests
                .iter()
                .rev()
                .find(|request| {
                    request.bot_id == bot_id && request.status == RoomRequestStatus::Working
                })
                .map(|request| (group.id.clone(), request.message_id.clone()))
        }) else {
            return;
        };
        let Some(view) = self.chats.get(bot_id).cloned() else {
            return;
        };
        if !view.read(cx).bot_history_ready() {
            return;
        }
        let now = now_ms();
        let mut reply = None;
        let mut error = None;
        let status = if !had_inflight {
            error = Some("The Bot stopped before replying to the room.".to_owned());
            RoomRequestStatus::Failed
        } else {
            let (ok, outcome) = view.read(cx).bot_outcome_status();
            if !ok {
                if outcome.starts_with("Stopped") {
                    RoomRequestStatus::Stopped
                } else {
                    let line = native_code_core::response::limit(outcome.trim(), 400);
                    error = Some(if line.trim().is_empty() {
                        "Room reply failed".into()
                    } else {
                        line
                    });
                    RoomRequestStatus::Failed
                }
            } else {
                let answer = {
                    let rows = view.read(cx).bot_rows(cx);
                    if rows
                        .iter()
                        .rev()
                        .any(|row| row.role == "assistant" && !row.text.trim().is_empty())
                    {
                        native_code_core::response::limit(
                            &native_code_core::response::final_prose(rows),
                            16_000,
                        )
                    } else {
                        String::new()
                    }
                };
                if answer.trim().is_empty() {
                    error = Some("The Bot replied without text.".into());
                    RoomRequestStatus::Failed
                } else {
                    reply = Some(answer);
                    RoomRequestStatus::Replied
                }
            }
        };
        if let Some(group) = self.roster.group_mut(&room_id)
            && let Some(request) = group.request_for_mut(&message_id, bot_id)
        {
            request.status = status;
            request.delivery = if status == RoomRequestStatus::Replied {
                native_code_core::delivery::DeliveryStatus::Delivered
            } else {
                native_code_core::delivery::DeliveryStatus::Failed
            };
            request.reply = reply;
            request.error = error;
            request.replied_at = Some(now);
        }
        self.save(cx);
        self.sync_room_cards(&room_id, cx);
        if self.active_room.as_deref() == Some(room_id.as_str()) {
            self.room_scroll.scroll_to_bottom();
        }
    }

    /// Stops one Bot inside the active room without stopping its peers. A
    /// queued room message is cancelled even if the Bot is busy with unrelated
    /// work; only a running room turn stops the Bot's own conversation.
    pub(super) fn stop_room_bot(&mut self, room_id: &str, bot_id: &str, cx: &mut Context<Self>) {
        let Some(group) = self.roster.group(room_id).cloned() else {
            return;
        };
        let request = group
            .requests
            .iter()
            .rev()
            .find(|request| request.bot_id == bot_id && request.active())
            .cloned();
        let busy = self
            .chats
            .get(bot_id)
            .is_some_and(|chat| chat.read(cx).busy);
        let running = request
            .as_ref()
            .is_some_and(|request| request.status == RoomRequestStatus::Working);
        if running && busy {
            if let Some(chat) = self.chats.get(bot_id).cloned() {
                chat.update(cx, |view, cx| view.bot_stop(cx));
            }
            cx.notify();
            return;
        }
        if busy && request.is_none() {
            if let Some(chat) = self.chats.get(bot_id).cloned() {
                chat.update(cx, |view, cx| view.bot_stop(cx));
            }
            cx.notify();
            return;
        }
        let Some(request) = request else {
            return;
        };
        // Queued (or settled without a running turn): remove the room message
        // from the Bot's outbox and settle the request as stopped right away.
        if let Some(bot) = self.roster.get_mut(bot_id) {
            bot.outbox.retain(|message| {
                message.room.as_ref().is_none_or(|room| {
                    room.room_id != room_id || room.message_id != request.message_id
                })
            });
        }
        if let Some(slot) = self.roster.group_mut(room_id)
            && let Some(record) = slot.request_for_mut(&request.message_id, bot_id)
        {
            record.status = RoomRequestStatus::Stopped;
            record.delivery = native_code_core::delivery::DeliveryStatus::Failed;
            record.replied_at = Some(now_ms());
        }
        self.save(cx);
        self.configure_chat(bot_id, cx);
        self.sync_room_cards(room_id, cx);
    }

    pub(super) fn open_room_editor(
        &mut self,
        room_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = room_id.and_then(|id| self.roster.group(id).cloned());
        let initial_name = group
            .as_ref()
            .map(|group| group.name.clone())
            .unwrap_or_default();
        let initial_instructions = group
            .as_ref()
            .map(|group| group.instructions.clone())
            .unwrap_or_default();
        let members = group
            .as_ref()
            .map(|group| group.bot_ids.clone())
            .unwrap_or_default();
        let lead = group.as_ref().and_then(|group| group.lead_bot_id.clone());
        let name = cx.new(|cx| {
            let mut field = Input::field("Room name", "Room name", content(0.45), cx);
            field.set_max_chars(bot::room::MAX_GROUP_NAME_CHARS);
            field.set_text(initial_name, cx);
            field
        });
        let instructions = cx.new(|cx| {
            let mut field = Input::habit_instructions(cx);
            field.set_placeholder(
                "Shared instructions for every Bot in this room (optional)",
                cx,
            );
            field.set_max_chars(MAX_GROUP_INSTRUCTIONS_CHARS);
            field.set_text(initial_instructions, cx);
            field
        });
        let subs = vec![
            cx.subscribe(&name, |_, _, _: &input::Changed, cx| cx.notify()),
            cx.subscribe(&instructions, |_, _, _: &input::Changed, cx| cx.notify()),
            cx.subscribe(&name, |this, _, _: &input::Submitted, cx| {
                this.save_room_editor(None, cx)
            }),
        ];
        let focus = name.read(cx).focus_handle(cx);
        self.settings = None;
        self.profile = None;
        self.menu = None;
        self.picker = None;
        self.room_delete = None;
        self.room_error = None;
        self.room_editor = Some(RoomEditor {
            editing: room_id.map(str::to_owned),
            name,
            instructions,
            members,
            lead,
            error: None,
            _subs: subs,
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn toggle_room_editor_member(&mut self, bot_id: &str, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.room_editor else {
            return;
        };
        editor.error = None;
        if let Some(index) = editor.members.iter().position(|id| id == bot_id) {
            editor.members.remove(index);
            if editor.lead.as_deref() == Some(bot_id) {
                editor.lead = None;
            }
        } else if editor.members.len() >= MAX_GROUP_MEMBERS {
            editor.error = Some(format!("A room can have at most {MAX_GROUP_MEMBERS} Bots"));
        } else {
            editor.members.push(bot_id.to_owned());
        }
        cx.notify();
    }

    pub(super) fn set_room_editor_lead(&mut self, bot_id: Option<&str>, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.room_editor else {
            return;
        };
        editor.error = None;
        editor.lead = match bot_id {
            Some(bot_id) if editor.members.iter().any(|id| id == bot_id) => Some(bot_id.to_owned()),
            _ => None,
        };
        cx.notify();
    }

    pub(super) fn save_room_editor(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(editor) = &self.room_editor else {
            return;
        };
        let editing = editor.editing.clone();
        let name = editor.name.read(cx).content.trim().to_owned();
        let instructions = editor.instructions.read(cx).content.trim().to_owned();
        let members = editor.members.clone();
        let lead = editor.lead.clone();
        let result = match &editing {
            Some(id) => self.roster.update_group(
                id,
                Some(&name),
                Some(&members),
                Some(lead.as_deref()),
                Some(&instructions),
                None,
                None,
            ),
            None => {
                let look = members
                    .first()
                    .and_then(|id| self.roster.get(id))
                    .map(|bot| (bot.mascot.clone(), bot.color));
                let (mascot, color) = match look {
                    Some((mascot, color)) => (Some(mascot), Some(color)),
                    None => (None, None),
                };
                self.roster.create_group(
                    &name,
                    &members,
                    lead.as_deref(),
                    &instructions,
                    mascot.as_deref(),
                    color,
                )
            }
        };
        match result {
            Ok(group) => {
                self.room_editor = None;
                self.room_error = None;
                let target = group.id.clone();
                if self.active_room.as_deref() != Some(target.as_str()) {
                    self.room_rows = None;
                    self.room_loading = None;
                }
                self.active_room = Some(target.clone());
                self.ensure_room_session(&target, cx);
                self.sync_room_cards(&target, cx);
                self.load_room_rows(&target, cx);
                self.save(cx);
                if let Some(window) = window {
                    window.focus(&self.room_composer.focus_handle(cx), cx);
                }
                self.changed(cx);
            }
            Err(error) => {
                if let Some(editor) = &mut self.room_editor {
                    editor.error = Some(error);
                }
                cx.notify();
            }
        }
    }

    pub(super) fn confirm_delete_room(&mut self, room_id: &str, cx: &mut Context<Self>) {
        let target = self
            .roster
            .group(room_id)
            .map(|group| group.id.clone())
            .unwrap_or_else(|| room_id.to_owned());
        let Ok(group) = self.roster.delete_group(&target) else {
            return;
        };
        purge_room_outbox(&mut self.roster, &group.id);
        if let Some(session) = group.session_id {
            self.roster.hidden_sessions.retain(|id| *id != session);
            let store = self.store.clone();
            cx.background_executor()
                .spawn(async move {
                    if let Ok(mut db) = locked(&store) {
                        let _ = db.delete(session);
                    }
                })
                .detach();
        }
        if self.active_room.as_deref() == Some(group.id.as_str()) {
            self.active_room = None;
            self.room_rows = None;
            self.room_loading = None;
            self.room_error = None;
        }
        self.room_editor = None;
        self.room_delete = None;
        self.save(cx);
        self.changed(cx);
    }

    /// "Rooms" section of the sidebar column, above the Bot categories. Rows
    /// are focusable, open on Enter/Space and edit on F10/right-click.
    pub(super) fn rooms_section(
        &mut self,
        query: &str,
        unread_only: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.prefs.bots {
            return div().into_any_element();
        }
        let query = query.trim().to_lowercase();
        let filtering = !query.is_empty() || unread_only;
        let rooms: Vec<BotGroup> = self
            .roster
            .groups
            .iter()
            .filter(|group| {
                !unread_only
                    && (query.is_empty()
                        || group.name.to_lowercase().contains(&query)
                        || group
                            .members(&self.roster)
                            .iter()
                            .any(|bot| bot.label().to_lowercase().contains(&query)))
            })
            .cloned()
            .collect();
        if filtering && rooms.is_empty() {
            return div().into_any_element();
        }
        let count_selector = "bot-rooms-count";
        let header = div()
            .debug_selector(|| "bot-rooms-header".into())
            .h(px(26.))
            .px_2()
            .mt(px(2.))
            .flex()
            .items_center()
            .gap_1p5()
            .text_size(px(11.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(content(0.5))
            .child(icon("message-multiple", 13.).text_color(content(0.45)))
            .child(div().flex_1().child("Rooms"))
            .child(
                div()
                    .debug_selector(move || count_selector.to_owned())
                    .font_weight(gpui::FontWeight::NORMAL)
                    .text_color(content(0.35))
                    .child(rooms.len().to_string()),
            )
            .child(
                icon_button("bot-room-new-button", "New room", "plus")
                    .debug_selector(|| "bot-room-new".into())
                    .size(px(22.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_room_editor(None, window, cx);
                    })),
            );
        let mut column = div()
            .debug_selector(|| "bot-rooms-section".into())
            .child(header);
        for group in rooms {
            column = column.child(self.room_row(&group, cx));
        }
        column.into_any_element()
    }

    fn room_row(&mut self, group: &BotGroup, cx: &mut Context<Self>) -> AnyElement {
        let id = group.id.clone();
        let open_id = id.clone();
        let edit_id = id.clone();
        let key_id = id.clone();
        let key_edit_id = id.clone();
        let context_id = id.clone();
        let active = self.active_room.as_deref() == Some(group.id.as_str());
        let members = group.members(&self.roster);
        let count = members.len();
        let working = members.iter().any(|bot| {
            self.chats
                .get(&bot.id)
                .is_some_and(|chat| chat.read(cx).busy)
        });
        let state = if working { "working" } else { "idle" };
        let label = format!(
            "Room {}, {count} {}",
            group.name,
            if count == 1 { "Bot" } else { "Bots" }
        );
        let subtitle = members
            .iter()
            .map(|bot| bot.label())
            .collect::<Vec<_>>()
            .join(", ");
        div()
            .id(SharedString::from(format!("bot-room-{id}")))
            .debug_selector({
                let id = id.clone();
                move || format!("bot-room-row-{id}")
            })
            .group("bot-room-row")
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(active)
            .focusable()
            .tab_stop(true)
            .focus_visible(|s| s.border_1().border_color(content(0.5)))
            .cursor_pointer()
            .h(px(40.))
            .px(px(6.))
            .rounded_md()
            .flex()
            .items_center()
            .gap_2()
            .border_1()
            .border_color(if active { content(0.1) } else { content(0.0) })
            .when(active, |d| d.bg(content(0.08)))
            .hover(|s| s.bg(content(0.05)))
            .child(
                div()
                    .size(px(24.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(content(0.055))
                    .border_1()
                    .border_color(content(0.1))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(avatar::avatar(&group.mascot, group.color, state, 18., true)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(px(16.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(if active { 0.95 } else { 0.78 }))
                            .child(group.name.clone()),
                    )
                    .when(!subtitle.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_size(px(10.))
                                .line_height(px(13.))
                                .text_color(content(0.38))
                                .child(subtitle),
                        )
                    }),
            )
            .when(working, |d| {
                d.child(div().size(px(6.)).rounded_full().bg(content(0.8)))
            })
            .child(
                icon_button("bot-room-edit-button", "Edit room", "pencil-edit")
                    .debug_selector({
                        let id = id.clone();
                        move || format!("bot-room-edit-{id}")
                    })
                    .size(px(22.))
                    .invisible()
                    .group_hover("bot-room-row", |s| s.visible())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.open_room_editor(Some(&edit_id), window, cx);
                    })),
            )
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    let key = event.keystroke.key.to_ascii_lowercase();
                    if key == "enter" || key == "space" {
                        this.open_room(&key_id, window, cx);
                        cx.stop_propagation();
                    } else if key == "f10" || key == "contextmenu" {
                        this.open_room_editor(Some(&key_edit_id), window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_room(&open_id, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    this.open_room_editor(Some(&context_id), window, cx);
                }),
            )
            .into_any_element()
    }

    fn room_topbar(&mut self, group: &BotGroup, cx: &mut Context<Self>) -> AnyElement {
        let members = group.members(&self.roster);
        let lead_name = group
            .lead_bot_id
            .as_deref()
            .and_then(|id| self.roster.get(id))
            .map(|bot| bot.label())
            .unwrap_or_else(|| "No leader".into());
        let active_count = group
            .requests
            .iter()
            .filter(|request| request.active())
            .count();
        let working = members.iter().any(|bot| {
            self.chats
                .get(&bot.id)
                .is_some_and(|chat| chat.read(cx).busy)
        }) || active_count > 0;
        let state = if working { "working" } else { "idle" };
        let instructions = group.instructions.trim().to_owned();
        let edit_id = group.id.clone();
        let delete_id = group.id.clone();
        let instructions_id = group.id.clone();

        let member_chips = members.iter().map(|bot| {
            let bot_id = bot.id.clone();
            let chat = self.chats.get(&bot.id).cloned();
            let state = chat
                .as_ref()
                .map(|view| view.read(cx).bot_state())
                .unwrap_or("idle");
            let busy = chat.as_ref().is_some_and(|view| view.read(cx).busy);
            let stopping = chat
                .as_ref()
                .is_some_and(|view| view.read(cx).bot_stopping());
            let active_request = group
                .requests
                .iter()
                .rev()
                .find(|request| request.bot_id == bot.id && request.active());
            let can_stop = busy
                || active_request
                    .is_some_and(|request| request.status == RoomRequestStatus::Queued);
            let stop_room = group.id.clone();
            let stop_bot = bot_id.clone();
            let word = if stopping {
                "Stopping"
            } else {
                crate::shell::bot_word(state)
            };
            div()
                .id(SharedString::from(format!("room-member-{bot_id}")))
                .debug_selector({
                    let bot_id = bot_id.clone();
                    move || format!("room-member-{bot_id}")
                })
                .flex()
                .items_center()
                .gap_1p5()
                .h(px(28.))
                .pl(px(4.))
                .pr(px(6.))
                .rounded_full()
                .border_1()
                .border_color(content(0.09))
                .bg(content(0.035))
                .child(avatar::avatar(&bot.mascot, bot.color, state, 20., false))
                .child(
                    div()
                        .max_w(px(120.))
                        .truncate()
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(content(0.85))
                        .child(bot.label()),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(if matches!(state, "waiting" | "blocked") {
                            status_warn()
                        } else if matches!(state, "thinking" | "working") {
                            content(0.7)
                        } else {
                            content(0.38)
                        })
                        .child(word),
                )
                .when(can_stop, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("room-stop-{stop_bot}")))
                            .debug_selector({
                                let bot_id = stop_bot.clone();
                                move || format!("room-stop-{bot_id}")
                            })
                            .role(Role::Button)
                            .aria_label(format!("Stop {}", bot.label()))
                            .focusable()
                            .tab_stop(true)
                            .cursor_pointer()
                            .size(px(20.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(content(0.08))
                            .hover(|s| s.bg(content(0.16)))
                            .child(icon("stop", 10.).text_color(content(0.85)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stop_room_bot(&stop_room, &stop_bot, cx);
                            })),
                    )
                })
                .into_any_element()
        });

        div()
            .debug_selector(|| "room-header".into())
            .flex_shrink_0()
            .border_b_1()
            .border_color(content(0.06))
            .bg(chat_surface())
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(54.))
                    .px_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(avatar::avatar(
                        &group.mascot,
                        group.color,
                        state,
                        32.,
                        false,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .debug_selector(|| "room-name".into())
                                    .truncate()
                                    .text_size(px(14.))
                                    .line_height(px(19.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(content(0.95))
                                    .child(group.name.clone()),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "room-subtitle".into())
                                    .truncate()
                                    .text_size(px(11.))
                                    .line_height(px(15.))
                                    .text_color(content(0.45))
                                    .child(format!(
                                        "{count} {} · Lead: {lead_name}{}",
                                        if members.is_empty() { "Bot" } else { "Bots" },
                                        if active_count > 0 {
                                            format!(" · {active_count} active")
                                        } else {
                                            String::new()
                                        },
                                        count = members.len(),
                                    )),
                            ),
                    )
                    .when(!instructions.is_empty(), |d| {
                        d.child(
                            div()
                                .id("room-instructions-chip")
                                .debug_selector(|| "room-instructions-chip".into())
                                .role(Role::Button)
                                .aria_label("Shared room instructions")
                                .focusable()
                                .tab_stop(true)
                                .cursor_pointer()
                                .h(px(24.))
                                .max_w(px(240.))
                                .px(px(8.))
                                .rounded_full()
                                .border_1()
                                .border_color(content(0.12))
                                .bg(content(0.05))
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_size(px(10.5))
                                .text_color(content(0.62))
                                .hover(|s| s.bg(content(0.1)).text_color(content(0.95)))
                                .child(icon("file-text", 11.).text_color(content(0.5)))
                                .child(div().truncate().child("Shared instructions"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_room_editor(Some(&instructions_id), window, cx);
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        icon_button("room-edit-button", "Edit room", "pencil-edit")
                            .debug_selector(|| "room-edit".into())
                            .size(px(28.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_room_editor(Some(&edit_id), window, cx);
                            })),
                    )
                    .child(
                        icon_button("room-delete-button", "Delete room", "trash")
                            .debug_selector(|| "room-delete-open".into())
                            .size(px(28.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.room_delete = Some(delete_id.clone());
                                cx.notify();
                            })),
                    ),
            )
            .when(!members.is_empty(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "room-members".into())
                        .px_4()
                        .pb_2()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .children(member_chips),
                )
            })
            .into_any_element()
    }

    fn room_empty_state(&mut self, group: &BotGroup, cx: &mut Context<Self>) -> AnyElement {
        let members = group.members(&self.roster);
        let lead_name = group
            .lead_bot_id
            .as_deref()
            .and_then(|id| self.roster.get(id))
            .map(|bot| bot.label());
        let copy = match &lead_name {
            Some(lead) => format!(
                "A shared room for {}. Mention a Bot with @name to direct a message; without mentions, {lead} answers.",
                members
                    .iter()
                    .map(|bot| bot.label())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            None => format!(
                "A shared room for {}. Mention a Bot with @name to direct a message, or choose a leader in the room settings.",
                members
                    .iter()
                    .map(|bot| bot.label())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        let instructions = group.instructions.trim().to_owned();
        let mention_chips = members.iter().map(|bot| {
            let handle = bot.label();
            let text = format!("@{handle} ");
            let label = format!("@{}", bot.label());
            div()
                .id(SharedString::from(format!("room-mention-{}", bot.id)))
                .debug_selector({
                    let id = bot.id.clone();
                    move || format!("room-mention-{id}")
                })
                .role(Role::Button)
                .aria_label(format!("Mention {label}"))
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .h(px(26.))
                .px(px(10.))
                .rounded_full()
                .border_1()
                .border_color(content(0.12))
                .bg(content(0.04))
                .flex()
                .items_center()
                .gap_1p5()
                .text_size(px(11.5))
                .text_color(content(0.72))
                .hover(|s| s.bg(content(0.09)).text_color(content(1.)))
                .child(avatar::avatar(&bot.mascot, bot.color, "idle", 16., true))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.room_composer.update(cx, |input, cx| {
                        let mut next = input.content.to_string();
                        if !next.is_empty() && !next.ends_with(char::is_whitespace) {
                            next.push(' ');
                        }
                        next.push_str(&text);
                        input.set_text(next, cx);
                    });
                    window.focus(&this.room_composer.read(cx).focus_handle(cx), cx);
                    cx.notify();
                }))
                .into_any_element()
        });
        div()
            .debug_selector(|| "room-empty".into())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px_6()
            .py_10()
            .gap_3()
            .child(avatar::avatar(
                &group.mascot,
                group.color,
                "idle",
                64.,
                false,
            ))
            .child(
                div()
                    .h(px(30.))
                    .px(px(14.))
                    .rounded_full()
                    .border_1()
                    .border_color(content(0.14))
                    .bg(content(0.06))
                    .flex()
                    .items_center()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(group.name.clone()),
            )
            .child(
                div()
                    .max_w(px(420.))
                    .text_center()
                    .text_size(px(12.5))
                    .line_height(px(19.))
                    .text_color(content(0.55))
                    .child(copy),
            )
            .when(!instructions.is_empty(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "room-empty-instructions".into())
                        .max_w(px(460.))
                        .max_h(px(120.))
                        .overflow_hidden()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(content(0.09))
                        .bg(content(0.03))
                        .text_size(px(11.5))
                        .line_height(px(17.))
                        .text_color(content(0.65))
                        .child(instructions),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_1p5()
                    .children(mention_chips),
            )
            .into_any_element()
    }

    fn room_message_card(
        &mut self,
        group: &BotGroup,
        value: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card_id = value["id"].as_str().unwrap_or_default().to_owned();
        let status = value["status"].as_str().unwrap_or("queued").to_owned();
        let delivery = value["delivery"].as_str().unwrap_or("queued").to_owned();
        let bot_id = value["botId"]
            .as_str()
            .or_else(|| value["from"]["id"].as_str())
            .unwrap_or_default()
            .to_owned();
        let (name, mascot, color) = peer_look(value);
        let reply = value["reply"].as_str().map(str::to_owned);
        let error = value["error"].as_str().map(str::to_owned);
        let prompt_text = value["text"].as_str().unwrap_or_default().to_owned();
        let chat = self.chats.get(&bot_id).cloned();
        let bot_state = chat
            .as_ref()
            .map(|view| view.read(cx).bot_state())
            .unwrap_or("idle");
        let busy = chat.as_ref().is_some_and(|view| view.read(cx).busy);
        let stopping = chat
            .as_ref()
            .is_some_and(|view| view.read(cx).bot_stopping());
        let live = if status == "working" && busy {
            chat.as_ref().and_then(|view| {
                let rows = view.read(cx).bot_rows(cx);
                live_reply_text(rows)
            })
        } else {
            None
        };
        let can_stop = status == "working" && busy || status == "queued";
        let stop_room = group.id.clone();
        let stop_bot = bot_id.clone();
        let open_bot = bot_id.clone();
        let avatar_state = if status == "working" {
            bot_state
        } else {
            "idle"
        };
        let card_selector = card_id.clone();
        let status_selector = card_id.clone();
        let stop_selector = card_id.clone();
        let body = if let Some(reply) = reply {
            div()
                .text_size(px(13.))
                .line_height(px(20.))
                .text_color(content(0.9))
                .child(reply)
                .into_any_element()
        } else if status == "failed" {
            div()
                .debug_selector({
                    let card_id = card_id.clone();
                    move || format!("room-card-error-{card_id}")
                })
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(status_fail())
                .child(error.unwrap_or_else(|| "The Bot could not answer.".into()))
                .into_any_element()
        } else if status == "stopped" {
            div()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(content(0.5))
                .child(error.unwrap_or_else(|| "Stopped by the user.".into()))
                .into_any_element()
        } else if status == "working" {
            let status_word = if stopping {
                "Stopping…".to_owned()
            } else {
                format!("{}…", crate::shell::bot_word(bot_state))
            };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_size(px(11.)).text_color(content(0.45)).child(
                    if matches!(bot_state, "waiting" | "blocked") {
                        crate::shell::bot_word(bot_state).to_owned()
                    } else {
                        status_word
                    },
                ))
                .when_some(live, |d, text| {
                    d.child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .text_color(content(0.85))
                            .child(text),
                    )
                })
                .when(matches!(bot_state, "waiting" | "blocked"), |d| {
                    d.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(status_warn())
                            .child("This Bot needs you in its own chat."),
                    )
                })
                .into_any_element()
        } else {
            div()
                .text_size(px(12.))
                .text_color(content(0.5))
                .child("Queued")
                .into_any_element()
        };

        div()
            .debug_selector(move || format!("room-card-{card_selector}"))
            .flex()
            .items_start()
            .gap_2()
            .child(
                div()
                    .size(px(28.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(content(0.055))
                    .border_1()
                    .border_color(content(0.1))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(avatar::avatar(&mascot, color, avatar_state, 22., false)),
            )
            .child(
                div()
                    .min_w_0()
                    .max_w(px(620.))
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .debug_selector({
                                        let name = name.clone();
                                        move || format!("room-card-author-{name}")
                                    })
                                    .truncate()
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(content(0.92))
                                    .child(name.clone()),
                            )
                            .child(status_chip(
                                &status,
                                &delivery,
                                &status_selector,
                                cx.reduce_motion(),
                            ))
                            .when(can_stop, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "room-card-stop-{stop_selector}"
                                        )))
                                        .debug_selector({
                                            let card_id = stop_selector.clone();
                                            move || format!("room-card-stop-{card_id}")
                                        })
                                        .role(Role::Button)
                                        .aria_label(format!("Stop {name}"))
                                        .focusable()
                                        .tab_stop(true)
                                        .cursor_pointer()
                                        .h(px(20.))
                                        .px(px(7.))
                                        .rounded_full()
                                        .border_1()
                                        .border_color(content(0.14))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_size(px(10.))
                                        .text_color(content(0.7))
                                        .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
                                        .child(icon("stop", 9.).text_color(content(0.7)))
                                        .child("Stop")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.stop_room_bot(&stop_room, &stop_bot, cx);
                                        })),
                                )
                            })
                            .child(div().flex_1())
                            .when(!bot_id.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("room-open-bot-{open_bot}")))
                                        .debug_selector({
                                            let id = open_bot.clone();
                                            move || format!("room-open-bot-{id}")
                                        })
                                        .role(Role::Button)
                                        .aria_label(format!("Open {}'s chat", name))
                                        .cursor_pointer()
                                        .h(px(20.))
                                        .px(px(6.))
                                        .rounded_md()
                                        .text_size(px(10.))
                                        .text_color(content(0.45))
                                        .hover(|s| s.bg(content(0.08)).text_color(content(0.9)))
                                        .child("Open chat")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_from_card(open_bot.clone(), cx);
                                        })),
                                )
                            }),
                    )
                    .child(
                        div()
                            .rounded_xl()
                            .border_1()
                            .border_color(content(if status == "failed" { 0.16 } else { 0.09 }))
                            .bg(content(0.035))
                            .px_3()
                            .py_2()
                            .child(body)
                            .when(!prompt_text.is_empty(), |d| {
                                // Keep the addressed room message available as a
                                // quiet quote, so reloads remain self-contained.
                                d.child(
                                    div()
                                        .mt_1p5()
                                        .pt_1p5()
                                        .border_t_1()
                                        .border_color(content(0.06))
                                        .text_size(px(10.5))
                                        .line_height(px(15.))
                                        .text_color(content(0.38))
                                        .child(format!(
                                            "For: {}",
                                            prompt_text
                                                .split_whitespace()
                                                .collect::<Vec<_>>()
                                                .join(" ")
                                                .chars()
                                                .take(140)
                                                .collect::<String>()
                                        )),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn room_transcript(
        &mut self,
        group: &BotGroup,
        rows: Vec<Row>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if rows.is_empty() {
            return self.room_empty_state(group, cx);
        }
        let children = rows
            .into_iter()
            .filter_map(|row| match row.role.as_str() {
                "user" => Some(
                    div()
                        .debug_selector(|| "room-message-user".into())
                        .flex()
                        .justify_end()
                        .child(
                            div()
                                .max_w(px(560.))
                                .rounded_2xl()
                                .bg(user_bubble_fill())
                                .px_4()
                                .py_2p5()
                                .text_size(px(13.))
                                .line_height(px(20.))
                                .text_color(user_bubble_ink())
                                .child(row.text),
                        )
                        .into_any_element(),
                ),
                "bot-card" => {
                    let value: Value = serde_json::from_str(&row.text).ok()?;
                    match value["type"].as_str() {
                        Some("room-message") => Some(self.room_message_card(group, &value, cx)),
                        Some("room-notice") => Some(
                            div()
                                .debug_selector(|| "room-notice".into())
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .max_w(px(520.))
                                        .text_center()
                                        .text_size(px(11.5))
                                        .line_height(px(17.))
                                        .text_color(content(0.45))
                                        .child(
                                            value["text"].as_str().unwrap_or_default().to_owned(),
                                        ),
                                )
                                .into_any_element(),
                        ),
                        _ => None,
                    }
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        div()
            .id("room-transcript")
            .debug_selector(|| "room-transcript".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.room_scroll)
            .px_4()
            .py_4()
            .flex()
            .flex_col()
            .gap_3()
            .children(children)
            .into_any_element()
    }

    fn room_composer(
        &mut self,
        group: &BotGroup,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focused = self
            .room_composer
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let has_text = !self.room_composer.read(cx).content.trim().is_empty();
        let working = group.requests.iter().any(|request| request.active());
        let busy_steerable = group.members(&self.roster).into_iter().any(|bot| {
            self.chats.get(&bot.id).is_some_and(|chat| {
                let chat = chat.read(cx);
                chat.busy
                    && !chat.bot_stopping()
                    && native_code_core::engines::can_steer_harness(&chat.summary.provider)
            })
        });
        let any_active = working
            || group.members(&self.roster).into_iter().any(|bot| {
                self.chats
                    .get(&bot.id)
                    .is_some_and(|chat| chat.read(cx).busy)
            });
        let steer_mode = self.room_steer && busy_steerable;
        let lead_hint = group
            .lead_bot_id
            .as_deref()
            .and_then(|id| self.roster.get(id))
            .map(|bot| format!("Lead: @{}", bot.label()))
            .unwrap_or_else(|| "No leader yet".into());
        div()
            .flex_shrink_0()
            .px_4()
            .pb_4()
            .pt_2()
            .child(
                div()
                    .w_full()
                    .max_w(px(760.))
                    .mx_auto()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when_some(self.room_error.clone(), |d, error| {
                        d.child(
                            div()
                                .debug_selector(|| "room-error".into())
                                .rounded_lg()
                                .border_1()
                                .border_color(content(0.14))
                                .bg(content(0.04))
                                .px_3()
                                .py_2()
                                .text_size(px(11.5))
                                .line_height(px(17.))
                                .text_color(content(0.75))
                                .child(error),
                        )
                    })
                    .child(
                        div()
                            .id("room-composer")
                            .debug_selector(|| "room-composer".into())
                            .rounded(px(24.))
                            .border_1()
                            .border_color(crate::theme::composer_border(focused))
                            .shadow(crate::theme::composer_lift(focused, working))
                            .bg(crate::theme::composer_fill())
                            .flex()
                            .items_end()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.focus(&this.room_composer.read(cx).focus_handle(cx), cx);
                                    window.prevent_default();
                                }),
                            )
                            .child(
                                div()
                                    .size(px(26.))
                                    .mb(px(1.))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(avatar::avatar(
                                        &group.mascot,
                                        group.color,
                                        if working { "working" } else { "idle" },
                                        24.,
                                        false,
                                    )),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .pb(px(3.))
                                    .child(self.room_composer.clone()),
                            )
                            .when(any_active, |d| {
                                let label = if steer_mode { "Steer" } else { "Queue" };
                                let glyph = if steer_mode {
                                    "queue-steer"
                                } else {
                                    "queue-list"
                                };
                                let mut pill = div()
                                    .id("room-delivery-mode")
                                    .debug_selector(|| "room-delivery-mode".into())
                                    .role(Role::Button)
                                    .aria_label(if busy_steerable && self.room_steer {
                                        "Delivery mode: Steer busy members"
                                    } else if busy_steerable {
                                        "Delivery mode: Queue for the next turn"
                                    } else {
                                        "Delivery mode: Queue for the next turn (steering unavailable)"
                                    })
                                    .focusable()
                                    .tab_stop(true)
                                    .focus_visible(|s| {
                                        s.border_2().border_color(content(0.8))
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .h(px(28.))
                                    .mb(px(1.))
                                    .px(px(9.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(content(0.12))
                                    .bg(content(0.05))
                                    .text_size(px(11.))
                                    .line_height(px(14.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(content(0.78))
                                    .child(icon(glyph, 13.).text_color(content(0.72)))
                                    .child(label);
                                if busy_steerable {
                                    pill = pill
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(content(0.1)).text_color(content(1.))
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.room_steer = !this.room_steer;
                                            cx.notify();
                                        }));
                                }
                                d.child(pill)
                            })
                            .child(
                                div()
                                    .id("room-send")
                                    .debug_selector(|| "room-send".into())
                                    .role(Role::Button)
                                    .aria_label("Send to room")
                                    .cursor_pointer()
                                    .size(px(32.))
                                    .mb(px(1.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(content(if has_text { 0.92 } else { 0.08 }))
                                    .when(has_text, |d| d.hover(|s| s.bg(content(1.))))
                                    .child(icon("arrow-up", 15.).text_color(if has_text {
                                        background_base()
                                    } else {
                                        content(0.35)
                                    }))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.room_composer.read(cx).content.trim().is_empty() {
                                            return;
                                        }
                                        this.submit_room_message(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(px(10.5))
                            .text_color(content(0.38))
                            .child("Message room")
                            .child(div().size(px(2.5)).rounded_full().bg(content(0.2)))
                            .child("@name to direct")
                            .child(div().size(px(2.5)).rounded_full().bg(content(0.2)))
                            .child(lead_hint),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn room_editor_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editor = self.room_editor.as_ref()?;
        let editing = editor.editing.clone();
        let members = editor.members.clone();
        let lead = editor.lead.clone();
        let error = editor.error.clone();
        let name_input = editor.name.clone();
        let instructions_input = editor.instructions.clone();
        let title = if editing.is_some() {
            "Edit room"
        } else {
            "New room"
        };
        let bots: Vec<Bot> = self
            .roster
            .bots
            .iter()
            .filter(|bot| !bot.archived)
            .cloned()
            .collect();
        let editing_id = editing.clone();
        let member_chips = bots.iter().map(|bot| {
            let id = bot.id.clone();
            let selected = members.iter().any(|member| member == &id);
            let toggle_id = id.clone();
            let label = bot.label();
            div()
                .id(SharedString::from(format!("room-editor-member-{id}")))
                .debug_selector({
                    let id = id.clone();
                    move || format!("room-editor-member-{id}")
                })
                .role(Role::Button)
                .aria_label(format!("Toggle {label}"))
                .aria_selected(selected)
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .h(px(30.))
                .pl(px(5.))
                .pr(px(9.))
                .rounded_full()
                .border_1()
                .border_color(if selected { content(0.3) } else { content(0.1) })
                .bg(if selected {
                    content(0.9)
                } else {
                    content(0.04)
                })
                .flex()
                .items_center()
                .gap_1p5()
                .hover(|s| s.border_color(content(0.4)))
                .child(avatar::avatar(&bot.mascot, bot.color, "idle", 20., true))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(if selected {
                            background_base()
                        } else {
                            content(0.78)
                        })
                        .child(if selected {
                            format!("✓ {label}")
                        } else {
                            label
                        }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_room_editor_member(&toggle_id, cx);
                }))
                .into_any_element()
        });
        let lead_chips = {
            let mut chips = vec![
                div()
                    .id("room-editor-lead-none")
                    .debug_selector(|| "room-editor-lead-none".into())
                    .role(Role::Button)
                    .aria_label("No leader")
                    .aria_selected(lead.is_none())
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .h(px(26.))
                    .px_3()
                    .rounded_full()
                    .border_1()
                    .border_color(if lead.is_none() {
                        content(0.3)
                    } else {
                        content(0.1)
                    })
                    .bg(if lead.is_none() {
                        content(0.9)
                    } else {
                        content(0.04)
                    })
                    .text_size(px(11.))
                    .text_color(if lead.is_none() {
                        background_base()
                    } else {
                        content(0.7)
                    })
                    .child("No leader")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_room_editor_lead(None, cx);
                    }))
                    .into_any_element(),
            ];
            for bot in bots
                .iter()
                .filter(|bot| members.iter().any(|member| member == &bot.id))
            {
                let id = bot.id.clone();
                let set_id = id.clone();
                let selected = lead.as_deref() == Some(id.as_str());
                let label = format!("@{}", bot.label());
                chips.push(
                    div()
                        .id(SharedString::from(format!("room-editor-lead-{id}")))
                        .debug_selector({
                            let id = id.clone();
                            move || format!("room-editor-lead-{id}")
                        })
                        .role(Role::Button)
                        .aria_label(format!("Lead {label}"))
                        .aria_selected(selected)
                        .focusable()
                        .tab_stop(true)
                        .cursor_pointer()
                        .h(px(26.))
                        .px_3()
                        .rounded_full()
                        .border_1()
                        .border_color(if selected { content(0.3) } else { content(0.1) })
                        .bg(if selected {
                            content(0.9)
                        } else {
                            content(0.04)
                        })
                        .text_size(px(11.))
                        .text_color(if selected {
                            background_base()
                        } else {
                            content(0.7)
                        })
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_room_editor_lead(Some(&set_id), cx);
                        }))
                        .into_any_element(),
                );
            }
            chips
        };
        let surface = div()
            .id("room-editor")
            .debug_selector(|| "room-editor".into())
            .w(px(560.))
            .max_w(px(560.))
            .max_h(px(640.))
            .overflow_y_scroll()
            .rounded_2xl()
            .border_1()
            .border_color(content(0.14))
            .bg(background_base())
            .shadow(crate::theme::composer_lift(true, false))
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(content(0.95))
                            .child(title),
                    )
                    .child(
                        icon_button("room-editor-close", "Close", "close")
                            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                                if matches!(
                                    event.keystroke.key.to_ascii_lowercase().as_str(),
                                    "enter" | "space"
                                ) {
                                    this.room_editor = None;
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.room_editor = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.55))
                            .child("Name"),
                    )
                    .child(
                        div()
                            .rounded_lg()
                            .border_1()
                            .border_color(content(0.14))
                            .bg(content(0.04))
                            .px_3()
                            .py_1p5()
                            .text_size(px(13.))
                            .child(name_input),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.55))
                            .child(format!("Members ({}/{MAX_GROUP_MEMBERS})", members.len())),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .children(member_chips)
                            .when(bots.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(content(0.45))
                                        .child("No active Bots available. Create a Bot first."),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(content(0.38))
                            .child("Up to 8 non-archived Bots. Archived Bots cannot join a room."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.55))
                            .child("Leader (answers messages without @mentions)"),
                    )
                    .child(div().flex().flex_wrap().gap_1p5().children(lead_chips)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.55))
                            .child("Shared instructions"),
                    )
                    .child(
                        div()
                            .rounded_lg()
                            .border_1()
                            .border_color(content(0.14))
                            .bg(content(0.04))
                            .px_3()
                            .py_2()
                            .child(instructions_input),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(content(0.38))
                            .child("Injected as shared context into every member's room turn."),
                    ),
            )
            .when_some(error, |d, error| {
                d.child(
                    div()
                        .debug_selector(|| "room-editor-error".into())
                        .rounded_lg()
                        .border_1()
                        .border_color(content(0.16))
                        .bg(content(0.04))
                        .px_3()
                        .py_2()
                        .text_size(px(11.5))
                        .text_color(status_fail())
                        .child(error),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when_some(editing_id, |d, id| {
                        let key_id = id.clone();
                        let click_id = id;
                        d.child(
                            div()
                                .id("room-editor-delete")
                                .debug_selector(|| "room-editor-delete".into())
                                .role(Role::Button)
                                .aria_label("Delete room")
                                .focusable()
                                .tab_stop(true)
                                .cursor_pointer()
                                .h(px(30.))
                                .px_3()
                                .rounded_md()
                                .flex()
                                .items_center()
                                .text_size(px(12.))
                                .text_color(status_fail())
                                .hover(|s| s.bg(status_fail().opacity(0.12)))
                                .child("Delete room…")
                                .on_key_down(cx.listener(
                                    move |this, event: &gpui::KeyDownEvent, _, cx| {
                                        if matches!(
                                            event.keystroke.key.to_ascii_lowercase().as_str(),
                                            "enter" | "space"
                                        ) {
                                            this.room_delete = Some(key_id.clone());
                                            cx.stop_propagation();
                                            cx.notify();
                                        }
                                    },
                                ))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.room_delete = Some(click_id.clone());
                                    cx.notify();
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("room-editor-cancel")
                            .debug_selector(|| "room-editor-cancel".into())
                            .role(Role::Button)
                            .aria_label("Cancel")
                            .focusable()
                            .tab_stop(true)
                            .cursor_pointer()
                            .h(px(30.))
                            .px_3()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.7))
                            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                            .child("Cancel")
                            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                                if matches!(
                                    event.keystroke.key.to_ascii_lowercase().as_str(),
                                    "enter" | "space"
                                ) {
                                    this.room_editor = None;
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.room_editor = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("room-editor-save")
                            .debug_selector(|| "room-editor-save".into())
                            .role(Role::Button)
                            .aria_label("Save room")
                            .focusable()
                            .tab_stop(true)
                            .cursor_pointer()
                            .h(px(30.))
                            .px_3()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .bg(content(0.92))
                            .text_color(background_base())
                            .hover(|s| s.bg(content(1.)))
                            .child("Save")
                            .on_key_down(cx.listener(
                                |this, event: &gpui::KeyDownEvent, window, cx| {
                                    if matches!(
                                        event.keystroke.key.to_ascii_lowercase().as_str(),
                                        "enter" | "space"
                                    ) {
                                        this.save_room_editor(Some(window), cx);
                                        cx.stop_propagation();
                                    }
                                },
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_room_editor(Some(window), cx);
                            })),
                    ),
            );
        Some(
            div()
                .id("room-editor-backdrop")
                .debug_selector(|| "room-editor-backdrop".into())
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(black(0.45))
                .occlude()
                .child(surface)
                .into_any_element(),
        )
    }

    pub(super) fn room_delete_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let target = self.room_delete.clone()?;
        let group = self.roster.group(&target)?;
        let name = group.name.clone();
        let id = group.id.clone();
        let confirm_id = id.clone();
        let confirm_key_id = id;
        let surface = div()
            .id("room-delete-confirm")
            .debug_selector(|| "room-delete-confirm".into())
            .w(px(400.))
            .max_w(px(400.))
            .rounded_2xl()
            .border_1()
            .border_color(content(0.14))
            .bg(background_base())
            .shadow(crate::theme::composer_lift(true, false))
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(content(0.95))
                    .child(format!("Delete room {name}?")),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.55))
                    .child(
                        "The shared room transcript is deleted. Its Bots, their chats, memory and files stay untouched.",
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .id("room-delete-cancel")
                            .debug_selector(|| "room-delete-cancel".into())
                            .role(Role::Button)
                            .aria_label("Cancel")
                            .focusable()
                            .tab_stop(true)
                            .cursor_pointer()
                            .h(px(30.))
                            .px_3()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.7))
                            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                            .child("Cancel")
                            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                                if matches!(
                                    event.keystroke.key.to_ascii_lowercase().as_str(),
                                    "enter" | "space"
                                ) {
                                    this.room_delete = None;
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.room_delete = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("room-delete-button-confirm")
                            .debug_selector(|| "room-delete-confirm-button".into())
                            .role(Role::Button)
                            .aria_label("Delete room")
                            .focusable()
                            .tab_stop(true)
                            .cursor_pointer()
                            .h(px(30.))
                            .px_3()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .bg(status_fail())
                            .text_color(background_base())
                            .hover(|s| s.opacity(0.9))
                            .child("Delete")
                            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                                if matches!(
                                    event.keystroke.key.to_ascii_lowercase().as_str(),
                                    "enter" | "space"
                                ) {
                                    this.confirm_delete_room(&confirm_key_id, cx);
                                    cx.stop_propagation();
                                }
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm_delete_room(&confirm_id, cx);
                            })),
                    ),
            );
        Some(
            div()
                .id("room-delete-backdrop")
                .debug_selector(|| "room-delete-backdrop".into())
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(black(0.45))
                .occlude()
                .child(surface)
                .into_any_element(),
        )
    }

    /// Renders the active room in the main pane, reusing the chat surface and
    /// monochrome tokens of the Bot conversation.
    pub(super) fn render_room(
        &mut self,
        group: &BotGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self
            .room_rows
            .as_ref()
            .is_none_or(|(id, _)| id != &group.id)
        {
            self.ensure_room_session(&group.id, cx);
            self.sync_room_cards(&group.id, cx);
            self.load_room_rows(&group.id, cx);
        }
        let rows = self
            .room_rows
            .as_ref()
            .filter(|(id, _)| id == &group.id)
            .map(|(_, rows)| rows.clone())
            .unwrap_or_default();
        let editor = self.room_editor_overlay(cx);
        let delete = self.room_delete_overlay(cx);
        div()
            .debug_selector(|| "room-view".into())
            .size_full()
            .min_w_0()
            .relative()
            .flex()
            .flex_col()
            .bg(chat_surface())
            .capture_any_mouse_down(|_, window, _| {
                #[cfg(target_os = "macos")]
                crate::traffic_lights::focus_content(window);
                #[cfg(not(target_os = "macos"))]
                let _ = window;
            })
            .child(self.room_topbar(group, cx))
            .child(self.room_transcript(group, rows, cx))
            .child(self.room_composer(group, window, cx))
            .children(editor)
            .children(delete)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key != "escape" {
                    return;
                }
                if this.room_editor.is_some() {
                    this.room_editor = None;
                    cx.stop_propagation();
                    cx.notify();
                } else if this.room_delete.is_some() {
                    this.room_delete = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .into_any_element()
    }
}
