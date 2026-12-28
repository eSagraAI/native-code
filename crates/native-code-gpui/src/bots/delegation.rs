//! Bot-to-Bot delegation: `bots.send`, reply routing, anti-loop bounds and
//! the compact delegation cards persisted in each Bot's transcript.
use super::*;
use native_code_core::bot::delegation::{
    Delegation, DelegationPeer, DelegationSide, DelegationStatus, MAX_DELEGATION_HOPS,
    MessageDelegation,
};
use serde_json::{Value, json};

fn peer_json(peer: &DelegationPeer) -> Value {
    json!({
        "id": peer.id,
        "name": peer.name,
        "mascot": peer.mascot,
        "color": peer.color,
    })
}

/// The card stored as a `bot-card` row in the owning Bot's chat.
pub(super) fn card_value(record: &Delegation) -> Value {
    json!({
        "id": record.card_id(),
        "type": "delegation",
        "threadId": record.thread_id,
        "direction": match record.side {
            DelegationSide::Outgoing => "outgoing",
            DelegationSide::Incoming => "incoming",
        },
        "from": peer_json(&record.from),
        "to": peer_json(&record.to),
        "text": record.text,
        "reply": record.reply,
        "status": record.status.id(),
        "mode": record.mode.id(),
        "delivery": record.delivery.id(),
        "hop": record.hop,
        "isReply": record.is_reply,
        "sentAt": record.sent_at,
        "startedAt": record.started_at,
        "repliedAt": record.replied_at,
        "error": record.error,
    })
}

/// The reply-arrival card the initiator's chat shows once the other Bot
/// answered: `Correo replied to Leader - NativeCode`.
fn reply_card_value(record: &Delegation) -> Option<Value> {
    if record.side != DelegationSide::Outgoing || record.status != DelegationStatus::Replied {
        return None;
    }
    let reply = record.reply.as_ref()?;
    Some(json!({
        "id": record.reply_card_id(),
        "type": "delegation-reply",
        "threadId": record.thread_id,
        "direction": "incoming",
        "from": peer_json(&record.to),
        "to": peer_json(&record.from),
        "text": reply,
        "status": "replied",
        "mode": record.mode.id(),
        "delivery": "delivered",
        "hop": record.hop.saturating_add(1),
        "sentAt": record.replied_at.unwrap_or(record.sent_at),
    }))
}

fn trim_delegations(bot: &mut Bot) {
    const LIMIT: usize = 160;
    const KEEP: usize = 120;
    if bot.delegations.len() <= LIMIT {
        return;
    }
    let drop = bot.delegations.len() - KEEP;
    let mut index = 0;
    bot.delegations.retain(|record| {
        let keep = index >= drop || !record.status.terminal();
        index += 1;
        keep
    });
}

impl Bots {
    /// `bots.send {id|name, text, threadId?, botThread?}`: queue a visible
    /// delegation on another Bot's outbox and record both sides of it.
    /// `threadId` names the delegation chain; `botThread` the recipient's
    /// conversation thread. `caller_thread` is the one asking.
    pub(super) fn send_delegation(
        &mut self,
        caller_id: &str,
        caller_thread: &str,
        input: &Value,
        request_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        let caller = self
            .roster
            .get(caller_id)
            .cloned()
            .ok_or("This Bot is no longer available")?;
        let target = if let Some(id) = input
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            self.roster
                .get(id)
                .cloned()
                .ok_or_else(|| format!("Bot not found: {id}"))?
        } else if let Some(name) = input
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            let matches: Vec<_> = self
                .roster
                .bots
                .iter()
                .filter(|bot| {
                    bot.name.trim().eq_ignore_ascii_case(name)
                        || bot.label().eq_ignore_ascii_case(name)
                })
                .cloned()
                .collect();
            match matches.as_slice() {
                [] => return Err(format!("Bot not found: {name}")),
                [bot] => bot.clone(),
                _ => {
                    return Err(format!(
                        "More than one Bot is named {name}; send to its id instead"
                    ));
                }
            }
        } else {
            return Err("bots.send needs id or name".into());
        };
        if target.archived {
            return Err("This Bot is archived; restore it before messaging it".into());
        }
        if target.id == caller.id {
            return Err("A Bot cannot send a message to itself".into());
        }
        if let Some(block) = self.budget_block_for(Some(&target.id)) {
            return Err(block.message);
        }
        let body = super::host::text(input, "text", 240_000)?;
        let requested_thread = input
            .get("threadId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|thread| !thread.is_empty());
        let mode = match input.get("mode") {
            None | Some(Value::Null) => native_code_core::delivery::SendMode::Queue,
            Some(_) => native_code_core::delivery::mode_from_input(input)?,
        };
        if let Some(existing) = caller.delegations.iter().rev().find(|record| {
            record.side == DelegationSide::Outgoing
                && record.request_id.as_deref() == Some(request_id)
                && record.to.id == target.id
                && record.text == body
                && requested_thread.is_none_or(|thread| record.thread_id == thread)
        }) {
            let recipient = target.delegations.iter().rev().find(|record| {
                record.thread_id == existing.thread_id && record.side == DelegationSide::Incoming
            });
            return Ok(json!({
                "accepted": true,
                "queued": existing.delivery == native_code_core::delivery::DeliveryStatus::Queued,
                "steered": existing.delivery == native_code_core::delivery::DeliveryStatus::Steered,
                "delivered": existing.delivery == native_code_core::delivery::DeliveryStatus::Delivered,
                "botThread": recipient.map_or(MAIN_THREAD, Delegation::bot_thread_id),
                "id": target.id,
                "name": target.label(),
                "threadId": existing.thread_id,
                "hop": existing.hop,
                "status": existing.delivery.id(),
                "delegationStatus": existing.status.id(),
                "mode": existing.mode.id(),
                "duplicate": true,
            }));
        }

        let (thread_id, hop) = if let Some(thread_id) = requested_thread {
            let previous = caller
                .delegations
                .iter()
                .rev()
                .find(|record| record.thread_id == thread_id)
                .or_else(|| {
                    target
                        .delegations
                        .iter()
                        .rev()
                        .find(|record| record.thread_id == thread_id)
                })
                .cloned()
                .ok_or_else(|| format!("Delegation thread not found: {thread_id}"))?;
            if previous.from.id != caller.id {
                return Err("Only the Bot that started a delegation thread can continue it".into());
            }
            let hop = previous.hop.saturating_add(1);
            if hop >= MAX_DELEGATION_HOPS {
                return Err(format!(
                    "Delegation chain limit reached ({} hops); end the thread and start a new one",
                    MAX_DELEGATION_HOPS
                ));
            }
            (thread_id.to_owned(), hop)
        } else {
            let thread_id = native_code_core::bot::files::content_hash(&format!(
                "bot-delegation:{}:{}:{}",
                caller_id, request_id, target.id
            ))[..32]
                .to_owned();
            if let Some(existing) = caller
                .delegations
                .iter()
                .find(|record| record.thread_id == thread_id)
            {
                // A retried send replays the accepted result without queuing
                // a second message on the recipient.
                return Ok(json!({
                    "accepted": true,
                    "queued": existing.delivery == native_code_core::delivery::DeliveryStatus::Queued,
                    "steered": existing.delivery == native_code_core::delivery::DeliveryStatus::Steered,
                    "delivered": existing.delivery == native_code_core::delivery::DeliveryStatus::Delivered,
                    "botThread": target
                        .delegations
                        .iter()
                        .find(|record| record.thread_id == thread_id)
                        .map_or(MAIN_THREAD, Delegation::bot_thread_id),
                    "id": target.id,
                    "name": target.label(),
                    "threadId": existing.thread_id,
                    "hop": existing.hop,
                    "status": existing.delivery.id(),
                    "delegationStatus": existing.status.id(),
                    "mode": existing.mode.id(),
                    "duplicate": true,
                }));
            }
            (thread_id, 1)
        };

        // The recipient answers in the requested thread, else where this chain
        // already lives, else in its main thread.
        let target_thread = match input
            .get("botThread")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|thread| !thread.is_empty())
        {
            Some(requested) => {
                let found = target.find_thread(requested)?;
                if found.archived {
                    return Err(format!(
                        "That thread of {} is archived; choose another one",
                        target.label()
                    ));
                }
                found.id.clone()
            }
            None => target
                .route_thread(
                    target
                        .delegations
                        .iter()
                        .rev()
                        .find(|record| {
                            record.thread_id == thread_id && record.side == DelegationSide::Incoming
                        })
                        .map(Delegation::bot_thread_id),
                )
                .to_owned(),
        };
        let from = DelegationPeer::of(&caller);
        let to = DelegationPeer::of(&target);
        let now = native_code_core::time::now_ms();
        let message_id = native_code_core::bot::files::content_hash(&format!(
            "bot-delegation-message:{}:{}:{}",
            thread_id, hop, request_id
        ))[..32]
            .to_owned();
        let message = Message {
            id: message_id.clone(),
            text: body.clone(),
            sent_at: Some(now),
            internal: true,
            unattended: false,
            error: None,
            attachments: Vec::new(),
            delegation: Some(MessageDelegation {
                thread_id: thread_id.clone(),
                from: from.clone(),
                to: to.clone(),
                hop,
                is_reply: false,
            }),
            room: None,
            thread: stored_thread(&target_thread),
            mode,
            delivery: native_code_core::delivery::DeliveryStatus::Queued,
            telegram: None,
        };
        if let Some(bot) = self.roster.get_mut(caller_id) {
            bot.delegations.push(Delegation {
                thread_id: thread_id.clone(),
                side: DelegationSide::Outgoing,
                from: from.clone(),
                to: to.clone(),
                text: body.clone(),
                reply: None,
                status: DelegationStatus::Sent,
                hop,
                is_reply: false,
                message_id: message_id.clone(),
                reply_message_id: None,
                sent_at: now,
                started_at: None,
                replied_at: None,
                error: None,
                bot_thread: stored_thread(caller_thread),
                mode,
                delivery: native_code_core::delivery::DeliveryStatus::Queued,
                request_id: Some(request_id.to_owned()),
            });
            trim_delegations(bot);
        }
        let target_id = target.id.clone();
        if let Some(bot) = self.roster.get_mut(&target_id) {
            bot.delegations.push(Delegation {
                thread_id: thread_id.clone(),
                side: DelegationSide::Incoming,
                from,
                to: to.clone(),
                text: body,
                reply: None,
                status: DelegationStatus::Sent,
                hop,
                is_reply: false,
                message_id: message_id.clone(),
                reply_message_id: None,
                sent_at: now,
                started_at: None,
                replied_at: None,
                error: None,
                bot_thread: stored_thread(&target_thread),
                mode,
                delivery: native_code_core::delivery::DeliveryStatus::Queued,
                request_id: Some(request_id.to_owned()),
            });
            trim_delegations(bot);
        }
        let target_key = chat_key(&target_id, &target_thread);
        self.ensure_chat(&target_key, cx);
        let (planned, steer_unavailable) = self.enqueue_message(&target_key, message, cx);
        for id in [caller_id, target_id.as_str()] {
            if let Some(record) = self.roster.get_mut(id).and_then(|bot| {
                bot.delegations
                    .iter_mut()
                    .rev()
                    .find(|r| r.message_id == message_id)
            }) {
                record.delivery = planned;
            }
        }
        self.sync_delegation_cards(&chat_key(caller_id, caller_thread), cx);
        self.sync_delegation_cards(&target_key, cx);
        Ok(json!({
            "accepted": true,
            "queued": planned == native_code_core::delivery::DeliveryStatus::Queued,
            "steered": planned == native_code_core::delivery::DeliveryStatus::Steered,
            "delivered": planned == native_code_core::delivery::DeliveryStatus::Delivered,
            "id": target_id,
            "name": to.name,
            "threadId": thread_id,
            "botThread": target_thread,
            "hop": hop,
            "status": planned.id(),
            "delegationStatus": "sent",
            "mode": mode.id(),
            "steerUnavailable": steer_unavailable,
        }))
    }

    /// Marks the recipient record as running once the queued message starts
    /// its turn. Automatic reply messages wake their initiator without
    /// creating a new incoming record, so they never re-delegate on their own.
    pub(super) fn mark_delegation_dispatched(
        &mut self,
        id: &str,
        message: &Message,
        delivery: native_code_core::delivery::DeliveryStatus,
        cx: &mut Context<Self>,
    ) {
        let Some(delegation) = &message.delegation else {
            return;
        };
        if delegation.is_reply {
            return;
        }
        let now = native_code_core::time::now_ms();
        let mut changed = false;
        let recipient_bot = split_key(id).0;
        if let Some(bot) = self.roster.get_mut(recipient_bot)
            && let Some(record) = bot.delegations.iter_mut().rev().find(|record| {
                record.message_id == message.id && record.side == DelegationSide::Incoming
            })
            && !record.status.terminal()
        {
            record.status = DelegationStatus::Working;
            record.started_at.get_or_insert(now);
            record.delivery = delivery;
            record.mode = message.mode;
            changed = true;
        }
        let sender_id = delegation.from.id.clone();
        let mut sender_key = None;
        if sender_id != recipient_bot
            && let Some(sender) = self.roster.get_mut(&sender_id)
            && let Some(outgoing) = sender.delegations.iter_mut().rev().find(|record| {
                record.side == DelegationSide::Outgoing
                    && record.thread_id == delegation.thread_id
                    && record.hop == delegation.hop
            })
        {
            if outgoing.delivery != delivery {
                outgoing.delivery = delivery;
                changed = true;
            }
            sender_key = Some(chat_key(&sender_id, outgoing.bot_thread_id()));
        }
        if changed {
            self.save(cx);
            self.sync_delegation_cards(id, cx);
            if let Some(key) = sender_key {
                self.sync_delegation_cards(&key, cx);
            }
        }
    }
    /// A steered follow-up inside the same delegation chain replaces the
    /// pending leg: older Working/Sent legs become Failed with a clear reason
    /// so no sender waits forever or receives a crossed reply.
    pub(super) fn supersede_delegation(
        &mut self,
        bot_id: &str,
        thread: &str,
        message: &Message,
        cx: &mut Context<Self>,
    ) {
        let Some(delegation) = &message.delegation else {
            return;
        };
        if delegation.is_reply {
            return;
        }
        let now = native_code_core::time::now_ms();
        let mut changed = false;
        if let Some(bot) = self.roster.get_mut(bot_id) {
            for record in &mut bot.delegations {
                if record.side == DelegationSide::Incoming
                    && record.status == DelegationStatus::Working
                    && record.bot_thread_id() == thread
                    && record.thread_id == delegation.thread_id
                    && record.message_id != message.id
                {
                    record.status = DelegationStatus::Failed;
                    record.delivery = native_code_core::delivery::DeliveryStatus::Failed;
                    record.error = Some("Superseded by a steered follow-up.".into());
                    record.replied_at = Some(now);
                    changed = true;
                }
            }
        }
        let sender_id = delegation.from.id.clone();
        let mut sender_key = None;
        if sender_id != bot_id
            && let Some(sender) = self.roster.get_mut(&sender_id)
        {
            for record in &mut sender.delegations {
                if record.side == DelegationSide::Outgoing
                    && record.thread_id == delegation.thread_id
                    && record.status == DelegationStatus::Sent
                    && record.hop < delegation.hop
                {
                    record.status = DelegationStatus::Failed;
                    record.delivery = native_code_core::delivery::DeliveryStatus::Failed;
                    record.error = Some("Superseded by a steered follow-up.".into());
                    record.replied_at = Some(now);
                    sender_key = Some(chat_key(&sender_id, record.bot_thread_id()));
                    changed = true;
                }
            }
        }
        if changed {
            self.save(cx);
            self.sync_delegation_cards(&chat_key(bot_id, thread), cx);
            if let Some(key) = sender_key {
                self.sync_delegation_cards(&key, cx);
            }
        }
    }

    /// Reconciles the transcript cards with the Bot's delegation ledger:
    /// appends missing cards while the chat is idle and patches changed
    /// statuses or replies. Saving status changes in the ledger makes this
    /// converge after reloads even when the chat was closed meanwhile.
    pub(super) fn sync_delegation_cards(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.delegation_sync.insert(id.to_string()) {
            return;
        }
        let (bot, thread) = split_key(id);
        let Some(bot) = self.roster.get(bot).cloned() else {
            self.delegation_sync.remove(id);
            return;
        };
        let Some(chat) = self.chats.get(id).cloned() else {
            self.delegation_sync.remove(id);
            return;
        };
        let (busy, stopping, ready) = {
            let view = chat.read(cx);
            (view.busy, view.bot_stopping(), view.bot_history_ready())
        };
        if !ready {
            self.delegation_sync.remove(id);
            return;
        }
        let mut desired = Vec::new();
        // Each thread shows only the delegations made in it.
        for record in bot
            .delegations
            .iter()
            .filter(|record| record.bot_thread_id() == thread)
        {
            desired.push(card_value(record));
            if let Some(card) = reply_card_value(record) {
                desired.push(card);
            }
        }
        if desired.is_empty() {
            self.delegation_sync.remove(id);
            return;
        }
        let existing: Vec<(usize, String, Value)> = chat
            .read(cx)
            .bot_rows(cx)
            .iter()
            .enumerate()
            .filter(|(_, row)| row.role == "bot-card")
            .filter_map(|(index, row)| {
                let value: Value = serde_json::from_str(&row.text).ok()?;
                let card_id = value["id"].as_str()?.to_owned();
                Some((index, card_id, value))
            })
            .collect();
        for card in desired {
            let Some(card_id) = card["id"].as_str().map(str::to_owned) else {
                continue;
            };
            if let Some((index, _, current)) = existing.iter().find(|(_, id, _)| id == &card_id) {
                if current != &card && !stopping {
                    let _ = chat.update(cx, |view, cx| {
                        view.bot_patch_card(*index, &card_id, card.clone(), cx)
                    });
                }
            } else if !busy && !stopping {
                let _ = chat.update(cx, |view, cx| view.bot_append_card(card, cx));
            }
        }
        self.delegation_sync.remove(id);
        cx.notify();
    }

    /// Marks a delegated turn failed on both sides and refreshes their cards.
    fn fail_delegation_turn(
        &mut self,
        id: &str,
        index: usize,
        reason: &str,
        cx: &mut Context<Self>,
    ) {
        let bot = split_key(id).0;
        let Some(record) = self
            .roster
            .get(bot)
            .and_then(|bot| bot.delegations.get(index))
            .cloned()
        else {
            return;
        };
        let error = native_code_core::response::limit(reason.trim(), 400);
        let error = if error.trim().is_empty() {
            "Delegation failed".into()
        } else {
            error
        };
        let now = native_code_core::time::now_ms();
        if let Some(bot) = self.roster.get_mut(bot)
            && let Some(record) = bot.delegations.get_mut(index)
        {
            record.status = DelegationStatus::Failed;
            record.delivery = native_code_core::delivery::DeliveryStatus::Failed;
            record.error = Some(error.clone());
            record.replied_at = Some(now);
        }
        let sender_id = record.from.id.clone();
        let mut sender_key = None;
        if sender_id != bot
            && let Some(sender) = self.roster.get_mut(&sender_id)
            && let Some(outgoing) = sender.delegations.iter_mut().rev().find(|outgoing| {
                outgoing.thread_id == record.thread_id
                    && outgoing.hop == record.hop
                    && outgoing.side == DelegationSide::Outgoing
            })
        {
            outgoing.status = DelegationStatus::Failed;
            outgoing.delivery = native_code_core::delivery::DeliveryStatus::Failed;
            outgoing.error = Some(error);
            outgoing.replied_at = Some(now);
            sender_key = Some(chat_key(&sender_id, outgoing.bot_thread_id()));
        }
        self.save(cx);
        self.sync_delegation_cards(id, cx);
        if let Some(sender_key) = sender_key {
            self.sync_delegation_cards(&sender_key, cx);
        }
    }

    /// Fails the delegations a thread was still answering, before it goes.
    pub(super) fn fail_delegations_of(&mut self, key: &str, reason: &str, cx: &mut Context<Self>) {
        let (bot, thread) = split_key(key);
        let working: Vec<usize> = self.roster.get(bot).map_or_else(Vec::new, |bot| {
            bot.delegations
                .iter()
                .enumerate()
                .filter(|(_, record)| {
                    record.side == DelegationSide::Incoming
                        && record.status == DelegationStatus::Working
                        && record.bot_thread_id() == thread
                })
                .map(|(index, _)| index)
                .collect()
        });
        for index in working {
            self.fail_delegation_turn(key, index, reason, cx);
        }
    }

    /// Called when a Bot's turn settles: if it was answering an incoming
    /// delegation, relays the final answer back to the sender and wakes the
    /// sender with an internal message whose own answer is never auto-routed.
    pub(super) fn finish_delegation_turn(
        &mut self,
        id: &str,
        had_inflight: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.chats.get(id).cloned() else {
            return;
        };
        let (bot, bot_thread) = split_key(id);
        let Some((index, record)) = self.roster.get(bot).and_then(|bot| {
            bot.delegations
                .iter()
                .enumerate()
                .rev()
                .find(|(_, record)| {
                    record.side == DelegationSide::Incoming
                        && record.status == DelegationStatus::Working
                        && record.bot_thread_id() == bot_thread
                })
                .map(|(index, record)| (index, record.clone()))
        }) else {
            return;
        };
        if !view.read(cx).bot_history_ready() {
            return;
        }
        if !had_inflight {
            // A Working record without a turn in flight after loading history
            // belongs to an interrupted run: settle it instead of relaying a
            // stale answer.
            self.fail_delegation_turn(
                id,
                index,
                "The Bot stopped before replying to the delegation.",
                cx,
            );
            return;
        }
        let (ok, status) = view.read(cx).bot_outcome_status();
        if !ok {
            self.fail_delegation_turn(id, index, &status, cx);
            return;
        }
        let reply = {
            let rows = view.read(cx).bot_rows(cx);
            if !rows
                .iter()
                .rev()
                .any(|row| row.role == "assistant" && !row.text.trim().is_empty())
            {
                String::new()
            } else {
                native_code_core::response::limit(
                    &native_code_core::response::final_prose(rows),
                    16_000,
                )
            }
        };
        if reply.trim().is_empty() {
            self.fail_delegation_turn(id, index, "The Bot replied without text.", cx);
            return;
        }
        if record.hop >= MAX_DELEGATION_HOPS {
            self.fail_delegation_turn(
                id,
                index,
                &format!(
                    "Delegation chain limit reached ({} hops)",
                    MAX_DELEGATION_HOPS
                ),
                cx,
            );
            return;
        }
        if let Some(block) = self.budget_block_for(Some(&record.from.id)) {
            self.fail_delegation_turn(id, index, &block.message, cx);
            return;
        }
        let now = native_code_core::time::now_ms();
        let thread_id = record.thread_id.clone();
        let from = record.from.clone();
        let to = record.to.clone();
        if let Some(bot) = self.roster.get_mut(bot)
            && let Some(current) = bot.delegations.get_mut(index)
        {
            current.status = DelegationStatus::Replied;
            current.delivery = native_code_core::delivery::DeliveryStatus::Delivered;
            current.reply = Some(reply.clone());
            current.replied_at = Some(now);
        }
        let sender_id = from.id.clone();
        let mut sender_key = sender_id.clone();
        let reply_message = if let Some(sender) = self.roster.get_mut(&sender_id) {
            let archived = sender.archived;
            // The reply goes back to the thread that asked, or to the main
            // one if that thread is gone by now.
            let asked = sender
                .delegations
                .iter()
                .rev()
                .find(|outgoing| {
                    outgoing.thread_id == thread_id
                        && outgoing.hop == record.hop
                        && outgoing.side == DelegationSide::Outgoing
                })
                .and_then(|outgoing| outgoing.bot_thread.clone());
            let reply_thread = sender.route_thread(asked.as_deref()).to_owned();
            sender_key = chat_key(&sender_id, &reply_thread);
            let outgoing = sender.delegations.iter_mut().rev().find(|outgoing| {
                outgoing.thread_id == thread_id
                    && outgoing.hop == record.hop
                    && outgoing.side == DelegationSide::Outgoing
            });
            let mut reply_message = None;
            if let Some(outgoing) = outgoing {
                outgoing.status = DelegationStatus::Replied;
                outgoing.delivery = native_code_core::delivery::DeliveryStatus::Delivered;
                outgoing.reply = Some(reply.clone());
                outgoing.replied_at = Some(now);
                outgoing.bot_thread = stored_thread(&reply_thread);
                if outgoing.reply_message_id.is_none() && !archived {
                    let message_id = format!(
                        "reply-{}",
                        &native_code_core::bot::files::content_hash(&format!(
                            "bot-delegation-reply:{}:{}",
                            thread_id, record.hop
                        ))[..32]
                    );
                    outgoing.reply_message_id = Some(message_id.clone());
                    reply_message = Some(Message {
                        id: message_id,
                        text: reply.clone(),
                        sent_at: Some(now),
                        internal: true,
                        unattended: false,
                        error: None,
                        attachments: Vec::new(),
                        delegation: Some(MessageDelegation {
                            thread_id: thread_id.clone(),
                            from: to.clone(),
                            to: from.clone(),
                            hop: record.hop.saturating_add(1),
                            is_reply: true,
                        }),
                        room: None,
                        thread: stored_thread(&reply_thread),
                        mode: native_code_core::delivery::SendMode::Queue,
                        delivery: native_code_core::delivery::DeliveryStatus::Queued,
                        telegram: None,
                    });
                }
            }
            reply_message
        } else {
            None
        };
        self.save(cx);
        self.sync_delegation_cards(id, cx);
        if sender_id != bot {
            self.sync_delegation_cards(&sender_key, cx);
            if let Some(message) = reply_message {
                self.enqueue_message(&sender_key, message, cx);
            }
        }
    }

    /// Opens another Bot's chat from a delegation card in the current one.
    pub(super) fn open_from_card(&mut self, id: String, cx: &mut Context<Self>) {
        if self.roster.get(&id).is_none_or(|bot| bot.archived) {
            return;
        }
        if let Some(handle) = self.parent_window {
            let owner = cx.weak_entity();
            let app: &mut App = cx;
            app.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = owner.update(cx, |this, cx| this.open(&id, window, cx));
                });
            });
        } else {
            self.make_active(&id, cx);
            let key = self.selected_key(&id);
            self.ensure_chat(&key, cx);
            cx.emit(TabOpened(id));
            self.save(cx);
            self.changed(cx);
        }
    }
}
