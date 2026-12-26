//! Desktop work references belong to conversation blocks, not the Bot roster.
//! Keep projection separate from persistence so opening a Bot never rewrites it.
use serde_json::{json, Value};
use std::collections::HashMap;

pub fn session_handle(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().map(crate::store::desktop_session_handle))
}

pub(crate) fn document_cards(block: &Value) -> Vec<Value> {
    block["artifactCards"].as_array().into_iter().flatten().filter_map(|card| {
        let id = card["id"].as_str()?;
        let kind = card["kind"].as_str()?;
        if id.is_empty() || !matches!(kind, "document" | "html") { return None; }
        Some(json!({"id":format!("artifact:{id}"),"type":"document","documentId":id,
            "kind":kind,"title":card["title"].as_str().unwrap_or("Document"),"summary":card["summary"]}))
    }).collect()
}

/// A visual block's document, keyed by its visual id so republishing replaces it.
pub(crate) fn visual_document(block: &Value) -> Option<super::Document> {
    if block["role"] != "visual" {
        return None;
    }
    let visual: crate::visual::VisualDocument =
        serde_json::from_str(block["text"].as_str()?).ok()?;
    let at = block["sentAt"].as_u64().unwrap_or_default();
    Some(super::Document {
        id: format!("visual:{}", visual.id),
        kind: "visual".into(),
        title: visual.title.clone(),
        summary: String::new(),
        body: block["text"].as_str()?.into(),
        created_at: at,
        updated_at: at,
    })
}

fn launch(value: &Value) -> Option<Value> {
    let id = value["sessionId"].as_str().or(value["id"].as_str())?;
    if id.is_empty()
        || id.len() > 512
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    {
        return None;
    }
    let cwd = value["cwd"].as_str()?.trim();
    let model = value["model"].as_str()?.trim();
    let harness = value["harness"].as_str()?;
    // Match desktop HARNESSES, including providers not yet executable natively.
    if cwd.is_empty()
        || model.is_empty()
        || ![
            "codex",
            "claude",
            "cursor",
            "opencode",
            "pi",
            "omp",
            "fx",
            "hermes",
            "antigravity",
            "devin",
            "grok",
        ]
        .contains(&harness)
    {
        return None;
    }
    let title = value["title"].as_str()?.trim();
    Some(
        json!({"sessionId":id,"cwd":cwd,"title":if title.is_empty(){"Agent session".into()}else{title.chars().take(300).collect::<String>()},"harness":harness,"model":model}),
    )
}

/// Conservative shell tokenization: a CLI mention in echo/output is not a call.
fn words(command: &str) -> Option<Vec<String>> {
    let mut result = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut escape = false;
    for ch in command.chars() {
        if escape {
            word.push(ch);
            escape = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escape = true;
            continue;
        }
        if quote == Some(ch) {
            quote = None;
            continue;
        }
        if (ch == '\'' || ch == '"') && quote.is_none() {
            quote = Some(ch);
            continue;
        }
        if quote.is_none() && ch.is_whitespace() {
            if !word.is_empty() {
                result.push(std::mem::take(&mut word));
            }
            continue;
        }
        if quote != Some('\'') && matches!(ch, '$' | '`') {
            return None;
        }
        if quote.is_none()
            && matches!(
                ch,
                ';' | '&' | '|' | '<' | '>' | '(' | ')' | '#' | '\n' | '\r'
            )
        {
            return None;
        }
        word.push(ch);
    }
    if quote.is_some() || escape {
        return None;
    }
    if !word.is_empty() {
        result.push(word);
    }
    Some(result)
}
fn action(block: &Value) -> Option<String> {
    if block["role"] != "tool"
        || !matches!(
            block["tool"]["status"].as_str(),
            Some("completed" | "success")
        )
    {
        return None;
    }
    let meta = &block["tool"];
    let command = if meta["preview"]["kind"] == "shell" {
        meta["preview"]["title"].as_str()
    } else {
        None
    }
    .or(meta["title"].as_str())
    .or(block["text"].as_str())?;
    command_action(command)
}
/// Successful results of a native app call, whether printed by the CLI (one
/// JSON receipt, or newline-delimited receipts) or wrapped in an MCP
/// `content` array. Error receipts are dropped.
pub fn app_results(output: &str) -> Vec<Value> {
    fn parse(text: &str) -> Vec<Value> {
        let mut values: Vec<Value> = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .collect();
        if values.is_empty() {
            if let Ok(value) = serde_json::from_str::<Value>(text.trim()) {
                values.push(value);
            }
        }
        values
    }
    fn collect(value: &Value, out: &mut Vec<Value>) {
        if value.get("isError") == Some(&Value::Bool(true)) {
            return;
        }
        if let Some(items) = value.get("content").and_then(Value::as_array) {
            for item in items {
                if let Some(text) = item.get("text").and_then(Value::as_str) {
                    for value in parse(text) {
                        collect(&value, out);
                    }
                }
            }
            return;
        }
        if value.get("ok") == Some(&Value::Bool(true)) {
            if let Some(result) = value.get("result") {
                out.push(result.clone());
            }
            return;
        }
        if value.get("sessionId").is_some() || value.get("submitted").is_some() {
            out.push(value.clone());
        }
    }
    let mut results = Vec::new();
    for value in parse(output) {
        collect(&value, &mut results);
    }
    results
}

/// Session results of a completed tool call that started or continued a
/// thread, whichever transport the caller used: the app CLI through a shell,
/// or the `native_code_app` MCP tool. Returns `(action, result)`.
pub fn app_session_receipts(call: &crate::tool::ToolCall) -> Vec<(String, Value)> {
    if call.state != crate::tool::ToolState::Completed {
        return Vec::new();
    }
    let input: Value = serde_json::from_str(&call.input).unwrap_or(Value::Null);
    let action = if crate::tool::app_tool(&call.name) {
        input["action"].as_str().map(str::to_owned)
    } else {
        input["command"]
            .as_str()
            .or_else(|| input["cmd"].as_str())
            .and_then(command_action)
    };
    let Some(action) = action else {
        return Vec::new();
    };
    if !matches!(action.as_str(), "sessions.start" | "sessions.send") {
        return Vec::new();
    }
    app_results(&call.output)
        .into_iter()
        .map(|result| (action.clone(), result))
        .collect()
}

/// Recognize the app CLI itself, including the desktop shell wrapper.
pub fn command_action(command: &str) -> Option<String> {
    let mut parts = words(command.trim())?;
    if parts.len() == 3
        && parts[1].starts_with('-')
        && parts[1].contains('c')
        && parts[0]
            .rsplit('/')
            .next()
            .is_some_and(|s| ["sh", "bash", "zsh"].contains(&s))
    {
        parts = words(&parts[2])?;
    }
    let executable = parts
        .first()?
        .rsplit(['/', '\\'])
        .next()?
        .trim_end_matches(".exe");
    if !matches!(executable, "native-code") || parts.get(1)? != "app" {
        return None;
    }
    for flags in parts[3.min(parts.len())..].chunks(2) {
        if flags.len() != 2 || !["--json", "--input", "--request-id"].contains(&flags[0].as_str()) {
            return None;
        }
    }
    parts.get(2).cloned()
}

/// One receipt list per source block. Listings supply details for accepted sends
/// but never create launch cards by themselves (botSpawnedSessions.ts).
pub(crate) fn block_launches(blocks: &[Value]) -> Vec<Vec<Value>> {
    let mut result = Vec::new();
    let mut known = HashMap::new();
    let mut sent = Vec::new();
    for block in blocks {
        // `monoSpawnedSessions` is the field name written by older builds.
        let spawned = block
            .get("botSpawnedSessions")
            .or_else(|| block.get("monoSpawnedSessions"));
        let mut launches: Vec<Value> = spawned
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(launch)
            .collect();
        // Desktop blocks that remember the native tool name can also carry
        // an MCP `native_code_app` call; read it like the native transcript.
        if block["tool"]["nativeName"]
            .as_str()
            .is_some_and(crate::tool::app_tool)
        {
            let meta = &block["tool"];
            let call = crate::tool::ToolCall {
                id: String::new(),
                name: meta["nativeName"].as_str().unwrap_or_default().into(),
                input: meta["nativeInput"].as_str().unwrap_or("{}").into(),
                output: meta["detail"]
                    .as_str()
                    .or_else(|| meta["rawOutput"].as_str())
                    .unwrap_or_default()
                    .into(),
                state: match meta["status"].as_str() {
                    Some("failed" | "error") => crate::tool::ToolState::Failed,
                    Some("cancelled" | "canceled" | "aborted") => crate::tool::ToolState::Cancelled,
                    Some("in_progress" | "running" | "pending") => crate::tool::ToolState::Running,
                    _ => crate::tool::ToolState::Completed,
                },
                panel: None,
                display: None,
            };
            for (action, value) in app_session_receipts(&call) {
                if action == "sessions.send" && value["submitted"] == true {
                    if let Some(id) = value["sessionId"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| value["sessionId"].as_i64().map(|id| id.to_string()))
                    {
                        sent.push((result.len(), id));
                    }
                } else if action == "sessions.start" {
                    let mut value = value;
                    if let Some(id) = value["sessionId"].as_i64() {
                        value["sessionId"] = json!(id.to_string());
                    }
                    if value["title"].is_null() {
                        value["title"] = json!("Agent session");
                    }
                    if let Some(value) = launch(&value) {
                        launches.push(value);
                    }
                }
            }
        }
        let receipt: Option<Value> = block["tool"]["detail"]
            .as_str()
            .and_then(|text| serde_json::from_str(text).ok());
        if let Some(receipt) = receipt.filter(|r| r["ok"] == true) {
            let value = &receipt["result"];
            match action(block).as_deref() {
                Some("sessions.start")
                    if value["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("app-")) =>
                {
                    let mut value = value.clone();
                    if value["title"].is_null() {
                        value["title"] = json!("Agent session");
                    }
                    if let Some(value) = launch(&value) {
                        launches.push(value);
                    }
                }
                Some("sessions.list") => {
                    for value in value["sessions"].as_array().into_iter().flatten() {
                        let mut value = value.clone();
                        value["cwd"] = receipt["result"]["cwd"].clone();
                        if let Some(value) = launch(&value) {
                            known.insert(value["sessionId"].as_str().unwrap().to_owned(), value);
                        }
                    }
                }
                Some("sessions.send") if value["submitted"] == true => {
                    if let Some(id) = value["sessionId"].as_str() {
                        sent.push((result.len(), id.to_owned()));
                    }
                }
                _ => {}
            }
        }
        for value in &launches {
            known.insert(
                value["sessionId"].as_str().unwrap().to_owned(),
                value.clone(),
            );
        }
        result.push(launches);
    }
    for (index, id) in sent {
        if let Some(value) = known.get(&id) {
            result[index].push(value.clone());
        }
    }
    result
}

impl super::Bot {
    /// Refresh references without discarding native-created documents or launch
    /// monitoring state. Removed desktop references disappear on the next read.
    pub fn refresh_work(&mut self, store: &crate::store::Store) -> Result<bool, String> {
        let mut work = Vec::new();
        for session in self.thread_sessions() {
            if let Some(data) = store.bot_work(session)? {
                work.push((session, data));
            }
        }
        self.apply_thread_work(work)
    }
    /// Merges what each thread's chat published: documents and started sessions.
    pub fn apply_thread_work(&mut self, work: Vec<(i64, super::Work)>) -> Result<bool, String> {
        if work.is_empty() {
            return Ok(false);
        }
        let mut documents = Vec::new();
        let mut launches = Vec::new();
        for (session, (found, mut started)) in work {
            let thread = self
                .thread_of_session(session)
                .and_then(super::threads::stored_thread);
            for launch in &mut started {
                launch.thread = thread.clone();
            }
            documents.extend(found);
            launches.extend(started);
        }
        self.apply_work(documents, launches)
    }
    pub fn apply_work(
        &mut self,
        documents: Vec<super::Document>,
        mut launches: Vec<super::Launch>,
    ) -> Result<bool, String> {
        let before = serde_json::to_string(&(self.documents.clone(), self.launches.clone()))
            .map_err(|e| e.to_string())?;
        for launch in &mut launches {
            if let Some(previous) = self
                .launches
                .iter()
                .find(|old| old.session_id == launch.session_id)
            {
                launch.origin_turn = previous.origin_turn;
                launch.notify_on_complete = previous.notify_on_complete;
                launch.completed = previous.completed;
                launch.dismissed = previous.dismissed;
                launch.thread.clone_from(&previous.thread);
            }
        }
        self.documents.retain(|d| {
            !self.desktop_document_ids.contains(&d.id)
                && !documents.iter().any(|new| new.id == d.id)
        });
        self.launches.retain(|l| {
            !self.desktop_launch_ids.contains(&l.session_id)
                && !launches.iter().any(|new| new.session_id == l.session_id)
        });
        self.desktop_document_ids = documents.iter().map(|d| d.id.clone()).collect();
        self.desktop_launch_ids = launches.iter().map(|l| l.session_id).collect();
        self.documents.extend(documents);
        self.launches.extend(launches);
        Ok(before
            != serde_json::to_string(&(self.documents.clone(), self.launches.clone()))
                .map_err(|e| e.to_string())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_app_commands_recognize_the_packaged_executable() {
        for command in [
            "native-code app sessions.start --json '{}'",
            r#"'/Applications/Native Code.app/Contents/MacOS/native-code' app sessions.start --json '{}'"#,
            r#"/bin/zsh -lc 'native-code app sessions.start --json "{}"'"#,
            "C:/Bot/native-code.exe app sessions.start --json '{}'",
        ] {
            assert_eq!(
                command_action(command).as_deref(),
                Some("sessions.start"),
                "{command}"
            );
        }
        for command in [
            "echo native-code app sessions.start",
            "other-app app sessions.start",
            "native-code app sessions.start && echo done",
        ] {
            assert_eq!(command_action(command), None, "{command}");
        }
    }

    fn details(id: &str) -> Value {
        json!({"sessionId":id,"cwd":"/repo","title":"Review","harness":"codex","model":"gpt-6"})
    }
    fn receipt(command: &str, result: Value) -> Value {
        json!({"role":"tool","text":command,"tool":{"status":"completed","detail":json!({"ok":true,"result":result}).to_string()}})
    }
    #[test]
    fn desktop_receipts_recover_launches_and_accepted_followups_without_linking_listings() {
        let start = receipt("/bin/zsh -lc 'native-code app sessions.start'", {
            let mut v = details("app-child");
            v["id"] = json!("app-child");
            v
        });
        let listing = receipt(
            "native-code app sessions.list",
            json!({"cwd":"/repo","sessions":[{"id":"existing","title":"Continue","harness":"claude","model":"opus"}]}),
        );
        let send = receipt(
            "native-code app sessions.send",
            json!({"submitted":true,"sessionId":"existing"}),
        );
        let results = block_launches(&[listing.clone(), start.clone(), send.clone()]);
        assert!(results[0].is_empty());
        assert_eq!(results[1][0]["sessionId"], "app-child");
        assert_eq!(results[2][0]["sessionId"], "existing");
        let mut failed = start.clone();
        failed["tool"]["status"] = json!("error");
        let mut truncated = start.clone();
        truncated["tool"]["detail"] = json!("{\"ok\":true,");
        let echo = receipt(
            "echo native-code app sessions.start",
            json!({"id":"app-child"}),
        );
        assert!(block_launches(&[failed, truncated, echo, listing])
            .into_iter()
            .flatten()
            .next()
            .is_none());
        assert!(block_launches(&[send])[0].is_empty());
    }
    #[test]
    fn mcp_app_tool_results_decode_and_recover_launch_receipts() {
        let call = crate::tool::ToolCall {
            id: "t".into(),
            name: "mcp__native_code_app__app".into(),
            input: json!({"action":"sessions.start","input":{"prompt":"Review"}}).to_string(),
            output: json!({"content":[{"type":"text","text":json!({"ok":true,"result":{"sessionId":42,"accepted":true}}).to_string()}],"isError":false}).to_string(),
            state: crate::tool::ToolState::Completed,
            panel: None,
            display: None,
        };
        let receipts = app_session_receipts(&call);
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].0, "sessions.start");
        assert_eq!(receipts[0].1["sessionId"], 42);
        let nested = app_results(&json!({"content":[{"type":"text","text":json!({"ok":true,"result":{"sessionId":7}}).to_string()},{"type":"text","text":json!({"ok":true,"result":{"sessionId":8}}).to_string()}]}).to_string());
        assert_eq!(nested.len(), 2);
        let denied = app_results(&json!({"content":[{"type":"text","text":"{\"ok\":false,\"error\":\"no\"}"}],"isError":true}).to_string());
        assert!(denied.is_empty());
    }

    #[test]
    fn reconcile_work_retains_native_documents_monitoring_and_desktop_removals() {
        let mut bot = super::super::Bot::default();
        let document = super::super::Document {
            id: "desktop".into(),
            kind: "html".into(),
            title: "Visual".into(),
            summary: "Summary".into(),
            body: "<h1>Saved</h1>".into(),
            created_at: 1,
            updated_at: 2,
        };
        let mut native = document.clone();
        native.id = "native".into();
        bot.documents.push(native);
        bot.apply_work(vec![document], Vec::new()).unwrap();
        assert_eq!(bot.documents.len(), 2);
        bot.apply_work(Vec::new(), Vec::new()).unwrap();
        assert_eq!(bot.documents.len(), 1);
        assert_eq!(bot.documents[0].id, "native");
    }
}
