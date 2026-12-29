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
             specific pid/windowId, or turn off \"Stay in the background\" in Settings → Computer Use."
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
    if let Some(capture_id) = optional_str(args, "captureId") {
        driver.insert("capture_id".into(), json!(capture_id));
    }
}

/// Cua Driver 0.82+ retired `double_click`, `right_click`, `hotkey` and
/// `move_cursor`; batches name the surviving tools and carry the old intent as
/// arguments. Keeps existing `computer_steps` payloads working.
fn normalize_step(step: &mut Value) {
    strip_session(step);
    let Some(map) = step.as_object_mut() else {
        return;
    };
    // Shorthand `{double_click: {...}}` becomes `{tool: "click", args: {...}}`.
    const RETIRED: [&str; 4] = ["double_click", "right_click", "hotkey", "move_cursor"];
    if !map.contains_key("tool") {
        let shorthand = map
            .keys()
            .find(|key| RETIRED.contains(&key.as_str()))
            .cloned();
        if let Some(key) = shorthand {
            if map.len() == 1 {
                let args = map.remove(&key).unwrap_or_else(|| json!({}));
                map.insert("tool".into(), json!(key));
                map.insert("args".into(), args);
            }
        }
    }
    let Some(tool) = map.get("tool").and_then(Value::as_str).map(str::to_owned) else {
        return;
    };
    let (name, patch) = match tool.as_str() {
        "double_click" => ("click", Some(json!({"count": 2}))),
        "right_click" => ("click", Some(json!({"button": "right"}))),
        "hotkey" => ("press_key", None),
        "move_cursor" => ("hover", None),
        _ => return,
    };
    map.insert("tool".into(), json!(name));
    if !map.get("args").is_some_and(Value::is_object) {
        map.insert("args".into(), json!({}));
    }
    if let Some(args) = map.get_mut("args").and_then(Value::as_object_mut) {
        if let Some(patch) = patch.as_ref().and_then(Value::as_object) {
            for (key, value) in patch {
                args.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        if tool == "double_click" || tool == "right_click" {
            args.remove("role");
            args.remove("name");
        }
        if tool == "hotkey" {
            // Old hotkey steps used `keys: ["ctrl","shift","c"]`; 0.82+
            // press_key takes `key` plus `modifiers`.
            if let Some(keys) = args.remove("keys").and_then(|v| v.as_array().cloned()) {
                if let Some((last, rest)) = keys.split_last() {
                    args.entry("key".to_string())
                        .or_insert_with(|| last.clone());
                    if !rest.is_empty() {
                        args.entry("modifiers".to_string())
                            .or_insert_with(|| json!(rest));
                    }
                }
            }
        }
    }
}

fn modifier_name(name: &str) -> String {
    let name = name.to_lowercase();
    if cfg!(target_os = "macos") && name == "win" {
        "cmd".into()
    } else {
        name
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
             (Settings → Computer Use). computer_launch starts apps hidden without stealing focus; turn off \
             \"Stay in the background\" only if the user needs a window brought forward."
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
                    && step_args.get("delivery_mode").and_then(Value::as_str) != Some("foreground")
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
            // On macOS an app is its bundle: an identifier, or a path as name.
            let (path_key, id_key) = if cfg!(target_os = "macos") {
                ("name", "bundle_id")
            } else {
                ("path", "aumid")
            };
            if let Some(name) = name {
                driver.insert("name".into(), json!(name));
            }
            if let Some(path) = path {
                driver.insert(path_key.into(), json!(path));
            }
            if let Some(id) = aumid {
                driver.insert(id_key.into(), json!(id));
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
            if optional_str(args, "metadataOnly").is_some_and(|kind| !kind.is_empty()) {
                driver.insert(
                    "metadata_only".into(),
                    json!(optional_str(args, "metadataOnly")),
                );
            }
            ("get_desktop_state", Duration::from_secs(20))
        }
        "computer_zoom" => {
            // Cropped locally from a fresh window capture: Cua Driver 0.82+
            // retired its `zoom` tool. The driver still accepts the old
            // x1..y2 keys for 0.76–0.81, but the framing here is ours.
            return Ok(None);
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
            // 0.82+ merged `hotkey` into press_key(modifiers); the old tool is
            // gone from the registry and fails as an unknown tool.
            driver.insert("key".into(), json!(key));
            if !modifiers.is_empty() {
                let modifiers: Vec<String> =
                    modifiers.iter().map(|item| modifier_name(item)).collect();
                driver.insert("modifiers".into(), json!(modifiers));
            }
            ("press_key", Duration::from_secs(20))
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
            if !desktop && driver.get("pid").is_none() {
                return Err("computer_drag needs \"pid\" (or scope=desktop when foreground input is allowed).".into());
            }
            ("drag", Duration::from_secs(25))
        }
        "computer_move_cursor" => {
            // `move_cursor` was retired in 0.82. A window-scope hover only
            // moves the agent cursor; moving the real pointer requires the
            // explicit desktop scope, which background-only mode refuses.
            let desktop = desktop_scope(args, background_only, tool)?;
            let mode = delivery_mode(args, background_only, tool)?;
            let x = number(args, "x").ok_or("computer_move_cursor requires numeric \"x\".")?;
            let y = number(args, "y").ok_or("computer_move_cursor requires numeric \"y\".")?;
            if desktop {
                driver.insert("scope".into(), json!("desktop"));
            } else {
                driver.insert("scope".into(), json!("window"));
            }
            driver.insert("x".into(), json!(x));
            driver.insert("y".into(), json!(y));
            if !desktop {
                driver.insert("delivery_mode".into(), json!(mode));
            }
            ("hover", Duration::from_secs(15))
        }
        "computer_verify" => return Ok(None),
        "computer_steps" => {
            let mode = delivery_mode(args, background_only, tool)?;
            let steps = args
                .get("steps")
                .and_then(Value::as_array)
                .filter(|items| !items.is_empty())
                .ok_or("computer_steps requires a non-empty \"steps\" array.")?;
            let mut clean_steps = Vec::with_capacity(steps.len());
            for mut step in steps.clone() {
                normalize_step(&mut step);
                clean_steps.push(step);
            }
            // 0.86+ refuses a batch-level delivery_mode and only takes exact
            // {tool, args} steps. Copy the default onto each step; older
            // drivers accept the per-step key too.
            for step in clean_steps.iter_mut() {
                if let Some(map) = step.as_object_mut() {
                    if map.get("tool").and_then(Value::as_str).is_some() {
                        let step_args = map.entry("args").or_insert_with(|| json!({}));
                        if let Some(step_args) = step_args.as_object_mut() {
                            step_args
                                .entry("delivery_mode")
                                .or_insert_with(|| json!(mode));
                        }
                    }
                }
            }
            driver.insert("steps".into(), json!(clean_steps));
            if let Some(pid) = integer(args, "pid") {
                driver.insert("pid".into(), json!(pid));
            }
            if let Some(window_id) = integer(args, "windowId") {
                driver.insert("window_id".into(), json!(window_id));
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

/// Coordinates of the `computer_zoom` region: numeric, ordered, finite.
pub fn zoom_box(args: &Value) -> Result<(f64, f64, f64, f64), String> {
    let number = |key: &str| {
        args.get(key)
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("computer_zoom requires numeric \"{key}\"."))
    };
    let (x1, y1, x2, y2) = (number("x1")?, number("y1")?, number("x2")?, number("y2")?);
    if x2 <= x1 || y2 <= y1 {
        return Err("computer_zoom needs x2 > x1 and y2 > y1.".into());
    }
    Ok((x1, y1, x2, y2))
}

/// Clamps a zoom region to the captured window pixels.
pub fn clamp_zoom(
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    width: u32,
    height: u32,
) -> (u32, u32, u32, u32) {
    let clamp_x = |value: f64| value.max(0.0).min(f64::from(width)) as u32;
    let clamp_y = |value: f64| value.max(0.0).min(f64::from(height)) as u32;
    (clamp_x(x1), clamp_y(y1), clamp_x(x2), clamp_y(y2))
}

/// Maps a region given in the last snapshot's PNG pixels (capped by its
/// `maxDimension`) onto the native-resolution capture used for zooming.
pub fn map_zoom_box(
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    snapshot: Option<(u32, u32)>,
    width: u32,
    height: u32,
) -> (u32, u32, u32, u32) {
    match snapshot {
        Some((sw, sh)) if sw > 0 && sh > 0 && (sw != width || sh != height) => {
            let fx = f64::from(width) / f64::from(sw);
            let fy = f64::from(height) / f64::from(sh);
            clamp_zoom(x1 * fx, y1 * fy, x2 * fx, y2 * fy, width, height)
        }
        _ => clamp_zoom(x1, y1, x2, y2, width, height),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VerifyPredicate {
    pub status: &'static str,
    pub observed: String,
    pub unknown_reason: Option<String>,
}

fn element_role(element: &Value) -> &str {
    element.get("role").and_then(Value::as_str).unwrap_or("")
}

/// `Document`/`WebArea` subtrees and embedded surfaces show web content that a
/// page can rewrite; predicates over them stay `unknown`.
fn untrusted_elements(state: &Value) -> std::collections::HashSet<i64> {
    let elements = state.get("elements").and_then(Value::as_array);
    let mut untrusted: std::collections::HashSet<i64> = Default::default();
    let Some(elements) = elements else {
        return untrusted;
    };
    let index_of = |element: &Value| element.get("element_index").and_then(Value::as_i64);
    let mut parents: std::collections::HashMap<i64, i64> = Default::default();
    for element in elements {
        if let (Some(index), Some(parent)) = (
            index_of(element),
            element.get("parent_index").and_then(Value::as_i64),
        ) {
            parents.insert(index, parent);
        }
    }
    let by_index: std::collections::HashMap<i64, &Value> = elements
        .iter()
        .filter_map(|element| index_of(element).map(|index| (index, element)))
        .collect();
    for element in elements {
        let Some(index) = index_of(element) else {
            continue;
        };
        let mut cursor = Some(index);
        let mut hops = 0;
        while let Some(current) = cursor {
            let Some(node) = by_index.get(&current) else {
                break;
            };
            if matches!(element_role(node), "Document" | "WebArea" | "embedded") {
                untrusted.insert(index);
                break;
            }
            hops += 1;
            if hops > 64 {
                break;
            }
            cursor = parents.get(&current).copied();
        }
    }
    untrusted
}

fn selector_matches(selector: &Value, element: &Value) -> bool {
    let role = selector.get("role").and_then(Value::as_str);
    if let Some(role) = role {
        if !element_role(element).eq_ignore_ascii_case(role) {
            return false;
        }
    }
    if let Some(needle) = selector.get("label_contains").and_then(Value::as_str) {
        let label = element.get("label").and_then(Value::as_str).unwrap_or("");
        if !label.to_lowercase().contains(&needle.to_lowercase()) {
            return false;
        }
    }
    true
}

fn observed_match(element: Option<&Value>, matches: usize) -> String {
    let mut observed = json!({"matches": matches});
    if let Some(element) = element {
        for key in ["role", "label", "value", "enabled", "selected"] {
            if let Some(value) = element.get(key).filter(|value| !value.is_null()) {
                observed[key] = value.clone();
            }
        }
    }
    observed.to_string()
}

fn evaluate_predicate(predicate: &Value, state: &Value) -> VerifyPredicate {
    if let Some(window) = predicate.get("window") {
        let exists = state
            .get("window_id")
            .and_then(Value::as_i64)
            .is_some_and(|id| id != 0)
            && state.get("pid").and_then(Value::as_i64).is_some();
        let bounds = state.get("window_bounds");
        let observed = json!({"exists": exists, "bounds": bounds}).to_string();
        let has_window = state.get("window_bound").is_some() || bounds.is_some();
        if !has_window {
            // get_window_state from an unreadable window has no bounds: the
            // state cannot tell us whether it exists.
            return VerifyPredicate {
                status: "unknown",
                observed,
                unknown_reason: Some("window_unreadable".into()),
            };
        }
        if let Some(want) = window.get("exists").and_then(Value::as_bool) {
            if want != exists {
                return VerifyPredicate {
                    status: "unsatisfied",
                    observed,
                    unknown_reason: None,
                };
            }
        }
        if let Some(expected) = window.get("bounds").and_then(Value::as_object) {
            if !exists {
                return VerifyPredicate {
                    status: "unsatisfied",
                    observed,
                    unknown_reason: None,
                };
            }
            let tolerance = expected
                .get("tolerance_px")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                .max(0.0);
            let actual = bounds.unwrap_or(&Value::Null);
            for (key, alias) in [("x", "x"), ("y", "y"), ("width", "w"), ("height", "h")] {
                let Some(want) = expected.get(key).and_then(Value::as_f64) else {
                    continue;
                };
                let got = actual
                    .get(key)
                    .or_else(|| actual.get(alias))
                    .and_then(Value::as_f64);
                if !got.is_some_and(|got| (got - want).abs() <= tolerance) {
                    return VerifyPredicate {
                        status: "unsatisfied",
                        observed,
                        unknown_reason: None,
                    };
                }
            }
        }
        return VerifyPredicate {
            status: "satisfied",
            observed,
            unknown_reason: None,
        };
    }
    let Some(spec) = predicate.get("element") else {
        return VerifyPredicate {
            status: "unknown",
            observed: "{}".into(),
            unknown_reason: Some("unsupported_predicate".into()),
        };
    };
    let selector = spec.get("selector").cloned().unwrap_or(Value::Null);
    let elements = state
        .get("elements")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let untrusted = untrusted_elements(state);
    let (trusted, untrusted_matches): (Vec<&Value>, Vec<&Value>) = elements
        .iter()
        .filter(|element| selector_matches(&selector, element))
        .partition(|element| {
            !element
                .get("element_index")
                .and_then(Value::as_i64)
                .is_some_and(|index| untrusted.contains(&index))
        });
    let matching = trusted;
    let wants_exists = spec.get("exists").and_then(Value::as_bool);
    if let Some(want) = wants_exists {
        if !want {
            if matching.is_empty() && untrusted_matches.is_empty() {
                return VerifyPredicate {
                    status: "satisfied",
                    observed: observed_match(None, 0),
                    unknown_reason: None,
                };
            }
            return VerifyPredicate {
                status: if matching.is_empty() {
                    "unknown"
                } else {
                    "unsatisfied"
                },
                observed: observed_match(
                    matching
                        .first()
                        .or_else(|| untrusted_matches.first())
                        .copied(),
                    matching.len() + untrusted_matches.len(),
                ),
                unknown_reason: matching.is_empty().then(|| "untrusted_source".into()),
            };
        }
        if matching.is_empty() {
            return VerifyPredicate {
                status: if untrusted_matches.is_empty() {
                    "unsatisfied"
                } else {
                    "unknown"
                },
                observed: observed_match(
                    untrusted_matches.first().copied(),
                    untrusted_matches.len(),
                ),
                unknown_reason: (!untrusted_matches.is_empty()).then(|| "untrusted_source".into()),
            };
        }
    }
    if matching.is_empty() {
        if !untrusted_matches.is_empty() {
            return VerifyPredicate {
                status: "unknown",
                observed: observed_match(
                    untrusted_matches.first().copied(),
                    untrusted_matches.len(),
                ),
                unknown_reason: Some("untrusted_source".into()),
            };
        }
        return VerifyPredicate {
            status: "unsatisfied",
            observed: observed_match(None, 0),
            unknown_reason: None,
        };
    }
    let value_equals = spec.get("value_equals").and_then(Value::as_str);
    let enabled = spec.get("enabled").and_then(Value::as_bool);
    let selected = spec.get("selected").and_then(Value::as_bool);
    let matches_element = |element: &Value| {
        value_equals.is_none_or(|want| element.get("value").and_then(Value::as_str) == Some(want))
            && enabled
                .is_none_or(|want| element.get("enabled").and_then(Value::as_bool) == Some(want))
            && selected
                .is_none_or(|want| element.get("selected").and_then(Value::as_bool) == Some(want))
    };
    let satisfied = matching.iter().any(|element| matches_element(element));
    let observed = matching
        .iter()
        .find(|element| matches_element(element))
        .or_else(|| matching.first())
        .copied();
    if !satisfied && !untrusted_matches.is_empty() {
        return VerifyPredicate {
            status: "unknown",
            observed: observed_match(observed, matching.len()),
            unknown_reason: Some("untrusted_source".into()),
        };
    }
    VerifyPredicate {
        status: if satisfied {
            "satisfied"
        } else {
            "unsatisfied"
        },
        observed: observed_match(observed, matching.len()),
        unknown_reason: None,
    }
}

pub fn evaluate_verify(expect: &[Value], state: &Value) -> Vec<VerifyPredicate> {
    expect
        .iter()
        .map(|predicate| evaluate_predicate(predicate, state))
        .collect()
}

/// Whether retrying cannot change an `unsatisfied` result. A missing or
/// mismatched element may still appear or change within the timeout, so it
/// keeps waiting; a readable window whose bounds miss tolerance is settled.
pub fn verify_is_settled(expect: &[Value], state: &Value, results: &[VerifyPredicate]) -> bool {
    if state.get("window_bounds").is_none() {
        return false;
    }
    !expect.iter().zip(results).any(|(predicate, result)| {
        result.status == "unsatisfied" && predicate.get("element").is_some()
    })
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
    if let Some(revision) = structured.get("ui_tree_revision").and_then(Value::as_i64) {
        out.push_str(&format!("revision={revision}\n"));
    }
    if let Some(capture) = structured.get("capture_id").and_then(Value::as_str) {
        out.push_str(&format!("capture_id={capture}\n"));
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
            if let Some(structured) = structured.filter(|s| s.get("width").is_some()) {
                return format!(
                    "Display: {}x{} pixels @ {}x (metadata only; no screenshot taken)",
                    structured["width"], structured["height"], structured["scale_factor"]
                );
            }
            let mut out = match media {
                Some(media) => format!("Desktop screenshot: {}", media.path),
                None => "Desktop screenshot captured (no image returned).".into(),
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
            out.push_str("\nRead-only: snapshot tokens stay valid. Coordinates are window screenshot pixels, like computer_snapshot.");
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
        || lower.contains("background delivery is not available")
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
    } else if lower.contains("screenshot_context_missing") {
        Some("Call computer_snapshot for this window first (same chat) and take pixel coordinates from that snapshot's screenshot.")
    } else if lower.contains("unsupported_step")
        || lower.contains("unknown arguments")
        || (tool == "computer_steps" && lower.contains("invalid_batch"))
    {
        Some("computer_steps steps must be {tool, args} with the surviving driver tools (click, type_text, set_value, press_key, scroll, drag, hover) and raw driver argument names (pid, window_id, element_token, delivery_mode). Resolve targets with computer_snapshot first; waiting is done with a fresh snapshot.")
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

        // 0.82+ retired `hotkey`: chords are press_key + modifiers.
        let key = call(
            "computer_press_key",
            json!({"pid": 10, "key": "c", "modifiers": ["ctrl", "Shift"]}),
        );
        assert_eq!(key.tool, "press_key");
        assert_eq!(key.arguments["key"], "c");
        assert_eq!(key.arguments["modifiers"], json!(["ctrl", "shift"]));
        assert!(key.arguments.get("keys").is_none());

        let single = call("computer_press_key", json!({"pid": 10, "key": "return"}));
        assert_eq!(single.tool, "press_key");
        assert_eq!(single.arguments["key"], "return");
        assert!(single.arguments.get("modifiers").is_none());

        // 0.86+ retired `move_cursor`; hover keeps the agent cursor window-safe.
        let cursor = call(
            "computer_move_cursor",
            json!({"x": 3, "y": 4, "scope": "window"}),
        );
        assert_eq!(cursor.tool, "hover");
        assert_eq!(cursor.arguments["x"].as_f64(), Some(3.0));
        assert_eq!(cursor.arguments["y"].as_f64(), Some(4.0));
        assert_eq!(cursor.arguments["scope"], "window");
        assert_eq!(cursor.arguments["delivery_mode"], "background");

        let shot = call("computer_screenshot", json!({"pid": 10, "windowId": 20}));
        assert_eq!(shot.tool, "get_window_state");
        assert_eq!(shot.arguments["include_accessibility_tree"], false);
        assert_eq!(shot.arguments["display_only"], true);

        // Retired driver tools are framed locally or normalized, never sent raw.
        assert!(build_call(
            "computer_verify",
            &json!({"pid": 1, "windowId": 2, "expect": [{"window": {"exists": true}}]}),
            "nc-7",
            true
        )
        .unwrap()
        .is_none());
        assert!(build_call(
            "computer_zoom",
            &json!({"pid": 1, "windowId": 2, "x1": 0, "y1": 0, "x2": 9, "y2": 9}),
            "nc-7",
            true
        )
        .unwrap()
        .is_none());
        let steps = call(
            "computer_steps",
            json!({
                "pid": 10,
                "windowId": 20,
                "steps": [
                    {"tool": "double_click", "args": {"element_token": "s00000001:4"}},
                    {"tool": "right_click", "args": {"element_token": "s00000001:4"}},
                    {"tool": "hotkey", "args": {"key": "c", "modifiers": ["ctrl"]}},
                    {"tool": "move_cursor", "args": {"x": 1, "y": 2}}
                ]
            }),
        );
        assert_eq!(steps.tool, "run_steps");
        let list = steps.arguments["steps"].as_array().unwrap();
        assert_eq!(list[0]["tool"], "click");
        assert_eq!(list[0]["args"]["count"], 2);
        assert_eq!(list[0]["args"]["delivery_mode"], "background");
        assert_eq!(list[1]["tool"], "click");
        assert_eq!(list[1]["args"]["button"], "right");
        assert_eq!(list[2]["tool"], "press_key");
        assert_eq!(list[3]["tool"], "hover");
        assert!(steps.arguments.get("delivery_mode").is_none());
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

    #[test]
    fn local_verify_evaluates_window_and_element_predicates() {
        let state = json!({
            "pid": 10,
            "window_id": 20,
            "window_bounds": {"x": 0, "y": 0, "w": 800, "h": 600},
            "elements": [
                {"element_index": 0, "role": "Window", "label": "Demo", "enabled": true},
                {"element_index": 1, "parent_index": 0, "role": "Button", "label": "Save", "enabled": true},
                {"element_index": 2, "parent_index": 0, "role": "Edit", "label": "Name", "value": "Ada", "enabled": false},
                {"element_index": 3, "parent_index": 0, "role": "Document", "label": "Page"},
                {"element_index": 4, "parent_index": 3, "role": "Button", "label": "Web save"},
                {"element_index": 5, "parent_index": 0, "role": "TabItem", "label": "One", "selected": true}
            ]
        });
        let expect = vec![
            json!({"window": {"exists": true, "bounds": {"x": 0, "y": 0, "width": 800, "height": 600}}}),
            json!({"element": {"selector": {"role": "Button", "label_contains": "save"}, "exists": true}}),
            json!({"element": {"selector": {"role": "Edit"}, "value_equals": "Ada", "enabled": false}}),
            json!({"element": {"selector": {"role": "TabItem"}, "selected": true}}),
        ];
        let results = evaluate_verify(&expect, &state);
        assert_eq!(
            results.iter().map(|p| p.status).collect::<Vec<_>>(),
            ["satisfied"; 4]
        );
        assert!(verify_is_settled(&expect, &state, &results));

        // Bounds outside tolerance and missing element fail visibly.
        let failed = evaluate_verify(
            &[
                json!({"window": {"exists": true, "bounds": {"x": 10, "y": 0, "width": 800, "height": 600, "tolerance_px": 2}}}),
                json!({"element": {"selector": {"role": "Button", "label_contains": "Delete"}, "exists": true}}),
            ],
            &state,
        );
        assert_eq!(failed[0].status, "unsatisfied");
        assert_eq!(failed[1].status, "unsatisfied");

        // Content inside Document is a web surface the page can rewrite.
        let untrusted = evaluate_verify(
            &[
                json!({"element": {"selector": {"role": "Button", "label_contains": "Web save"}, "exists": true}}),
            ],
            &state,
        );
        assert_eq!(untrusted[0].status, "unknown");
        assert_eq!(
            untrusted[0].unknown_reason.as_deref(),
            Some("untrusted_source")
        );
    }

    #[test]
    fn local_zoom_validates_and_clamps_the_region() {
        let args = json!({"x1": 10.0, "y1": 20.0, "x2": 110.0, "y2": 220.0});
        assert_eq!(zoom_box(&args).unwrap(), (10.0, 20.0, 110.0, 220.0));
        assert_eq!(
            clamp_zoom(10.0, 20.0, 110.0, 220.0, 200, 150),
            (10, 20, 110, 150)
        );
        assert_eq!(clamp_zoom(-5.0, -3.0, 50.0, 40.0, 100, 100), (0, 0, 50, 40));
        // Snapshot PNG (100×50) scaled from a 200×100 native window.
        assert_eq!(
            map_zoom_box(10.0, 5.0, 50.0, 25.0, Some((100, 50)), 200, 100),
            (20, 10, 100, 50)
        );
        // No snapshot yet, or equal sizes: native pixels as given.
        assert_eq!(
            map_zoom_box(10.0, 5.0, 50.0, 25.0, None, 200, 100),
            (10, 5, 50, 25)
        );
        assert_eq!(
            map_zoom_box(10.0, 5.0, 50.0, 25.0, Some((200, 100)), 200, 100),
            (10, 5, 50, 25)
        );
        assert!(zoom_box(&json!({"x1": 5, "y1": 5, "x2": 5, "y2": 9})).is_err());
        assert!(zoom_box(&json!({"x1": 0, "y1": 0, "x2": 9})).is_err());
        assert!(zoom_box(&json!({"x1": 0, "y1": 0, "x2": 9, "y2": f64::INFINITY})).is_err());
    }

    #[test]
    fn compact_errors_name_the_new_driver_codes_and_settings() {
        let stale = ToolResult {
            is_error: true,
            structured: Some(json!({"refusal": {"code": "stale_element_token"}})),
            text: "element_token is stale".into(),
            ..Default::default()
        };
        let text = compact_error("computer_click", &stale, CompactContext::default());
        assert!(text.contains("computer_snapshot"));
        let missing = ToolResult {
            is_error: true,
            structured: Some(json!({"code": "screenshot_context_missing"})),
            text: "No screenshot of window in this session".into(),
            ..Default::default()
        };
        let text = compact_error("computer_click", &missing, CompactContext::default());
        assert!(text.contains("computer_snapshot"));
        let snapshot = ToolResult {
            structured: Some(json!({
                "snapshot_id": "s00000001", "pid": 1, "window_id": 2,
                "window_title": "Demo", "app_name": "Demo.exe",
                "element_count": 1, "returned_element_count": 1,
                "total_element_count": 1, "elements_complete": true,
                "truncated": false, "screenshot_width": 640, "screenshot_height": 480,
                "ui_tree_revision": 42, "capture_id": "capture_1",
                "tree_markdown": "- Window \"Demo\""
            })),
            ..Default::default()
        };
        let text = compact_success(
            "computer_snapshot",
            &json!({"pid": 1, "windowId": 2}),
            &snapshot,
            None,
            CompactContext::default(),
        );
        assert!(text.contains("revision=42") && text.contains("capture_id=capture_1"));
        let meta = ToolResult {
            structured: Some(json!({"width": 1920, "height": 1080, "scale_factor": 1})),
            ..Default::default()
        };
        let text = compact_success(
            "computer_desktop",
            &json!({"metadataOnly": "display"}),
            &meta,
            None,
            CompactContext::default(),
        );
        assert!(text.contains("1920x1080") && text.contains("metadata only"));
    }
}
