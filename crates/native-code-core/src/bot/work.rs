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

/// Conservative shell splitting: a CLI mention in echo/output is not a call.
fn base_name(token: &str) -> &str {
    token.rsplit(['/', '\\']).next().unwrap_or(token)
}

fn valid_variable_name(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn expand_variables(word: &str, vars: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(word.len());
    let mut chars = word.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '$' {
            out.push(ch);
            continue;
        }
        if chars.peek() == Some(&'{') {
            // Only plain identifier expansions are resolved; any command
            // substitution or parameter expression stays literal.
            let mut look = chars.clone();
            look.next();
            let mut name = String::new();
            let mut closed = false;
            for c in look.by_ref() {
                if c == '}' {
                    closed = true;
                    break;
                }
                name.push(c);
            }
            if closed && valid_variable_name(&name) {
                chars = look;
                if let Some(value) = vars.get(&name) {
                    out.push_str(value);
                }
                continue;
            }
            out.push('$');
            continue;
        }
        let mut name = String::new();
        while let Some(&c) = chars.peek() {
            if c.is_ascii_alphanumeric() || c == '_' {
                name.push(c);
                chars.next();
            } else {
                break;
            }
        }
        if valid_variable_name(&name) {
            if let Some(value) = vars.get(&name) {
                out.push_str(value);
            }
        } else {
            out.push('$');
            out.push_str(&name);
        }
    }
    out
}

/// Split a shell script into simple commands at unquoted list and pipe
/// operators. Quotes are respected per segment; an unbalanced tail simply
/// stops contributing matches instead of hiding earlier commands.
fn shell_segments(script: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escape = false;
    let mut comment = false;
    let mut chars = script.chars().peekable();
    while let Some(ch) = chars.next() {
        if comment {
            if ch == '\n' {
                comment = false;
                if !current.trim().is_empty() {
                    segments.push(std::mem::take(&mut current));
                } else {
                    current.clear();
                }
            }
            continue;
        }
        if escape {
            current.push(ch);
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            if q == '"' && ch == '\\' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            current.push(ch);
            continue;
        }
        match ch {
            '\\' => {
                escape = true;
                current.push(ch);
            }
            '\'' | '"' => {
                quote = Some(ch);
                current.push(ch);
            }
            '#' if current.is_empty() || current.ends_with(|c: char| c.is_whitespace()) => {
                comment = true;
            }
            '&' => {
                // `2>&1`, `>&2` and `&>file` are redirections, not separators.
                let redirection =
                    current.ends_with('>') || current.ends_with('<') || chars.peek() == Some(&'>');
                if redirection {
                    current.push('&');
                } else {
                    if chars.peek() == Some(&'&') {
                        chars.next();
                    }
                    if !current.trim().is_empty() {
                        segments.push(std::mem::take(&mut current));
                    } else {
                        current.clear();
                    }
                }
            }
            ';' | '\n' | '|' => {
                if ch == '|' && chars.peek() == Some(&'|') {
                    chars.next();
                }
                if !current.trim().is_empty() {
                    segments.push(std::mem::take(&mut current));
                } else {
                    current.clear();
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() {
        segments.push(current);
    }
    segments
}

/// Remove redirections and their targets outside quotes so the remaining
/// words keep the command's arguments even when `2>&1` or `> file` sits in
/// the middle of the invocation.
fn strip_redirections(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    let mut chars = segment.chars().peekable();
    let mut quote: Option<char> = None;
    let mut escape = false;
    while let Some(ch) = chars.next() {
        if escape {
            out.push(ch);
            escape = false;
            continue;
        }
        if let Some(q) = quote {
            if q == '"' && ch == '\\' {
                escape = true;
            } else if ch == q {
                quote = None;
            }
            out.push(ch);
            continue;
        }
        match ch {
            '\\' => {
                escape = true;
                out.push(ch);
            }
            '\'' | '"' => {
                quote = Some(ch);
                out.push(ch);
            }
            '<' | '>' => {
                let digits = out.trim_end_matches(|c: char| c.is_ascii_digit()).len();
                if digits != out.len()
                    && out[..digits].chars().next_back().is_none_or(|c| {
                        c.is_whitespace() || matches!(c, '(' | ')' | ';' | '&' | '|')
                    })
                {
                    out.truncate(digits);
                }
                while let Some(&next) = chars.peek() {
                    if matches!(next, '<' | '>' | '&' | '|') {
                        chars.next();
                    } else {
                        break;
                    }
                }
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
                if !chars
                    .peek()
                    .is_some_and(|c| matches!(c, '<' | '>' | ';' | '|' | '&' | ')'))
                {
                    let mut target_quote: Option<char> = None;
                    while let Some(&next) = chars.peek() {
                        if target_quote.is_none() {
                            if next.is_whitespace() || next == '(' || next == ')' {
                                break;
                            }
                            if matches!(next, '\'' | '"') {
                                target_quote = Some(next);
                                chars.next();
                                continue;
                            }
                            if matches!(next, ';' | '|' | '&') {
                                break;
                            }
                        } else if Some(next) == target_quote {
                            chars.next();
                            break;
                        }
                        chars.next();
                    }
                }
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Split one simple command into words with redirections removed. Returns
/// `None` for an unparseable segment.
fn segment_words(segment: &str) -> Option<Vec<String>> {
    let cleaned = strip_redirections(segment);
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut escape = false;
    let mut started = false;
    for ch in cleaned.chars() {
        if escape {
            word.push(ch);
            escape = false;
            started = true;
            continue;
        }
        if let Some(q) = quote {
            if q == '\'' {
                if ch == '\'' {
                    quote = None;
                } else {
                    word.push(ch);
                }
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                quote = None;
            } else {
                word.push(ch);
            }
            started = true;
            continue;
        }
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                started = true;
            }
            '\\' => escape = true,
            ' ' | '\t' | '\r' | '\n' | '(' | ')' | '<' | '>' => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            _ => {
                word.push(ch);
                started = true;
            }
        }
    }
    if quote.is_some() || escape {
        return None;
    }
    if started {
        words.push(word);
    }
    Some(words)
}

fn assignment(token: &str) -> Option<(&str, &str)> {
    let (name, value) = token.split_once('=')?;
    let mut chars = name.chars();
    let first = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_')
        || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    Some((name, value))
}

fn native_app_action(words: &[String]) -> Option<String> {
    let words: Vec<&String> = words
        .iter()
        .skip_while(|word| matches!(word.as_str(), "do" | "then" | "else" | "{" | "!"))
        .take_while(|word| !matches!(word.as_str(), "}" | "fi" | "done" | "else" | "elif"))
        .collect();
    if words.len() < 3
        || base_name(words[0]).trim_end_matches(".exe") != "native-code"
        || words[1] != "app"
        || words[2].is_empty()
    {
        return None;
    }
    for flags in words[3..].chunks(2) {
        if flags.len() != 2 || !["--json", "--input", "--request-id"].contains(&flags[0].as_str()) {
            return None;
        }
    }
    Some(words[2].clone())
}

fn shell_actions(
    script: &str,
    vars: &mut HashMap<String, String>,
    actions: &mut Vec<String>,
    depth: usize,
) {
    if depth > 8 {
        return;
    }
    for segment in shell_segments(script) {
        let Some(raw) = segment_words(&segment) else {
            continue;
        };
        let mut index = 0;
        while index < raw.len() {
            let Some((name, value)) = assignment(&raw[index]) else {
                break;
            };
            let value = expand_variables(value, vars);
            vars.insert(name.to_owned(), value);
            index += 1;
        }
        let words: Vec<String> = raw[index..]
            .iter()
            .map(|word| expand_variables(word, vars))
            .collect();
        if words.is_empty() {
            continue;
        }
        if words.len() == 3
            && words[1].starts_with('-')
            && words[1].contains('c')
            && matches!(base_name(&words[0]), "sh" | "bash" | "zsh")
        {
            shell_actions(&words[2], vars, actions, depth + 1);
            continue;
        }
        if let Some(action) = native_app_action(&words) {
            actions.push(action);
        }
    }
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

/// Recognize the app CLI itself, including the desktop shell wrapper and
/// compound scripts that prepare a payload before calling it.
pub fn command_action(command: &str) -> Option<String> {
    let mut vars = HashMap::new();
    let mut actions = Vec::new();
    shell_actions(command.trim(), &mut vars, &mut actions, 0);
    actions
        .iter()
        .rev()
        .find(|action| matches!(action.as_str(), "sessions.start" | "sessions.send"))
        .or_else(|| actions.last())
        .cloned()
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
            // A session one thread started and another followed up is one launch.
            for launch in started {
                if !launches
                    .iter()
                    .any(|known: &super::Launch| known.session_id == launch.session_id)
                {
                    launches.push(launch);
                }
            }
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
                // The chat only records that it started; when it ran and how it
                // ended was learned from the live session.
                if launch.started_at == 0 {
                    launch.started_at = previous.started_at;
                }
                launch.completed_at = launch.completed_at.or(previous.completed_at);
                launch.failed |= previous.failed;
                launch.error = launch.error.take().or_else(|| previous.error.clone());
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
            "native-code app sessions.start && echo done",
            "cd /repo && ./crates/native-code-gpui/target/native-dev/native-code.exe app sessions.start --input '/tmp/payload.json' 2>&1 | head -c 3000",
            "cd /tmp && jq -n --rawfile prompt p.md '{prompt:$prompt}' > payload.json && 'C:/Bot/native-code.exe' app sessions.start --input 'C:/tmp/payload.json'",
            "APP=\"C:/Bot/native-code.exe\"; for k in A B; do echo \"=== $k ===\"; \"$APP\" app sessions.start --input \"C:/tmp/$k.json\"; done",
            "EXE=\"C:/Bot/native-code.exe\"; for k in A B; do \"${EXE}\" app sessions.start --input \"C:/tmp/$k.json\"; done",
            "cat <<'JSON' | 'C:/Bot/native-code.exe' app sessions.start --input - 2>&1 | head -c 3000\n{\"prompt\":\"don't stop\"}\nJSON",
            "2>/dev/null native-code app sessions.start --json '{}'",
            ">/tmp/log native-code app sessions.start --json '{}'",
            "native-code app sessions.start 2>/dev/null --input '/tmp/payload.json'",
            "cd /repo && echo ok; native-code app sessions.start --json '{}'",
            "native-code app sessions.start --json '{\"prompt\":\"hola\"}' > /tmp/ñandú/out.txt",
            "'/tmp/ñandú/native-code.exe' app sessions.start --input '/tmp/payload.json'",
        ] {
            assert_eq!(
                command_action(command).as_deref(),
                Some("sessions.start"),
                "{command}"
            );
        }
        for command in [
            "echo native-code app sessions.start",
            "echo \"native-code app sessions.start\"",
            "other-app app sessions.start",
            "printf '%s' 'native-code app sessions.start'",
            "# native-code app sessions.start",
            "echo ok # native-code app sessions.start",
            "echo hi > out.txt",
            "echo \"hi\" > out.txt",
            "echo native-code app sessions.start > /tmp/out",
            "APP=$(echo native-code); \"$APP\" app sessions.start --json '{}'",
            "APP=`echo native-code`; \"$APP\" app sessions.start --json '{}'",
            "\"${APP$(echo native-code)}\" app sessions.start --json '{}'",
        ] {
            assert_eq!(command_action(command), None, "{command}");
        }
    }

    #[test]
    fn app_session_receipts_recognize_compound_shell_launch_commands() {
        let call = crate::tool::ToolCall {
            id: "t".into(),
            name: "bash".into(),
            input: json!({"command":"cd /repo && ./crates/native-code-gpui/target/native-dev/native-code.exe app sessions.start --input payload.json 2>&1 | head -c 3000"}).to_string(),
            output: json!({"ok":true,"result":{"sessionId":42,"accepted":true,"cwd":"/repo","title":"Review","harness":"omp","model":"m"}}).to_string(),
            state: crate::tool::ToolState::Completed,
            panel: None,
            display: None,
        };
        let receipts = app_session_receipts(&call);
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].0, "sessions.start");
        assert_eq!(receipts[0].1["sessionId"], 42);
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

    #[test]
    fn a_session_two_threads_worked_with_is_launched_once() {
        let started = |title: &str, completed: bool| super::super::Launch {
            session_id: 7,
            cwd: "/repo".into(),
            title: title.into(),
            harness: "codex".into(),
            model: None,
            origin_turn: 0,
            notify_on_complete: false,
            completed,
            dismissed: false,
            started_at: 0,
            completed_at: None,
            failed: false,
            error: None,
            thread: None,
        };
        let mut bot = super::super::Bot {
            session_id: Some(1),
            ..Default::default()
        };
        // One thread started the session, another one followed it up.
        let work = || {
            vec![
                (1, (Vec::new(), vec![started("Audit", true)])),
                (2, (Vec::new(), vec![started("Agent session", true)])),
            ]
        };
        bot.apply_thread_work(work()).unwrap();
        assert_eq!(bot.launches.len(), 1);
        assert_eq!(bot.launches[0].title, "Audit");
        // What the roster learned about it survives the next reconciliation.
        bot.launches[0].notify_on_complete = true;
        bot.launches[0].started_at = 42;
        bot.apply_thread_work(work()).unwrap();
        assert_eq!(bot.launches.len(), 1);
        assert!(bot.launches[0].notify_on_complete);
        assert_eq!(bot.launches[0].started_at, 42);
    }
}
