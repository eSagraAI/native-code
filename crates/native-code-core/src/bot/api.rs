use super::memory::{Kind, Scope, Source};
use serde_json::Value;
/// Reject misspelled fields and ambiguous types before any app mutation.
pub fn validate(action: &str, input: &Value) -> Result<(), String> {
    let fields = match action {
        "logs.path" | "models.list" | "soul.read" | "habits.list" => "",
        "sessions.list" | "folders.list" | "worktrees.list" => "project",
        "sessions.read" => "sessionId project before limit maxChars charOffset",
        "sessions.start" => "prompt project harness model modelSettings effort runtimeMode title draft reveal workspaceMode worktreeBase worktreeCwd placement besideSessionId notifyOnComplete",
        "sessions.send" => "sessionId prompt project notifyOnComplete mode",
        "sessions.draft" => "sessionId prompt project",
        "sessions.stop" | "sessions.archive" | "sessions.delete" => "sessionId project",
        "worktrees.create" => "branch base existing project",
        "folders.move" => "sessionId folderId newFolderName project",
        "notes.list" => "limit offset",
        "notes.read" => "id",
        "notes.write" => "id title body tags",
        "todos.list" => "status project limit offset",
        "todos.read" => "id",
        "todos.create" => "title body status priority project tags",
        "todos.update" => "id title body status priority project tags",
        "todos.complete" => "id done",
        "todos.delete" => "id",
        "inbox.list" => "kind botId sessionId limit",
        "inbox.resolve" => "id action answers option",
        "artifacts.list" => "kind limit offset",
        "artifacts.read" => "id",
        "artifacts.write" => "id kind title body summary",
        "soul.update" => "text expectedHash",
        "memory.read" => "topic",
        "memory.search" => "query since limit",
        "memory.add" => "fact topic until kind tags pin importance source scope",
        "memory.replace" => "find fact topic until kind tags pin importance source scope",
        "memory.remove" => "find topic",
        "memory.pin" => "find topic pin",
        "memory.fit" => "topic",
        "memory.history" => "topic limit",
        "memory.show_revision" | "memory.diff" | "memory.revert" => "id",
        "habits.add" => "name instructions schedule",
        "habits.update" => "id name instructions schedule enabled",
        "habits.run" | "habits.remove" => "id",
        "chat.note" => "text kind",
        "chat.card" => "type repo number note sessionId options name instructions schedule",
        "cards.list" => "limit",
        "cards.dismiss" => "id",
        "diary.read" => "limit",
        "diary.add" => "text",
        "bots.list" => "includeArchived",
        "bots.read" | "bots.archive" | "bots.restore" => "id",
        "bots.create" => "name role mascot color projects proactivity notesPerTurn quietHours heartbeatMinutes maxActiveSessions showStartedSessionsInSidebar useSidebarFolders subsessions fallback pinned category",
        "bots.update" => "id name role mascot color projects proactivity notesPerTurn quietHours heartbeatMinutes maxActiveSessions showStartedSessionsInSidebar useSidebarFolders subsessions fallback pinned category",
        "bots.categories.list" => "",
        "bots.categories.create" => "name",
        "bots.categories.rename" => "id name newName",
        "bots.categories.delete" => "id name",
        "bots.categories.reorder" => "order",
        "bots.groups.list" => "",
        "bots.groups.read" | "bots.groups.delete" => "id name",
        "bots.groups.create" => "name mascot color botIds leadBotId instructions",
        "bots.groups.update" => "id name mascot color botIds leadBotId instructions",
        "bots.send" => "id name text threadId botThread mode",
        "bots.threads.list" => "id includeArchived",
        "bots.threads.create" => "id title folder",
        "bots.threads.rename" => "id thread title",
        "bots.threads.archive" => "id thread archived",
        "bots.threads.move" => "id thread folder",
        "bots.threads.folders.list" => "id",
        "bots.threads.folders.create" => "id name global",
        "bots.threads.folders.rename" => "id folder newName",
        "bots.threads.folders.delete" => "id folder",
        "bots.export_template" => "id ids name description markdown",
        "bots.import_template" => "template preview overwrite importSkills",
        "skills.list" => "",
        "skills.preview" | "skills.install" => "definition",
        "skills.remove" => "name",
        "skills.assign" => "bot skill enabled",
        "mcp.list" => "",
        "mcp.add" | "mcp.update" => "name server enabled",
        "mcp.remove" | "mcp.test" => "name",
        "mcp.import" => "provider name",
        "backup.inspect" | "backup.export" => "path",
        "backup.restore" => "path passphrase",
        "automations.list" => "project limit offset",
        "automations.read" | "automations.pause" | "automations.resume" | "automations.run"
        | "automations.delete" | "automations.undo" => "id",
        "automations.create" => {
            "name prompt project schedule triggers harness model modelSettings runtimeMode workspaceMode reuseSession missedRunGraceMinutes onLimit enabled"
        }
        "automations.update" => {
            "id name prompt project schedule triggers harness model modelSettings runtimeMode workspaceMode reuseSession missedRunGraceMinutes onLimit enabled"
        }
        "webhooks.list" => "",
        "webhooks.read" | "webhooks.delete" | "webhooks.rotate_secret" | "webhooks.test" => "id",
        "webhooks.create" => "name description destination target template enabled",
        "webhooks.update" => "id name description destination target template enabled",
        "webhooks.deliveries" => "id limit",
        "telegram.status" | "telegram.disconnect" | "telegram.chats"
        | "telegram.regenerate_code" => "botId",
        "telegram.connect" => "botId token deleteWebhook",
        "telegram.unlink_chat" => "botId chatId",
        "proactivity.list" => "",
        "proactivity.propose" => "topic title detail source session sessionId agent agentId botId",
        "proactivity.complete" | "proactivity.dismiss" => "id",
        "proactivity.clear" => "agent pending history",
        _ => return Err("Unknown app action. Run app help".into()),
    };
    if matches!(
        action,
        "backup.inspect" | "backup.export" | "backup.restore"
    ) {
        let path = input
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|path| !path.is_empty() && path.len() <= 4096);
        let Some(path) = path else {
            return Err(format!(
                "{action} needs path (an absolute .ncbak file path)"
            ));
        };
        if !std::path::Path::new(path).is_absolute() {
            return Err("Provide an absolute .ncbak file path".into());
        }
        if action == "backup.restore" {
            let passphrase = input.get("passphrase").and_then(Value::as_str);
            if !passphrase.is_some_and(|value| (8..=1024).contains(&value.len())) {
                return Err("Provide a passphrase of at least 8 characters".into());
            }
        }
        if action == "backup.export"
            && input
                .as_object()
                .is_some_and(|fields| fields.contains_key("passphrase"))
        {
            return Err(
                "backup.export does not take a passphrase; it generates one and stores it in the Vault."
                    .into(),
            );
        }
    }
    for (key, value) in input.as_object().ok_or("Input must be an object")? {
        if !fields.split_whitespace().any(|f| f == key) {
            return Err(format!("{action} does not take {key}"));
        }
        if [
            "draft",
            "reveal",
            "notifyOnComplete",
            "existing",
            "enabled",
            "done",
            "includeArchived",
            "showStartedSessionsInSidebar",
            "useSidebarFolders",
            "pin",
            "pinned",
            "markdown",
            "preview",
            "overwrite",
            "importSkills",
            "reuseSession",
            "archived",
            "global",
            "pending",
            "history",
            "deleteWebhook",
        ]
        .contains(&key.as_str())
            && !value.is_boolean()
        {
            return Err(format!("{key} must be true or false"));
        }
        if [
            "limit",
            "offset",
            "maxChars",
            "charOffset",
            "number",
            "heartbeatMinutes",
            "maxActiveSessions",
            "notesPerTurn",
            "importance",
            "missedRunGraceMinutes",
        ]
        .contains(&key.as_str())
            && value.as_u64().is_none()
        {
            return Err(format!("{key} must be a non-negative integer"));
        }
        if key == "before" && !value.is_string() && value.as_u64().is_none() {
            return Err("before must be a turn ID".into());
        }
        // Only a JSON integer is accepted: strings (including anything that
        // looks like a command or a session name) are rejected here.
        if key == "session" && value.as_i64().is_none() {
            return Err("session must be a numeric session ID".into());
        }
        if matches!(key.as_str(), "id" | "sessionId" | "besideSessionId")
            && !value.is_string()
            && value.as_u64().is_none()
        {
            return Err(format!("{key} must be an ID"));
        }
        if (action.starts_with("bots.")
            || action.starts_with("automations.")
            || action.starts_with("webhooks.")
            || matches!(
                action,
                "cards.dismiss" | "proactivity.complete" | "proactivity.dismiss"
            ))
            && key == "id"
            && value.as_str().is_none_or(|s| s.trim().is_empty())
        {
            return Err(format!(
                "{key} must be a Bot, automation, webhook or card ID string"
            ));
        }
        if matches!(
            action,
            "memory.show_revision" | "memory.diff" | "memory.revert"
        ) && key == "id"
            && value.as_str().is_none_or(|s| s.trim().is_empty())
        {
            return Err(format!("{action} needs a non-empty string id"));
        }
        if ![
            "draft",
            "reveal",
            "notifyOnComplete",
            "existing",
            "enabled",
            "done",
            "includeArchived",
            "showStartedSessionsInSidebar",
            "useSidebarFolders",
            "pin",
            "pinned",
            "markdown",
            "preview",
            "overwrite",
            "importSkills",
            "reuseSession",
            "archived",
            "global",
            "folder",
            "category",
            "order",
            "before",
            "limit",
            "offset",
            "maxChars",
            "charOffset",
            "number",
            "heartbeatMinutes",
            "maxActiveSessions",
            "notesPerTurn",
            "quietHours",
            "importance",
            "missedRunGraceMinutes",
            "id",
            "sessionId",
            "besideSessionId",
            "modelSettings",
            "schedule",
            "triggers",
            "tags",
            "options",
            "projects",
            "subsessions",
            "fallback",
            "onLimit",
            "ids",
            "template",
            "definition",
            "server",
            "botIds",
            "leadBotId",
            "instructions",
            "pending",
            "history",
            "agent",
            "agentId",
            "botId",
            "topic",
            "detail",
            "source",
            "session",
            "botId",
            "token",
        ]
        .contains(&key.as_str())
            && !value.is_string()
        {
            return Err(format!("{key} must be text"));
        }
        if key == "projects"
            && value.as_array().is_none_or(|paths| {
                paths.len() > 20
                    || paths.iter().any(|path| {
                        path.as_str()
                            .is_none_or(|p| p.trim().is_empty() || p.len() > 4096)
                    })
            })
        {
            return Err("projects must be an array of up to 20 project paths".into());
        }
        if matches!(key.as_str(), "folder" | "thread" | "botThread" | "title")
            && action.starts_with("bots.")
            && !(key == "folder" && value.is_null())
            && value
                .as_str()
                .is_none_or(|target| target.trim().is_empty() || target.len() > 256)
        {
            return Err(format!(
                "{key} must be a non-empty string of at most 256 bytes"
            ));
        }
        if key == "category"
            && !value.is_null()
            && value.as_str().is_none_or(|target| target.len() > 256)
        {
            return Err("category must be null or a category id or name".into());
        }
        if key == "botIds"
            && value.as_array().is_none_or(|items| {
                items.len() > crate::bot::room::MAX_GROUP_MEMBERS
                    || items.iter().any(|item| {
                        item.as_str()
                            .is_none_or(|id| id.trim().is_empty() || id.len() > 128)
                    })
            })
        {
            return Err(format!(
                "botIds must be an array of up to {} Bot IDs",
                crate::bot::room::MAX_GROUP_MEMBERS
            ));
        }
        if key == "leadBotId"
            && !value.is_null()
            && value
                .as_str()
                .is_none_or(|lead| lead.trim().is_empty() || lead.len() > 128)
        {
            return Err("leadBotId must be null or a Bot ID, name or @handle".into());
        }
        if key == "order"
            && value.as_array().is_none_or(|items| {
                items.len() > crate::bot::MAX_CATEGORIES
                    || items.iter().any(|item| {
                        item.as_str()
                            .is_none_or(|name| name.trim().is_empty() || name.len() > 256)
                    })
            })
        {
            return Err("order must be an array of category ids or names".into());
        }
        if key == "subsessions"
            && !value.is_null()
            && value.as_object().is_none_or(|object| {
                object
                    .keys()
                    .any(|k| !matches!(k.as_str(), "harness" | "model" | "effort"))
                    || object.values().any(|v| {
                        !v.is_null()
                            && v.as_str()
                                .is_none_or(|s| s.trim().is_empty() || s.len() > 256)
                    })
            })
        {
            return Err(
                "subsessions must be null or an object with harness, model and effort".into(),
            );
        }
        if key == "fallback" {
            crate::agent::fallback_from_json(value)?;
        }
        if key == "onLimit" && !matches!(value.as_str(), Some("queue" | "skip" | "fallback")) {
            return Err("onLimit must be queue, skip or fallback".into());
        }
    }
    if let Some(name) = input.get("name") {
        let limit = if action == "bots.export_template" {
            crate::bot::template::MAX_TEMPLATE_NAME_CHARS
        } else if action.starts_with("automations.") {
            200
        } else {
            40
        };
        if name.as_str().is_none_or(|s| s.chars().count() > limit) {
            return Err(format!("name must be at most {limit} characters"));
        }
    }
    if let Some(new_name) = input.get("newName") {
        let valid = new_name.as_str().is_some_and(|name| {
            let trimmed = name.trim();
            !trimmed.is_empty() && trimmed.chars().count() <= crate::bot::MAX_CATEGORY_NAME_CHARS
        });
        if !valid {
            return Err(format!(
                "newName must contain 1–{} characters",
                crate::bot::MAX_CATEGORY_NAME_CHARS
            ));
        }
    }
    if matches!(
        action,
        "bots.groups.read" | "bots.groups.delete" | "bots.groups.update"
    ) && input
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(|id| id.trim().is_empty())
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err(format!("{action} needs id or name"));
    }
    if action == "bots.groups.create"
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("bots.groups.create needs a room name".into());
    }
    if action == "bots.groups.create"
        && input
            .get("botIds")
            .and_then(Value::as_array)
            .is_none_or(|ids| ids.is_empty())
    {
        return Err("bots.groups.create needs botIds".into());
    }
    if let Some(instructions) = input.get("instructions") {
        if instructions.as_str().is_none_or(|text| {
            text.chars().count() > crate::bot::room::MAX_GROUP_INSTRUCTIONS_CHARS
        }) {
            return Err(format!(
                "instructions must be at most {} characters",
                crate::bot::room::MAX_GROUP_INSTRUCTIONS_CHARS
            ));
        }
    }
    if action == "bots.categories.create"
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("bots.categories.create needs a category name".into());
    }
    if action == "bots.categories.rename"
        && input
            .get("id")
            .and_then(Value::as_str)
            .is_none_or(|id| id.trim().is_empty())
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("bots.categories.rename needs id or name".into());
    }
    if action == "bots.categories.rename"
        && input
            .get("newName")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("bots.categories.rename needs newName".into());
    }
    if action == "bots.categories.delete"
        && input
            .get("id")
            .and_then(Value::as_str)
            .is_none_or(|id| id.trim().is_empty())
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("bots.categories.delete needs id or name".into());
    }
    if let Some(role) = input.get("role") {
        if role
            .as_str()
            .is_none_or(|s| s.chars().count() > crate::bot::MAX_ROLE_CHARS)
        {
            return Err(format!(
                "role must be at most {} characters",
                crate::bot::MAX_ROLE_CHARS
            ));
        }
    }
    if let Some(mascot) = input.get("mascot") {
        if mascot.as_str().is_none_or(|s| s.is_empty() || s.len() > 64) {
            return Err("mascot must name a known avatar".into());
        }
    }
    if let Some(color) = input.get("color") {
        let valid = color.as_str().is_some_and(|text| {
            let hex = text.trim().strip_prefix('#').unwrap_or(text);
            hex.len() == 6
                && hex.chars().all(|c| c.is_ascii_hexdigit())
                && u32::from_str_radix(hex, 16).is_ok_and(|c| c <= 0xffffff)
        });
        if !valid {
            return Err("color must be a hex color like #4f8ef7".into());
        }
    }
    if let Some(minutes) = input.get("heartbeatMinutes").and_then(Value::as_u64) {
        if minutes > 1440 || minutes != 0 && minutes < 5 {
            return Err("heartbeatMinutes must be 0 (off) or from 5 to 1440".into());
        }
    }
    if let Some(max) = input.get("maxActiveSessions").and_then(Value::as_u64) {
        if !(1..=crate::bot::MAX_ACTIVE_SESSIONS as u64).contains(&max) {
            return Err(format!(
                "maxActiveSessions must be from 1 to {}",
                crate::bot::MAX_ACTIVE_SESSIONS
            ));
        }
    }
    if action == "chat.note" {
        crate::bot::proactivity::note_card(input, 0)?;
    }
    if matches!(action, "proactivity.complete" | "proactivity.dismiss")
        && input
            .get("id")
            .and_then(Value::as_str)
            .is_none_or(|id| id.trim().is_empty())
    {
        return Err(format!("{action} needs id (a follow-up ID)"));
    }
    if action == "proactivity.propose" {
        for key in [
            "topic", "title", "detail", "source", "agent", "agentId", "botId",
        ] {
            if input.get(key).is_some_and(|value| value.as_str().is_none()) {
                return Err(format!("{key} must be text"));
            }
        }
        if input
            .get("title")
            .and_then(Value::as_str)
            .is_none_or(|title| title.trim().is_empty())
        {
            return Err("title must be a non-empty question or headline".into());
        }
    }
    if action == "proactivity.clear"
        && !["pending", "history"]
            .iter()
            .any(|key| input.get(*key).and_then(Value::as_bool) == Some(true))
    {
        return Err("proactivity.clear needs pending:true, history:true or both".into());
    }
    if let Some(level) = input.get("proactivity") {
        if level
            .as_str()
            .and_then(crate::bot::Proactivity::parse)
            .is_none()
        {
            return Err("proactivity must be off, milestones or narrated".into());
        }
    }
    if let Some(notes) = input.get("notesPerTurn").and_then(Value::as_u64) {
        let max = crate::bot::proactivity::MAX_NOTES_PER_TURN;
        if !(1..=u64::from(max)).contains(&notes) {
            return Err(format!("notesPerTurn must be from 1 to {max}"));
        }
    }
    if let Some(window) = input.get("quietHours").filter(|value| !value.is_null()) {
        crate::bot::QuietHours::from_json(window)?;
    }
    if action == "bots.send" {
        if input
            .get("id")
            .and_then(Value::as_str)
            .is_none_or(|id| id.trim().is_empty())
            && input
                .get("name")
                .and_then(Value::as_str)
                .is_none_or(|name| name.trim().is_empty())
        {
            return Err("bots.send needs id or name".into());
        }
        if input
            .get("text")
            .and_then(Value::as_str)
            .is_none_or(|text| text.trim().is_empty() || text.len() > 240_000)
        {
            return Err("text must contain 1–240000 bytes".into());
        }
        if input
            .get("threadId")
            .and_then(Value::as_str)
            .is_some_and(|id| id.trim().is_empty() || id.len() > 128)
        {
            return Err("threadId must be a non-empty string of at most 128 bytes".into());
        }
        if input
            .get("botThread")
            .and_then(Value::as_str)
            .is_some_and(|id| id.trim().is_empty() || id.len() > 128)
        {
            return Err("botThread must be a non-empty string of at most 128 bytes".into());
        }
    }
    if input.get("mode").is_some() && crate::delivery::mode_from_input(input).is_err() {
        return Err("mode must be auto, steer or queue".into());
    }
    if matches!(
        action,
        "bots.threads.rename" | "bots.threads.archive" | "bots.threads.move"
    ) && input.get("thread").is_none()
    {
        return Err(format!("{action} needs thread (id or title)"));
    }
    if action == "bots.threads.rename" && input.get("title").is_none() {
        return Err("bots.threads.rename needs title".into());
    }
    if action == "bots.threads.move" && input.get("folder").is_none() {
        return Err("bots.threads.move needs folder (id or name, or null)".into());
    }
    if action == "bots.threads.folders.create" && input.get("name").is_none() {
        return Err("bots.threads.folders.create needs a folder name".into());
    }
    if matches!(
        action,
        "bots.threads.folders.rename" | "bots.threads.folders.delete"
    ) && input.get("folder").is_none_or(Value::is_null)
    {
        return Err(format!("{action} needs folder (id or name)"));
    }
    if action == "bots.threads.folders.rename" && input.get("newName").is_none() {
        return Err("bots.threads.folders.rename needs newName".into());
    }
    if action == "diary.add"
        && input
            .get("text")
            .and_then(Value::as_str)
            .is_none_or(|text| text.trim().is_empty() || text.chars().count() > 1000)
    {
        return Err("text must contain 1–1000 characters".into());
    }
    if matches!(action, "memory.add" | "memory.replace") {
        if let Some(kind) = input.get("kind").and_then(Value::as_str) {
            if Kind::parse(kind).is_none() {
                return Err("kind must be fact, preference, decision, project or procedure".into());
            }
        }
        if let Some(scope) = input.get("scope").and_then(Value::as_str) {
            if Scope::parse(scope).is_none() {
                return Err("scope must be bot, project or topic".into());
            }
        }
        if let Some(source) = input.get("source").and_then(Value::as_str) {
            if Source::parse(source).is_none() {
                return Err("source must be user, bot, file, web, email or system".into());
            }
        }
        if input
            .get("importance")
            .and_then(Value::as_u64)
            .is_some_and(|n| n > 10)
        {
            return Err("importance must be from 0 to 10".into());
        }
    }
    if action == "memory.pin" && input.get("pin").and_then(Value::as_bool).is_none() {
        return Err("pin must be true or false".into());
    }
    if input.get("modelSettings").is_some_and(|value| {
        value
            .as_object()
            .is_none_or(|values| values.values().any(|v| !v.is_string()))
    }) {
        return Err("modelSettings must be an object of strings".into());
    }
    if input["draft"] == true && input["notifyOnComplete"] == true {
        return Err("An unsent draft cannot send a completion notification".into());
    }
    if input.get("runtimeMode").is_some_and(|v| {
        !matches!(
            v.as_str(),
            Some("read-only" | "supervised" | "auto-accept-edits" | "auto" | "full-access")
        )
    }) {
        return Err("Unknown runtimeMode".into());
    }
    if input
        .get("workspaceMode")
        .is_some_and(|v| !matches!(v.as_str(), Some("current" | "worktree")))
    {
        return Err("workspaceMode must be current or worktree".into());
    }
    if input
        .get("placement")
        .is_some_and(|v| !matches!(v.as_str(), Some("tab" | "right" | "down")))
    {
        return Err("placement must be tab, right or down".into());
    }
    if input.get("besideSessionId").is_some()
        && !matches!(input["placement"].as_str(), Some("right" | "down"))
    {
        return Err("besideSessionId requires placement right or down".into());
    }
    if input.get("tags").is_some_and(|v| {
        v.as_array().is_none_or(|a| {
            a.len() > crate::todos::MAX_TAGS
                || a.iter().any(|v| {
                    v.as_str()
                        .is_none_or(|s| s.len() > crate::todos::MAX_TAG_LENGTH)
                })
        })
    }) {
        return Err("tags must be an array of up to 20 short strings".into());
    }
    if let Some(ids) = input.get("ids") {
        if ids.as_array().is_none_or(|ids| {
            ids.len() > 20
                || ids.iter().any(|id| {
                    id.as_str()
                        .is_none_or(|s| s.trim().is_empty() || s.len() > 128)
                })
        }) {
            return Err("ids must be an array of up to 20 Bot IDs".into());
        }
    }
    if let Some(template) = input.get("template") {
        if template.as_object().is_none() && template.as_str().is_none() {
            return Err("template must be a Bot template object or JSON string".into());
        }
    }
    if matches!(action, "skills.preview" | "skills.install")
        && input.get("definition").and_then(Value::as_object).is_none()
    {
        return Err(format!("{action} needs a definition object"));
    }
    if action == "skills.remove"
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty() || name.len() > 64)
    {
        return Err("skills.remove needs a skill name".into());
    }
    if action == "skills.assign"
        && (input
            .get("bot")
            .and_then(Value::as_str)
            .is_none_or(|bot| bot.trim().is_empty() || bot.len() > 256)
            || input
                .get("skill")
                .and_then(Value::as_str)
                .is_none_or(|skill| skill.trim().is_empty() || skill.len() > 96))
    {
        return Err("skills.assign needs bot and skill".into());
    }
    if matches!(action, "mcp.add" | "mcp.update") {
        let name = input
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| !name.trim().is_empty());
        let server = input.get("server").is_some_and(Value::is_object);
        if !name || !server {
            return Err(format!("{action} needs name and a server object"));
        }
        if let Some(server) = input.get("server") {
            if !server.get("name").is_some_and(Value::is_string) {
                return Err(format!("{action} server needs a name"));
            }
        }
    }
    if matches!(action, "mcp.remove" | "mcp.test")
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err(format!("{action} needs name"));
    }
    if action == "bots.import_template" && input.get("template").is_none() {
        return Err("bots.import_template needs a template".into());
    }
    if action.starts_with("automations.") {
        validate_automations(action, input)?;
    }
    if action.starts_with("webhooks.") {
        crate::webhooks::tools::validate(action, input)?;
    }
    if action.starts_with("telegram.") {
        crate::telegram::tools::validate(action, input)?;
    }
    if action.starts_with("todos.") {
        if input.get("status").is_some_and(|v| {
            v.as_str()
                .and_then(crate::todos::TodoStatus::from_id)
                .is_none()
        }) {
            return Err("status must be backlog, todo, in_progress or done".into());
        }
        if input.get("priority").is_some_and(|v| {
            v.as_str()
                .and_then(crate::todos::TodoPriority::from_id)
                .is_none()
        }) {
            return Err("priority must be none, low, medium, high or urgent".into());
        }
        if input.get("id").is_some_and(|v| v.as_str().is_none()) {
            return Err("id must be a to-do ID".into());
        }
    }
    if matches!(
        action,
        "memory.show_revision" | "memory.diff" | "memory.revert"
    ) && input.get("id").is_none()
    {
        return Err(format!("{action} needs id"));
    }
    Ok(())
}

fn valid_clock_time(value: &str) -> bool {
    value.split_once(':').is_some_and(|(hour, minute)| {
        hour.len() == 2
            && minute.len() == 2
            && hour.parse::<u8>().is_ok_and(|hour| hour < 24)
            && minute.parse::<u8>().is_ok_and(|minute| minute < 60)
    })
}

fn validate_schedule_input(value: &Value) -> Result<(), String> {
    let object = value.as_object().ok_or("schedule must be an object")?;
    if let Some(key) = object.keys().find(|key| {
        !matches!(
            key.as_str(),
            "kind" | "time" | "minute" | "dayOfWeek" | "day_of_week"
        )
    }) {
        return Err(format!("schedule does not take {key}"));
    }
    if let Some(kind) = object.get("kind") {
        if !matches!(
            kind.as_str(),
            Some("hourly" | "daily" | "weekdays" | "weekly")
        ) {
            return Err("schedule.kind must be hourly, daily, weekdays or weekly".into());
        }
    }
    if let Some(time) = object.get("time") {
        if time.as_str().is_none_or(|time| !valid_clock_time(time)) {
            return Err("schedule.time must be HH:MM".into());
        }
    }
    if let Some(minute) = object.get("minute") {
        if minute.as_u64().is_none_or(|minute| minute > 59) {
            return Err("schedule.minute must be 0–59".into());
        }
    }
    if let Some(day) = object
        .get("dayOfWeek")
        .or_else(|| object.get("day_of_week"))
    {
        if day.as_u64().is_none_or(|day| day > 6) {
            return Err("schedule.dayOfWeek must be 0–6".into());
        }
    }
    Ok(())
}

fn validate_trigger_input(value: &Value) -> Result<(), String> {
    let object = value.as_object().ok_or("triggers must be objects")?;
    if let Some(key) = object.keys().find(|key| {
        !matches!(
            key.as_str(),
            "id" | "kind"
                | "event"
                | "scheduleKind"
                | "schedule_kind"
                | "time"
                | "minute"
                | "dayOfWeek"
                | "day_of_week"
                | "repos"
                | "repo"
                | "branch"
                | "actor"
                | "app"
                | "triggerConfig"
                | "trigger_config"
                | "account"
                | "filter"
                | "notifyBot"
                | "notify_bot"
                | "subscription"
        )
    }) {
        return Err(format!("trigger does not take {key}"));
    }
    let kind = object.get("kind").and_then(Value::as_str).unwrap_or("time");
    if !matches!(
        kind,
        "time"
            | "github"
            | "linear"
            | "jira"
            | "gitlab"
            | "gitea"
            | "azuredevops"
            | "webhook"
            | "app_event"
    ) {
        return Err(
            "trigger kind must be time, github, linear, jira, gitlab, gitea, azuredevops, webhook or app_event"
                .into(),
        );
    }
    let app_event_keys = [
        "app",
        "triggerConfig",
        "trigger_config",
        "account",
        "filter",
        "notifyBot",
        "notify_bot",
        "subscription",
    ];
    if kind == "app_event" {
        let app = object.get("app").and_then(Value::as_str);
        if app.is_none_or(|app| {
            let app = app.trim();
            app.is_empty()
                || app.len() > 80
                || !app
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        }) {
            return Err("App event triggers need app (for example github)".into());
        }
        let config = object
            .get("triggerConfig")
            .or_else(|| object.get("trigger_config"));
        if let Some(config) = config {
            if !config.is_null() && !config.is_object() {
                return Err("triggerConfig must be a JSON object".into());
            }
            let too_large = match serde_json::to_string(config) {
                Ok(raw) => raw.len() > 16 * 1024,
                Err(_) => true,
            };
            if too_large {
                return Err("triggerConfig is too large (maximum 16 KiB)".into());
            }
        }
        if let Some(account) = object.get("account") {
            if account.as_str().is_none_or(|account| {
                account.len() > 200 || account.chars().any(|c| c.is_control())
            }) {
                return Err("trigger account must be text under 200 characters".into());
            }
        }
        if let Some(filter) = object.get("filter") {
            if filter
                .as_str()
                .is_none_or(|filter| filter.len() > 400 || filter.chars().any(|c| c.is_control()))
            {
                return Err("trigger filter must be text under 400 characters".into());
            }
        }
        if let Some(notify) = object.get("notifyBot").or_else(|| object.get("notify_bot")) {
            if !notify.is_null() && notify.as_bool().is_none() {
                return Err("notifyBot must be true or false".into());
            }
        }
        if let Some(subscription) = object.get("subscription") {
            if !subscription.is_null() && !subscription.is_object() {
                return Err("trigger subscription must be an object".into());
            }
        }
    } else if app_event_keys.iter().any(|key| object.contains_key(*key)) {
        return Err(
            "Only app_event triggers take app, triggerConfig, account, filter or notifyBot".into(),
        );
    }
    if let Some(event) = object.get("event") {
        if event.as_str().is_none_or(|event| event.len() > 200) {
            return Err("trigger event must be text under 200 characters".into());
        }
    }
    if kind != "time"
        && object
            .get("event")
            .and_then(Value::as_str)
            .is_none_or(|event| event.trim().is_empty())
    {
        return Err("Event triggers need an event".into());
    }
    if let Some(schedule) = object
        .get("scheduleKind")
        .or_else(|| object.get("schedule_kind"))
    {
        if !matches!(
            schedule.as_str(),
            Some("hourly" | "daily" | "weekdays" | "weekly")
        ) {
            return Err("trigger scheduleKind must be hourly, daily, weekdays or weekly".into());
        }
    }
    if let Some(time) = object.get("time") {
        if time.as_str().is_none_or(|time| !valid_clock_time(time)) {
            return Err("trigger time must be HH:MM".into());
        }
    }
    if let Some(minute) = object.get("minute") {
        if minute.as_u64().is_none_or(|minute| minute > 59) {
            return Err("trigger minute must be 0–59".into());
        }
    }
    if let Some(day) = object
        .get("dayOfWeek")
        .or_else(|| object.get("day_of_week"))
    {
        if day.as_u64().is_none_or(|day| day > 6) {
            return Err("trigger dayOfWeek must be 0–6".into());
        }
    }
    for (key, max) in [("id", 200), ("repo", 400), ("branch", 400), ("actor", 200)] {
        if let Some(value) = object.get(key) {
            if value.as_str().is_none_or(|text| text.len() > max) {
                return Err(format!("trigger {key} must be text under {max} characters"));
            }
        }
    }
    if let Some(repos) = object.get("repos") {
        let items = repos
            .as_array()
            .ok_or("trigger repos must be an array of repository names")?;
        if items.len() > 50
            || items
                .iter()
                .any(|repo| repo.as_str().is_none_or(|repo| repo.len() > 400))
        {
            return Err("trigger repos must be up to 50 repository names".into());
        }
    }
    Ok(())
}

fn validate_automations(action: &str, input: &Value) -> Result<(), String> {
    if matches!(
        action,
        "automations.read"
            | "automations.update"
            | "automations.pause"
            | "automations.resume"
            | "automations.run"
            | "automations.delete"
            | "automations.undo"
    ) && input
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(|id| id.trim().is_empty())
    {
        return Err("Provide id of the automation".into());
    }
    if matches!(action, "automations.create" | "automations.update") {
        for (key, max) in [("name", 200usize), ("prompt", 1_000_000)] {
            if let Some(value) = input.get(key) {
                if value
                    .as_str()
                    .is_none_or(|text| text.trim().is_empty() || text.len() > max)
                {
                    return Err(format!("{key} must contain 1–{max} bytes"));
                }
            } else if action == "automations.create" {
                return Err(format!("{key} is required"));
            }
        }
    }
    if action == "automations.update" {
        let field = [
            "name",
            "prompt",
            "project",
            "schedule",
            "triggers",
            "harness",
            "model",
            "modelSettings",
            "runtimeMode",
            "workspaceMode",
            "reuseSession",
            "missedRunGraceMinutes",
            "onLimit",
            "enabled",
        ]
        .iter()
        .any(|key| input.get(*key).is_some());
        if !field {
            return Err("automations.update needs a field to change".into());
        }
    }
    if let Some(value) = input.get("runtimeMode") {
        if !matches!(
            value.as_str(),
            Some("read-only" | "supervised" | "auto-accept-edits" | "auto" | "full-access")
        ) {
            return Err(
                "runtimeMode must be read-only, supervised, auto-accept-edits, auto or full-access"
                    .into(),
            );
        }
    }
    if let Some(value) = input.get("workspaceMode") {
        if !matches!(value.as_str(), Some("current" | "worktree")) {
            return Err("workspaceMode must be current or worktree".into());
        }
    }
    if let Some(value) = input.get("missedRunGraceMinutes") {
        if value.as_u64().is_none_or(|grace| grace > 43_200) {
            return Err("missedRunGraceMinutes must be from 0 to 43200".into());
        }
    }
    let has_schedule = input.get("schedule").is_some_and(|value| !value.is_null());
    let has_triggers = input.get("triggers").is_some_and(|value| !value.is_null());
    if has_schedule && has_triggers {
        return Err("Provide schedule or triggers, not both".into());
    }
    if let Some(value) = input.get("schedule").filter(|value| !value.is_null()) {
        validate_schedule_input(value)?;
    }
    if let Some(value) = input.get("triggers").filter(|value| !value.is_null()) {
        let items = value.as_array().ok_or("triggers must be an array")?;
        if items.len() > 20 {
            return Err("triggers must contain at most 20 entries".into());
        }
        for item in items {
            validate_trigger_input(item)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn validates_before_mutation() {
        assert!(validate("sessions.start", &json!({"prompt":"x","draft":"false"})).is_err());
        assert!(validate("sessions.delete", &json!({"sessionId":1,"force":true})).is_err());
        assert!(validate("logs.path", &json!({})).is_ok());
        assert!(validate("logs.path", &json!({"extra": true})).is_err());
        assert!(validate("sessions.start", &json!({"runtimeMode":"unsafe"})).is_err());
        assert!(validate(
            "sessions.start",
            &json!({"prompt":"x","project":"/code","draft":true})
        )
        .is_ok());
        assert!(validate(
            "sessions.start",
            &json!({"prompt":"x","workspaceMode":"checkout"})
        )
        .is_err());
        assert!(validate(
            "sessions.start",
            &json!({"prompt":"x","workspaceMode":"worktree"})
        )
        .is_ok());
    }
    #[test]
    fn validates_bot_management_cards_and_diary() {
        assert!(validate("bots.list", &json!({})).is_ok());
        assert!(validate("monos.list", &json!({})).is_err());
        assert!(validate(
            "bots.create",
            &json!({
                "name": "Atlas",
                "color": "#4f8ef7",
                "projects": ["/repo"],
                "heartbeatMinutes": 30,
                "maxActiveSessions": 4,
                "subsessions": {"harness": "codex", "model": "gpt-6.1-sol", "effort": "low"}
            })
        )
        .is_ok());
        assert!(validate("bots.create", &json!({"color": "blue"})).is_err());
        assert!(validate("bots.create", &json!({"projects": "not-an-array"})).is_err());
        assert!(validate("bots.create", &json!({"maxActiveSessions": 0})).is_err());
        assert!(validate("bots.create", &json!({"maxActiveSessions": 21})).is_err());
        assert!(validate("bots.create", &json!({"heartbeatMinutes": 2})).is_err());
        assert!(validate("bots.create", &json!({"name": "x".repeat(41)})).is_err());
        assert!(validate("bots.create", &json!({"role": "Reviews pull requests"})).is_ok());
        assert!(validate(
            "bots.update",
            &json!({"id": "m1", "role": "Reviews pull requests"})
        )
        .is_ok());
        assert!(validate(
            "bots.create",
            &json!({"role": "x".repeat(crate::bot::MAX_ROLE_CHARS + 1)})
        )
        .is_err());
        assert!(validate("bots.create", &json!({"role": 12})).is_err());
        assert!(validate(
            "bots.create",
            &json!({"subsessions": {"harness": "codex", "other": "x"}})
        )
        .is_err());
        assert!(validate(
            "bots.create",
            &json!({"fallback": {"harness": "codex", "model": "gpt-6", "model_settings": {"fast": "true"}, "effort": "high"}})
        )
        .is_ok());
        assert!(validate("bots.create", &json!({"fallback": {"harness": "codex"}})).is_err());
        assert!(validate(
            "bots.create",
            &json!({"fallback": {"harness": "codex", "model": "gpt-6", "account": "x"}})
        )
        .is_err());
        assert!(validate("bots.archive", &json!({"id": 12})).is_err());
        assert!(validate("bots.update", &json!({"id": "m1", "archived": true})).is_err());
        assert!(validate("bots.list", &json!({"includeArchived": "yes"})).is_err());
        assert!(validate(
            "bots.update",
            &json!({"id": "m1", "pinned": true, "category": "Personal"})
        )
        .is_ok());
        assert!(validate("bots.update", &json!({"id": "m1", "pinned": "yes"})).is_err());
        assert!(validate("bots.update", &json!({"id": "m1", "category": 4})).is_err());
        assert!(validate("bots.update", &json!({"id": "m1", "category": null})).is_ok());
        assert!(validate("bots.categories.list", &json!({})).is_ok());
        assert!(validate("bots.categories.create", &json!({"name": "Personal"})).is_ok());
        assert!(validate("bots.categories.create", &json!({})).is_err());
        assert!(validate("bots.categories.create", &json!({"name": "  "})).is_err());
        assert!(validate(
            "bots.categories.rename",
            &json!({"id": "c1", "newName": "Projects"})
        )
        .is_ok());
        assert!(validate(
            "bots.categories.rename",
            &json!({"name": "Personal", "newName": "Projects"})
        )
        .is_ok());
        assert!(validate("bots.categories.rename", &json!({"id": "c1"})).is_err());
        assert!(validate(
            "bots.categories.rename",
            &json!({"id": "c1", "newName": " "})
        )
        .is_err());
        assert!(validate("bots.categories.delete", &json!({"name": "Personal"})).is_ok());
        assert!(validate("bots.categories.delete", &json!({})).is_err());
        assert!(validate(
            "bots.categories.reorder",
            &json!({"order": ["Projects", "Personal"]})
        )
        .is_ok());
        assert!(validate("bots.categories.reorder", &json!({"order": "Projects"})).is_err());
        assert!(validate("bots.categories.reorder", &json!({"order": [1, 2]})).is_err());
        assert!(validate(
            "bots.send",
            &json!({"name": "Correo", "text": "Revisa el PR"})
        )
        .is_ok());
        assert!(validate("bots.send", &json!({"id": "m2", "text": "Hola"})).is_ok());
        assert!(validate("bots.send", &json!({"text": "Hola"})).is_err());
        assert!(validate("bots.send", &json!({"name": "Correo", "text": "  "})).is_err());
        assert!(validate(
            "bots.send",
            &json!({"name": "Correo", "text": "Hola", "threadId": ""})
        )
        .is_err());
        assert!(validate(
            "bots.send",
            &json!({"name": "Correo", "text": "Hola", "extra": true})
        )
        .is_err());
        assert!(validate("cards.list", &json!({})).is_ok());
        assert!(validate("cards.dismiss", &json!({"id": "card-1"})).is_ok());
        assert!(validate("cards.dismiss", &json!({"id": 12})).is_err());
        assert!(validate("diary.add", &json!({"text": "Reviewed PR"})).is_ok());
        assert!(validate("diary.add", &json!({"text": "   "})).is_err());
        assert!(validate("diary.read", &json!({"limit": 10})).is_ok());
    }
    #[test]
    fn validates_template_and_skill_actions() {
        assert!(validate("bots.export_template", &json!({})).is_ok());
        assert!(validate(
            "bots.export_template",
            &json!({"id": "m1", "name": "Reviewer", "description": "Reusable", "markdown": true})
        )
        .is_ok());
        assert!(validate(
            "bots.export_template",
            &json!({"ids": ["m1", "m2"], "markdown": "yes"})
        )
        .is_err());
        assert!(validate("bots.export_template", &json!({"ids": "m1"})).is_err());
        assert!(validate("bots.export_template", &json!({"ids": [1]})).is_err());
        assert!(validate("bots.export_template", &json!({"extra": true})).is_err());
        assert!(validate(
            "bots.import_template",
            &json!({"template": {"format": "native-code-bot-template", "version": 1, "bots": []}})
        )
        .is_ok());
        assert!(validate(
            "bots.import_template",
            &json!({"template": "{\"format\":\"native-code-bot-template\"}", "preview": true, "overwrite": false, "importSkills": true})
        )
        .is_ok());
        assert!(validate("bots.import_template", &json!({})).is_err());
        assert!(validate("bots.import_template", &json!({"template": 12})).is_err());
        assert!(validate(
            "bots.import_template",
            &json!({"template": {}, "preview": "no"})
        )
        .is_err());
        assert!(validate("skills.list", &json!({})).is_ok());
        let def = json!({"name": "review-pr", "instructions": "Read the diff."});
        assert!(validate("skills.preview", &json!({"definition": def})).is_ok());
        assert!(validate("skills.install", &json!({"definition": def})).is_ok());
        assert!(validate("skills.preview", &json!({})).is_err());
        assert!(validate("skills.install", &json!({"definition": "text"})).is_err());
        assert!(validate("skills.remove", &json!({"name": "review-pr"})).is_ok());
        assert!(validate("skills.remove", &json!({"name": ""})).is_err());
        assert!(validate("skills.remove", &json!({})).is_err());
        assert!(validate(
            "skills.assign",
            &json!({"bot": "m1", "skill": "review-pr", "enabled": false})
        )
        .is_ok());
        assert!(validate("skills.assign", &json!({"bot": "m1", "skill": "review-pr"})).is_ok());
        assert!(validate("skills.assign", &json!({"bot": "m1"})).is_err());
        assert!(validate(
            "skills.assign",
            &json!({"bot": "m1", "skill": "review-pr", "enabled": "no"})
        )
        .is_err());
        // Native Code MCP registry actions.
        assert!(validate("mcp.list", &json!({})).is_ok());
        let server = json!({
            "name": "searxng",
            "transport": {"type": "stdio", "command": "docker"}
        });
        assert!(validate("mcp.add", &json!({"name": "searxng", "server": server})).is_ok());
        assert!(validate(
            "mcp.update",
            &json!({"name": "searxng", "server": server, "enabled": false})
        )
        .is_ok());
        assert!(validate("mcp.add", &json!({"name": "searxng"})).is_err());
        assert!(validate("mcp.add", &json!({"name": "searxng", "server": "text"})).is_err());
        assert!(validate(
            "mcp.add",
            &json!({"name": "searxng", "server": {"command": "x"}})
        )
        .is_err());
        assert!(validate("mcp.remove", &json!({"name": "searxng"})).is_ok());
        assert!(validate("mcp.remove", &json!({})).is_err());
        assert!(validate("mcp.test", &json!({"name": "searxng"})).is_ok());
        assert!(validate("mcp.test", &json!({})).is_err());
        assert!(validate(
            "mcp.import",
            &json!({"provider": "claude", "name": "searxng"})
        )
        .is_ok());
        assert!(validate("mcp.import", &json!({"provider": 3})).is_err());
    }

    #[test]
    fn validates_bot_automations_actions() {
        assert!(validate(
            "automations.create",
            &json!({
                "name": "Morning digest",
                "prompt": "Summarize changes",
                "project": "/repo",
                "schedule": {"kind": "daily", "time": "09:00"},
                "runtimeMode": "auto",
                "workspaceMode": "current",
                "reuseSession": true,
                "missedRunGraceMinutes": 720,
                "enabled": true
            })
        )
        .is_ok());
        assert!(validate(
            "automations.create",
            &json!({
                "name": "Review PRs",
                "prompt": "Review",
                "triggers": [
                    {"kind": "github", "event": "pull_request_opened", "repos": ["acme/app"]},
                    {"kind": "time", "scheduleKind": "weekly", "dayOfWeek": 1, "time": "10:00"}
                ]
            })
        )
        .is_ok());
        assert!(validate("automations.create", &json!({"prompt": "x"})).is_err());
        assert!(validate("automations.create", &json!({"name": "x"})).is_err());
        assert!(validate("automations.create", &json!({"name": "  ", "prompt": "x"})).is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "extra": true})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "schedule": {"kind": "monthly"}})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "schedule": {"kind": "daily", "time": "25:00"}})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "schedule": {"kind": "daily", "minute": 60}})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "schedule": {"kind": "weekly", "dayOfWeek": 7}})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "schedule": {"kind": "daily", "extra": 1}})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "schedule": {"kind": "daily"}, "triggers": []})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "triggers": [{"kind": "github"}]})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "triggers": [{"kind": "slack", "event": "x"}]})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "triggers": "nope"})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "triggers": [{"kind": "github", "event": "x", "repos": "acme/app"}]})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "runtimeMode": "root"})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "runtimeMode": "read-only"})
        )
        .is_ok());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "workspaceMode": "existing"})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "reuseSession": "yes"})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "missedRunGraceMinutes": -1})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "missedRunGraceMinutes": 43201})
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "onLimit": "queue"})
        )
        .is_ok());
        assert!(validate(
            "automations.create",
            &json!({"name": "x", "prompt": "y", "onLimit": "retry"})
        )
        .is_err());
        assert!(validate(
            "automations.update",
            &json!({"id": "a1", "onLimit": "fallback"})
        )
        .is_ok());
        assert!(validate(
            "automations.update",
            &json!({"id": "a1", "onLimit": "drop"})
        )
        .is_err());
        assert!(validate("automations.update", &json!({"id": "a1"})).is_err());
        assert!(validate(
            "automations.update",
            &json!({"id": "a1", "name": "Renamed", "enabled": false})
        )
        .is_ok());
        assert!(validate("automations.update", &json!({"id": 12, "name": "x"})).is_err());
        assert!(validate("automations.pause", &json!({"id": "a1"})).is_ok());
        assert!(validate("automations.resume", &json!({"id": "a1"})).is_ok());
        assert!(validate("automations.run", &json!({"id": "a1"})).is_ok());
        assert!(validate("automations.delete", &json!({"id": "a1"})).is_ok());
        assert!(validate("automations.undo", &json!({"id": "a1"})).is_ok());
        assert!(validate("automations.undo", &json!({"id": ""})).is_err());
        assert!(validate("automations.undo", &json!({})).is_err());
        assert!(validate("automations.list", &json!({})).is_ok());
        assert!(validate("automations.list", &json!({"project": "/repo", "limit": 5})).is_ok());
        assert!(validate("automations.list", &json!({"limit": "5"})).is_err());
        assert!(validate("automations.read", &json!({"id": "a1"})).is_ok());
        assert!(validate(
            "automations.create",
            &json!({
                "name": "Watch",
                "prompt": "Handle",
                "triggers": [{
                    "kind": "app_event",
                    "app": "github",
                    "event": "GITHUB_COMMIT_EVENT",
                    "triggerConfig": {"owner": "acme", "repo": "app"},
                    "account": "Personal",
                    "filter": "action=opened"
                }]
            })
        )
        .is_ok());
        assert!(validate(
            "automations.create",
            &json!({
                "name": "Watch",
                "prompt": "Handle",
                "triggers": [{"kind": "app_event", "event": "GITHUB_COMMIT_EVENT"}]
            })
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({
                "name": "Watch",
                "prompt": "Handle",
                "triggers": [{"kind": "github", "event": "issue_opened", "app": "github"}]
            })
        )
        .is_err());
        assert!(validate(
            "automations.create",
            &json!({
                "name": "Watch",
                "prompt": "Handle",
                "triggers": [{
                    "kind": "app_event",
                    "app": "github",
                    "event": "GITHUB_COMMIT_EVENT",
                    "triggerConfig": [1]
                }]
            })
        )
        .is_err());
    }

    #[test]
    fn validates_memory_history_actions() {
        assert!(validate("memory.history", &json!({})).is_ok());
        assert!(validate("memory.history", &json!({"topic": "ui", "limit": 5})).is_ok());
        assert!(validate("memory.history", &json!({"limit": "5"})).is_err());
        assert!(validate("memory.history", &json!({"extra": true})).is_err());
        assert!(validate("memory.show_revision", &json!({"id": "rev-1"})).is_ok());
        assert!(validate("memory.diff", &json!({"id": "rev-1"})).is_ok());
        assert!(validate("memory.revert", &json!({"id": "rev-1"})).is_ok());
        assert!(validate("memory.show_revision", &json!({"id": ""})).is_err());
        assert!(validate("memory.revert", &json!({"id": 12})).is_err());
        assert!(validate("memory.revert", &json!({})).is_err());
        assert!(validate("memory.diff", &json!({"id": "rev-1", "extra": true})).is_err());

        // Thread notes were removed: their public actions are unknown now.
        for action in [
            "sessions.notes.list",
            "sessions.notes.add",
            "sessions.notes.update",
            "sessions.notes.delete",
        ] {
            assert!(
                validate(action, &json!({"sessionId": 7})).is_err(),
                "{action} must be rejected"
            );
        }
    }
}
