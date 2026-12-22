use super::memory::{Kind, Scope, Source};
use serde_json::Value;
/// Reject misspelled fields and ambiguous types before any app mutation.
pub fn validate(action: &str, input: &Value) -> Result<(), String> {
    let fields = match action {
        "models.list" | "soul.read" | "habits.list" => "",
        "sessions.list" | "folders.list" | "worktrees.list" => "project",
        "sessions.read" => "sessionId project before limit maxChars charOffset",
        "sessions.start" => "prompt project harness model modelSettings effort runtimeMode title draft reveal workspaceMode worktreeBase worktreeCwd placement besideSessionId notifyOnComplete",
        "sessions.send" => "sessionId prompt project notifyOnComplete",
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
        "habits.add" => "name instructions schedule",
        "habits.update" => "id name instructions schedule enabled",
        "habits.run" | "habits.remove" => "id",
        "chat.card" => "type repo number note sessionId options name instructions schedule",
        "cards.list" => "limit",
        "cards.dismiss" => "id",
        "diary.read" => "limit",
        "diary.add" => "text",
        "monos.list" => "includeArchived",
        "monos.read" | "monos.archive" | "monos.restore" => "id",
        "monos.create" => "name role mascot color projects heartbeatMinutes maxActiveSessions showStartedSessionsInSidebar useSidebarFolders subsessions pinned category",
        "monos.update" => "id name role mascot color projects heartbeatMinutes maxActiveSessions showStartedSessionsInSidebar useSidebarFolders subsessions pinned category",
        "monos.categories.list" => "",
        "monos.categories.create" => "name",
        "monos.categories.rename" => "id name newName",
        "monos.categories.delete" => "id name",
        "monos.categories.reorder" => "order",
        "monos.send" => "id name text threadId",
        "monos.export_template" => "id ids name description markdown",
        "monos.import_template" => "template preview overwrite importSkills",
        "skills.list" => "",
        "skills.preview" | "skills.install" => "definition",
        "skills.remove" => "name",
        "skills.assign" => "bot skill enabled",
        _ => return Err("Unknown app action. Run app help".into()),
    };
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
            "importance",
        ]
        .contains(&key.as_str())
            && value.as_u64().is_none()
        {
            return Err(format!("{key} must be a non-negative integer"));
        }
        if key == "before" && !value.is_string() && value.as_u64().is_none() {
            return Err("before must be a turn ID".into());
        }
        if matches!(key.as_str(), "id" | "sessionId" | "besideSessionId")
            && !value.is_string()
            && value.as_u64().is_none()
        {
            return Err(format!("{key} must be an ID"));
        }
        if (action.starts_with("monos.") || action == "cards.dismiss")
            && key == "id"
            && value.as_str().is_none_or(|s| s.trim().is_empty())
        {
            return Err(format!("{key} must be a Bot or card ID string"));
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
            "importance",
            "id",
            "sessionId",
            "besideSessionId",
            "modelSettings",
            "schedule",
            "tags",
            "options",
            "projects",
            "subsessions",
            "ids",
            "template",
            "definition",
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
        if key == "category"
            && !value.is_null()
            && value.as_str().is_none_or(|target| target.len() > 256)
        {
            return Err("category must be null or a category id or name".into());
        }
        if key == "order"
            && value.as_array().is_none_or(|items| {
                items.len() > crate::mono::MAX_CATEGORIES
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
    }
    if let Some(name) = input.get("name") {
        let limit = if action == "monos.export_template" {
            crate::mono::template::MAX_TEMPLATE_NAME_CHARS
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
            !trimmed.is_empty() && trimmed.chars().count() <= crate::mono::MAX_CATEGORY_NAME_CHARS
        });
        if !valid {
            return Err(format!(
                "newName must contain 1–{} characters",
                crate::mono::MAX_CATEGORY_NAME_CHARS
            ));
        }
    }
    if action == "monos.categories.create"
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("monos.categories.create needs a category name".into());
    }
    if action == "monos.categories.rename"
        && input
            .get("id")
            .and_then(Value::as_str)
            .is_none_or(|id| id.trim().is_empty())
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("monos.categories.rename needs id or name".into());
    }
    if action == "monos.categories.rename"
        && input
            .get("newName")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("monos.categories.rename needs newName".into());
    }
    if action == "monos.categories.delete"
        && input
            .get("id")
            .and_then(Value::as_str)
            .is_none_or(|id| id.trim().is_empty())
        && input
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        return Err("monos.categories.delete needs id or name".into());
    }
    if let Some(role) = input.get("role") {
        if role
            .as_str()
            .is_none_or(|s| s.chars().count() > crate::mono::MAX_ROLE_CHARS)
        {
            return Err(format!(
                "role must be at most {} characters",
                crate::mono::MAX_ROLE_CHARS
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
        if !(1..=crate::mono::MAX_ACTIVE_SESSIONS as u64).contains(&max) {
            return Err(format!(
                "maxActiveSessions must be from 1 to {}",
                crate::mono::MAX_ACTIVE_SESSIONS
            ));
        }
    }
    if action == "monos.send" {
        if input
            .get("id")
            .and_then(Value::as_str)
            .is_none_or(|id| id.trim().is_empty())
            && input
                .get("name")
                .and_then(Value::as_str)
                .is_none_or(|name| name.trim().is_empty())
        {
            return Err("monos.send needs id or name".into());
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
    if action == "monos.import_template" && input.get("template").is_none() {
        return Err("monos.import_template needs a template".into());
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
        assert!(validate(
            "monos.create",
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
        assert!(validate("monos.create", &json!({"color": "blue"})).is_err());
        assert!(validate("monos.create", &json!({"projects": "not-an-array"})).is_err());
        assert!(validate("monos.create", &json!({"maxActiveSessions": 0})).is_err());
        assert!(validate("monos.create", &json!({"maxActiveSessions": 21})).is_err());
        assert!(validate("monos.create", &json!({"heartbeatMinutes": 2})).is_err());
        assert!(validate("monos.create", &json!({"name": "x".repeat(41)})).is_err());
        assert!(validate("monos.create", &json!({"role": "Reviews pull requests"})).is_ok());
        assert!(validate(
            "monos.update",
            &json!({"id": "m1", "role": "Reviews pull requests"})
        )
        .is_ok());
        assert!(validate(
            "monos.create",
            &json!({"role": "x".repeat(crate::mono::MAX_ROLE_CHARS + 1)})
        )
        .is_err());
        assert!(validate("monos.create", &json!({"role": 12})).is_err());
        assert!(validate(
            "monos.create",
            &json!({"subsessions": {"harness": "codex", "other": "x"}})
        )
        .is_err());
        assert!(validate("monos.archive", &json!({"id": 12})).is_err());
        assert!(validate("monos.update", &json!({"id": "m1", "archived": true})).is_err());
        assert!(validate("monos.list", &json!({"includeArchived": "yes"})).is_err());
        assert!(validate(
            "monos.update",
            &json!({"id": "m1", "pinned": true, "category": "Personal"})
        )
        .is_ok());
        assert!(validate("monos.update", &json!({"id": "m1", "pinned": "yes"})).is_err());
        assert!(validate("monos.update", &json!({"id": "m1", "category": 4})).is_err());
        assert!(validate("monos.update", &json!({"id": "m1", "category": null})).is_ok());
        assert!(validate("monos.categories.list", &json!({})).is_ok());
        assert!(validate("monos.categories.create", &json!({"name": "Personal"})).is_ok());
        assert!(validate("monos.categories.create", &json!({})).is_err());
        assert!(validate("monos.categories.create", &json!({"name": "  "})).is_err());
        assert!(validate(
            "monos.categories.rename",
            &json!({"id": "c1", "newName": "Projects"})
        )
        .is_ok());
        assert!(validate(
            "monos.categories.rename",
            &json!({"name": "Personal", "newName": "Projects"})
        )
        .is_ok());
        assert!(validate("monos.categories.rename", &json!({"id": "c1"})).is_err());
        assert!(validate(
            "monos.categories.rename",
            &json!({"id": "c1", "newName": " "})
        )
        .is_err());
        assert!(validate("monos.categories.delete", &json!({"name": "Personal"})).is_ok());
        assert!(validate("monos.categories.delete", &json!({})).is_err());
        assert!(validate(
            "monos.categories.reorder",
            &json!({"order": ["Projects", "Personal"]})
        )
        .is_ok());
        assert!(validate("monos.categories.reorder", &json!({"order": "Projects"})).is_err());
        assert!(validate("monos.categories.reorder", &json!({"order": [1, 2]})).is_err());
        assert!(validate(
            "monos.send",
            &json!({"name": "Correo", "text": "Revisa el PR"})
        )
        .is_ok());
        assert!(validate("monos.send", &json!({"id": "m2", "text": "Hola"})).is_ok());
        assert!(validate("monos.send", &json!({"text": "Hola"})).is_err());
        assert!(validate("monos.send", &json!({"name": "Correo", "text": "  "})).is_err());
        assert!(validate(
            "monos.send",
            &json!({"name": "Correo", "text": "Hola", "threadId": ""})
        )
        .is_err());
        assert!(validate(
            "monos.send",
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
        assert!(validate("monos.export_template", &json!({})).is_ok());
        assert!(validate(
            "monos.export_template",
            &json!({"id": "m1", "name": "Reviewer", "description": "Reusable", "markdown": true})
        )
        .is_ok());
        assert!(validate(
            "monos.export_template",
            &json!({"ids": ["m1", "m2"], "markdown": "yes"})
        )
        .is_err());
        assert!(validate("monos.export_template", &json!({"ids": "m1"})).is_err());
        assert!(validate("monos.export_template", &json!({"ids": [1]})).is_err());
        assert!(validate("monos.export_template", &json!({"extra": true})).is_err());
        assert!(validate(
            "monos.import_template",
            &json!({"template": {"format": "native-code-bot-template", "version": 1, "bots": []}})
        )
        .is_ok());
        assert!(validate(
            "monos.import_template",
            &json!({"template": "{\"format\":\"native-code-bot-template\"}", "preview": true, "overwrite": false, "importSkills": true})
        )
        .is_ok());
        assert!(validate("monos.import_template", &json!({})).is_err());
        assert!(validate("monos.import_template", &json!({"template": 12})).is_err());
        assert!(validate(
            "monos.import_template",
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
    }
}
