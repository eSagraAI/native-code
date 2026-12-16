//! Background pump for browser-level and per-tab CDP events.
use super::*;
use base64::Engine;
use std::sync::mpsc::RecvTimeoutError;

impl Live {
    pub(super) fn pump(self: Arc<Self>, events: std::sync::mpsc::Receiver<CdpEvent>) {
        loop {
            if self.stop_flag.load(Ordering::Acquire) {
                break;
            }
            match events.recv_timeout(Duration::from_millis(500)) {
                Ok(event) => self.handle_event(event),
                Err(RecvTimeoutError::Timeout) => {
                    self.expire_dialogs();
                    if !self.cdp.is_alive() {
                        break;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        if !self.stop_flag.load(Ordering::Acquire) {
            self.with_state(|state| {
                if state.error.is_none() {
                    state.error = Some(
                        "The integrated browser stopped unexpectedly. Press reload to start it again."
                            .into(),
                    );
                }
            });
            self.notify();
        }
    }

    fn handle_event(self: &Arc<Self>, event: CdpEvent) {
        let params = event.params;
        let session = event.session_id.clone();
        match event.method.as_str() {
            "Page.screencastFrame" => self.on_screencast_frame(&session, &params),
            "Page.frameNavigated" => self.on_frame_navigated(&session, &params),
            "Page.navigatedWithinDocument" => {
                let Some(target) = session.as_deref().and_then(|s| self.target_for_session(s))
                else {
                    return;
                };
                let url = params["url"].as_str().unwrap_or("").to_owned();
                if url.is_empty() {
                    return;
                }
                self.with_state(|state| {
                    if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == target) {
                        tab.url = url;
                        tab.nav_seq = tab.nav_seq.wrapping_add(1);
                    }
                });
                self.note_history(&target, None);
                self.notify();
            }
            "Page.loadEventFired" => {
                let Some(target) = session.as_deref().and_then(|s| self.target_for_session(s))
                else {
                    return;
                };
                self.with_state(|state| {
                    if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == target) {
                        tab.loading = false;
                        tab.load_seq = tab.load_seq.wrapping_add(1);
                        tab.inflight = tab.inflight.saturating_sub(1);
                    }
                });
                self.refresh_nav_state(&target);
                self.note_history(&target, None);
                self.refresh_title(&target);
                self.notify();
            }
            "Page.lifecycleEvent" => {
                if params["name"] == "networkIdle" {
                    if let Some(target) =
                        session.as_deref().and_then(|s| self.target_for_session(s))
                    {
                        self.with_state(|state| {
                            if let Some(tab) =
                                state.tabs.iter_mut().find(|tab| tab.target_id == target)
                            {
                                tab.idle_since = Some(Instant::now());
                            }
                        });
                    }
                }
            }
            "Network.requestWillBeSent" => {
                if let Some(target) = session.as_deref().and_then(|s| self.target_for_session(s)) {
                    self.with_state(|state| {
                        if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == target)
                        {
                            tab.inflight = tab.inflight.saturating_add(1);
                            tab.idle_since = None;
                        }
                    });
                }
            }
            "Network.loadingFinished" | "Network.loadingFailed" => {
                if let Some(target) = session.as_deref().and_then(|s| self.target_for_session(s)) {
                    self.with_state(|state| {
                        if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == target)
                        {
                            tab.inflight = tab.inflight.saturating_sub(1);
                            if tab.inflight == 0 {
                                tab.idle_since = Some(Instant::now());
                            }
                        }
                    });
                }
            }
            "Page.javascriptDialogOpening" => self.on_dialog_opening(&session, &params),
            "Page.javascriptDialogClosed" => {
                let Some(target) = session.as_deref().and_then(|s| self.target_for_session(s))
                else {
                    return;
                };
                self.with_state(|state| {
                    if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == target) {
                        tab.pending_dialog = None;
                    }
                });
                self.notify();
            }
            "Runtime.consoleAPICalled" => self.on_console(&session, &params),
            "Runtime.exceptionThrown" => self.on_exception(&session, &params),
            "Target.targetCreated" => self.on_target_created(&params),
            "Target.targetDestroyed" => self.on_target_destroyed(&params),
            "Target.targetInfoChanged" => self.on_target_info_changed(&params),
            "Target.targetCrashed" => {
                if let Some(target) = params["targetId"].as_str() {
                    self.with_state(|state| {
                        for tab in &mut state.tabs {
                            if tab.target_id == target {
                                tab.loading = false;
                            }
                        }
                        state.error = Some("The page crashed. Reload the tab to continue.".into());
                    });
                    self.notify();
                }
            }
            "Browser.downloadWillBegin" => self.on_download_begin(&params),
            "Browser.downloadProgress" => self.on_download_progress(&params),
            _ => {}
        }
    }

    fn on_screencast_frame(&self, session: &Option<String>, params: &Value) {
        let Some(cdp_session) = session.clone() else {
            return;
        };
        let Some(target) = self.target_for_session(&cdp_session) else {
            return;
        };
        if let Some(frame_id) = params["sessionId"].as_i64() {
            let _ = self.cdp.call_timeout(
                "Page.screencastFrameAck",
                json!({"sessionId": frame_id}),
                Some(&cdp_session),
                Duration::from_secs(2),
            );
        }
        let (active, visible) = self.with_state(|state| {
            let tab = state.tabs.iter().find(|tab| tab.target_id == target);
            (
                state.active.as_deref() == Some(target.as_str()),
                tab.is_some_and(|tab| tab.visible),
            )
        });
        if !active || !visible {
            return;
        }
        let Some(data) = params["data"].as_str() else {
            return;
        };
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) else {
            return;
        };
        let Ok(image) = image::load_from_memory(&bytes) else {
            return;
        };
        let mut rgba = image.into_rgba8();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let (width, height) = rgba.dimensions();
        let sequence = self.with_state(|state| {
            state.frame_seq = state.frame_seq.wrapping_add(1);
            state.frame = Some(Arc::new(FramePixels {
                width,
                height,
                pixels: rgba.into_raw(),
                sequence: state.frame_seq,
            }));
            state.frame_seq
        });
        let _ = sequence;
        self.notify();
    }

    /// Re-reads `document.title` after load: Chromium's target-info title can
    /// stay at the URL for pages that set their title from script.
    fn refresh_title(&self, target: &str) {
        if self.pending_dialog(target).is_some() {
            return;
        }
        let Ok(Value::String(title)) = self.eval_json(target, "document.title") else {
            return;
        };
        let title = title.trim().to_owned();
        if title.is_empty() {
            return;
        }
        let mut changed = false;
        let mut url = String::new();
        self.with_state(|state| {
            if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == target) {
                url = tab.url.clone();
                if tab.title != title {
                    tab.title = title.clone();
                    changed = true;
                }
            }
        });
        if changed {
            let inner = self.inner.upgrade();
            if let Some(inner) = inner {
                if let Ok(mut history) = inner.history.lock() {
                    history.set_title(&url, &title);
                }
            }
            self.notify();
        }
    }

    fn on_frame_navigated(&self, session: &Option<String>, params: &Value) {
        let Some(target) = session.as_deref().and_then(|s| self.target_for_session(s)) else {
            return;
        };
        let frame = &params["frame"];
        if frame["parentId"].as_str().is_some_and(|id| !id.is_empty()) {
            return;
        }
        let url = frame["url"].as_str().unwrap_or("").to_owned();
        if is_internal_url(&url) {
            // Edge/Chrome internal pages (for example the downloads hub that
            // Edge opens after a download) are not web tabs; close them and
            // return to the page the user was on.
            let _ = self.cdp.call_timeout(
                "Target.closeTarget",
                json!({"targetId": target}),
                None,
                Duration::from_secs(3),
            );
            let was_active =
                self.with_state(|state| state.active.as_deref() == Some(target.as_str()));
            self.remove_tab_state(&target);
            if was_active {
                let next = self.with_state(|state| state.active.clone());
                if let Some(next) = next {
                    let _ = self.set_active(&next, self.is_visible());
                }
            }
            return;
        }
        self.with_state(|state| {
            if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == target) {
                tab.url = url;
                tab.loading = true;
                tab.nav_seq = tab.nav_seq.wrapping_add(1);
                tab.inflight = 0;
                tab.idle_since = None;
            }
        });
        self.refresh_nav_state(&target);
        self.notify();
    }

    fn on_dialog_opening(&self, session: &Option<String>, params: &Value) {
        let Some(target) = session.as_deref().and_then(|s| self.target_for_session(s)) else {
            return;
        };
        let id = format!("d{}", self.dialog_seq.fetch_add(1, Ordering::Relaxed));
        let dialog = DialogInfo {
            id,
            tab_id: target.clone(),
            kind: params["type"].as_str().unwrap_or("alert").to_owned(),
            message: params["message"].as_str().unwrap_or("").to_owned(),
            default_prompt: params["defaultPrompt"].as_str().unwrap_or("").to_owned(),
            deadline_ms: now_ms() + DIALOG_TIMEOUT.as_millis() as u64,
        };
        self.with_state(|state| {
            if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == target) {
                tab.pending_dialog = Some(dialog);
            }
        });
        self.notify();
    }

    fn on_console(&self, session: &Option<String>, params: &Value) {
        let Some(target) = session.as_deref().and_then(|s| self.target_for_session(s)) else {
            return;
        };
        let level = params["type"].as_str().unwrap_or("log").to_owned();
        let text = params["args"]
            .as_array()
            .into_iter()
            .flatten()
            .map(console_arg_text)
            .collect::<Vec<_>>()
            .join(" ");
        let text = truncate_chars(&text, 500);
        self.push_console(&target, level, text);
    }

    fn on_exception(&self, session: &Option<String>, params: &Value) {
        let Some(target) = session.as_deref().and_then(|s| self.target_for_session(s)) else {
            return;
        };
        let details = &params["exceptionDetails"];
        let text = details["exception"]["description"]
            .as_str()
            .or_else(|| details["text"].as_str())
            .unwrap_or("Uncaught exception");
        self.push_console(&target, "error".into(), truncate_chars(text, 600));
    }

    fn push_console(&self, target: &str, level: String, text: String) {
        self.with_state(|state| {
            if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == target) {
                tab.console.push_back(ConsoleEntry { level, text });
                while tab.console.len() > 120 {
                    tab.console.pop_front();
                }
            }
        });
    }

    fn on_target_created(self: &Arc<Self>, params: &Value) {
        let info = &params["targetInfo"];
        if info["type"] != "page" {
            return;
        }
        let url = info["url"].as_str().unwrap_or("");
        if is_internal_url(url) || !web_target(url) {
            return;
        }
        // A real page popup either has an opener or already points at a web
        // document. Browser-internal helpers (Edge's downloads hub) arrive as
        // opaque about:blank targets without an opener; ignore those.
        let has_opener = info["openerId"].as_str().is_some_and(|id| !id.is_empty());
        let web_url = url.starts_with("http://") || url.starts_with("https://");
        if !has_opener && !web_url {
            return;
        }
        let Some(target_id) = info["targetId"].as_str() else {
            return;
        };
        let known =
            self.with_state(|state| state.tabs.iter().any(|tab| tab.target_id == target_id));
        if known {
            return;
        }
        match self.attach_target(target_id, true) {
            Ok(_) => {
                let _ = self.set_active(target_id, self.is_visible());
            }
            Err(error) => {
                self.with_state(|state| {
                    state.error = Some(format!("Could not attach new tab: {error}"))
                });
                self.notify();
            }
        }
    }

    fn on_target_destroyed(self: &Arc<Self>, params: &Value) {
        let Some(target_id) = params["targetId"].as_str() else {
            return;
        };
        let was_active = self.with_state(|state| state.active.as_deref() == Some(target_id));
        if !self.remove_tab_state(target_id) {
            return;
        }
        if was_active {
            let next = self.with_state(|state| state.active.clone());
            if let Some(next) = next {
                let _ = self.set_active(&next, self.is_visible());
            }
        }
    }

    fn on_target_info_changed(&self, params: &Value) {
        let info = &params["targetInfo"];
        let Some(target_id) = info["targetId"].as_str() else {
            return;
        };
        let title = info["title"].as_str().unwrap_or("").to_owned();
        let url = info["url"].as_str().unwrap_or("").to_owned();
        let mut changed = false;
        self.with_state(|state| {
            if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == target_id) {
                if !title.is_empty() && tab.title != title {
                    tab.title = title.clone();
                    changed = true;
                }
                if !url.is_empty() && tab.url != url && web_target(&url) {
                    tab.url = url.clone();
                    changed = true;
                }
            }
        });
        if changed {
            if !title.is_empty() {
                let inner = self.inner.upgrade();
                if let Some(inner) = inner {
                    if let Ok(mut history) = inner.history.lock() {
                        history.set_title(&url, &title);
                    }
                }
            }
            self.notify();
        }
    }

    fn on_download_begin(&self, params: &Value) {
        let Some(guid) = params["guid"].as_str() else {
            return;
        };
        let filename =
            sanitize_filename(params["suggestedFilename"].as_str().unwrap_or("download"));
        let url = params["url"].as_str().unwrap_or("").to_owned();
        let record = DownloadInfo {
            id: guid.to_owned(),
            filename,
            url,
            state: "inProgress".into(),
            received: 0,
            total: 0,
            path: None,
            started_at: now_ms(),
        };
        self.with_state(|state| {
            state.downloads.retain(|download| download.id != guid);
            state.downloads.insert(0, record);
            while state.downloads.len() > 60 {
                if let Some(index) = state
                    .downloads
                    .iter()
                    .rposition(|d| d.state != "inProgress")
                {
                    state.downloads.remove(index);
                } else {
                    break;
                }
            }
        });
        self.notify();
    }

    fn on_download_progress(&self, params: &Value) {
        let Some(guid) = params["guid"].as_str() else {
            return;
        };
        let state_name = match params["state"].as_str().unwrap_or("inProgress") {
            "completed" => "completed",
            "canceled" => "canceled",
            _ => "inProgress",
        };
        let received = params["receivedBytes"].as_u64().unwrap_or(0);
        let total = params["totalBytes"].as_u64().unwrap_or(0);
        if state_name == "completed" {
            let downloads_dir = self
                .inner
                .upgrade()
                .map(|inner| inner.downloads_dir.clone())
                .unwrap_or_default();
            let filename = self.with_state(|state| {
                state
                    .downloads
                    .iter()
                    .find(|download| download.id == guid)
                    .map(|download| download.filename.clone())
                    .unwrap_or_else(|| "download".into())
            });
            let source = downloads_dir.join(guid);
            let final_path = unique_download_path(&downloads_dir, &filename);
            let resolved = if source.exists() {
                match std::fs::rename(&source, &final_path) {
                    Ok(()) => Some(final_path),
                    Err(_) => {
                        if std::fs::copy(&source, &final_path).is_ok() {
                            let _ = std::fs::remove_file(&source);
                            Some(final_path)
                        } else {
                            Some(source)
                        }
                    }
                }
            } else if final_path.exists() {
                Some(final_path)
            } else {
                None
            };
            self.with_state(|state| {
                if let Some(record) = state.downloads.iter_mut().find(|d| d.id == guid) {
                    record.state = "completed".into();
                    record.received = received.max(record.received);
                    record.total = total.max(received);
                    record.path = resolved.map(|path| path.to_string_lossy().into_owned());
                }
            });
        } else {
            self.with_state(|state| {
                if let Some(record) = state.downloads.iter_mut().find(|d| d.id == guid) {
                    record.state = state_name.to_owned();
                    record.received = received;
                    record.total = total;
                }
            });
        }
        self.notify();
    }

    pub(super) fn expire_dialogs(&self) {
        let now = now_ms();
        let expired = self.with_state(|state| {
            state
                .tabs
                .iter()
                .filter_map(|tab| tab.pending_dialog.clone())
                .filter(|dialog| dialog.deadline_ms <= now)
                .collect::<Vec<_>>()
        });
        for dialog in expired {
            let _ = self.respond_dialog_raw(&dialog.tab_id, false, None);
        }
    }

    pub(super) fn respond_dialog_raw(
        &self,
        target_id: &str,
        accept: bool,
        prompt: Option<&str>,
    ) -> Result<(), String> {
        let mut params = json!({"accept": accept});
        if let Some(prompt) = prompt {
            params["promptText"] = json!(prompt);
        }
        self.cdp_call(target_id, "Page.handleJavaScriptDialog", params)?;
        self.with_state(|state| {
            if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.target_id == target_id) {
                tab.pending_dialog = None;
            }
        });
        self.notify();
        Ok(())
    }
}

fn console_arg_text(arg: &Value) -> String {
    match arg.get("value") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) => "null".into(),
        Some(value) => value.to_string(),
        None => arg["description"]
            .as_str()
            .or_else(|| arg["unserializableValue"].as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| match arg["type"].as_str() {
                Some("undefined") => "undefined".into(),
                Some(other) => format!("[{other}]"),
                None => String::new(),
            }),
    }
}
