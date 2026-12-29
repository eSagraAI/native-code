//! Minimal stdio MCP client for a private `cua-driver mcp --direct` process.
//! Newline-delimited JSON-RPC 2.0, one reader thread, timeouts per call.
use base64::Engine;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};

const STDERR_LINES: usize = 40;

/// Cua Driver answers an unknown tool name with JSON-RPC `-32602` ("unknown
/// tool"). Native Code version-gates `--legacy-mcp`, so this is not an expected
/// outcome; surfacing it in plain words saves guessing.
fn protocol_error(message: &str) -> String {
    if message.contains("unknown tool") {
        "Cua Driver does not expose this tool in this mode (unknown tool). The installed driver may be newer than Native Code's pin; update Native Code.".into()
    } else {
        message.to_owned()
    }
}

#[derive(Clone, Debug)]
pub struct ImageBlock {
    pub mime: String,
    pub base64: String,
}

impl ImageBlock {
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        base64::engine::general_purpose::STANDARD
            .decode(&self.base64)
            .map_err(|e| format!("Invalid image data from Cua Driver: {e}"))
    }
}

#[derive(Clone, Debug, Default)]
pub struct ToolResult {
    pub is_error: bool,
    pub text: String,
    pub structured: Option<Value>,
    pub images: Vec<ImageBlock>,
}

#[derive(Clone, Debug)]
pub enum McpError {
    Timeout(String),
    Closed(String),
    Protocol(String),
}

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout(message) | Self::Closed(message) | Self::Protocol(message) => {
                f.write_str(message)
            }
        }
    }
}

/// Only Native Code decides what its driver may do.
pub(super) fn clear_inherited_authority(command: &mut Command) {
    for key in [
        "CUA_DRIVER_PERMISSION_MODE",
        "CUA_DRIVER_CAPABILITY_MANIFEST_FILE",
        "CUA_DRIVER_CAPABILITY_MANIFEST_APPROVED",
        "CUA_DRIVER_DANGEROUSLY_BYPASS_APPROVALS",
        "CUA_DRIVER_EMBEDDED",
    ] {
        command.env_remove(key);
    }
}

type PendingResponses = Arc<Mutex<HashMap<u64, mpsc::Sender<Result<Value, String>>>>>;

pub struct McpClient {
    child: Mutex<Option<Child>>,
    stdin: Mutex<Option<ChildStdin>>,
    pending: PendingResponses,
    next_id: AtomicU64,
    call_lock: Mutex<()>,
    stderr: Arc<Mutex<VecDeque<String>>>,
    closed: Arc<AtomicBool>,
    pid: u32,
}

impl McpClient {
    /// Spawns `cua-driver` with the given argv and environment. The process is
    /// private to Native Code: no user daemon is contacted and unrestricted
    /// inherited authorization variables are cleared before applying ours.
    pub fn spawn(
        program: &Path,
        args: &[String],
        environment: &[(String, String)],
    ) -> Result<Self, String> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        clear_inherited_authority(&mut command);
        for (key, value) in environment {
            command.env(key, value);
        }
        let mut child = command.spawn().map_err(|e| {
            format!(
                "Cannot start Cua Driver ({}): {e}. Reinstall it from Settings → Computer Use.",
                program.display()
            )
        })?;
        let pid = child.id();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let pending: PendingResponses = Arc::new(Mutex::new(HashMap::new()));
        let stderr_lines = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_LINES)));
        let closed = Arc::new(AtomicBool::new(false));
        if let Some(stderr) = stderr {
            let lines = stderr_lines.clone();
            let _ = thread::Builder::new()
                .name("nc-cua-stderr".into())
                .spawn(move || {
                    for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                        let line = line.trim();
                        if line.is_empty() {
                            continue;
                        }
                        let sample: String = line.chars().take(320).collect();
                        if let Ok(mut buffer) = lines.lock() {
                            if buffer.len() >= STDERR_LINES {
                                buffer.pop_front();
                            }
                            buffer.push_back(sample);
                        }
                    }
                });
        }
        let Some(stdout) = stdout else {
            let _ = child.kill();
            return Err("Cua Driver stdout is unavailable".into());
        };
        let reader_pending = pending.clone();
        let reader_closed = closed.clone();
        let reader_stderr = stderr_lines.clone();
        thread::Builder::new()
            .name("nc-cua-mcp".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                                continue;
                            };
                            let Some(id) = message.get("id").and_then(Value::as_u64) else {
                                continue; // notification or server-initiated request
                            };
                            let waiter = reader_pending
                                .lock()
                                .ok()
                                .and_then(|mut pending| pending.remove(&id));
                            if let Some(waiter) = waiter {
                                let _ = waiter.send(Ok(message));
                            }
                        }
                    }
                }
                reader_closed.store(true, Ordering::Release);
                let tail = stderr_tail(&reader_stderr);
                let error = if tail.is_empty() {
                    "Cua Driver exited unexpectedly.".to_owned()
                } else {
                    format!("Cua Driver exited unexpectedly. stderr: {tail}")
                };
                if let Ok(mut pending) = reader_pending.lock() {
                    for (_, waiter) in pending.drain() {
                        let _ = waiter.send(Err(error.clone()));
                    }
                }
            })
            .map_err(|e| format!("Cannot start Cua Driver reader: {e}"))?;
        Ok(Self {
            child: Mutex::new(Some(child)),
            stdin: Mutex::new(stdin),
            pending,
            next_id: AtomicU64::new(1),
            call_lock: Mutex::new(()),
            stderr: stderr_lines,
            closed,
            pid,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn is_alive(&self) -> bool {
        !self.closed.load(Ordering::Acquire)
    }

    pub fn stderr_tail(&self) -> String {
        stderr_tail(&self.stderr)
    }

    fn write_message(&self, message: &Value) -> Result<(), McpError> {
        let mut stdin = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stdin) = stdin.as_mut() else {
            return Err(McpError::Closed("Cua Driver connection is closed.".into()));
        };
        let mut line =
            serde_json::to_string(message).map_err(|e| McpError::Protocol(e.to_string()))?;
        line.push('\n');
        stdin
            .write_all(line.as_bytes())
            .and_then(|_| stdin.flush())
            .map_err(|e| McpError::Closed(format!("Cannot write to Cua Driver: {e}")))
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), McpError> {
        self.write_message(&json!({"jsonrpc":"2.0","method":method,"params":params}))
    }

    fn request_locked(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, McpError> {
        if !self.is_alive() {
            return Err(McpError::Closed(format!(
                "Cua Driver is not running.{}",
                tail_suffix(&self.stderr_tail())
            )));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, sender);
        if let Err(error) = self.write_message(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        })) {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            return Err(error);
        }
        match receiver.recv_timeout(timeout) {
            Ok(Ok(message)) => {
                if let Some(error) = message.get("error") {
                    let text = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Cua Driver rejected the request");
                    return Err(McpError::Protocol(protocol_error(text)));
                }
                Ok(message.get("result").cloned().unwrap_or(Value::Null))
            }
            Ok(Err(error)) => Err(McpError::Closed(error)),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                Err(McpError::Timeout(format!(
                    "Cua Driver did not answer {method} within {}s.",
                    timeout.as_secs_f32()
                )))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(McpError::Closed("Cua Driver closed the connection.".into()))
            }
        }
    }

    /// Legacy MCP handshake (2025-06-18), supported by current Cua Driver
    /// releases alongside the modern per-request metadata flow.
    pub fn initialize(&self) -> Result<Value, McpError> {
        let _guard = self.call_lock.lock().unwrap_or_else(|e| e.into_inner());
        let result = self.request_locked(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "native-code", "version": env!("CARGO_PKG_VERSION")}
            }),
            Duration::from_secs(15),
        )?;
        self.notify("notifications/initialized", json!({}))?;
        Ok(result)
    }

    pub fn call_tool(
        &self,
        name: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<ToolResult, McpError> {
        let _guard = self.call_lock.lock().unwrap_or_else(|e| e.into_inner());
        let result = self.request_locked(
            "tools/call",
            json!({"name": name, "arguments": arguments}),
            timeout,
        )?;
        Ok(parse_tool_result(result))
    }

    /// Closes stdin so the driver shuts down its runtime, then reaps the
    /// process. Force-kills the tree only if graceful exit does not land.
    pub fn shutdown(&self) {
        let _guard = self.call_lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(mut stdin) = self.stdin.lock() {
            stdin.take();
        }
        let mut child = match self.child.lock() {
            Ok(mut slot) => slot.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(child) = child.as_mut() {
            let deadline = std::time::Instant::now() + Duration::from_millis(1500);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if std::time::Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(25));
                    }
                    _ => {
                        #[cfg(windows)]
                        {
                            let mut kill = Command::new("taskkill");
                            kill.args(["/PID", &self.pid.to_string(), "/T", "/F"])
                                .stdin(Stdio::null())
                                .stdout(Stdio::null())
                                .stderr(Stdio::null());
                            use std::os::windows::process::CommandExt;
                            kill.creation_flags(0x0800_0000);
                            let _ = kill.status();
                        }
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        }
        self.closed.store(true, Ordering::Release);
        if let Ok(mut pending) = self.pending.lock() {
            pending.clear();
        }
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let alive = !self.closed.swap(true, Ordering::AcqRel);
        if alive {
            if let Ok(mut stdin) = self.stdin.lock() {
                stdin.take();
            }
            if let Ok(mut slot) = self.child.lock() {
                if let Some(mut child) = slot.take() {
                    let deadline = std::time::Instant::now() + Duration::from_millis(600);
                    loop {
                        match child.try_wait() {
                            Ok(Some(_)) => break,
                            Ok(None) if std::time::Instant::now() < deadline => {
                                thread::sleep(Duration::from_millis(20));
                            }
                            _ => {
                                let _ = child.kill();
                                let _ = child.wait();
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
}

fn parse_tool_result(result: Value) -> ToolResult {
    let mut parsed = ToolResult {
        is_error: result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        structured: result
            .get("structuredContent")
            .cloned()
            .filter(|v| !v.is_null()),
        ..Default::default()
    };
    let mut texts = Vec::new();
    if let Some(content) = result.get("content").and_then(Value::as_array) {
        for block in content {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        texts.push(text.to_owned());
                    }
                }
                Some("image") => {
                    if let (Some(mime), Some(data)) = (
                        block.get("mimeType").and_then(Value::as_str),
                        block.get("data").and_then(Value::as_str),
                    ) {
                        parsed.images.push(ImageBlock {
                            mime: mime.to_owned(),
                            base64: data.to_owned(),
                        });
                    }
                }
                _ => {}
            }
        }
    }
    parsed.text = texts.join("\n");
    parsed
}

fn stderr_tail(buffer: &Arc<Mutex<VecDeque<String>>>) -> String {
    buffer
        .lock()
        .map(|lines| lines.iter().cloned().collect::<Vec<_>>().join(" | "))
        .unwrap_or_default()
}

fn tail_suffix(tail: &str) -> String {
    if tail.is_empty() {
        String::new()
    } else {
        format!(" stderr: {tail}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_result_parses_text_images_and_structured_content() {
        let parsed = parse_tool_result(json!({
            "content": [
                {"type": "text", "text": "hello"},
                {"type": "text", "text": "world"},
                {"type": "image", "mimeType": "image/png", "data": "AA=="}
            ],
            "structuredContent": {"effect": "confirmed"},
            "isError": false
        }));
        assert!(!parsed.is_error);
        assert_eq!(parsed.text, "hello\nworld");
        assert_eq!(parsed.images.len(), 1);
        assert_eq!(parsed.images[0].mime, "image/png");
        assert_eq!(parsed.images[0].bytes().unwrap(), vec![0]);
        assert_eq!(parsed.structured.unwrap()["effect"], "confirmed");
    }
}
