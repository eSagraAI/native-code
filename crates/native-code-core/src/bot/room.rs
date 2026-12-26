//! Bot rooms (Salas de Bots): several Bots and the user sharing one
//! conversation. A room persists its membership, lead and shared instructions
//! in the roster, keeps a transcript in a hidden session and routes each user
//! message to the mentioned Bots or to the room leader.
use super::{delegation::DelegationPeer, new_id, Bot, Roster};
use crate::{
    project_appearance::{COLORS, MASCOTS},
    time::now_ms,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;

pub const MAX_GROUP_MEMBERS: usize = 8;
pub const MAX_GROUP_NAME_CHARS: usize = 40;
pub const MAX_GROUP_INSTRUCTIONS_CHARS: usize = 4000;
pub const MAX_ROOM_REQUESTS: usize = 160;
pub const KEEP_ROOM_REQUESTS: usize = 120;
/// Maximum legs a room dispatch chain may walk. Replies posted to the room
/// never re-dispatch other Bots, so a user message is always hop 1; the bound
/// is enforced anyway so a queued/legacy message cannot loop.
pub const MAX_ROOM_HOPS: u32 = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RoomRequestStatus {
    #[default]
    Queued,
    Working,
    Replied,
    Failed,
    Stopped,
}

impl RoomRequestStatus {
    pub fn id(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Working => "working",
            Self::Replied => "replied",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "queued" => Some(Self::Queued),
            "working" => Some(Self::Working),
            "replied" => Some(Self::Replied),
            "failed" => Some(Self::Failed),
            "stopped" => Some(Self::Stopped),
            _ => None,
        }
    }
    pub fn terminal(self) -> bool {
        matches!(self, Self::Replied | Self::Failed | Self::Stopped)
    }
}

/// One Bot's pending or settled answer inside a room message.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RoomRequest {
    pub room_id: String,
    /// Id shared by the user message and every Bot request it routed to.
    pub message_id: String,
    pub bot_id: String,
    /// Snapshot of the Bot's identity when it was addressed.
    pub from: DelegationPeer,
    /// The user's room message text.
    pub text: String,
    pub status: RoomRequestStatus,
    pub reply: Option<String>,
    pub error: Option<String>,
    pub hop: u32,
    pub sent_at: u64,
    pub started_at: Option<u64>,
    pub replied_at: Option<u64>,
    /// How the room message was requested to enter this Bot.
    #[serde(default)]
    pub mode: crate::delivery::SendMode,
    /// Delivery state (queued/steered/delivered/failed) before the reply.
    #[serde(default)]
    pub delivery: crate::delivery::DeliveryStatus,
}
impl Default for RoomRequest {
    fn default() -> Self {
        Self {
            room_id: String::new(),
            message_id: String::new(),
            bot_id: String::new(),
            from: DelegationPeer::default(),
            text: String::new(),
            status: RoomRequestStatus::Queued,
            reply: None,
            error: None,
            hop: 1,
            sent_at: now_ms(),
            started_at: None,
            replied_at: None,
            mode: crate::delivery::SendMode::Queue,
            delivery: crate::delivery::DeliveryStatus::Queued,
        }
    }
}

impl RoomRequest {
    /// Stable id of the transcript card that mirrors this request.
    pub fn card_id(&self) -> String {
        format!("room:{}:{}:{}", self.room_id, self.message_id, self.bot_id)
    }
    /// Whether another reply is still expected.
    pub fn active(&self) -> bool {
        !self.status.terminal()
    }
    /// The `bot-card` row persisted in the room transcript.
    pub fn card_value(&self, room_name: &str) -> Value {
        json!({
            "id": self.card_id(),
            "type": "room-message",
            "roomId": self.room_id,
            "roomName": room_name,
            "messageId": self.message_id,
            "botId": self.bot_id,
            "from": peer_json(&self.from),
            "text": self.text,
            "reply": self.reply,
            "status": self.status.id(),
            "mode": self.mode.id(),
            "delivery": self.delivery.id(),
            "hop": self.hop,
            "sentAt": self.sent_at,
            "startedAt": self.started_at,
            "repliedAt": self.replied_at,
            "error": self.error,
        })
    }
}

fn peer_json(peer: &DelegationPeer) -> Value {
    json!({
        "id": peer.id,
        "name": peer.name,
        "mascot": peer.mascot,
        "color": peer.color,
    })
}

/// Metadata carried by a queued `Message` that came from a room.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MessageRoom {
    pub room_id: String,
    pub room_name: String,
    pub message_id: String,
    pub hop: u32,
    /// Snapshot of the room's shared instructions, injected into the turn.
    pub instructions: String,
    /// Names of the active member Bots, for the turn's room note.
    pub members: Vec<String>,
}
impl MessageRoom {
    /// Prompt handed to the recipient Bot's own conversation. The room
    /// instructions travel as a context prefix so every participating member
    /// receives them with its own permissions and capabilities.
    pub fn prompt(&self, bot_name: &str, text: &str) -> String {
        let members = if self.members.is_empty() {
            "other Bots".to_owned()
        } else {
            self.members.join(", ")
        };
        let shared = if self.instructions.trim().is_empty() {
            String::new()
        } else {
            format!(
                "\nShared room instructions from the user (apply to every Bot in this room):\n{}\n",
                self.instructions.trim()
            )
        };
        format!(
            "[Bot room: {name}]\nYou are {bot} in a shared room with the user and these Bots: {members}. Answer the user directly and concisely; your final reply is posted in the room under your name and does not automatically wake the other Bots. Use bots.send only if the work truly needs a private delegation.{shared}\nUser message in the room:\n{text}",
            name = self.room_name,
            bot = bot_name,
        )
    }
}

/// A room of Bots plus the user. Persisted in `Roster.groups`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BotGroup {
    pub id: String,
    pub name: String,
    pub mascot: String,
    pub color: u32,
    pub bot_ids: Vec<String>,
    pub lead_bot_id: Option<String>,
    pub instructions: String,
    /// Hidden session that stores the room transcript.
    pub session_id: Option<i64>,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<RoomRequest>,
}
impl Default for BotGroup {
    fn default() -> Self {
        Self {
            id: new_id(),
            name: String::new(),
            mascot: MASCOTS[0].to_owned(),
            color: COLORS[1],
            bot_ids: Vec::new(),
            lead_bot_id: None,
            instructions: String::new(),
            session_id: None,
            created_at: now_ms(),
            requests: Vec::new(),
        }
    }
}

impl BotGroup {
    /// Active, non-archived member Bots in membership order.
    pub fn members<'a>(&'a self, roster: &'a Roster) -> Vec<&'a Bot> {
        self.bot_ids
            .iter()
            .filter_map(|id| roster.get(id))
            .filter(|bot| !bot.archived)
            .collect()
    }
    pub fn has_member(&self, roster: &Roster, id: &str) -> bool {
        self.bot_ids
            .iter()
            .any(|member| member == id && roster.get(member).is_some_and(|bot| !bot.archived))
    }
    pub fn normalize(&mut self) {
        self.name = self.name.split_whitespace().collect::<Vec<_>>().join(" ");
        self.name = self.name.chars().take(MAX_GROUP_NAME_CHARS).collect();
        self.mascot = crate::project_appearance::resolve_mascot_id(&self.mascot)
            .unwrap_or_else(|| MASCOTS[0].into());
        if self.color > 0xffffff {
            self.color = COLORS[1];
        }
        self.instructions = self
            .instructions
            .trim()
            .chars()
            .take(MAX_GROUP_INSTRUCTIONS_CHARS)
            .collect();
        for request in &mut self.requests {
            request.room_id = self.id.clone();
        }
        trim_requests(self);
    }
    /// The room's slug handle for mentions, derived from its name.
    pub fn slug(&self) -> String {
        slug(&self.name)
    }
    pub fn request_for(&self, message_id: &str, bot_id: &str) -> Option<&RoomRequest> {
        self.requests
            .iter()
            .rev()
            .find(|request| request.message_id == message_id && request.bot_id == bot_id)
    }
    pub fn request_for_mut(&mut self, message_id: &str, bot_id: &str) -> Option<&mut RoomRequest> {
        self.requests
            .iter_mut()
            .rev()
            .find(|request| request.message_id == message_id && request.bot_id == bot_id)
    }
}

fn trim_requests(group: &mut BotGroup) {
    if group.requests.len() <= MAX_ROOM_REQUESTS {
        return;
    }
    let drop = group.requests.len() - KEEP_ROOM_REQUESTS;
    let mut index = 0;
    group.requests.retain(|request| {
        let keep = index >= drop || !request.status.terminal();
        index += 1;
        keep
    });
}

/// Limits a new room request to the persisted ledger.
pub fn trim_group_requests(group: &mut BotGroup) {
    trim_requests(group);
}

/// Lowercase handle for `@slug` mentions: alphanumeric words joined by `-`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in name.trim().chars() {
        if ch.is_alphanumeric() {
            out.extend(ch.to_lowercase());
            dash = false;
        } else if !out.is_empty() && !dash {
            out.push('-');
            dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Handles that can address a Bot in a room: id, name, label and slugs.
pub fn handles(bot: &Bot) -> Vec<String> {
    let label = bot.label();
    let mut values = vec![bot.id.clone(), bot.name.clone(), label.clone()];
    values.push(slug(&label));
    values.push(slug(&bot.name));
    let mut seen = HashSet::new();
    values
        .into_iter()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty() && seen.insert(value.to_lowercase()))
        .collect()
}

fn starts_ignore_case(rest: &str, handle: &str) -> Option<usize> {
    let mut rest_chars = rest.chars();
    for expected in handle.chars() {
        let actual = rest_chars.next()?;
        if actual.to_lowercase().collect::<String>() != expected.to_lowercase().collect::<String>()
        {
            return None;
        }
    }
    Some(rest.len() - rest_chars.as_str().len())
}

fn mention_boundary(next: Option<char>) -> bool {
    next.is_none_or(|ch| !ch.is_alphanumeric() && ch != '_' && ch != '-')
}

fn mention_start(prev: Option<char>) -> bool {
    prev.is_none_or(|ch| !ch.is_alphanumeric() && ch != '_' && ch != '@')
}

#[derive(Default)]
struct MentionScan {
    ids: Vec<String>,
    unknown: Vec<String>,
}

fn scan_mentions(text: &str, members: &[&Bot]) -> MentionScan {
    let handles_by_member: Vec<Vec<String>> = members.iter().map(|bot| handles(bot)).collect();
    let mut scan = MentionScan::default();
    let mut index = 0;
    while index < text.len() {
        let ch = text[index..].chars().next().unwrap();
        if ch != '@' {
            index += ch.len_utf8();
            continue;
        }
        let prev = text[..index].chars().next_back();
        if !mention_start(prev) {
            index += 1;
            continue;
        }
        let rest = &text[index + 1..];
        let mut best: Option<(usize, usize)> = None; // (matched bytes, member index)
        for (member_index, handles) in handles_by_member.iter().enumerate() {
            for handle in handles {
                if let Some(matched) = starts_ignore_case(rest, handle) {
                    let next = rest[matched..].chars().next();
                    if !mention_boundary(next) {
                        continue;
                    }
                    if best.is_none_or(|(len, _)| matched > len) {
                        best = Some((matched, member_index));
                    }
                }
            }
        }
        if let Some((matched, member_index)) = best {
            let id = members[member_index].id.clone();
            if !scan.ids.contains(&id) {
                scan.ids.push(id);
            }
            index += 1 + matched;
            continue;
        }
        // Unknown mention: consume the token until whitespace/punctuation.
        let token_len = rest
            .chars()
            .take_while(|c| {
                !c.is_whitespace() && !matches!(c, ',' | '.' | ';' | ':' | '!' | '?' | ')' | ']')
            })
            .map(char::len_utf8)
            .sum::<usize>();
        let token = rest[..token_len].trim();
        if !token.is_empty()
            && !scan
                .unknown
                .iter()
                .any(|seen| seen.eq_ignore_ascii_case(token))
        {
            scan.unknown.push(token.to_owned());
        }
        index += if token_len == 0 { 1 } else { 1 + token_len };
    }
    scan
}

/// Result of routing one room message to its recipient Bots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomRoute {
    pub targets: Vec<String>,
    /// Unknown `@tokens` that were ignored because known mentions existed.
    pub unknown: Vec<String>,
}

/// Routes a user message: explicit `@Name`/`@slug` mentions win, otherwise the
/// room leader answers. Unknown mentions are reported instead of silently
/// falling back to the leader. Archived/deleted members are never targets.
pub fn route_message(group: &BotGroup, roster: &Roster, text: &str) -> Result<RoomRoute, String> {
    let members = group.members(roster);
    if members.is_empty() {
        return Err("This room has no active Bots; add a member in its settings".into());
    }
    let scan = scan_mentions(text, &members);
    if !scan.ids.is_empty() {
        return Ok(RoomRoute {
            targets: scan.ids,
            unknown: scan.unknown,
        });
    }
    if !scan.unknown.is_empty() {
        return Err(format!(
            "No Bot in this room matches @{}",
            scan.unknown.join(", @")
        ));
    }
    if let Some(lead) = &group.lead_bot_id {
        if members.iter().any(|bot| &bot.id == lead) {
            return Ok(RoomRoute {
                targets: vec![lead.clone()],
                unknown: Vec::new(),
            });
        }
    }
    Err(
        "This room has no leader. Mention a Bot with @name, or choose a leader in the room settings"
            .into(),
    )
}

/// A room hop is valid only inside the finite dispatch bound.
pub fn hop_allowed(hop: u32) -> bool {
    (1..=MAX_ROOM_HOPS).contains(&hop)
}

/// Resolves an optional lead input (id, name or `@handle`) among `bot_ids`.
pub fn resolve_lead(roster: &Roster, bot_ids: &[String], lead: &str) -> Result<String, String> {
    let raw = lead.trim().trim_start_matches('@');
    if raw.is_empty() {
        return Err("Choose a room leader or leave it empty".into());
    }
    for id in bot_ids {
        let Some(bot) = roster.get(id) else {
            continue;
        };
        let matches = id.eq_ignore_ascii_case(raw)
            || bot.name.trim().eq_ignore_ascii_case(raw)
            || bot.label().eq_ignore_ascii_case(raw)
            || slug(&bot.label()).eq_ignore_ascii_case(raw)
            || slug(&bot.name).eq_ignore_ascii_case(raw)
            || handles(bot)
                .iter()
                .any(|handle| handle.eq_ignore_ascii_case(raw));
        if matches {
            return Ok(id.clone());
        }
    }
    Err("The room leader must be one of its members".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::{Bot, Roster};

    fn bot(id: &str, name: &str) -> Bot {
        Bot {
            id: id.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    fn roster_with(bots: Vec<Bot>) -> Roster {
        let mut roster = Roster {
            bots,
            ..Default::default()
        };
        roster.normalize();
        roster
    }

    #[test]
    fn slug_handles_normalize_names() {
        assert_eq!(slug("Leader - NativeCode"), "leader-nativecode");
        assert_eq!(slug("  Correo  "), "correo");
        assert_eq!(slug("Revisor_2"), "revisor-2");
        assert_eq!(slug(""), "");
    }

    #[test]
    fn room_routes_mentions_and_falls_back_to_the_leader() {
        let roster = roster_with(vec![bot("a", "Atlas"), bot("b", "Marea"), bot("c", "Nube")]);
        let mut group = BotGroup {
            id: "room-1".into(),
            name: "Equipo".into(),
            bot_ids: vec!["a".into(), "b".into(), "c".into()],
            lead_bot_id: Some("a".into()),
            ..Default::default()
        };
        group.normalize();
        // No mention: the leader answers.
        let route = route_message(&group, &roster, "¿Cómo va el PR?").unwrap();
        assert_eq!(route.targets, vec!["a".to_string()]);
        // @Name and @slug both address the Bot, in mention order, deduplicated.
        let route = route_message(
            &group,
            &roster,
            "@Marea revisa esto; @nube y @marea de nuevo",
        )
        .unwrap();
        assert_eq!(route.targets, vec!["b".to_string(), "c".to_string()]);
        // An unknown mention never silently falls back to the leader.
        let error = route_message(&group, &roster, "@Nadie mira esto").unwrap_err();
        assert!(error.contains("@Nadie"), "{error}");
        // Emails are not mentions: the leader still answers.
        let route = route_message(&group, &roster, "escribe a team@example.com").unwrap();
        assert_eq!(route.targets, vec!["a".to_string()]);
        // Without a leader an unaddressed message asks for a selector.
        group.lead_bot_id = None;
        let error = route_message(&group, &roster, "hola a todos").unwrap_err();
        assert!(error.contains("no leader"), "{error}");
        // Archived bots are ignored as targets and as leaders.
        let mut roster = roster;
        roster.get_mut("a").unwrap().archived = true;
        group.lead_bot_id = Some("a".into());
        let route = route_message(&group, &roster, "@Marea hola").unwrap();
        assert_eq!(route.targets, vec!["b".to_string()]);
        assert!(route_message(&group, &roster, "hola").is_err());
    }

    #[test]
    fn room_prompt_injects_shared_instructions_once() {
        let room = MessageRoom {
            room_id: "room-1".into(),
            room_name: "Equipo".into(),
            message_id: "m1".into(),
            hop: 1,
            instructions: "Responde en español y cita archivos.".into(),
            members: vec!["Atlas".into(), "Marea".into()],
        };
        let prompt = room.prompt("Marea", "Revisa el diff");
        assert!(prompt.contains("[Bot room: Equipo]"));
        assert!(prompt.contains("You are Marea"));
        assert!(prompt.contains("Atlas, Marea"));
        assert!(prompt.contains("Responde en español y cita archivos."));
        assert!(prompt.contains("User message in the room:\nRevisa el diff"));
        assert!(prompt.contains("does not automatically wake the other Bots"));
        let empty = MessageRoom {
            instructions: "  ".into(),
            ..room.clone()
        };
        let prompt = empty.prompt("Marea", "Hola");
        assert!(!prompt.contains("Shared room instructions"));
        assert_eq!(MAX_ROOM_HOPS, 4);
        assert!(hop_allowed(1));
        assert!(hop_allowed(MAX_ROOM_HOPS));
        assert!(!hop_allowed(MAX_ROOM_HOPS + 1));
        assert!(!hop_allowed(0));
    }

    #[test]
    fn room_request_ledger_round_trips_and_renders_a_card() {
        let peer = DelegationPeer {
            id: "b".into(),
            name: "Marea".into(),
            mascot: "cat".into(),
            color: 0x4f8ef7,
        };
        let record = RoomRequest {
            room_id: "room-1".into(),
            message_id: "msg-1".into(),
            bot_id: "b".into(),
            from: peer,
            text: "Revisa esto".into(),
            status: RoomRequestStatus::Working,
            hop: 1,
            ..Default::default()
        };
        assert_eq!(record.card_id(), "room:room-1:msg-1:b");
        let card = record.card_value("Equipo");
        assert_eq!(card["type"], "room-message");
        assert_eq!(card["from"]["name"], "Marea");
        assert_eq!(card["status"], "working");
        assert_eq!(card["mode"], "queue");
        assert_eq!(card["delivery"], "queued");
        assert!(record.active());
        let encoded = serde_json::to_string(&record).unwrap();
        let loaded: RoomRequest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(loaded.card_id(), record.card_id());
        assert_eq!(loaded.status, RoomRequestStatus::Working);
        let legacy: RoomRequest = serde_json::from_str(
            r#"{"roomId":"r","messageId":"m","botId":"b","status":"working"}"#,
        )
        .unwrap();
        assert_eq!(legacy.mode, crate::delivery::SendMode::Queue);
        assert_eq!(legacy.delivery, crate::delivery::DeliveryStatus::Queued);
        assert!(RoomRequestStatus::parse("replied") == Some(RoomRequestStatus::Replied));
        assert!(RoomRequestStatus::Replied.terminal());
        assert!(RoomRequestStatus::Failed.terminal());
        assert!(RoomRequestStatus::Stopped.terminal());
        assert!(!RoomRequestStatus::Queued.terminal());
    }

    #[test]
    fn roster_validates_rooms_limits_members_and_cleans_deleted_or_archived_bots() {
        let mut bots: Vec<Bot> = vec![bot("a", "Atlas"), bot("b", "Marea")];
        for index in 0..8 {
            bots.push(bot(&format!("x{index}"), &format!("Extra {index}")));
        }
        let mut archived = bot("z", "Zeta");
        archived.archived = true;
        bots.push(archived);
        let mut roster = roster_with(bots);

        let created = roster
            .create_group(
                "  Equipo   Core  ",
                &["a".into(), "b".into()],
                Some("@marea"),
                "  Responde en español.  ",
                None,
                None,
            )
            .unwrap();
        assert_eq!(created.name, "Equipo Core");
        assert_eq!(created.bot_ids, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(created.lead_bot_id.as_deref(), Some("b"));
        assert_eq!(created.instructions, "Responde en español.");
        assert!(created.created_at > 0);
        assert_eq!(roster.groups.len(), 1);

        // Names are unique case-insensitively and instructions are bounded.
        assert!(roster
            .create_group("equipo core", &["a".into()], None, "", None, None)
            .unwrap_err()
            .contains("already exists"));
        assert!(roster
            .create_group("Long", &["a".into()], None, &"x".repeat(4001), None, None)
            .unwrap_err()
            .contains("4000"));
        // Archived members and unknown leaders are refused.
        assert!(roster
            .create_group("Archived", &["z".into()], None, "", None, None)
            .unwrap_err()
            .contains("archived"));
        assert!(roster
            .create_group("No lead", &["a".into()], Some("z"), "", None, None)
            .unwrap_err()
            .contains("members"));
        assert!(roster
            .create_group("Empty", &[], None, "", None, None)
            .unwrap_err()
            .contains("at least one"));
        // More than eight members is rejected.
        let nine: Vec<String> = ["a", "b", "x0", "x1", "x2", "x3", "x4", "x5", "x6"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert!(roster
            .create_group("Too many", &nine, None, "", None, None)
            .unwrap_err()
            .contains("at most 8"));

        // Updating members drops a removed leader unless one is supplied.
        let updated = roster
            .update_group(
                &created.id,
                Some("Equipo"),
                Some(&["a".to_string(), "x0".to_string()]),
                None,
                Some("Nueva nota"),
                None,
                None,
            )
            .unwrap();
        assert_eq!(updated.name, "Equipo");
        assert_eq!(updated.lead_bot_id, None);
        assert_eq!(updated.instructions, "Nueva nota");
        let with_lead = roster
            .update_group(
                &created.id,
                None,
                None,
                Some(Some("Atlas")),
                None,
                None,
                None,
            )
            .unwrap();
        assert_eq!(with_lead.lead_bot_id.as_deref(), Some("a"));
        assert!(roster
            .update_group(
                &created.id,
                None,
                None,
                Some(Some("Nube")),
                None,
                None,
                None
            )
            .unwrap_err()
            .contains("members"));

        // Archiving a Bot removes it from every room and clears its lead.
        roster.get_mut("a").unwrap().archived = true;
        roster.normalize_groups();
        let normalized = roster.group(&created.id).unwrap().clone();
        assert_eq!(normalized.bot_ids, vec!["x0".to_string()]);
        assert_eq!(normalized.lead_bot_id, None);

        // Deleting a Bot clears its membership; deleting a room never deletes Bots.
        roster.bots.retain(|bot| bot.id != "x0");
        roster.normalize_groups();
        let before = roster.bots.len();
        assert!(roster.group(&created.id).unwrap().bot_ids.is_empty());
        let removed = roster.delete_group("Equipo").unwrap();
        assert_eq!(removed.id, created.id);
        assert_eq!(roster.bots.len(), before);
        assert!(roster.group("Equipo").is_none());
        assert!(roster
            .delete_group("missing")
            .unwrap_err()
            .contains("not found"));
    }

    #[test]
    fn group_api_validation_and_persistence_round_trip() {
        let mut roster = Roster::default();
        roster.bots.push(bot("a", "Atlas"));
        roster.bots.push(bot("b", "Marea"));
        roster
            .create_group(
                "Equipo",
                &["a".into(), "b".into()],
                Some("a"),
                "contexto",
                None,
                None,
            )
            .unwrap();
        let saved = serde_json::to_string(&roster).unwrap();
        assert!(saved.contains("\"groups\""));
        let loaded: Roster = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.groups.len(), 1);
        assert_eq!(loaded.groups[0].lead_bot_id.as_deref(), Some("a"));
        assert_eq!(loaded.groups[0].instructions, "contexto");

        let validate = crate::bot::api::validate;
        assert!(validate(
            "bots.groups.create",
            &json!({"name":"Equipo","botIds":["a","b"],"leadBotId":"a","instructions":"ctx"})
        )
        .is_ok());
        assert!(validate("bots.groups.create", &json!({"name":"Equipo"})).is_err());
        assert!(validate(
            "bots.groups.create",
            &json!({"name":"Equipo","botIds":["a","b","c","d","e","f","g","h","i"]})
        )
        .is_err());
        assert!(validate(
            "bots.groups.create",
            &json!({"name":"Equipo","botIds":["a"],"extra":true})
        )
        .is_err());
        assert!(validate("bots.groups.list", &json!({})).is_ok());
        assert!(validate("bots.groups.read", &json!({"name":"Equipo"})).is_ok());
        assert!(validate("bots.groups.read", &json!({})).is_err());
        assert!(validate(
            "bots.groups.update",
            &json!({"id":"g1","leadBotId":null,"botIds":["a"]})
        )
        .is_ok());
        assert!(validate("bots.groups.update", &json!({"id":"g1","leadBotId":12})).is_err());
        assert!(validate(
            "bots.groups.update",
            &json!({"id":"g1","instructions":"x".repeat(4001)})
        )
        .is_err());
    }
}
