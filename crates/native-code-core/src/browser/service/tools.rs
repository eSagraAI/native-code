//! Blocking browser operations shared by the native UI and the model tools.
use super::*;
use crate::browser::snapshot::{self, RawSnapshot};
use crate::browser::util::{
    eval_guard, normalize_tool_url, one_line, parse_key_modifiers, redact_sensitive,
    truncate_chars, valid_ref,
};

impl Live {
    fn note_error(&self, error: Option<String>) {
        self.set_error(error);
    }

    fn require_no_dialog(&self, tab_id: &str) -> Result<(), String> {
        if let Some(dialog) = self.pending_dialog(tab_id) {
            return Err(format!(
                "A JavaScript {} dialog is blocking the page (\"{}\"). Use browser_dialog with accept or dismiss first.",
                dialog.kind,
                truncate_chars(&dialog.message, 120)
            ));
        }
        Ok(())
    }

    pub(super) fn eval_raw(
        &self,
        tab_id: &str,
        expression: &str,
        return_by_value: bool,
        await_promise: bool,
    ) -> Result<Value, String> {
        let mut params = json!({
            "expression": expression,
            "returnByValue": return_by_value,
            "awaitPromise": await_promise,
            "userGesture": true
        });
        if expression.len() < 64 * 1024 {
            params["timeout"] = json!(15000);
        }
        let session = self.session_for(tab_id)?;
        let mut result = self.cdp.call_timeout(
            "Runtime.evaluate",
            params,
            Some(&session),
            Duration::from_secs(20),
        )?;
        if let Some(details) = result.get("exceptionDetails").filter(|v| !v.is_null()) {
            let message = details["exception"]["description"]
                .as_str()
                .or_else(|| details["exception"]["value"].as_str())
                .or_else(|| details["text"].as_str())
                .unwrap_or("JavaScript evaluation failed");
            return Err(format!(
                "JavaScript error: {}",
                truncate_chars(message, 600)
            ));
        }
        Ok(result
            .get_mut("result")
            .map(Value::take)
            .unwrap_or_else(|| json!({"type": "undefined"})))
    }

    pub(super) fn eval(
        &self,
        tab_id: &str,
        expression: &str,
        return_by_value: bool,
        await_promise: bool,
    ) -> Result<Value, String> {
        let remote = self.eval_raw(tab_id, expression, return_by_value, await_promise)?;
        if return_by_value {
            Ok(remote.get("value").cloned().unwrap_or(Value::Null))
        } else {
            Ok(remote)
        }
    }

    pub(super) fn eval_json(&self, tab_id: &str, expression: &str) -> Result<Value, String> {
        self.eval(tab_id, expression, true, false)
    }

    /// Dispatches a mouse input. A click that opens a JS dialog blocks the
    /// renderer before DevTools can acknowledge the input, so a short timeout
    /// followed by a dialog probe is the reliable completion signal.
    fn dispatch_mouse_input(&self, tab_id: &str, params: Value) -> Result<(), String> {
        let session = self.session_for(tab_id)?;
        match self.cdp.call_timeout(
            "Input.dispatchMouseEvent",
            params,
            Some(&session),
            Duration::from_secs(2),
        ) {
            Ok(_) => Ok(()),
            Err(error) if error.contains("timed out") => {
                let deadline = Instant::now() + Duration::from_millis(900);
                while Instant::now() < deadline {
                    if self.pending_dialog(tab_id).is_some() {
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(30));
                }
                Err(error)
            }
            Err(error) => Err(error),
        }
    }

    /// Lets the page drain queued input events and paint one frame before the
    /// next observation, so a click's DOM effect is visible to the snapshot.
    fn settle_page(&self, tab_id: &str) {
        let _ = self.eval_raw(
            tab_id,
            "new Promise(r => requestAnimationFrame(() => setTimeout(() => r(true), 0)))",
            true,
            true,
        );
    }

    fn ensure_no_dialog(&self, tab_id: &str) -> Result<(), String> {
        self.require_no_dialog(tab_id)
    }

    pub(super) fn navigate_nowait(&self, tab_id: &str, url: &str) -> Result<(), String> {
        let result = self.cdp_call(tab_id, "Page.navigate", json!({"url": url}));
        match result {
            Ok(value) => {
                if let Some(error) = value["errorText"].as_str().filter(|e| !e.is_empty()) {
                    self.with_state(|state| {
                        if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == tab_id)
                        {
                            tab.loading = false;
                            tab.url = url.to_owned();
                        }
                    });
                    let message = format!("Could not load {url}: {error}");
                    self.note_error(Some(message.clone()));
                    return Err(message);
                }
                self.with_state(|state| {
                    if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == tab_id) {
                        tab.loading = url != "about:blank";
                        tab.idle_since = None;
                        tab.inflight = 0;
                        if tab.url.is_empty() || tab.url == "about:blank" {
                            tab.url = url.to_owned();
                        }
                    }
                    state.error = None;
                });
                self.notify();
                Ok(())
            }
            Err(error) => {
                self.note_error(Some(error.clone()));
                Err(error)
            }
        }
    }

    pub(super) fn wait_ready(
        &self,
        tab_id: &str,
        wait_until: &str,
        timeout: Duration,
    ) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        let mut fresh_complete_since: Option<Instant> = None;
        loop {
            if self.pending_dialog(tab_id).is_some() {
                return Ok(());
            }
            let probe =
                self.eval_json(tab_id, "({ready: document.readyState, url: location.href})");
            match probe {
                Ok(value) => {
                    let ready = value["ready"].as_str().unwrap_or("");
                    let ready = match wait_until {
                        "domcontentloaded" => matches!(ready, "interactive" | "complete"),
                        _ => ready == "complete",
                    };
                    if ready {
                        if wait_until != "networkidle" {
                            return Ok(());
                        }
                        let (inflight, idle_since) = self.with_state(|state| {
                            state
                                .tabs
                                .iter()
                                .find(|tab| tab.target_id == tab_id)
                                .map(|tab| (tab.inflight, tab.idle_since))
                                .unwrap_or((0, None))
                        });
                        let since = *fresh_complete_since.get_or_insert_with(Instant::now);
                        let quiet = idle_since
                            .is_some_and(|at| at.elapsed() >= Duration::from_millis(180))
                            || since.elapsed() >= Duration::from_millis(350);
                        if inflight == 0 && quiet {
                            return Ok(());
                        }
                    } else {
                        fresh_complete_since = None;
                    }
                }
                // The execution context disappears while a new document commits.
                Err(_) => fresh_complete_since = None,
            }
            if Instant::now() >= deadline {
                let (url, title) = self.tab_url_title(tab_id);
                return Err(format!(
                    "Timed out after {:.1}s waiting for {wait_until} on {url} ({title}). The page may still be loading; try browser_wait or browser_snapshot.",
                    timeout.as_secs_f32()
                ));
            }
            thread::sleep(Duration::from_millis(55));
        }
    }

    /// Waits up to `grace` for an interaction (click/key/form submit) to
    /// start a navigation or enter the loading state. Returns true when it
    /// should be followed by [`Self::wait_for_navigation`].
    fn wait_for_navigation_start(&self, tab_id: &str, before_seq: u64, grace: Duration) -> bool {
        let deadline = Instant::now() + grace;
        loop {
            if self.pending_dialog(tab_id).is_some() {
                return false;
            }
            let state = self.with_state(|state| {
                state
                    .tabs
                    .iter()
                    .find(|tab| tab.target_id == tab_id)
                    .map(|tab| (tab.nav_seq != before_seq, tab.loading))
            });
            if state.is_some_and(|(navigated, loading)| navigated || loading) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(30));
        }
    }

    pub(super) fn wait_for_navigation(
        &self,
        tab_id: &str,
        before_seq: u64,
        wait_until: &str,
        timeout: Duration,
    ) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.pending_dialog(tab_id).is_some() {
                return Ok(());
            }
            let seq = self.with_state(|state| {
                state
                    .tabs
                    .iter()
                    .find(|tab| tab.target_id == tab_id)
                    .map(|tab| tab.nav_seq)
            });
            let Some(seq) = seq else {
                return Err("That browser tab no longer exists.".into());
            };
            if seq != before_seq {
                let remaining = deadline.saturating_duration_since(Instant::now());
                return self.wait_ready(
                    tab_id,
                    wait_until,
                    remaining.max(Duration::from_millis(500)),
                );
            }
            if Instant::now() >= deadline {
                let (url, title) = self.tab_url_title(tab_id);
                return Err(format!(
                    "Timed out after {:.1}s waiting for navigation (current page: {title} — {url}).",
                    timeout.as_secs_f32()
                ));
            }
            thread::sleep(Duration::from_millis(45));
        }
    }

    pub(super) fn navigate(
        &self,
        tab_id: &str,
        url: &str,
        wait_until: &str,
        timeout: Duration,
    ) -> Result<(), String> {
        let before = self.nav_seq(tab_id)?;
        self.navigate_nowait(tab_id, url)?;
        if url == "about:blank" {
            thread::sleep(Duration::from_millis(80));
            return Ok(());
        }
        self.wait_for_navigation(tab_id, before, wait_until, timeout)
    }

    fn nav_seq(&self, tab_id: &str) -> Result<u64, String> {
        self.with_state(|state| {
            state
                .tabs
                .iter()
                .find(|tab| tab.target_id == tab_id)
                .map(|tab| tab.nav_seq)
        })
        .ok_or_else(|| "That browser tab no longer exists.".to_owned())
    }

    pub(super) fn create_tab(self: &Arc<Self>, url: Option<&str>) -> Result<String, String> {
        let created = self.cdp.call_timeout(
            "Target.createTarget",
            json!({"url": "about:blank"}),
            None,
            Duration::from_secs(6),
        )?;
        let target = created["targetId"]
            .as_str()
            .ok_or("Browser did not create a tab")?
            .to_owned();
        self.attach_target(&target, true)?;
        self.set_active(&target, self.is_visible())?;
        if let Some(url) = url.filter(|url| *url != "about:blank") {
            self.navigate(&target, url, "load", Duration::from_secs(15))?;
        }
        Ok(target)
    }

    pub(super) fn close_tab(self: &Arc<Self>, tab_id: &str) -> Result<(), String> {
        if self.with_state(|state| !state.tabs.iter().any(|tab| tab.target_id == tab_id)) {
            return Err("That browser tab no longer exists.".into());
        }
        let _ = self.cdp.call_timeout(
            "Target.closeTarget",
            json!({"targetId": tab_id}),
            None,
            Duration::from_secs(5),
        );
        let was_active = self.with_state(|state| state.active.as_deref() == Some(tab_id));
        self.remove_tab_state(tab_id);
        let remaining = self.with_state(|state| (state.tabs.len(), state.active.clone()));
        if remaining.0 == 0 {
            let _ = self.create_tab(None)?;
        } else if was_active {
            if let Some(next) = remaining.1 {
                self.set_active(&next, self.is_visible())?;
            }
        }
        Ok(())
    }

    fn history_entry(&self, tab_id: &str, forward: bool) -> Result<Option<i64>, String> {
        let history = self.cdp_call(tab_id, "Page.getNavigationHistory", json!({}))?;
        let current = history["currentIndex"].as_i64().unwrap_or(0);
        let entries = history["entries"].as_array().cloned().unwrap_or_default();
        let target = if forward { current + 1 } else { current - 1 };
        if target < 0 || target as usize >= entries.len() {
            return Ok(None);
        }
        Ok(entries[target as usize]["id"].as_i64())
    }

    pub(super) fn go_back(&self, tab_id: &str, wait: bool) -> Result<(), String> {
        let Some(entry) = self.history_entry(tab_id, false)? else {
            return Err("There is no previous page in this tab's history.".into());
        };
        let before = self.nav_seq(tab_id)?;
        self.cdp_call(
            tab_id,
            "Page.navigateToHistoryEntry",
            json!({"entryId": entry}),
        )?;
        self.mark_loading(tab_id);
        if wait {
            self.wait_for_navigation(tab_id, before, "load", Duration::from_secs(12))?;
        }
        Ok(())
    }

    pub(super) fn go_forward(&self, tab_id: &str, wait: bool) -> Result<(), String> {
        let Some(entry) = self.history_entry(tab_id, true)? else {
            return Err("There is no next page in this tab's history.".into());
        };
        let before = self.nav_seq(tab_id)?;
        self.cdp_call(
            tab_id,
            "Page.navigateToHistoryEntry",
            json!({"entryId": entry}),
        )?;
        self.mark_loading(tab_id);
        if wait {
            self.wait_for_navigation(tab_id, before, "load", Duration::from_secs(12))?;
        }
        Ok(())
    }

    fn mark_loading(&self, tab_id: &str) {
        self.with_state(|state| {
            if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == tab_id) {
                tab.loading = true;
                tab.inflight = 0;
                tab.idle_since = None;
            }
        });
        self.notify();
    }

    pub(super) fn reload_nowait(&self, tab_id: &str) -> Result<(), String> {
        self.mark_loading(tab_id);
        self.cdp_call(tab_id, "Page.reload", json!({"ignoreCache": false}))?;
        Ok(())
    }

    pub(super) fn reload(&self, tab_id: &str, wait: bool) -> Result<(), String> {
        let before = self.nav_seq(tab_id)?;
        self.reload_nowait(tab_id)?;
        if wait {
            self.wait_for_navigation(tab_id, before, "load", Duration::from_secs(12))?;
        }
        Ok(())
    }

    pub(super) fn snapshot_text(
        &self,
        tab_id: &str,
        full: bool,
        max: usize,
    ) -> Result<String, String> {
        let (url, title) = self.tab_url_title(tab_id);
        if let Some(dialog) = self.pending_dialog(tab_id) {
            let raw = RawSnapshot {
                url,
                title,
                ..RawSnapshot::default()
            };
            let dialog_text = format!(
                "{} \"{}\"",
                dialog.kind,
                truncate_chars(&dialog.message, 160)
            );
            return Ok(snapshot_format_with_hint(&raw, Some(&dialog_text)));
        }
        let expression = snapshot::snapshot_expression(full, max);
        let value = self.eval_json(tab_id, &expression).map_err(|error| {
            format!("Could not snapshot the page ({error}). It may be navigating; retry or call browser_wait.")
        })?;
        let raw = snapshot::parse_snapshot(&value)?;
        Ok(snapshot::format_snapshot(&raw, None))
    }

    pub(super) fn resolve_ref(
        &self,
        tab_id: &str,
        reference: &str,
        scroll: bool,
    ) -> Result<Value, String> {
        self.ensure_no_dialog(tab_id)?;
        let expression = snapshot::resolve_expression(reference, scroll)?;
        let value = self.eval_json(tab_id, &expression)?;
        map_element_error(reference, value)
    }

    fn css_point(&self, tab_id: &str, x: f64, y: f64) -> Result<(f64, f64), String> {
        let zoom = self.with_state(|state| {
            state
                .tabs
                .iter()
                .find(|tab| tab.target_id == tab_id)
                .map(|tab| tab.zoom)
                .unwrap_or(1.0)
        });
        Ok((x / zoom, y / zoom))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn surface_mouse(
        &self,
        tab_id: &str,
        kind: &str,
        surface_x: f64,
        surface_y: f64,
        button: &str,
        click_count: u32,
        modifiers: u8,
    ) -> Result<(), String> {
        if self.pending_dialog(tab_id).is_some() {
            return Ok(());
        }
        let (x, y) = self.css_point(tab_id, surface_x, surface_y)?;
        let button = normalize_button(button);
        let buttons = if kind == "mousePressed" {
            button_bits(button)
        } else {
            0
        };
        let params = json!({
            "type": kind,
            "x": x,
            "y": y,
            "button": button,
            "buttons": buttons,
            "clickCount": click_count.max(1),
            "modifiers": modifiers,
            "pointerType": "mouse"
        });
        self.dispatch_mouse_input(tab_id, params)
    }

    pub(super) fn surface_mouse_move(
        &self,
        tab_id: &str,
        surface_x: f64,
        surface_y: f64,
        buttons: u8,
    ) -> Result<(), String> {
        if self.pending_dialog(tab_id).is_some() {
            return Ok(());
        }
        let (x, y) = self.css_point(tab_id, surface_x, surface_y)?;
        let button = if buttons & 1 != 0 {
            "left"
        } else if buttons & 2 != 0 {
            "right"
        } else if buttons & 4 != 0 {
            "middle"
        } else {
            "none"
        };
        self.cdp_call(
            tab_id,
            "Input.dispatchMouseEvent",
            json!({
                "type": "mouseMoved",
                "x": x,
                "y": y,
                "button": button,
                "buttons": buttons,
                "pointerType": "mouse"
            }),
        )?;
        Ok(())
    }

    pub(super) fn surface_wheel(
        &self,
        tab_id: &str,
        surface_x: f64,
        surface_y: f64,
        delta_x: f64,
        delta_y: f64,
    ) -> Result<(), String> {
        if self.pending_dialog(tab_id).is_some() {
            return Ok(());
        }
        let (x, y) = self.css_point(tab_id, surface_x, surface_y)?;
        let (dx, dy) = self.css_point(tab_id, delta_x, delta_y)?;
        self.cdp_call(
            tab_id,
            "Input.dispatchMouseEvent",
            json!({
                "type": "mouseWheel",
                "x": x,
                "y": y,
                "deltaX": dx,
                "deltaY": dy,
                "pointerType": "mouse"
            }),
        )?;
        Ok(())
    }

    pub(super) fn insert_text_in_tab(&self, tab_id: &str, text: &str) -> Result<(), String> {
        self.ensure_no_dialog(tab_id)?;
        if text.is_empty() {
            return Ok(());
        }
        self.cdp_call(tab_id, "Input.insertText", json!({"text": text}))?;
        Ok(())
    }

    pub(super) fn press_key_in_tab(
        &self,
        tab_id: &str,
        key: &str,
        modifiers: &[String],
    ) -> Result<(), String> {
        self.ensure_no_dialog(tab_id)?;
        dispatch_key_with(&self.cdp, &self.session_for(tab_id)?, key, modifiers)
    }

    pub(super) fn click_surface(
        &self,
        tab_id: &str,
        surface_x: f64,
        surface_y: f64,
        button: &str,
        click_count: u32,
    ) -> Result<ClickOutcome, String> {
        self.ensure_no_dialog(tab_id)?;
        let (x, y) = self.css_point(tab_id, surface_x, surface_y)?;
        let button = normalize_button(button);
        if button == "left" && click_count <= 1 {
            let expression = format!(
                "(() => {{ const el = document.elementFromPoint({x}, {y}); return !!(el && el.closest && el.closest('input[type=file]')); }})()"
            );
            if self.eval_json(tab_id, &expression)?.as_bool() == Some(true) {
                return Ok(ClickOutcome::FileInput);
            }
        }
        let bits = button_bits(button);
        for (kind, buttons) in [
            ("mouseMoved", 0),
            ("mousePressed", bits),
            ("mouseReleased", 0),
        ] {
            self.dispatch_mouse_input(
                tab_id,
                json!({
                    "type": kind,
                    "x": x,
                    "y": y,
                    "button": if kind == "mouseMoved" { "none" } else { button },
                    "buttons": buttons,
                    "clickCount": click_count.max(1),
                    "pointerType": "mouse"
                }),
            )?;
        }
        Ok(ClickOutcome::Dispatched)
    }

    pub(super) fn file_input_at_surface(
        &self,
        tab_id: &str,
        surface_x: f64,
        surface_y: f64,
    ) -> Result<bool, String> {
        if self.pending_dialog(tab_id).is_some() {
            return Ok(false);
        }
        let (x, y) = self.css_point(tab_id, surface_x, surface_y)?;
        let expression = format!(
            "(() => {{ const el = document.elementFromPoint({x}, {y}); return !!(el && el.closest && el.closest('input[type=file]')); }})()"
        );
        Ok(self.eval_json(tab_id, &expression)?.as_bool() == Some(true))
    }

    pub(super) fn upload_files_at_surface(
        &self,
        tab_id: &str,
        surface_x: f64,
        surface_y: f64,
        paths: &[PathBuf],
    ) -> Result<String, String> {
        self.ensure_no_dialog(tab_id)?;
        let (x, y) = self.css_point(tab_id, surface_x, surface_y)?;
        let expression = snapshot::file_input_at_point_expression(x, y);
        let remote = self.eval(tab_id, &expression, false, false)?;
        let object_id = remote["objectId"]
            .as_str()
            .ok_or("No file input is under the pointer.")?
            .to_owned();
        set_files_on_object(self, tab_id, &object_id, paths)?;
        let names = file_names_at_point(self, tab_id, x, y)?;
        Ok(format!(
            "Attached {} file(s): {}",
            names.len(),
            names.join(", ")
        ))
    }

    pub(super) fn element_at_surface(
        &self,
        tab_id: &str,
        surface_x: f64,
        surface_y: f64,
    ) -> Result<Value, String> {
        self.ensure_no_dialog(tab_id)?;
        let (x, y) = self.css_point(tab_id, surface_x, surface_y)?;
        let expression = snapshot::element_at_point_expression(x, y);
        let value = self.eval_json(tab_id, &expression)?;
        map_element_error("element", value)
    }
}

fn snapshot_format_with_hint(raw: &RawSnapshot, dialog: Option<&str>) -> String {
    let mut text = snapshot::format_snapshot(raw, dialog);
    text.push_str("No DOM snapshot while the dialog is open; respond with browser_dialog.\n");
    text
}

fn map_element_error(reference: &str, value: Value) -> Result<Value, String> {
    match value.get("error").and_then(Value::as_str) {
        Some("stale") => Err(format!(
            "Ref {reference} is stale: the element was removed or the page navigated. Call browser_snapshot for fresh refs."
        )),
        Some("empty") => Err("No element was found at that point.".into()),
        Some("not-editable") => {
            let tag = value["tag"].as_str().unwrap_or("element");
            let kind = value["type"].as_str().unwrap_or("");
            Err(format!(
                "Ref {reference} is a <{tag}{}> and cannot receive text. Use browser_click, browser_type on a textbox, or browser_upload for file inputs.",
                if kind.is_empty() { String::new() } else { format!(" type={kind}") }
            ))
        }
        Some(other) => Err(format!("Element lookup failed: {other}")),
        None => Ok(value),
    }
}

fn normalize_button(button: &str) -> &'static str {
    match button.to_ascii_lowercase().as_str() {
        "right" => "right",
        "middle" => "middle",
        _ => "left",
    }
}

fn button_bits(button: &str) -> u8 {
    match button {
        "left" => 1,
        "right" => 2,
        "middle" => 4,
        _ => 0,
    }
}

pub(super) fn dispatch_key_with(
    cdp: &CdpConnection,
    session: &str,
    key: &str,
    modifiers: &[String],
) -> Result<(), String> {
    let (bits, _) = parse_key_modifiers(modifiers)?;
    let normalized = normalize_key_name(key);
    let spec = key_spec(&normalized, bits);
    let mut down = json!({
        "type": "keyDown",
        "key": spec.key,
        "code": spec.code,
        "windowsVirtualKeyCode": spec.vk,
        "nativeVirtualKeyCode": spec.vk,
        "modifiers": bits
    });
    if let Some(text) = spec.text {
        down["text"] = json!(text);
        down["unmodifiedText"] = json!(text);
    }
    cdp.call_timeout(
        "Input.dispatchKeyEvent",
        down,
        Some(session),
        Duration::from_secs(6),
    )?;
    cdp.call_timeout(
        "Input.dispatchKeyEvent",
        json!({
            "type": "keyUp",
            "key": spec.key,
            "code": spec.code,
            "windowsVirtualKeyCode": spec.vk,
            "nativeVirtualKeyCode": spec.vk,
            "modifiers": bits
        }),
        Some(session),
        Duration::from_secs(6),
    )?;
    Ok(())
}

struct KeySpec {
    key: String,
    code: String,
    vk: u32,
    text: Option<String>,
}

fn normalize_key_name(key: &str) -> String {
    match key.to_ascii_lowercase().as_str() {
        "enter" | "return" => "Enter".into(),
        "tab" => "Tab".into(),
        "escape" | "esc" => "Escape".into(),
        "backspace" => "Backspace".into(),
        "delete" | "del" => "Delete".into(),
        "insert" => "Insert".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" | "page_up" => "PageUp".into(),
        "pagedown" | "page_down" => "PageDown".into(),
        "arrowup" | "up" => "ArrowUp".into(),
        "arrowdown" | "down" => "ArrowDown".into(),
        "arrowleft" | "left" => "ArrowLeft".into(),
        "arrowright" | "right" => "ArrowRight".into(),
        "space" | "spacebar" | " " => " ".into(),
        other if other.starts_with('f') && other[1..].parse::<u8>().is_ok() => {
            format!("F{}", &other[1..])
        }
        _ => key.to_owned(),
    }
}

fn key_spec(key: &str, modifiers: u8) -> KeySpec {
    let no_text = modifiers & (1 | 2 | 4) != 0;
    let named = |key: &str, code: &str, vk: u32, text: Option<&str>| KeySpec {
        key: key.into(),
        code: code.into(),
        vk,
        text: text.filter(|_| !no_text).map(str::to_owned),
    };
    match key {
        "Enter" => named("Enter", "Enter", 13, Some("\r")),
        "Tab" => named("Tab", "Tab", 9, None),
        "Escape" => named("Escape", "Escape", 27, None),
        "Backspace" => named("Backspace", "Backspace", 8, None),
        "Delete" => named("Delete", "Delete", 46, None),
        "Insert" => named("Insert", "Insert", 45, None),
        "Home" => named("Home", "Home", 36, None),
        "End" => named("End", "End", 35, None),
        "PageUp" => named("PageUp", "PageUp", 33, None),
        "PageDown" => named("PageDown", "PageDown", 34, None),
        "ArrowUp" => named("ArrowUp", "ArrowUp", 38, None),
        "ArrowDown" => named("ArrowDown", "ArrowDown", 40, None),
        "ArrowLeft" => named("ArrowLeft", "ArrowLeft", 37, None),
        "ArrowRight" => named("ArrowRight", "ArrowRight", 39, None),
        " " => named(" ", "Space", 32, Some(" ")),
        "F1" => named("F1", "F1", 112, None),
        "F2" => named("F2", "F2", 113, None),
        "F3" => named("F3", "F3", 114, None),
        "F4" => named("F4", "F4", 115, None),
        "F5" => named("F5", "F5", 116, None),
        "F6" => named("F6", "F6", 117, None),
        "F7" => named("F7", "F7", 118, None),
        "F8" => named("F8", "F8", 119, None),
        "F9" => named("F9", "F9", 120, None),
        "F10" => named("F10", "F10", 121, None),
        "F11" => named("F11", "F11", 122, None),
        "F12" => named("F12", "F12", 123, None),
        _ => {
            let chars: Vec<char> = key.chars().collect();
            if chars.len() == 1 {
                let ch = chars[0];
                let (code, vk) = if ch.is_ascii_alphabetic() {
                    (
                        format!("Key{}", ch.to_ascii_uppercase()),
                        ch.to_ascii_uppercase() as u32,
                    )
                } else if ch.is_ascii_digit() {
                    (format!("Digit{ch}"), ch as u32)
                } else {
                    (punctuation_code(ch).to_owned(), punctuation_vk(ch))
                };
                KeySpec {
                    key: ch.to_string(),
                    code,
                    vk,
                    text: (!no_text).then(|| ch.to_string()),
                }
            } else {
                KeySpec {
                    key: key.to_owned(),
                    code: String::new(),
                    vk: 0,
                    text: None,
                }
            }
        }
    }
}

fn punctuation_vk(ch: char) -> u32 {
    match ch {
        '`' | '~' => 192,
        '-' | '_' => 189,
        '=' | '+' => 187,
        '[' | '{' => 219,
        ']' | '}' => 221,
        '\\' | '|' => 220,
        ';' | ':' => 186,
        '\'' | '"' => 222,
        ',' | '<' => 188,
        '.' | '>' => 190,
        '/' | '?' => 191,
        _ => ch as u32,
    }
}

fn punctuation_code(ch: char) -> &'static str {
    match ch {
        '`' | '~' => "Backquote",
        '-' | '_' => "Minus",
        '=' | '+' => "Equal",
        '[' | '{' => "BracketLeft",
        ']' | '}' => "BracketRight",
        '\\' | '|' => "Backslash",
        ';' | ':' => "Semicolon",
        '\'' | '"' => "Quote",
        ',' | '<' => "Comma",
        '.' | '>' => "Period",
        '/' | '?' => "Slash",
        _ => "",
    }
}

fn set_files_on_object(
    live: &Live,
    tab_id: &str,
    object_id: &str,
    paths: &[PathBuf],
) -> Result<(), String> {
    let session = live.session_for(tab_id)?;
    let files: Vec<String> = paths
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    live.cdp.call_timeout(
        "DOM.setFileInputFiles",
        json!({"files": files, "objectId": object_id}),
        Some(&session),
        Duration::from_secs(8),
    )?;
    Ok(())
}

fn file_names_at_point(live: &Live, tab_id: &str, x: f64, y: f64) -> Result<Vec<String>, String> {
    let expression = format!(
        "(() => {{ const el = document.elementFromPoint({x}, {y}); if (!el || !el.files) return []; return Array.from(el.files).map(f => f.name); }})()"
    );
    let value = live.eval_json(tab_id, &expression)?;
    Ok(value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect())
}

// ---------------------------------------------------------------------------
// Model-facing tools
// ---------------------------------------------------------------------------

impl BrowserService {
    pub fn execute_tool(&self, tool: &str, args: &Value) -> Result<String, String> {
        if tool == "browser_docs" {
            return Ok(crate::browser::tool_spec::documentation_text());
        }
        if !args.is_object() && !args.is_null() {
            return Err("arguments must be a JSON object".into());
        }
        let empty = json!({});
        let args = if args.is_null() { &empty } else { args };
        match tool {
            "browser_navigate" => self.tool_navigate(args),
            "browser_snapshot" => self.tool_snapshot(args),
            "browser_click" => self.tool_click(args),
            "browser_type" => self.tool_type(args),
            "browser_press_key" => self.tool_press_key(args),
            "browser_scroll" => self.tool_scroll(args),
            "browser_wait" => self.tool_wait(args),
            "browser_navigation" => self.tool_navigation(args),
            "browser_tabs" => self.tool_tabs(args),
            "browser_history" => self.tool_history(args),
            "browser_bookmarks" => self.tool_bookmarks(args),
            "browser_extract" => self.tool_extract(args),
            "browser_screenshot" => self.tool_screenshot(args),
            "browser_upload" => self.tool_upload(args),
            "browser_downloads" => self.tool_downloads(args),
            "browser_annotate" => self.tool_annotate(args),
            "browser_dialog" => self.tool_dialog(args),
            "browser_eval" => self.tool_eval(args),
            "browser_console" => self.tool_console(args),
            other => Err(format!(
                "Unknown browser tool {other:?}. Call browser_docs for the tool list and schemas."
            )),
        }
    }

    fn tool_navigate(&self, args: &Value) -> Result<String, String> {
        let url = normalize_tool_url(&json_string_arg(args, "url")?)?;
        let wait_until = optional_string_arg(args, "waitUntil").unwrap_or_else(|| "load".into());
        if !matches!(
            wait_until.as_str(),
            "domcontentloaded" | "load" | "networkidle"
        ) {
            return Err("waitUntil must be domcontentloaded, load or networkidle".into());
        }
        let timeout = Duration::from_millis(json_u64_arg(args, "timeoutMs", 15_000, 500, 60_000));
        let new_tab = json_bool_arg(args, "newTab", false);
        let include_snapshot = json_bool_arg(args, "snapshot", true);
        let live = self.ensure_live()?;
        let has_tabs = live.with_state(|state| !state.tabs.is_empty());
        let target = if new_tab || !has_tabs {
            live.create_tab(None)?
        } else {
            live.active_tab()?
        };
        if new_tab && !has_tabs {
            // create_tab already made the blank tab active.
        }
        live.navigate(&target, &url, &wait_until, timeout)?;
        let tab = live.latest_tab_snapshot(&target);
        if include_snapshot {
            live.snapshot_text(&target, false, snapshot::SNAPSHOT_DEFAULT_MAX)
        } else {
            Ok(format!("Navigated to {}\nTitle: {}", tab.url, tab.title))
        }
    }

    fn tool_snapshot(&self, args: &Value) -> Result<String, String> {
        let live = self.ensure_live()?;
        let tab = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        let full = json_bool_arg(args, "full", false);
        let max = json_u64_arg(args, "maxElements", 80, 5, 200) as usize;
        live.snapshot_text(&tab, full, max)
    }

    fn tool_click(&self, args: &Value) -> Result<String, String> {
        let reference = json_string_arg(args, "ref")?;
        if !valid_ref(&reference) {
            return Err(format!("Invalid ref {reference:?}; expected e1, e2, ..."));
        }
        let button = optional_string_arg(args, "button").unwrap_or_else(|| "left".into());
        let click_count = json_u64_arg(args, "clickCount", 1, 1, 3) as u32;
        let live = self.ensure_live()?;
        let tab = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        let info = live.resolve_ref(&tab, &reference, true)?;
        let tag = info["tag"].as_str().unwrap_or("");
        let kind = info["type"].as_str().unwrap_or("");
        if tag == "input" && kind == "file" {
            return Err(format!(
                "Ref {reference} is a file input. Use browser_upload with ref and absolute paths instead."
            ));
        }
        let x = info["center"]["x"]
            .as_f64()
            .ok_or("Element has no clickable center")?;
        let y = info["center"]["y"]
            .as_f64()
            .ok_or("Element has no clickable center")?;
        let before = live.nav_seq(&tab)?;
        let button = normalize_button(&button);
        let bits = button_bits(button);
        for (kind, buttons) in [
            ("mouseMoved", 0),
            ("mousePressed", bits),
            ("mouseReleased", 0),
        ] {
            live.dispatch_mouse_input(
                &tab,
                json!({
                    "type": kind,
                    "x": x,
                    "y": y,
                    "button": if kind == "mouseMoved" { "none" } else { button },
                    "buttons": buttons,
                    "clickCount": click_count,
                    "pointerType": "mouse"
                }),
            )?;
        }
        thread::sleep(Duration::from_millis(110));
        if live.pending_dialog(&tab).is_none() {
            live.settle_page(&tab);
            if live.pending_dialog(&tab).is_none()
                && live.wait_for_navigation_start(&tab, before, Duration::from_millis(400))
            {
                let _ = live.wait_for_navigation(&tab, before, "load", Duration::from_secs(10));
            }
        }
        live.snapshot_text(&tab, false, snapshot::SNAPSHOT_DEFAULT_MAX)
    }

    fn tool_type(&self, args: &Value) -> Result<String, String> {
        let reference = json_string_arg(args, "ref")?;
        if !valid_ref(&reference) {
            return Err(format!("Invalid ref {reference:?}; expected e1, e2, ..."));
        }
        let text = args
            .get("text")
            .and_then(Value::as_str)
            .ok_or("text is required (use an empty string with clear=true to erase a field)")?
            .to_owned();
        if text.len() > 32_000 {
            return Err("text exceeds 32000 bytes".into());
        }
        let clear = json_bool_arg(args, "clear", true);
        let submit = json_bool_arg(args, "submit", false);
        let live = self.ensure_live()?;
        let tab = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        live.ensure_no_dialog(&tab)?;
        let expression = snapshot::focus_ref_expression(&reference, clear)?;
        let focused = live.eval_json(&tab, &expression)?;
        map_element_error(&reference, focused)?;
        let before = live.nav_seq(&tab)?;
        let session = live.session_for(&tab)?;
        if text.is_empty() {
            if clear {
                dispatch_key_with(&live.cdp, &session, "Backspace", &[])?;
            }
        } else {
            live.cdp.call_timeout(
                "Input.insertText",
                json!({"text": text}),
                Some(&session),
                Duration::from_secs(8),
            )?;
        }
        if submit {
            dispatch_key_with(&live.cdp, &session, "Enter", &[])?;
            thread::sleep(Duration::from_millis(150));
            if live.pending_dialog(&tab).is_none()
                && live.wait_for_navigation_start(&tab, before, Duration::from_millis(800))
            {
                let _ = live.wait_for_navigation(&tab, before, "load", Duration::from_secs(10));
            }
        }
        let info = live
            .resolve_ref(&tab, &reference, false)
            .unwrap_or(Value::Null);
        let name = info["name"].as_str().unwrap_or("");
        let value = info["value"].as_str();
        let mut line = format!("Typed into {reference}");
        if !name.is_empty() {
            line.push_str(&format!(" \"{}\"", one_line(name, 60)));
        }
        if let Some(value) = value {
            line.push_str(&format!(" (value=\"{}\")", one_line(value, 70)));
        }
        line.push('.');
        if submit {
            line.push_str(" Submitted with Enter.");
        }
        let (url, title) = live.tab_url_title(&tab);
        line.push_str(&format!("\nURL: {url}\nTitle: {title}"));
        Ok(line)
    }

    fn tool_press_key(&self, args: &Value) -> Result<String, String> {
        let key = json_string_arg(args, "key")?;
        let modifiers = args
            .get("modifiers")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let live = self.ensure_live()?;
        let tab = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        live.ensure_no_dialog(&tab)?;
        let before = live.nav_seq(&tab)?;
        let session = live.session_for(&tab)?;
        dispatch_key_with(&live.cdp, &session, &key, &modifiers)?;
        thread::sleep(Duration::from_millis(120));
        if live.pending_dialog(&tab).is_none() {
            let navigation_key = matches!(
                key.to_ascii_lowercase().as_str(),
                "enter" | "return" | "space" | "numpadenter"
            );
            let grace = if navigation_key {
                Duration::from_millis(800)
            } else {
                Duration::from_millis(160)
            };
            if live.wait_for_navigation_start(&tab, before, grace) {
                let _ = live.wait_for_navigation(&tab, before, "load", Duration::from_secs(10));
            }
        }
        let (url, title) = live.tab_url_title(&tab);
        Ok(format!("Pressed {key}.\nURL: {url}\nTitle: {title}"))
    }

    fn tool_scroll(&self, args: &Value) -> Result<String, String> {
        let direction = optional_string_arg(args, "direction").unwrap_or_else(|| "down".into());
        let amount = json_u64_arg(args, "amount", 600, 1, 5000) as f64;
        let live = self.ensure_live()?;
        let tab = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        live.ensure_no_dialog(&tab)?;
        let reference = optional_string_arg(args, "ref");
        if matches!(direction.as_str(), "top" | "bottom") {
            let js = if direction == "top" {
                "window.scrollTo({top: 0, behavior: 'instant'})"
            } else {
                "window.scrollTo({top: document.documentElement.scrollHeight, behavior: 'instant'})"
            };
            live.eval_json(&tab, &format!("(() => {{ {js}; return true; }})()"))?;
        } else {
            let (cx, cy) = if let Some(reference) = &reference {
                let info = live.resolve_ref(&tab, reference, true)?;
                (
                    info["center"]["x"].as_f64().unwrap_or(10.0),
                    info["center"]["y"].as_f64().unwrap_or(10.0),
                )
            } else {
                let view = live.eval_json(&tab, "({x: innerWidth / 2, y: innerHeight / 2})")?;
                (
                    view["x"].as_f64().unwrap_or(100.0),
                    view["y"].as_f64().unwrap_or(100.0),
                )
            };
            let default_dy = match direction.as_str() {
                "up" => -amount,
                "left" | "right" => 0.0,
                "down" => amount,
                other => {
                    return Err(format!(
                    "Unknown scroll direction {other:?}; use up, down, top, bottom, left or right"
                ))
                }
            };
            let default_dx = match direction.as_str() {
                "left" => -amount,
                "right" => amount,
                _ => 0.0,
            };
            let dy = args.get("dy").and_then(Value::as_f64).unwrap_or(default_dy);
            let dx = args.get("dx").and_then(Value::as_f64).unwrap_or(default_dx);
            let session = live.session_for(&tab)?;
            live.cdp.call(
                "Input.dispatchMouseEvent",
                json!({
                    "type": "mouseWheel",
                    "x": cx,
                    "y": cy,
                    "deltaX": dx,
                    "deltaY": dy,
                    "pointerType": "mouse"
                }),
                Some(&session),
            )?;
        }
        thread::sleep(Duration::from_millis(140));
        let info = live.eval_json(
            &tab,
            "({x: Math.round(window.scrollX), y: Math.round(window.scrollY), height: Math.round(document.documentElement.scrollHeight), viewport: Math.round(window.innerHeight), url: location.href})",
        )?;
        Ok(format!(
            "Scroll: x={} y={} of {}px (viewport {}px)\nURL: {}",
            info["x"].as_i64().unwrap_or(0),
            info["y"].as_i64().unwrap_or(0),
            info["height"].as_i64().unwrap_or(0),
            info["viewport"].as_i64().unwrap_or(0),
            info["url"].as_str().unwrap_or("")
        ))
    }

    fn tool_wait(&self, args: &Value) -> Result<String, String> {
        let condition = optional_string_arg(args, "condition")
            .or_else(|| optional_string_arg(args, "for"))
            .unwrap_or_else(|| "load".into());
        let timeout = Duration::from_millis(json_u64_arg(args, "timeoutMs", 10_000, 200, 60_000));
        let live = self.ensure_live()?;
        let tab = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        match condition.as_str() {
            "load" | "domcontentloaded" | "networkidle" => {
                live.wait_ready(&tab, &condition, timeout)?;
            }
            "selector" | "text" | "url" => {
                let probe_js = match condition.as_str() {
                    "selector" => {
                        let selector = json_string_arg(args, "selector")?;
                        let literal = serde_json::to_string(&selector).unwrap();
                        format!(
                            "(() => {{ try {{ return {{ok: !!document.querySelector({literal})}}; }} catch (e) {{ return {{error: e.message}}; }} }})()"
                        )
                    }
                    "text" => {
                        let needle = json_string_arg(args, "text")?.to_lowercase();
                        let literal = serde_json::to_string(&needle).unwrap();
                        format!(
                            "(() => {{ const body = document.body ? (document.body.innerText || '') : ''; return {{ok: body.toLowerCase().includes({literal})}}; }})()"
                        )
                    }
                    _ => {
                        let needle = json_string_arg(args, "urlContains")?;
                        let literal = serde_json::to_string(&needle).unwrap();
                        format!("(() => {{ return {{ok: location.href.includes({literal})}}; }})()")
                    }
                };
                let deadline = Instant::now() + timeout;
                loop {
                    if let Ok(value) = live.eval_json(&tab, &probe_js) {
                        if let Some(error) = value["error"].as_str() {
                            return Err(format!("Invalid selector: {error}"));
                        }
                        if value["ok"].as_bool() == Some(true) {
                            break;
                        }
                    }
                    if Instant::now() >= deadline {
                        return Err(format!(
                            "Timed out after {:.1}s waiting for {condition} {}. The page is still at {}.",
                            timeout.as_secs_f32(),
                            wait_target(args, &condition),
                            live.tab_url_title(&tab).0
                        ));
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
            other => {
                return Err(format!(
                    "Unknown wait condition {other:?}; use load, domcontentloaded, networkidle, selector, text or url"
                ));
            }
        }
        let state = live
            .eval_json(
                &tab,
                "({url: location.href, title: document.title, ready: document.readyState})",
            )
            .unwrap_or(Value::Null);
        Ok(format!(
            "Wait satisfied: {condition}.\nURL: {}\nTitle: {}\nReady: {}",
            state["url"].as_str().unwrap_or(""),
            state["title"].as_str().unwrap_or(""),
            state["ready"].as_str().unwrap_or("")
        ))
    }

    fn tool_navigation(&self, args: &Value) -> Result<String, String> {
        let action = optional_string_arg(args, "action").unwrap_or_else(|| "reload".into());
        let live = self.ensure_live()?;
        let tab = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        match action.as_str() {
            "back" => {
                live.go_back(&tab, true)?;
                live.snapshot_text(&tab, false, snapshot::SNAPSHOT_DEFAULT_MAX)
            }
            "forward" => {
                live.go_forward(&tab, true)?;
                live.snapshot_text(&tab, false, snapshot::SNAPSHOT_DEFAULT_MAX)
            }
            "reload" => {
                live.reload(&tab, true)?;
                live.snapshot_text(&tab, false, snapshot::SNAPSHOT_DEFAULT_MAX)
            }
            "stop" => {
                let _ = live.cdp_call(&tab, "Page.stopLoading", json!({}));
                live.with_state(|state| {
                    if let Some(record) =
                        state.tabs.iter_mut().find(|record| record.target_id == tab)
                    {
                        record.loading = false;
                    }
                });
                live.notify();
                let (url, title) = live.tab_url_title(&tab);
                Ok(format!("Stopped loading.\nURL: {url}\nTitle: {title}"))
            }
            other => Err(format!(
                "Unknown navigation action {other:?}; use back, forward, reload or stop"
            )),
        }
    }

    fn tool_tabs(&self, args: &Value) -> Result<String, String> {
        let action = optional_string_arg(args, "action").unwrap_or_else(|| "list".into());
        let live = self.ensure_live()?;
        match action.as_str() {
            "list" => Ok(format_tabs(&live)),
            "new" => {
                let url = optional_string_arg(args, "url");
                let target = live.create_tab(None)?;
                if let Some(url) = url {
                    let url = normalize_tool_url(&url)?;
                    live.navigate(&target, &url, "load", Duration::from_secs(15))?;
                }
                let mut out = format!("Opened tab {target}.\n");
                out.push_str(&format_tabs(&live));
                Ok(out)
            }
            "select" => {
                let tab = json_string_arg(args, "tabId")?;
                live.set_active(&tab, live.is_visible())?;
                let mut out = format!("Active tab: {tab}\n");
                out.push_str(&format_tabs(&live));
                Ok(out)
            }
            "close" => {
                let tab = json_string_arg(args, "tabId")?;
                live.close_tab(&tab)?;
                Ok(format!("Closed tab {tab}.\n{}", format_tabs(&live)))
            }
            other => Err(format!(
                "Unknown tabs action {other:?}; use list, new, select or close"
            )),
        }
    }

    fn tool_history(&self, args: &Value) -> Result<String, String> {
        let action = optional_string_arg(args, "action").unwrap_or_else(|| "list".into());
        match action.as_str() {
            "list" | "search" => {
                let query = optional_string_arg(args, "query");
                let limit = json_u64_arg(args, "limit", 30, 1, 200) as usize;
                let entries = self.history(query.as_deref(), limit);
                if entries.is_empty() {
                    return Ok("No history entries.".into());
                }
                let mut out = String::new();
                for entry in entries {
                    let title = if entry.title.trim().is_empty() {
                        entry.url.as_str()
                    } else {
                        entry.title.trim()
                    };
                    out.push_str(&format!(
                        "- {} — {}\n",
                        truncate_chars(title, 90),
                        entry.url
                    ));
                }
                Ok(out.trim_end().to_owned())
            }
            "clear" => {
                self.clear_history();
                Ok("History cleared.".into())
            }
            other => Err(format!(
                "Unknown history action {other:?}; use list, search or clear"
            )),
        }
    }

    fn tool_bookmarks(&self, args: &Value) -> Result<String, String> {
        let action = optional_string_arg(args, "action").unwrap_or_else(|| "list".into());
        match action.as_str() {
            "list" => {
                let bookmarks = self.bookmarks();
                if bookmarks.is_empty() {
                    return Ok("No bookmarks yet.".into());
                }
                Ok(bookmarks
                    .into_iter()
                    .map(|bookmark| {
                        format!(
                            "- {} — {}",
                            truncate_chars(&bookmark.title, 90),
                            bookmark.url
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            "add" => {
                let url = normalize_tool_url(&json_string_arg(args, "url")?)?;
                let title = optional_string_arg(args, "title").unwrap_or_else(|| url.clone());
                if let Ok(mut store) = self.inner.bookmarks.lock() {
                    store.add(&url, &title)?;
                }
                self.inner.notifier.notify();
                Ok(format!("Bookmarked: {title} — {url}"))
            }
            "remove" => {
                let url = json_string_arg(args, "url")?;
                let removed = self.remove_bookmark(&url);
                Ok(if removed {
                    format!("Removed bookmark: {url}")
                } else {
                    format!("No bookmark exists for {url}")
                })
            }
            other => Err(format!(
                "Unknown bookmarks action {other:?}; use list, add or remove"
            )),
        }
    }

    fn tool_extract(&self, args: &Value) -> Result<String, String> {
        let mode = optional_string_arg(args, "mode").unwrap_or_else(|| "text".into());
        let reference = optional_string_arg(args, "ref");
        let max_chars = json_u64_arg(args, "maxChars", 6000, 200, 30_000) as usize;
        let live = self.ensure_live()?;
        let tab = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        live.ensure_no_dialog(&tab)?;
        let (url, title) = live.tab_url_title(&tab);
        match mode.as_str() {
            "text" => {
                let expression =
                    snapshot::text_extract_expression(reference.as_deref(), max_chars)?;
                let value = live.eval_json(&tab, &expression)?;
                let text = value["text"].as_str().unwrap_or("");
                let mut out = format!("URL: {url}\nTitle: {title}\n\n{}", text.trim());
                if value["truncated"].as_bool() == Some(true) {
                    out.push_str("\n[truncated; raise maxChars or target a ref]");
                }
                Ok(out)
            }
            "links" => {
                let links = live.eval_json(&tab, snapshot::links_extract_expression())?;
                let mut out = format!("URL: {url}\nTitle: {title}\n");
                for link in links.as_array().into_iter().flatten() {
                    out.push_str(&format!(
                        "- \"{}\" -> {}\n",
                        truncate_chars(link["text"].as_str().unwrap_or(""), 100),
                        link["href"].as_str().unwrap_or("")
                    ));
                }
                if out.lines().count() <= 2 {
                    out.push_str("(no visible links)\n");
                }
                Ok(out.trim_end().to_owned())
            }
            "forms" => {
                let forms = live.eval_json(&tab, snapshot::forms_extract_expression())?;
                let mut out = format!("URL: {url}\nTitle: {title}\n");
                for field in forms.as_array().into_iter().flatten() {
                    let reference = field["ref"].as_str().unwrap_or("-");
                    let tag = field["tag"].as_str().unwrap_or("input");
                    let kind = field["type"].as_str().unwrap_or("");
                    let name = field["name"].as_str().unwrap_or("");
                    let mut details = Vec::new();
                    if field["secret"].as_bool() == Some(true) {
                        details.push("value=<hidden>".to_owned());
                    } else if let Some(value) = field["value"].as_str() {
                        details.push(format!("value=\"{}\"", one_line(value, 50)));
                    }
                    if let Some(checked) = field["checked"].as_bool() {
                        details.push(if checked {
                            "checked".into()
                        } else {
                            "unchecked".into()
                        });
                    }
                    if field["required"].as_bool() == Some(true) {
                        details.push("required".into());
                    }
                    if field["disabled"].as_bool() == Some(true) {
                        details.push("disabled".into());
                    }
                    out.push_str(&format!(
                        "- {reference} {tag}{}{} \"{}\"{}\n",
                        if kind.is_empty() {
                            String::new()
                        } else {
                            format!(":{kind}")
                        },
                        "",
                        name,
                        if details.is_empty() {
                            String::new()
                        } else {
                            format!(" [{}]", details.join(", "))
                        }
                    ));
                }
                if out.lines().count() <= 2 {
                    out.push_str("(no form fields)\n");
                }
                Ok(out.trim_end().to_owned())
            }
            "html" => {
                let expression =
                    snapshot::html_extract_expression(reference.as_deref(), max_chars)?;
                let value = live.eval_json(&tab, &expression)?;
                Ok(format!(
                    "URL: {url}\nTitle: {title}\nHTML ({} chars{}):\n{}",
                    value["length"].as_i64().unwrap_or(0),
                    if value["truncated"].as_bool() == Some(true) {
                        ", truncated"
                    } else {
                        ""
                    },
                    value["html"].as_str().unwrap_or("")
                ))
            }
            other => Err(format!(
                "Unknown extract mode {other:?}; use text, links, forms or html"
            )),
        }
    }

    fn tool_screenshot(&self, args: &Value) -> Result<String, String> {
        let full_page = json_bool_arg(args, "fullPage", false);
        let reference = optional_string_arg(args, "ref");
        let live = self.ensure_live()?;
        let tab = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        let (url, title) = live.tab_url_title(&tab);
        let mut clip: Option<Value> = None;
        let mut label = "viewport".to_owned();
        if let Some(reference) = &reference {
            let info = live.resolve_ref(&tab, reference, true)?;
            let rect = &info["rect"];
            let x = rect["x"].as_f64().unwrap_or(0.0);
            let y = rect["y"].as_f64().unwrap_or(0.0);
            let width = rect["width"].as_f64().unwrap_or(0.0);
            let height = rect["height"].as_f64().unwrap_or(0.0);
            if width < 1.0 || height < 1.0 {
                return Err(format!("Ref {reference} has no visible area to capture."));
            }
            let scroll = live.eval_json(&tab, "({x: window.scrollX, y: window.scrollY})")?;
            clip = Some(json!({
                "x": scroll["x"].as_f64().unwrap_or(0.0) + x,
                "y": scroll["y"].as_f64().unwrap_or(0.0) + y,
                "width": width,
                "height": height,
                "scale": 1
            }));
            label = format!("ref {reference}");
        } else if full_page {
            let metrics = live.cdp_call(&tab, "Page.getLayoutMetrics", json!({}))?;
            let size = &metrics["cssContentSize"];
            let width = size["width"].as_f64().unwrap_or(900.0).clamp(1.0, 2400.0);
            let height = size["height"].as_f64().unwrap_or(600.0).clamp(1.0, 8000.0);
            clip = Some(json!({"x": 0, "y": 0, "width": width, "height": height, "scale": 1}));
            label = "full page".into();
        }
        let mut params = json!({"format": "png", "fromSurface": true});
        if let Some(clip) = clip {
            params["clip"] = clip;
            params["captureBeyondViewport"] = json!(true);
        }
        let result = live.cdp_call_timeout(
            &tab,
            "Page.captureScreenshot",
            params,
            Duration::from_secs(20),
        )?;
        let data = result["data"]
            .as_str()
            .ok_or("Browser returned no screenshot data")?;
        let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data)
            .map_err(|e| format!("Invalid screenshot data: {e}"))?;
        let seq = live.open_seq.fetch_add(1, Ordering::Relaxed);
        let path = self
            .inner
            .shots_dir
            .join(format!("shot-{}-{seq}.png", now_ms()));
        std::fs::create_dir_all(&self.inner.shots_dir).map_err(|e| e.to_string())?;
        std::fs::write(&path, &bytes).map_err(|e| format!("Cannot save screenshot: {e}"))?;
        Ok(format!(
            "Saved screenshot ({label}): {}\nBytes: {}\nURL: {url}\nTitle: {title}",
            path.display(),
            bytes.len()
        ))
    }

    fn tool_upload(&self, args: &Value) -> Result<String, String> {
        let reference = json_string_arg(args, "ref")?;
        if !valid_ref(&reference) {
            return Err(format!("Invalid ref {reference:?}; expected e1, e2, ..."));
        }
        let raw_paths = args
            .get("paths")
            .and_then(Value::as_array)
            .ok_or("paths must be an array of absolute file paths")?;
        if raw_paths.is_empty() || raw_paths.len() > 20 {
            return Err("paths must contain between 1 and 20 files".into());
        }
        let mut paths = Vec::new();
        for raw in raw_paths {
            let raw = raw.as_str().ok_or("Every path must be a string")?;
            let path = PathBuf::from(raw);
            let path = path
                .canonicalize()
                .map_err(|_| format!("File does not exist: {raw}"))?;
            let metadata = std::fs::metadata(&path)
                .map_err(|e| format!("Cannot inspect {}: {e}", path.display()))?;
            if !metadata.is_file() {
                return Err(format!("Not a file: {}", path.display()));
            }
            if metadata.len() > 256 * 1024 * 1024 {
                return Err(format!("File exceeds 256 MB: {}", path.display()));
            }
            paths.push(path);
        }
        let live = self.ensure_live()?;
        let tab = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        let info = live.resolve_ref(&tab, &reference, true)?;
        let tag = info["tag"].as_str().unwrap_or("");
        let kind = info["type"].as_str().unwrap_or("");
        if tag != "input" || kind != "file" {
            return Err(format!(
                "Ref {reference} is not a file input (it is <{tag}{}>). Call browser_snapshot and use a file-input ref.",
                if kind.is_empty() { String::new() } else { format!(" type={kind}") }
            ));
        }
        let literal = serde_json::to_string(&reference).unwrap();
        let expression = format!(
            "(() => {{ const el = (window.__ncRefs || {{}})[{literal}]; return el && el.isConnected ? el : null; }})()"
        );
        let remote = live.eval(&tab, &expression, false, false)?;
        let object_id = remote["objectId"].as_str().ok_or_else(|| {
            format!("Ref {reference} is stale. Call browser_snapshot for fresh refs.")
        })?;
        set_files_on_object(&live, &tab, object_id, &paths)?;
        thread::sleep(Duration::from_millis(90));
        let names_js = format!(
            "(() => {{ const el = (window.__ncRefs || {{}})[{literal}]; return el && el.files ? Array.from(el.files).map(f => f.name) : []; }})()"
        );
        let names = live.eval_json(&tab, &names_js)?;
        let names: Vec<String> = names
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        Ok(format!(
            "Attached {} file(s) to {reference}: {}",
            names.len(),
            if names.is_empty() {
                "(no files reported by the input)".into()
            } else {
                names.join(", ")
            }
        ))
    }

    fn tool_downloads(&self, args: &Value) -> Result<String, String> {
        let action = optional_string_arg(args, "action").unwrap_or_else(|| "list".into());
        match action.as_str() {
            "list" => {
                let Some(live) = self.live() else {
                    return Ok(format!(
                        "No downloads yet. Downloads folder: {}",
                        self.inner.downloads_dir.display()
                    ));
                };
                let downloads = live.with_state(|state| state.downloads.clone());
                if downloads.is_empty() {
                    return Ok(format!(
                        "No downloads yet. Downloads folder: {}",
                        self.inner.downloads_dir.display()
                    ));
                }
                let mut out = format!("Downloads folder: {}\n", self.inner.downloads_dir.display());
                for download in downloads {
                    let path = download.path.unwrap_or_else(|| "(pending)".into());
                    let size = if download.total > 0 {
                        format!("{}/{} bytes", download.received, download.total)
                    } else {
                        format!("{} bytes", download.received)
                    };
                    out.push_str(&format!(
                        "- {} [{}] {} ({size}) -> {path} <- {}\n",
                        download.id, download.state, download.filename, download.url
                    ));
                }
                Ok(out.trim_end().to_owned())
            }
            "read" => {
                let id = json_string_arg(args, "id")?;
                let max_chars = json_u64_arg(args, "maxChars", 6000, 200, 30_000) as usize;
                let live = self.live().ok_or("The browser is not running.")?;
                let record = live
                    .with_state(|state| state.downloads.iter().find(|d| d.id == id).cloned())
                    .ok_or_else(|| {
                        format!("Unknown download id {id}. Use browser_downloads with action=list.")
                    })?;
                if record.state != "completed" {
                    return Err(format!(
                        "Download {id} is {} and has no complete file yet.",
                        record.state
                    ));
                }
                let path = record.path.ok_or("Download has no file path.")?;
                let bytes = std::fs::read(&path).map_err(|e| format!("Cannot read {path}: {e}"))?;
                let slice = &bytes[..bytes.len().min(512 * 1024)];
                match std::str::from_utf8(slice) {
                    Ok(text) => {
                        let mut out = format!("File: {path}\nSize: {} bytes\n\n", bytes.len());
                        out.push_str(&truncate_chars(text, max_chars));
                        Ok(out)
                    }
                    Err(_) => Ok(format!(
                        "Binary file ({} bytes): {path}\nOpen it with the system application from the Downloads panel, or inspect it with your file tools.",
                        bytes.len()
                    )),
                }
            }
            other => Err(format!(
                "Unknown downloads action {other:?}; use list or read"
            )),
        }
    }

    fn tool_annotate(&self, args: &Value) -> Result<String, String> {
        let reference = optional_string_arg(args, "ref");
        let note = optional_string_arg(args, "note").unwrap_or_default();
        let live = self.ensure_live()?;
        let tab = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        live.ensure_no_dialog(&tab)?;
        let result = live.annotate(
            &tab,
            reference.as_deref(),
            args.get("rect"),
            &note,
            &self.inner.annotations_dir,
        )?;
        Ok(format_annotation(&result))
    }

    fn tool_dialog(&self, args: &Value) -> Result<String, String> {
        let action = optional_string_arg(args, "action").unwrap_or_default();
        let accept = match action.as_str() {
            "accept" => true,
            "dismiss" => false,
            _ => return Err("action must be accept or dismiss".into()),
        };
        let live = self.ensure_live()?;
        let tab = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        let dialog = live
            .pending_dialog(&tab)
            .ok_or("No JavaScript dialog is pending on that tab.")?;
        let prompt = optional_string_arg(args, "promptText").or_else(|| {
            (accept && dialog.kind == "prompt" && !dialog.default_prompt.is_empty())
                .then(|| dialog.default_prompt.clone())
        });
        live.respond_dialog_raw(&tab, accept, prompt.as_deref())?;
        thread::sleep(Duration::from_millis(80));
        let verb = if accept { "accepted" } else { "dismissed" };
        let summary = format!(
            "Dialog {} ({}) {verb}.",
            dialog.kind,
            truncate_chars(&dialog.message, 100)
        );
        match live.snapshot_text(&tab, false, snapshot::SNAPSHOT_DEFAULT_MAX) {
            Ok(snapshot) => Ok(format!("{summary}\n{snapshot}")),
            Err(_) => Ok(summary),
        }
    }

    fn tool_eval(&self, args: &Value) -> Result<String, String> {
        let expression = json_string_arg(args, "expression")?;
        eval_guard(&expression)?;
        let await_promise = json_bool_arg(args, "awaitPromise", true);
        let live = self.ensure_live()?;
        let tab = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        live.ensure_no_dialog(&tab)?;
        let remote = live.eval_raw(&tab, &expression, true, await_promise)?;
        let text = match remote.get("value") {
            Some(Value::String(text)) => text.clone(),
            Some(value) => {
                serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
            }
            None => match remote["type"].as_str() {
                Some("undefined") => "undefined".into(),
                Some(other) => format!("[{other}]"),
                None => "undefined".into(),
            },
        };
        Ok(format!(
            "Result:\n{}",
            truncate_chars(&redact_sensitive(&text), 8000)
        ))
    }

    fn tool_console(&self, args: &Value) -> Result<String, String> {
        let level = optional_string_arg(args, "level").unwrap_or_else(|| "all".into());
        let limit = json_u64_arg(args, "limit", 30, 1, 100) as usize;
        let live = self.ensure_live()?;
        let tab_id = live.resolve_tab(optional_string_arg(args, "tabId").as_deref())?;
        let entries = live.with_state(|state| {
            state
                .tabs
                .iter()
                .find(|tab| tab.target_id == tab_id)
                .map(|tab| tab.console.iter().cloned().collect::<Vec<_>>())
                .unwrap_or_default()
        });
        let filtered: Vec<_> = entries
            .into_iter()
            .filter(|entry| match level.as_str() {
                "error" | "errors" => entry.level == "error" || entry.level == "assert",
                "warning" | "warnings" | "warn" => {
                    entry.level == "warning" || entry.level == "warn"
                }
                _ => true,
            })
            .collect();
        if filtered.is_empty() {
            return Ok(format!("No console messages ({level})."));
        }
        let skip = filtered.len().saturating_sub(limit);
        Ok(filtered[skip..]
            .iter()
            .map(|entry| format!("[{}] {}", entry.level, redact_sensitive(&entry.text)))
            .collect::<Vec<_>>()
            .join("\n"))
    }
}

fn wait_target(args: &Value, condition: &str) -> String {
    match condition {
        "selector" => args["selector"].as_str().unwrap_or("").to_owned(),
        "text" => format!("\"{}\"", args["text"].as_str().unwrap_or("")),
        "url" => args["urlContains"].as_str().unwrap_or("").to_owned(),
        _ => String::new(),
    }
}

fn format_tabs(live: &Live) -> String {
    let snapshot = live.snapshot_state();
    if snapshot.tabs.is_empty() {
        return "No open tabs.".into();
    }
    let active = snapshot.active.unwrap_or_default();
    snapshot
        .tabs
        .into_iter()
        .map(|tab| {
            let mark = if tab.id == active { "*" } else { " " };
            let title = if tab.title.trim().is_empty() {
                "(untitled)"
            } else {
                tab.title.trim()
            };
            format!(
                "{mark} {}{} {} — {}{}",
                tab.id,
                if tab.loading { " [loading]" } else { "" },
                truncate_chars(title, 70),
                tab.url,
                if (tab.zoom - 1.0).abs() > 0.01 {
                    format!(" [zoom {}%]", (tab.zoom * 100.0).round() as i64)
                } else {
                    String::new()
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl Live {
    pub(super) fn annotate(
        &self,
        tab_id: &str,
        reference: Option<&str>,
        rect_arg: Option<&Value>,
        note: &str,
        dir: &Path,
    ) -> Result<AnnotationResult, String> {
        let (url, title) = self.tab_url_title(tab_id);
        let (css_rect, mut target) = if let Some(reference) = reference {
            let info = self.resolve_ref(tab_id, reference, true)?;
            let rect = &info["rect"];
            (
                (
                    rect["x"].as_f64().unwrap_or(0.0),
                    rect["y"].as_f64().unwrap_or(0.0),
                    rect["width"].as_f64().unwrap_or(0.0),
                    rect["height"].as_f64().unwrap_or(0.0),
                ),
                Some(info),
            )
        } else if let Some(rect) = rect_arg.filter(|r| r.is_object()) {
            let x = rect["x"].as_f64().ok_or("rect.x must be a number")?;
            let y = rect["y"].as_f64().ok_or("rect.y must be a number")?;
            let width = rect["width"]
                .as_f64()
                .ok_or("rect.width must be a number")?;
            let height = rect["height"]
                .as_f64()
                .ok_or("rect.height must be a number")?;
            let center_x = x + width / 2.0;
            let center_y = y + height / 2.0;
            let info = self
                .eval_json(
                    tab_id,
                    &snapshot::element_at_point_expression(center_x, center_y),
                )
                .ok()
                .filter(|value| value.get("error").is_none());
            ((x, y, width, height), info)
        } else {
            let viewport = self.eval_json(tab_id, "({width: innerWidth, height: innerHeight})")?;
            (
                (
                    0.0,
                    0.0,
                    viewport["width"].as_f64().unwrap_or(900.0),
                    viewport["height"].as_f64().unwrap_or(600.0),
                ),
                None,
            )
        };
        let (x, y, width, height) = css_rect;
        if !(x.is_finite() && y.is_finite() && width.is_finite() && height.is_finite())
            || width < 2.0
            || height < 2.0
        {
            return Err("Annotation region must be at least 2x2 CSS pixels.".into());
        }
        if width > 8000.0 || height > 8000.0 {
            return Err("Annotation region is larger than 8000x8000 CSS pixels.".into());
        }
        let scroll = self.eval_json(tab_id, "({x: window.scrollX, y: window.scrollY})")?;
        let page_x = scroll["x"].as_f64().unwrap_or(0.0) + x;
        let page_y = scroll["y"].as_f64().unwrap_or(0.0) + y;
        let shot = self.cdp_call_timeout(
            tab_id,
            "Page.captureScreenshot",
            json!({
                "format": "png",
                "fromSurface": true,
                "captureBeyondViewport": true,
                "clip": {"x": page_x, "y": page_y, "width": width, "height": height, "scale": 1}
            }),
            Duration::from_secs(20),
        )?;
        let data = shot["data"]
            .as_str()
            .ok_or("Browser returned no annotation capture")?;
        let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data)
            .map_err(|e| format!("Invalid annotation image: {e}"))?;
        let decoded = image::load_from_memory(&bytes).map_err(|e| format!("Invalid PNG: {e}"))?;
        let (pixel_width, pixel_height) = (decoded.width(), decoded.height());
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let stamp = format!(
            "annotation-{}-{}",
            now_ms(),
            self.open_seq.fetch_add(1, Ordering::Relaxed)
        );
        let image_path = dir.join(format!("{stamp}.png"));
        std::fs::write(&image_path, &bytes).map_err(|e| format!("Cannot save annotation: {e}"))?;
        if let Some(value) = target.as_mut() {
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "rect".into(),
                    json!({"x": x, "y": y, "width": width, "height": height}),
                );
            }
        }
        let result = AnnotationResult {
            path: image_path.to_string_lossy().into_owned(),
            url: url.clone(),
            title: title.clone(),
            width: pixel_width,
            height: pixel_height,
            note: note.to_owned(),
            target: target.clone(),
        };
        let meta = json!({
            "url": url,
            "title": title,
            "note": note,
            "image": image_path.file_name().and_then(|n| n.to_str()).unwrap_or(""),
            "rect": {"x": x, "y": y, "width": width, "height": height},
            "target": target,
            "createdAt": now_ms()
        });
        let _ = write_text_atomic(
            &dir.join(format!("{stamp}.json")),
            &serde_json::to_string_pretty(&meta).unwrap_or_default(),
        );
        Ok(result)
    }
}

pub(super) fn format_annotation(result: &AnnotationResult) -> String {
    let mut out = format!(
        "Annotation captured: {}\nImage: {}x{} px\nPage: {} — {}\n",
        result.path, result.width, result.height, result.title, result.url
    );
    if let Some(target) = &result.target {
        let tag = target["tag"].as_str().unwrap_or("element");
        let name = target["name"].as_str().unwrap_or("");
        let selector = target["selector"].as_str().unwrap_or("");
        let text = target["text"].as_str().unwrap_or("");
        out.push_str(&format!(
            "Target: <{tag}> \"{}\" selector={selector}\n",
            truncate_chars(name, 80)
        ));
        if !text.is_empty() {
            out.push_str(&format!(
                "Text: {}\n",
                truncate_chars(&one_line(text, 160), 160)
            ));
        }
    }
    if !result.note.is_empty() {
        out.push_str(&format!("Note: {}\n", result.note));
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_specs_use_windows_virtual_keys_for_letters_and_punctuation() {
        let letter = key_spec("s", 0);
        assert_eq!(letter.key, "s");
        assert_eq!(letter.code, "KeyS");
        assert_eq!(letter.vk, 83);
        assert_eq!(letter.text.as_deref(), Some("s"));

        let upper = key_spec("S", 8);
        assert_eq!(upper.text.as_deref(), Some("S"));

        let period = key_spec(".", 0);
        assert_eq!(period.code, "Period");
        assert_eq!(period.vk, 190);

        let shortcut = key_spec("a", 2);
        assert_eq!(shortcut.code, "KeyA");
        assert_eq!(shortcut.vk, 65);
        assert!(shortcut.text.is_none());

        let enter = key_spec("Enter", 0);
        assert_eq!(enter.vk, 13);
        assert_eq!(enter.text.as_deref(), Some("\r"));
    }

    #[test]
    fn modifier_parsing_and_button_mapping_are_stable() {
        assert_eq!(button_bits(normalize_button("Left")), 1);
        assert_eq!(button_bits(normalize_button("right")), 2);
        assert_eq!(button_bits(normalize_button("middle")), 4);
        assert!(
            parse_key_modifiers(&["ctrl".into(), "shift".into()])
                .unwrap()
                .0
                == 10
        );
    }
}
