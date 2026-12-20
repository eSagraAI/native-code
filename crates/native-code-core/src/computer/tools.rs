//! Maps the curated `computer_*` tools onto Cua Driver MCP calls, enforces
//! background-only guards and compacts driver results for models.
use super::mcp::{ImageBlock, ToolResult};
use serde_json::{json, Map, Value};
use std::time::Duration;

const MAX_TREE_CHARS: usize = 16_000;
const MAX_TEXT_CHARS: usize = 1_800;

#[derive(Clone, Debug)]
pub struct DriverCall {
    pub tool: String,
    pub arguments: Value,
    pub timeout: Duration,
}

#[derive(Clone, Debug, Default)]
pub struct MediaInfo {
    pub path: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CompactContext {
    pub background_only: bool,
    pub bounded: bool,
}

fn obj(args: &Value) -> Result<&Map<String, Value>, String> {
    args.as_object()
        .ok_or_else(|| "Tool arguments must be a JSON object.".to_owned())
}

fn optional_str<'a>(args: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn required_str<'a>(
    args: &'a Map<String, Value>,
    key: &str,
    tool: &str,
) -> Result<&'a str, String> {
    optional_str(args, key)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{tool} requires \"{key}\"."))
}

fn integer(args: &Map<String, Value>, key: &str) -> Option<i64> {
    args.get(key).and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
    })
}

fn number(args: &Map<String, Value>, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64)
}

fn boolean(args: &Map<String, Value>, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

fn string_array(args: &Map<String, Value>, key: &str) -> Result<Option<Vec<String>>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("\"{key}\" must be an array of strings."))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(_) => Err(format!("\"{key}\" must be an array of strings.")),
    }
}

fn delivery_mode(
    args: &Map<String, Value>,
    background_only: bool,
    tool: &str,
) -> Result<&'static str, String> {
    match optional_str(args, "deliveryMode") {
        None | Some("background") => Ok("background"),
        Some("foreground") => {
            if background_only {
                Err(format!(
                    "Foreground delivery is disabled in background-only mode (Settings → Computer Use). \
                     {tool} was not sent to the desktop. If background input is unavailable, tell the user \
                     that this window/toolkit needs foreground delivery and can be enabled in Settings."
                ))
            } else {
                Ok("foreground")
            }
        }
        Some(other) => Err(format!(
            "Invalid deliveryMode {other:?}; use \"background\" or \"foreground\"."
        )),
    }
}

fn desktop_scope(
    args: &Map<String, Value>,
    background_only: bool,
    tool: &str,
) -> Result<bool, String> {
    let desktop = optional_str(args, "scope") == Some("desktop");
    if desktop && background_only {
        return Err(format!(
            "Desktop-scope input is disabled in background-only mode because it moves the real pointer \
             and changes the foreground window. {tool} was not sent. Use window-scoped actions on a \
             specific pid/windowId, or enable Allow foreground fallback in Settings → Computer Use."
        ));
    }
    Ok(desktop)
}

fn apply_target(args: &Map<String, Value>, driver: &mut Map<String, Value>, desktop: bool) {
    if desktop {
        driver.insert("scope".into(), json!("desktop"));
        return;
    }
    if let Some(pid) = integer(args, "pid") {
        driver.insert("pid".into(), json!(pid));
    }
    if let Some(window_id) = integer(args, "windowId") {
        driver.insert("window_id".into(), json!(window_id));
    }
    if let Some(token) = optional_str(args, "elementToken") {
        driver.insert("element_token".into(), json!(token));
    }
    if let Some(x) = number(args, "x") {
        driver.insert("x".into(), json!(x));
    }
    if let Some(y) = number(args, "y") {
        driver.insert("y".into(), json!(y));
    }
}

fn require_window_target(args: &Map<String, Value>, tool: &str) -> Result<(i64, i64), String> {
    let pid = integer(args, "pid").ok_or_else(|| format!("{tool} requires \"pid\"."))?;
    let window_id =
        integer(args, "windowId").ok_or_else(|| format!("{tool} requires \"windowId\"."))?;
    Ok((pid, window_id))
}

fn guard_background_only(tool: &str, args: &Value) -> Result<(), String> {
    let args = obj(args)?;
    if tool == "computer_focus" {
        return Err(
            "computer_focus changes the user's foreground window and is disabled in background-only mode \
             (Settings → Computer Use). computer_launch starts apps hidden without stealing focus; enable \
             Allow foreground fallback only if the user needs a window brought forward."
                .into(),
        );
    }
    if tool == "computer_steps" {
        if optional_str(args, "deliveryMode") == Some("foreground") {
            return Err(
                "computer_steps deliveryMode=foreground is disabled in background-only mode (Settings → Computer Use)."
                    .into(),
            );
        }
        if boolean(args, "foregroundFallback") == Some(true) {
            return Err(
                "computer_steps foregroundFallback=true is disabled in background-only mode (Settings → Computer Use)."
                    .into(),
            );
        }
        if let Some(steps) = args.get("steps").and_then(Value::as_array) {
            for (index, step) in steps.iter().enumerate() {
                let Some(step_obj) = step.as_object() else {
                    continue;
                };
                let (tool_name, step_args) =
                    if let Some(name) = step_obj.get("tool").and_then(Value::as_str) {
                        (
                            name.to_owned(),
                            step_obj
                                .get("args")
                                .and_then(Value::as_object)
                                .cloned()
                                .unwrap_or_default(),
                        )
                    } else {
                        let Some((name, value)) = step_obj.iter().find(|(key, _)| {
                            matches!(
                                key.as_str(),
                                "click"
                                    | "double_click"
                                    | "right_click"
                                    | "set_value"
                                    | "type_text"
                                    | "press_key"
                                    | "hotkey"
                                    | "scroll"
                                    | "drag"
                                    | "move_cursor"
                            )
                        }) else {
                            continue;
                        };
                        (name.clone(), value.as_object().cloned().unwrap_or_default())
                    };
                if step_args.get("delivery_mode").and_then(Value::as_str) == Some("foreground") {
                    return Err(format!(
                        "computer_steps step {} ({tool_name}) requests delivery_mode=\"foreground\", which is disabled in background-only mode (Settings → Computer Use).",
                        index + 1
                    ));
                }
                if step_args.get("scope").and_then(Value::as_str) == Some("desktop")
                    && tool_name != "set_value"
                {
                    return Err(format!(
                        "computer_steps step {} ({tool_name}) requests scope=\"desktop\", which is disabled in background-only mode because it moves the real pointer.",
                        index + 1
                    ));
                }
                if let Some(target) = step_args.get("target") {
                    if target.get("kind").and_then(Value::as_str) == Some("desktop")
                        && tool_name != "set_value"
                    {
                        return Err(format!(
                            "computer_steps step {} ({tool_name}) targets the desktop, which is disabled in background-only mode.",
                            index + 1
                        ));
                    }
                }
            }
        }
        return Ok(());
    }
    if tool == "computer_move_cursor" {
        if optional_str(args, "scope") == Some("desktop") {
            return Err(
                "computer_move_cursor scope=desktop moves the real mouse pointer and is disabled in background-only mode. \
                 Omit scope (default window) to move only the agent cursor overlay."
                    .into(),
            );
        }
        return Ok(());
    }
    if matches!(
        tool,
        "computer_click"
            | "computer_type"
            | "computer_press_key"
            | "computer_scroll"
            | "computer_drag"
    ) {
        if optional_str(args, "scope") == Some("desktop") {
            return Err(format!(
                "{tool} scope=desktop moves the real pointer/input and is disabled in background-only mode \
                 (Settings → Computer Use). Use a specific window (pid/windowId) instead."
            ));
        }
        if optional_str(args, "deliveryMode") == Some("foreground") {
            return Err(format!(
                "Foreground delivery is disabled in background-only mode (Settings → Computer Use). {tool} was not sent."
            ));
        }
    }
    Ok(())
}

/// Validates arguments and converts a curated tool call into a driver tool
/// call. `session` is always set to Native Code's per-thread label.
pub fn build_call(
    tool: &str,
    args: &Value,
    session: &str,
    background_only: bool,
) -> Result<Option<DriverCall>, String> {
    if tool == "computer_docs" || tool == "computer_status" {
        return Ok(None);
    }
    if background_only {
        guard_background_only(tool, args)?;
    }
    let args = obj(args)?;
    let mut driver = Map::new();
    driver.insert("session".into(), json!(session));
    let (driver_tool, timeout) = match tool {
        "computer_apps" => ("list_apps", Duration::from_secs(20)),
        "computer_windows" => {
            if let Some(app) = optional_str(args, "app") {
                driver.insert("app".into(), json!(app));
            }
            if let Some(pid) = integer(args, "pid") {
                driver.insert("pid".into(), json!(pid));
            }
            if let Some(on_screen) = boolean(args, "onScreenOnly") {
                driver.insert("on_screen_only".into(), json!(on_screen));
            }
            ("list_windows", Duration::from_secs(20))
        }
        "computer_launch" => {
            let path = optional_str(args, "path");
            let name = optional_str(args, "name");
            let aumid = optional_str(args, "aumid");
            let urls = string_array(args, "urls")?;
            let arguments = string_array(args, "args")?;
            if path.is_none()
                && name.is_none()
                && aumid.is_none()
                && urls.as_ref().is_none_or(Vec::is_empty)
            {
                return Err(
                    "computer_launch needs at least one of \"aumid\", \"name\", \"path\" or \"urls\"."
                        .into(),
                );
            }
            if let Some(path) = path {
                driver.insert("path".into(), json!(path));
            }
            if let Some(name) = name {
                driver.insert("name".into(), json!(name));
            }
            if let Some(aumid) = aumid {
                driver.insert("aumid".into(), json!(aumid));
            }
            if let Some(arguments) = arguments {
                driver.insert("additional_arguments".into(), json!(arguments));
            }
            if let Some(urls) = urls {
                driver.insert("urls".into(), json!(urls));
            }
            ("launch_app", Duration::from_secs(25))
        }
        "computer_focus" => {
            let pid = integer(args, "pid").ok_or("computer_focus requires \"pid\".")?;
            driver.insert("pid".into(), json!(pid));
            if let Some(window_id) = integer(args, "windowId") {
                driver.insert("window_id".into(), json!(window_id));
            }
            ("bring_to_front", Duration::from_secs(20))
        }
        "computer_quit" => {
            let pid = integer(args, "pid").ok_or("computer_quit requires \"pid\".")?;
            driver.insert("pid".into(), json!(pid));
            ("kill_app", Duration::from_secs(15))
        }
        "computer_snapshot" => {
            let (pid, window_id) = require_window_target(args, tool)?;
            driver.insert("pid".into(), json!(pid));
            driver.insert("window_id".into(), json!(window_id));
            driver.insert("tree_format".into(), json!("markdown"));
            driver.insert(
                "include_screenshot".into(),
                json!(boolean(args, "includeScreenshot").unwrap_or(true)),
            );
            driver.insert(
                "max_image_dimension".into(),
                json!(integer(args, "maxDimension").unwrap_or(1280).clamp(0, 3000)),
            );
            if let Some(query) = optional_str(args, "query") {
                driver.insert("query".into(), json!(query));
            }
            if let Some(max_elements) = integer(args, "maxElements") {
                driver.insert("max_elements".into(), json!(max_elements.clamp(1, 5000)));
            }
            if let Some(max_depth) = integer(args, "maxDepth") {
                driver.insert("max_depth".into(), json!(max_depth.clamp(1, 25)));
            }
            if let Some(since) = optional_str(args, "since") {
                driver.insert("since".into(), json!(since));
            }
            if let Some(timeout) = integer(args, "timeoutMs") {
                driver.insert("timeout_ms".into(), json!(timeout.clamp(100, 120_000)));
            }
            ("get_window_state", Duration::from_secs(25))
        }
        "computer_screenshot" => {
            let (pid, window_id) = require_window_target(args, tool)?;
            driver.insert("pid".into(), json!(pid));
            driver.insert("window_id".into(), json!(window_id));
            driver.insert("include_accessibility_tree".into(), json!(false));
            driver.insert("include_screenshot".into(), json!(true));
            driver.insert("display_only".into(), json!(true));
            driver.insert(
                "max_image_dimension".into(),
                json!(integer(args, "maxDimension").unwrap_or(1280).clamp(0, 3000)),
            );
            ("get_window_state", Duration::from_secs(20))
        }
        "computer_desktop" => {
            driver.insert(
                "max_image_dimension".into(),
                json!(integer(args, "maxDimension").unwrap_or(1280).clamp(0, 3000)),
            );
            ("get_desktop_state", Duration::from_secs(20))
        }
        "computer_zoom" => {
            let (pid, window_id) = require_window_target(args, tool)?;
            driver.insert("pid".into(), json!(pid));
            driver.insert("window_id".into(), json!(window_id));
            for key in ["x1", "y1", "x2", "y2"] {
                let value = number(args, key)
                    .ok_or_else(|| format!("computer_zoom requires numeric \"{key}\"."))?;
                driver.insert(key.into(), json!(value));
            }
            ("zoom", Duration::from_secs(20))
        }
        "computer_click" => {
            let desktop = desktop_scope(args, background_only, tool)?;
            let mode = delivery_mode(args, background_only, tool)?;
            apply_target(args, &mut driver, desktop);
            driver.insert("delivery_mode".into(), json!(mode));
            if let Some(button) = optional_str(args, "button") {
                driver.insert("button".into(), json!(button));
            }
            if let Some(count) = integer(args, "count") {
                driver.insert("count".into(), json!(count.clamp(1, 3)));
            }
            if let Some(action) = optional_str(args, "action") {
                driver.insert("action".into(), json!(action));
            }
            if let Some(modifier) = string_array(args, "modifier")? {
                driver.insert("modifier".into(), json!(modifier));
            }
            if boolean(args, "fromZoom") == Some(true) {
                driver.insert("from_zoom".into(), json!(true));
            }
            if let Some(capture_id) = optional_str(args, "captureId") {
                driver.insert("capture_id".into(), json!(capture_id));
            }
            if !desktop && driver.get("pid").is_none() && driver.get("element_token").is_none() {
                return Err("computer_click needs \"elementToken\" or \"pid\" (with coordinates or windowId).".into());
            }
            ("click", Duration::from_secs(20))
        }
        "computer_type" => {
            let desktop = desktop_scope(args, background_only, tool)?;
            let mode = delivery_mode(args, background_only, tool)?;
            let text = required_str(args, "text", tool)?;
            apply_target(args, &mut driver, desktop);
            driver.insert("text".into(), json!(text));
            driver.insert("delivery_mode".into(), json!(mode));
            if let Some(delay) = integer(args, "delayMs") {
                driver.insert("delay_ms".into(), json!(delay.clamp(0, 200)));
            }
            if !desktop && driver.get("pid").is_none() && driver.get("element_token").is_none() {
                return Err("computer_type needs \"pid\" or \"elementToken\".".into());
            }
            ("type_text", Duration::from_secs(25))
        }
        "computer_press_key" => {
            let desktop = desktop_scope(args, background_only, tool)?;
            let mode = delivery_mode(args, background_only, tool)?;
            let key = required_str(args, "key", tool)?.trim().to_owned();
            let modifiers = string_array(args, "modifiers")?.unwrap_or_default();
            apply_target(args, &mut driver, desktop);
            driver.insert("delivery_mode".into(), json!(mode));
            if modifiers.is_empty() {
                driver.insert("key".into(), json!(key));
                ("press_key", Duration::from_secs(20))
            } else {
                let mut keys: Vec<String> =
                    modifiers.iter().map(|item| item.to_lowercase()).collect();
                keys.push(key.to_lowercase());
                driver.insert("keys".into(), json!(keys));
                ("hotkey", Duration::from_secs(20))
            }
        }
        "computer_set_value" => {
            let mode = delivery_mode(args, background_only, tool)?;
            let token = required_str(args, "elementToken", tool)?;
            let value = required_str(args, "value", tool)?;
            driver.insert("element_token".into(), json!(token));
            driver.insert("value".into(), json!(value));
            if let Some(pid) = integer(args, "pid") {
                driver.insert("pid".into(), json!(pid));
            }
            if let Some(window_id) = integer(args, "windowId") {
                driver.insert("window_id".into(), json!(window_id));
            }
            driver.insert("delivery_mode".into(), json!(mode));
            ("set_value", Duration::from_secs(20))
        }
        "computer_scroll" => {
            let desktop = desktop_scope(args, background_only, tool)?;
            let mode = delivery_mode(args, background_only, tool)?;
            let direction = required_str(args, "direction", tool)?;
            if !matches!(direction, "up" | "down" | "left" | "right") {
                return Err("computer_scroll direction must be up, down, left or right.".into());
            }
            apply_target(args, &mut driver, desktop);
            driver.insert("direction".into(), json!(direction));
            driver.insert("delivery_mode".into(), json!(mode));
            if let Some(amount) = integer(args, "amount") {
                driver.insert("amount".into(), json!(amount.clamp(1, 50)));
            }
            if let Some(by) = optional_str(args, "by") {
                driver.insert("by".into(), json!(by));
            }
            if !desktop && driver.get("pid").is_none() {
                return Err("computer_scroll needs \"pid\" (or scope=desktop when foreground input is allowed).".into());
            }
            ("scroll", Duration::from_secs(20))
        }
        "computer_drag" => {
            let desktop = desktop_scope(args, background_only, tool)?;
            let mode = delivery_mode(args, background_only, tool)?;
            apply_target(args, &mut driver, desktop);
            for key in ["fromX", "fromY", "toX", "toY"] {
                let value = number(args, key)
                    .ok_or_else(|| format!("computer_drag requires numeric \"{key}\"."))?;
                let driver_key = match key {
                    "fromX" => "from_x",
                    "fromY" => "from_y",
                    "toX" => "to_x",
                    _ => "to_y",
                };
                driver.insert(driver_key.into(), json!(value));
            }
            driver.insert("delivery_mode".into(), json!(mode));
            if let Some(button) = optional_str(args, "button") {
                driver.insert("button".into(), json!(button));
            }
            if let Some(duration) = integer(args, "durationMs") {
                driver.insert("duration_ms".into(), json!(duration.clamp(0, 10_000)));
            }
            if let Some(modifier) = string_array(args, "modifier")? {
                driver.insert("modifier".into(), json!(modifier));
            }
            if boolean(args, "fromZoom") == Some(true) {
                driver.insert("from_zoom".into(), json!(true));
            }
            if !desktop && driver.get("pid").is_none() {
                return Err("computer_drag needs \"pid\" (or scope=desktop when foreground input is allowed).".into());
            }
            ("drag", Duration::from_secs(25))
        }
        "computer_move_cursor" => {
            let x = number(args, "x").ok_or("computer_move_cursor requires numeric \"x\".")?;
            let y = number(args, "y").ok_or("computer_move_cursor requires numeric \"y\".")?;
            driver.insert("x".into(), json!(x));
            driver.insert("y".into(), json!(y));
            driver.insert(
                "scope".into(),
                json!(optional_str(args, "scope").unwrap_or("window")),
            );
            if let Some(cursor_id) = optional_str(args, "cursorId") {
                driver.insert("cursor_id".into(), json!(cursor_id));
            }
            ("move_cursor", Duration::from_secs(15))
        }
        "computer_verify" => {
            let (pid, window_id) = require_window_target(args, tool)?;
            let expect = args
                .get("expect")
                .and_then(Value::as_array)
                .filter(|items| !items.is_empty())
                .ok_or("computer_verify requires a non-empty \"expect\" array of predicates.")?;
            driver.insert("pid".into(), json!(pid));
            driver.insert("window_id".into(), json!(window_id));
            driver.insert("expect".into(), json!(expect));
            driver.insert(
                "include_screenshot".into(),
                json!(boolean(args, "includeScreenshot").unwrap_or(false)),
            );
            if let Some(timeout) = integer(args, "timeoutMs") {
                driver.insert("timeout_ms".into(), json!(timeout.clamp(0, 30_000)));
            }
            if let Some(samples) = integer(args, "stableSamples") {
                driver.insert("stable_samples".into(), json!(samples.clamp(1, 5)));
            }
            ("verify_state", Duration::from_secs(35))
        }
        "computer_steps" => {
            let mode = delivery_mode(args, background_only, tool)?;
            let steps = args
                .get("steps")
                .and_then(Value::as_array)
                .filter(|items| !items.is_empty())
                .ok_or("computer_steps requires a non-empty \"steps\" array.")?;
            let mut clean_steps = Vec::with_capacity(steps.len());
            for mut step in steps.clone() {
                strip_session(&mut step);
                clean_steps.push(step);
            }
            driver.insert("steps".into(), json!(clean_steps));
            driver.insert("delivery_mode".into(), json!(mode));
            if let Some(pid) = integer(args, "pid") {
                driver.insert("pid".into(), json!(pid));
            }
            if let Some(window_id) = integer(args, "windowId") {
                driver.insert("window_id".into(), json!(window_id));
            }
            if let Some(app) = optional_str(args, "app") {
                driver.insert("app".into(), json!(app));
            }
            if let Some(window) = optional_str(args, "window") {
                driver.insert("window".into(), json!(window));
            }
            if boolean(args, "foregroundFallback") == Some(true) {
                if background_only {
                    return Err(
                        "computer_steps foregroundFallback is disabled in background-only mode."
                            .into(),
                    );
                }
                driver.insert("foreground_fallback".into(), json!(true));
            }
            if let Some(observe) = args.get("observe").filter(|value| value.is_object()) {
                let mut observe = observe.clone();
                strip_session(&mut observe);
                driver.insert("observe".into(), observe);
            }
            if let Some(delay) = integer(args, "delayMs") {
                driver.insert("delay_ms".into(), json!(delay.clamp(0, 2000)));
            }
            ("run_steps", Duration::from_secs(70))
        }
        other => {
            return Err(format!(
                "Unknown computer tool {other:?}. Call computer_docs."
            ))
        }
    };
    Ok(Some(DriverCall {
        tool: driver_tool.into(),
        arguments: Value::Object(driver),
        timeout,
    }))
}

fn strip_session(value: &mut Value) {
    if let Value::Object(map) = value {
        map.remove("session");
        if let Some(Value::Object(args)) = map.get_mut("args") {
            args.remove("session");
        }
        for (key, nested) in map.iter_mut() {
            if nested.is_object() && key != "args" {
                nested
                    .as_object_mut()
                    .map(|nested| nested.remove("session"));
            }
        }
    }
}

fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn one_line(text: &str, max_chars: usize) -> String {
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    clip(&single, max_chars)
}

fn strip_summary_noise(text: &str) -> String {
    let first = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(1)
        .next()
        .unwrap_or("");
    let cleaned = first
        .trim_start_matches(|c: char| !c.is_alphanumeric() && c != '[')
        .trim_start();
    clip(cleaned, 420)
}

fn format_action(structured: Option<&Value>, result_text: &str) -> String {
    if let Some(structured) = structured {
        if let Some(effect) = structured.get("effect").and_then(Value::as_str) {
            let route = structured
                .get("route")
                .and_then(Value::as_str)
                .unwrap_or("?");
            let mode = structured
                .pointer("/delivery/mode")
                .and_then(Value::as_str)
                .unwrap_or("background");
            let summary = structured
                .get("summary")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| strip_summary_noise(result_text));
            let mut out = format!(
                "effect={effect} route={route} delivery={mode}\n{}",
                one_line(&summary, 420)
            );
            if let Some(escalation) = structured.get("escalation").filter(|v| !v.is_null()) {
                let target = escalation
                    .get("recommended")
                    .or_else(|| escalation.get("target"))
                    .and_then(Value::as_str)
                    .unwrap_or("retry");
                let reason = escalation
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("unconfirmed");
                out.push_str(&format!("\nescalation available: {target} ({reason})"));
            }
            if effect != "confirmed" {
                out.push_str(
                    "\nNot confirmed: take a fresh computer_snapshot or use computer_verify before assuming it worked.",
                );
            }
            return out;
        }
    }
    one_line(&strip_summary_noise(result_text), 500)
}

fn format_windows(structured: Option<&Value>, result_text: &str) -> String {
    let Some(windows) = structured
        .and_then(|value| value.get("windows"))
        .and_then(Value::as_array)
    else {
        return clip(result_text.trim(), MAX_TEXT_CHARS);
    };
    if windows.is_empty() {
        return "No windows matched.".into();
    }
    let mut out = format!("{} window(s):\n", windows.len());
    for window in windows.iter().take(40) {
        let title = window
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("(untitled)");
        let app = window
            .get("app_name")
            .and_then(Value::as_str)
            .unwrap_or("?");
        let pid = window.get("pid").and_then(Value::as_i64).unwrap_or(0);
        let id = window.get("window_id").and_then(Value::as_i64).unwrap_or(0);
        let bounds = window.get("bounds");
        let w = bounds
            .and_then(|b| b.get("width"))
            .and_then(Value::as_f64)
            .unwrap_or(0.);
        let h = bounds
            .and_then(|b| b.get("height"))
            .and_then(Value::as_f64)
            .unwrap_or(0.);
        let x = bounds
            .and_then(|b| b.get("x"))
            .and_then(Value::as_f64)
            .unwrap_or(0.);
        let y = bounds
            .and_then(|b| b.get("y"))
            .and_then(Value::as_f64)
            .unwrap_or(0.);
        let mut flags = Vec::new();
        if window.get("is_on_screen").and_then(Value::as_bool) == Some(false) {
            flags.push("off-screen");
        }
        if window.get("minimized").and_then(Value::as_bool) == Some(true) {
            flags.push("minimized");
        }
        let flags = if flags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", flags.join(", "))
        };
        out.push_str(&format!(
            "- \"{}\" — {app} (pid {pid}, window_id {id}) {w:.0}x{h:.0} at {x:.0},{y:.0}{flags}\n",
            clip(title, 100)
        ));
    }
    if windows.len() > 40 {
        out.push_str(&format!("… {} more windows omitted\n", windows.len() - 40));
    }
    out.trim_end().to_owned()
}

fn format_apps(args: &Map<String, Value>, structured: Option<&Value>, result_text: &str) -> String {
    let Some(apps) = structured
        .and_then(|value| value.get("apps"))
        .and_then(Value::as_array)
    else {
        return clip(result_text.trim(), MAX_TEXT_CHARS);
    };
    let query = optional_str(args, "query").map(|q| q.to_lowercase());
    let running_only = boolean(args, "runningOnly").unwrap_or(false);
    let running_count = apps
        .iter()
        .filter(|app| app.get("running").and_then(Value::as_bool) == Some(true))
        .count();
    let mut matched: Vec<&Value> = apps
        .iter()
        .filter(|app| {
            let running = app.get("running").and_then(Value::as_bool) == Some(true);
            if running_only && !running {
                return false;
            }
            let Some(query) = &query else {
                return true;
            };
            let name = app.get("name").and_then(Value::as_str).unwrap_or("");
            let path = app
                .get("launch_path")
                .and_then(Value::as_str)
                .or_else(|| app.get("bundle_id").and_then(Value::as_str))
                .unwrap_or("");
            name.to_lowercase().contains(query) || path.to_lowercase().contains(query)
        })
        .collect();
    matched.sort_by_key(|app| {
        let running = app.get("running").and_then(Value::as_bool) == Some(true);
        let active = app.get("active").and_then(Value::as_bool) == Some(true);
        std::cmp::Reverse((active, running))
    });
    let total = matched.len();
    let limit = if query.is_some() || running_only {
        30
    } else {
        24
    };
    let mut out = if let Some(query) = optional_str(args, "query") {
        format!("{total} app(s) matching \"{query}\" (showing up to {limit}):\n")
    } else if running_only {
        format!("{total} running app(s):\n")
    } else {
        format!("{running_count} running app(s) of {total} known apps:\n")
    };
    if matched.is_empty() {
        return format!(
            "No apps matched{}.",
            optional_str(args, "query")
                .map(|q| format!(" \"{q}\""))
                .unwrap_or_default()
        );
    }
    for app in matched.drain(..).take(limit) {
        let name = app.get("name").and_then(Value::as_str).unwrap_or("?");
        let running = app.get("running").and_then(Value::as_bool) == Some(true);
        let active = app.get("active").and_then(Value::as_bool) == Some(true);
        let pid = app.get("pid").and_then(Value::as_i64).unwrap_or(0);
        let launch = app
            .get("launch_path")
            .and_then(Value::as_str)
            .or_else(|| app.get("bundle_id").and_then(Value::as_str))
            .unwrap_or("");
        let state = if running {
            format!("running pid {pid}{}", if active { ", active" } else { "" })
        } else {
            "installed".into()
        };
        out.push_str(&format!(
            "- {name} ({state}){}\n",
            if launch.is_empty() {
                String::new()
            } else {
                format!(" — {}", clip(launch, 120))
            }
        ));
    }
    if total > limit {
        out.push_str(&format!(
            "… {} more; narrow with query or runningOnly.\n",
            total - limit
        ));
    } else if query.is_none() && !running_only && total > running_count {
        out.push_str(&format!(
            "{} installed app(s) omitted; pass query to search installed apps.\n",
            total - running_count
        ));
    }
    out.trim_end().to_owned()
}

fn format_snapshot(
    structured: Option<&Value>,
    media: Option<&MediaInfo>,
    args: &Map<String, Value>,
) -> String {
    let Some(structured) = structured else {
        return "Snapshot returned no structured data.".into();
    };
    let snapshot_id = structured
        .get("snapshot_id")
        .and_then(Value::as_str)
        .unwrap_or("?");
    let pid = structured.get("pid").and_then(Value::as_i64).unwrap_or(0);
    let window_id = structured
        .get("window_id")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let title = structured
        .get("window_title")
        .and_then(Value::as_str)
        .unwrap_or("(untitled)");
    let app = structured
        .get("app_name")
        .and_then(Value::as_str)
        .unwrap_or("");
    let elements = structured
        .get("element_count")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let returned = structured
        .get("returned_element_count")
        .and_then(Value::as_i64)
        .unwrap_or(elements);
    let total = structured
        .get("total_element_count")
        .and_then(Value::as_i64)
        .unwrap_or(elements);
    let complete = structured
        .get("elements_complete")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let truncated = structured
        .get("truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let width = structured
        .get("screenshot_width")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let height = structured
        .get("screenshot_height")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let mut out = format!(
        "snapshot_id={snapshot_id} pid={pid} window_id={window_id} \"{}\" ({app})\nelements={returned}/{total} complete={complete} screenshot={width}x{height}",
        clip(title, 100)
    );
    if let Some(media) = media {
        out.push_str(&format!(" saved={}", media.path));
    } else if boolean(args, "includeScreenshot").unwrap_or(true) {
        out.push_str(" (no image returned)");
    }
    out.push('\n');
    if truncated {
        let reason = structured
            .get("truncation_reason")
            .and_then(Value::as_str)
            .unwrap_or("walk bound reached");
        out.push_str(&format!(
            "tree truncated: {reason} — narrow with query/maxDepth or raise maxElements/timeoutMs.\n"
        ));
    }
    if !complete && !truncated {
        out.push_str("tree may be incomplete (elements_complete=false).\n");
    }
    if let Some(reason) = structured.get("degraded_reason").and_then(Value::as_str) {
        out.push_str(&format!("degraded: {reason}\n"));
    }
    if let Some(since) = structured.get("since_status").and_then(Value::as_str) {
        out.push_str(&format!("since={since}\n"));
    }
    if let Some(invalidated) = structured
        .get("invalidated_snapshot_ids")
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty())
    {
        let ids = invalidated
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("invalidated previous snapshots: {ids}\n"));
    }
    out.push_str(&format!(
        "Tokens: {snapshot_id}:N (pass as elementToken to computer_click/type/set_value/press_key). Stale after the next snapshot of this window.\n"
    ));
    let tree = structured
        .get("tree_markdown")
        .and_then(Value::as_str)
        .unwrap_or("");
    if tree.trim().is_empty() {
        out.push_str("(no accessibility rows returned; use screenshot pixel coordinates or raise maxElements)");
    } else {
        let clipped = clip(tree, MAX_TREE_CHARS);
        out.push_str(&clipped);
        if clipped.len() < tree.len() {
            out.push_str("\n… tree clipped by Native Code; use query or a smaller scope.");
        }
    }
    out.trim_end().to_owned()
}

fn format_verify(structured: Option<&Value>, result_text: &str) -> String {
    let Some(structured) = structured else {
        return clip(result_text.trim(), MAX_TEXT_CHARS);
    };
    let status = structured
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let elapsed = structured
        .get("elapsed_ms")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let samples = structured
        .get("samples")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let mut out = format!("verify: {status} ({samples} sample(s), {elapsed} ms)");
    if let Some(predicates) = structured.get("predicates").and_then(Value::as_array) {
        for (index, predicate) in predicates.iter().enumerate() {
            let pred_status = predicate
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let observed = predicate
                .get("observed_json")
                .and_then(Value::as_str)
                .unwrap_or("");
            let reason = predicate
                .get("unknown_reason")
                .and_then(Value::as_str)
                .unwrap_or("");
            out.push_str(&format!(
                "\n  [{}] {pred_status} observed={} {}",
                index,
                clip(observed, 220),
                if reason.is_empty() {
                    String::new()
                } else {
                    format!("reason={reason}")
                }
            ));
        }
    }
    if status != "satisfied" {
        out.push_str("\nNot satisfied: treat this as not verified. Take a fresh computer_snapshot to inspect current state.");
    }
    out.trim_end().to_owned()
}

fn format_launch(structured: Option<&Value>, result_text: &str) -> String {
    let Some(structured) = structured else {
        return clip(result_text.trim(), 600);
    };
    let name = structured
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("app");
    let pid = structured.get("pid").and_then(Value::as_i64).unwrap_or(0);
    let mut out = format!("Launched {name} (pid {pid}) in background.");
    if let Some(app_pid) = structured.get("app_pid").and_then(Value::as_i64) {
        out.push_str(&format!(
            "\nApp process: pid {app_pid} (use for computer_quit; pid {pid} owns the shared window frame)"
        ));
    }
    if let Some(windows) = structured.get("windows").and_then(Value::as_array) {
        if windows.is_empty() {
            out.push_str("\nNo window yet; call computer_windows {pid} in a moment.");
        } else {
            for window in windows {
                let id = window.get("window_id").and_then(Value::as_i64).unwrap_or(0);
                let title = window.get("title").and_then(Value::as_str).unwrap_or("");
                out.push_str(&format!("\n- window_id {id} \"{}\"", clip(title, 90)));
            }
        }
    }
    out
}

fn format_steps(
    structured: Option<&Value>,
    result: &ToolResult,
    media: Option<&MediaInfo>,
) -> String {
    let mut text = String::new();
    if let Some(structured) = structured {
        let executed = structured
            .get("executed")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let failed = structured
            .get("failed_step")
            .and_then(Value::as_i64)
            .map(|n| format!(" failed_step={n}"))
            .unwrap_or_default();
        text.push_str(&format!("run_steps: executed={executed}{failed}\n"));
    }
    let driver_text = result.text.trim();
    if !driver_text.is_empty() {
        text.push_str(&clip(driver_text, 6_500));
    }
    if let Some(media) = media {
        text.push_str(&format!("\nScreenshot: {}", media.path));
    }
    text.trim().to_owned()
}

pub fn compact_success(
    tool: &str,
    args: &Value,
    result: &ToolResult,
    media: Option<&MediaInfo>,
    _context: CompactContext,
) -> String {
    let args_map = obj(args).ok();
    let structured = result.structured.as_ref();
    match tool {
        "computer_windows" => format_windows(structured, &result.text),
        "computer_apps" => format_apps(args_map.unwrap_or(&Map::new()), structured, &result.text),
        "computer_snapshot" => format_snapshot(structured, media, args_map.unwrap_or(&Map::new())),
        "computer_screenshot" => {
            let dimensions = media
                .map(|m| match (m.width, m.height) {
                    (Some(w), Some(h)) => format!("{w}x{h}"),
                    _ => "?".into(),
                })
                .unwrap_or_else(|| "?".into());
            let mut out = match media {
                Some(media) => format!("Screenshot: {} ({dimensions})", media.path),
                None => "Screenshot completed (no image path).".into(),
            };
            if let Some(structured) = structured {
                let title = structured
                    .get("window_title")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let window_id = structured
                    .get("window_id")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let pid = structured.get("pid").and_then(Value::as_i64).unwrap_or(0);
                out.push_str(&format!(
                    "\nwindow_id={window_id} pid={pid} \"{}\"",
                    clip(title, 90)
                ));
                out.push_str("\nSnapshot tokens remain valid (screenshot-only read).");
            }
            out
        }
        "computer_desktop" => {
            let mut out = match media {
                Some(media) => format!("Desktop screenshot: {}", media.path),
                None => "Desktop screenshot completed (no image path).".into(),
            };
            if let Some(structured) = structured {
                let cw = structured
                    .get("screenshot_width")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let ch = structured
                    .get("screenshot_height")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let sw = structured
                    .get("screen_width")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let sh = structured
                    .get("screen_height")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let capture = structured
                    .get("capture_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                out.push_str(&format!(
                    "\nCapture {cw}x{ch}; screen {sw}x{sh}; capture_id={capture}"
                ));
            }
            out.push_str("\nRead-only. Desktop-scope input requires foreground mode (disabled in background-only).");
            out
        }
        "computer_zoom" => {
            let mut out = match media {
                Some(media) => format!("Zoom: {}", media.path),
                None => "Zoom captured.".into(),
            };
            if let Some(structured) = structured {
                let w = structured.get("width").and_then(Value::as_i64).unwrap_or(0);
                let h = structured
                    .get("height")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                out.push_str(&format!(" ({w}x{h})"));
            }
            out.push_str("\nUse fromZoom=true for clicks whose x,y are in this zoomed image.");
            out
        }
        "computer_verify" => format_verify(structured, &result.text),
        "computer_launch" => format_launch(structured, &result.text),
        "computer_steps" => format_steps(structured, result, media),
        "computer_click"
        | "computer_type"
        | "computer_press_key"
        | "computer_set_value"
        | "computer_scroll"
        | "computer_drag"
        | "computer_move_cursor"
        | "computer_focus"
        | "computer_quit" => format_action(structured, &result.text),
        _ => clip(result.text.trim(), MAX_TEXT_CHARS),
    }
}

pub fn compact_error(tool: &str, result: &ToolResult, context: CompactContext) -> String {
    let structured = result.structured.as_ref();
    let code = structured
        .and_then(|value| {
            value
                .pointer("/refusal/code")
                .or_else(|| value.get("code"))
                .and_then(Value::as_str)
        })
        .unwrap_or("");
    let hint = structured
        .and_then(|value| {
            value
                .pointer("/refusal/message")
                .or_else(|| value.get("hint"))
                .and_then(Value::as_str)
        })
        .unwrap_or("");
    let mut message = result
        .text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .take(8)
        .collect::<Vec<_>>()
        .join("\n");
    if message.is_empty() {
        message = "Cua Driver refused the call.".into();
    }
    let mut out = String::new();
    if !code.is_empty() {
        out.push_str(&format!("error[{code}]: "));
    } else {
        out.push_str("error: ");
    }
    out.push_str(&clip(message.trim(), 1_000));
    if !hint.is_empty() && !message.contains(hint) {
        out.push_str(&format!("\nHint: {}", clip(hint, 300)));
    }
    let lower = format!("{code} {}", result.text).to_lowercase();
    let extra = if lower.contains("background_unavailable")
        || lower.contains("foreground_unavailable")
        || lower.contains("requires foreground")
    {
        if context.background_only {
            Some(
                "Background-only mode is active (Settings → Computer Use): foreground fallback is disabled. \
                 Report this limit to the user instead of working around it.",
            )
        } else {
            Some(
                "Retry the same action once with deliveryMode=\"foreground\" (or foregroundFallback=true in computer_steps).",
            )
        }
    } else if lower.contains("stale_element_token") || lower.contains("stale snapshot") {
        Some("Call computer_snapshot for this window again and use the new elementToken.")
    } else if lower.contains("outside the capability manifest")
        || lower.contains("bounded_resource")
        || lower.contains("permission_denied")
        || (context.bounded && lower.contains("permission denied"))
    {
        Some(
            "Bounded permission mode only allows the apps allowlisted in Cua Driver's manifest (Notepad, Character Map when present). \
             Switch to Standard in Settings → Computer Use for general desktop work.",
        )
    } else if lower.contains("ambiguous_window_target") {
        Some("Call computer_windows and pass the exact windowId for the target pid.")
    } else if lower.contains("authorization_suspended") || lower.contains("authorization_required")
    {
        Some("Cua Driver refused this authorization boundary; check Settings → Computer Use diagnostics.")
    } else if tool == "computer_snapshot" && lower.contains("not found") {
        Some("Refresh the window list with computer_windows; the window may have closed.")
    } else {
        None
    };
    if let Some(extra) = extra {
        out.push_str(&format!("\nNext: {extra}"));
    }
    clip(&out, 1_800)
}

/// Builds the compact agent-facing `computer_status` text.
pub fn format_status(status: &super::ComputerStatus) -> String {
    let mut out = String::new();
    let engine = &status.engine;
    if engine.found {
        out.push_str(&format!(
            "engine: Cua Driver {} ({}, {})\n",
            engine.version.as_deref().unwrap_or("?"),
            engine.source.as_deref().unwrap_or("?"),
            engine.path.as_deref().unwrap_or("?")
        ));
    } else {
        out.push_str(&format!(
            "engine: not installed — install Cua Driver {} from Settings → Computer Use\n",
            super::PINNED_VERSION
        ));
    }
    if engine.found && !engine.supported {
        out.push_str(&format!(
            "engine warning: minimum supported version is {}, update required.\n",
            engine.min_version
        ));
    } else if engine.needs_update {
        out.push_str(&format!(
            "engine note: pinned/tested version is {} (installed {}).\n",
            engine.pinned_version,
            engine.version.as_deref().unwrap_or("?")
        ));
    }
    out.push_str(&format!(
        "enabled={} permissionMode={} backgroundOnly={} runtime={}",
        status.enabled, status.permission_mode, status.background_only, status.runtime.state
    ));
    if let Some(pid) = status.runtime.pid {
        out.push_str(&format!(" pid={pid}"));
    }
    out.push('\n');
    if status.permission_mode == "bounded" {
        let apps = if status.bounded_apps.is_empty() {
            "none detected".to_owned()
        } else {
            status.bounded_apps.join(", ")
        };
        out.push_str(&format!("bounded allowlist: {apps}\n"));
    }
    if let Some(error) = &status.runtime.last_error {
        out.push_str(&format!("last error: {}\n", clip(error, 300)));
    }
    if let Some(doctor) = &status.doctor {
        let bad: Vec<String> = doctor
            .probes
            .iter()
            .filter(|probe| probe.status != "ok")
            .map(|probe| {
                format!(
                    "{}:{} ({})",
                    probe.label,
                    probe.status,
                    clip(&probe.message, 100)
                )
            })
            .collect();
        if bad.is_empty() && doctor.ok {
            out.push_str(&format!("doctor: ok ({} probes)\n", doctor.probes.len()));
        } else if let Some(error) = &doctor.error {
            out.push_str(&format!("doctor: {}\n", clip(error, 200)));
        } else {
            out.push_str(&format!("doctor issues: {}\n", bad.join("; ")));
        }
    }
    if let Some(daemon) = &status.daemon {
        out.push_str(&format!("machine daemon: {} (unused)\n", daemon.summary));
    }
    out.push_str(
        "Non-intrusive background delivery by default; agent cursor overlay on. Foreground fallback is controlled in Settings → Computer Use.",
    );
    out.trim_end().to_owned()
}

/// Returns the file extension for an image MIME type.
pub fn image_extension(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        _ => "png",
    }
}

/// Picks the primary image from a driver result (first image block).
pub fn primary_image(images: &[ImageBlock]) -> Option<&ImageBlock> {
    images.first()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(tool: &str, args: Value) -> DriverCall {
        build_call(tool, &args, "nc-7", true)
            .unwrap()
            .expect("driver call")
    }

    #[test]
    fn maps_camel_case_tools_to_driver_snake_case_and_session() {
        let snapshot = call(
            "computer_snapshot",
            json!({"pid": 10, "windowId": 20, "since": "s00000001", "maxElements": 40}),
        );
        assert_eq!(snapshot.tool, "get_window_state");
        assert_eq!(snapshot.arguments["session"], "nc-7");
        assert_eq!(snapshot.arguments["window_id"], 20);
        assert_eq!(snapshot.arguments["since"], "s00000001");
        assert_eq!(snapshot.arguments["max_elements"], 40);
        assert_eq!(snapshot.arguments["tree_format"], "markdown");
        assert_eq!(snapshot.arguments["max_image_dimension"], 1280);

        let click = call(
            "computer_click",
            json!({"pid": 10, "elementToken": "s00000001:4", "button": "right", "count": 2}),
        );
        assert_eq!(click.tool, "click");
        assert_eq!(click.arguments["element_token"], "s00000001:4");
        assert_eq!(click.arguments["button"], "right");
        assert_eq!(click.arguments["count"], 2);
        assert_eq!(click.arguments["delivery_mode"], "background");

        let key = call(
            "computer_press_key",
            json!({"pid": 10, "key": "c", "modifiers": ["ctrl", "Shift"]}),
        );
        assert_eq!(key.tool, "hotkey");
        assert_eq!(key.arguments["keys"], json!(["ctrl", "shift", "c"]));

        let single = call("computer_press_key", json!({"pid": 10, "key": "return"}));
        assert_eq!(single.tool, "press_key");
        assert_eq!(single.arguments["key"], "return");

        let shot = call("computer_screenshot", json!({"pid": 10, "windowId": 20}));
        assert_eq!(shot.tool, "get_window_state");
        assert_eq!(shot.arguments["include_accessibility_tree"], false);
        assert_eq!(shot.arguments["display_only"], true);
    }

    #[test]
    fn background_only_blocks_foreground_focus_and_desktop_inputs() {
        let error = build_call("computer_focus", &json!({"pid": 5}), "nc-1", true).unwrap_err();
        assert!(error.contains("background-only"));
        assert!(build_call("computer_focus", &json!({"pid": 5}), "nc-1", false).is_ok());

        let error = build_call(
            "computer_click",
            &json!({"pid": 5, "x": 1, "y": 2, "deliveryMode": "foreground"}),
            "nc-1",
            true,
        )
        .unwrap_err();
        assert!(error.contains("Foreground delivery"));
        assert!(build_call(
            "computer_click",
            &json!({"scope": "desktop", "x": 1, "y": 2}),
            "nc-1",
            true
        )
        .is_err());
        assert!(build_call(
            "computer_click",
            &json!({"scope": "desktop", "x": 1, "y": 2}),
            "nc-1",
            false
        )
        .is_ok());
        assert!(build_call(
            "computer_move_cursor",
            &json!({"x": 1, "y": 2, "scope": "desktop"}),
            "nc-1",
            true
        )
        .is_err());
        assert!(build_call(
            "computer_move_cursor",
            &json!({"x": 1, "y": 2}),
            "nc-1",
            true
        )
        .is_ok());

        let steps = json!({"pid": 5, "steps": [{"click": {"x": 1, "y": 2, "delivery_mode": "foreground"}}]});
        let error = build_call("computer_steps", &steps, "nc-1", true).unwrap_err();
        assert!(error.contains("background-only"));
        assert!(build_call("computer_steps", &steps, "nc-1", false).is_ok());
        let clean = call(
            "computer_steps",
            json!({"pid": 5, "session": "other", "steps": [{"type_text": {"text": "hi", "session": "other"}}]}),
        );
        assert_eq!(clean.arguments["session"], "nc-7");
        assert!(clean.arguments["steps"][0]["type_text"]
            .get("session")
            .is_none());
    }

    #[test]
    fn compacts_windows_apps_and_actions() {
        let windows = ToolResult {
            structured: Some(json!({"windows": [
                {"title":"Doc", "app_name":"Notepad.exe", "pid": 3, "window_id": 9, "bounds": {"x":1,"y":2,"width":800,"height":600}, "is_on_screen": true, "minimized": false},
                {"title":"Hidden", "app_name":"x.exe", "pid": 4, "window_id": 10, "bounds": {"x":0,"y":0,"width":10,"height":10}, "is_on_screen": false, "minimized": true}
            ]})),
            text: String::new(),
            ..Default::default()
        };
        let text = compact_success(
            "computer_windows",
            &json!({}),
            &windows,
            None,
            CompactContext::default(),
        );
        assert!(text.contains("\"Doc\" — Notepad.exe (pid 3, window_id 9) 800x600"));
        assert!(text.contains("[off-screen, minimized]"));

        let apps = ToolResult {
            structured: Some(json!({"apps": [
                {"name":"Notepad", "running": true, "active": true, "pid": 3, "launch_path":"C:\\notepad.exe"},
                {"name":"Paint", "running": false, "pid": 0, "launch_path":"C:\\paint.exe"}
            ]})),
            ..Default::default()
        };
        let text = compact_success(
            "computer_apps",
            &json!({"query": "paint"}),
            &apps,
            None,
            CompactContext::default(),
        );
        assert!(text.contains("1 app(s) matching \"paint\""));
        assert!(text.contains("Paint (installed)"));

        let action = ToolResult {
            structured: Some(json!({
                "effect": "confirmed",
                "route": "accessibility",
                "delivery": {"mode": "background"},
                "summary": "Wrote text"
            })),
            text: "ok".into(),
            ..Default::default()
        };
        let text = compact_success(
            "computer_type",
            &json!({}),
            &action,
            None,
            CompactContext::default(),
        );
        assert!(text.contains("effect=confirmed route=accessibility delivery=background"));
        assert!(!text.contains("Not confirmed"));

        let hosted_launch = ToolResult {
            structured: Some(json!({
                "name": "Calculator",
                "pid": 44,
                "app_pid": 55,
                "windows": [{"window_id": 99, "title": "Calculator"}]
            })),
            text: "Launched".into(),
            ..Default::default()
        };
        let text = compact_success(
            "computer_launch",
            &json!({}),
            &hosted_launch,
            None,
            CompactContext::default(),
        );
        assert!(text.contains("Launched Calculator (pid 44) in background."));
        assert!(text.contains("App process: pid 55"));
        assert!(text.contains("window_id 99 \"Calculator\""));
    }

    #[test]
    fn formats_snapshot_and_errors_actionably() {
        let snapshot = ToolResult {
            structured: Some(json!({
                "snapshot_id": "s00000001",
                "pid": 4, "window_id": 8,
                "window_title": "Demo", "app_name": "Demo.exe",
                "element_count": 3, "returned_element_count": 3, "total_element_count": 3,
                "elements_complete": true, "truncated": false,
                "screenshot_width": 640, "screenshot_height": 480,
                "tree_markdown": "- Window \"Demo\"\n  - [0] Button \"Save\""
            })),
            ..Default::default()
        };
        let media = MediaInfo {
            path: r"C:\data\shot.png".into(),
            width: Some(640),
            height: Some(480),
        };
        let text = compact_success(
            "computer_snapshot",
            &json!({"pid": 4, "windowId": 8}),
            &snapshot,
            Some(&media),
            CompactContext::default(),
        );
        assert!(text.contains("snapshot_id=s00000001"));
        assert!(text.contains("saved=C:\\data\\shot.png"));
        assert!(text.contains("s00000001:N"));
        assert!(text.contains("[0] Button \"Save\""));

        let error = ToolResult {
            is_error: true,
            text: "background_unavailable: target drops posted input\nNext: retry with delivery_mode foreground".into(),
            structured: Some(json!({"code": "background_unavailable"})),
            ..Default::default()
        };
        let text = compact_error(
            "computer_click",
            &error,
            CompactContext {
                background_only: true,
                bounded: false,
            },
        );
        assert!(text.contains("error[background_unavailable]"));
        assert!(text.contains("Background-only mode is active"));
        let text = compact_error("computer_click", &error, CompactContext::default());
        assert!(text.contains("deliveryMode=\"foreground\""));

        let bounded = ToolResult {
            is_error: true,
            text: "protected resource is outside the capability manifest".into(),
            structured: Some(
                json!({"refusal": {"code": "bounded_resource_outside_manifest", "message": "denied"}}),
            ),
            ..Default::default()
        };
        let text = compact_error(
            "computer_snapshot",
            &bounded,
            CompactContext {
                background_only: true,
                bounded: true,
            },
        );
        assert!(text.contains("Bounded permission mode"));
    }

    #[test]
    fn verify_unknown_is_explicit_and_never_success() {
        let verify = ToolResult {
            structured: Some(json!({
                "status": "unknown", "elapsed_ms": 120, "samples": 3,
                "predicates": [{"index": 0, "status": "unknown", "observed_json": "{\"matches\":0}", "unknown_reason": "untrusted_source"}]
            })),
            ..Default::default()
        };
        let text = compact_success(
            "computer_verify",
            &json!({}),
            &verify,
            None,
            CompactContext::default(),
        );
        assert!(text.starts_with("verify: unknown"));
        assert!(text.contains("Not satisfied"));
        assert!(text.contains("untrusted_source"));
    }
}
