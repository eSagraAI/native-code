//! Voluntary feedback and opt-in crash report wiring for the Shell.
use super::*;
use crate::report::{ReportConfig, ReportDialog, ReportEvent, ReportMode};
use native_code_core::feedback;

impl Shell {
    pub(crate) fn open_feedback_dialog(&mut self, cx: &mut Context<Self>) {
        self.open_report_dialog(ReportMode::Feedback, cx);
    }

    fn open_report_dialog(&mut self, mode: ReportMode, cx: &mut Context<Self>) {
        if self.feedback_dialog.is_some() {
            return;
        }
        let mut config = ReportConfig::new(self.feedback_data_dir.clone());
        config.endpoint = self.feedback_url_override.clone();
        let view = cx.new(|cx| ReportDialog::new(mode, config, cx));
        let events = cx.subscribe(&view, |this, _, event: &ReportEvent, cx| match event {
            ReportEvent::Close => {
                this.feedback_dialog = None;
                cx.notify();
            }
            ReportEvent::Sent => cx.notify(),
            ReportEvent::DisableVoluntary => {
                this.workspace.preferences.voluntary_reports = false;
                crate::app_log::set_crash_reports(false);
                let _ = feedback::clear_crash_marker(&this.feedback_data_dir);
                this.feedback_dialog = None;
                this.sync_settings(cx);
                this.apply_preferences(cx);
                this.persist(cx);
                cx.notify();
            }
        });
        self.feedback_dialog = Some((view, events));
        self.feedback_focus_pending = true;
        cx.notify();
    }

    /// Startup: show the crash prompt only when voluntary reports are on and
    /// a valid marker exists; stale or corrupt markers are cleaned up.
    pub(crate) fn prompt_pending_crash(&mut self, cx: &mut Context<Self>) {
        let dir = self.feedback_data_dir.clone();
        if !self.workspace.preferences.voluntary_reports {
            let _ = feedback::clear_crash_marker(&dir);
            return;
        }
        if self.feedback_dialog.is_some() {
            return;
        }
        if let Some(marker) = feedback::read_crash_marker(&dir) {
            self.open_report_dialog(ReportMode::Crash(marker), cx);
        }
    }

    pub(crate) fn feedback_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (view, _) = self.feedback_dialog.as_ref()?;
        let view = view.clone();
        if self.feedback_focus_pending {
            self.feedback_focus_pending = false;
            crate::report::focus_dialog(&view, window, cx);
        }
        Some(view.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };

    static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "native-code-shell-feedback-{tag}-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn marker() -> feedback::CrashMarker {
        feedback::build_crash_marker(
            "0.9.4",
            "2026-12-31T10:00:00Z",
            "boom",
            "main.rs:1:1",
            "backtrace line",
            "log line",
            None,
            None,
        )
    }

    struct MockServer {
        url: String,
        requests: Arc<Mutex<Vec<String>>>,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl MockServer {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let address = listener.local_addr().unwrap();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let thread_requests = requests.clone();
            let thread_stop = stop.clone();
            let body = r#"{"id":"crash_9"}"#;
            let handle = std::thread::spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                            let mut request = Vec::new();
                            let mut buffer = [0u8; 4096];
                            let mut header_end = None;
                            let mut expected = 0usize;
                            loop {
                                let read = stream.read(&mut buffer).unwrap_or(0);
                                if read == 0 {
                                    break;
                                }
                                request.extend_from_slice(&buffer[..read]);
                                if header_end.is_none() {
                                    if let Some(index) =
                                        request.windows(4).position(|window| window == b"\r\n\r\n")
                                    {
                                        header_end = Some(index + 4);
                                        let head = String::from_utf8_lossy(&request[..index]);
                                        expected = head
                                            .lines()
                                            .find_map(|line| {
                                                line.to_ascii_lowercase()
                                                    .strip_prefix("content-length:")
                                                    .and_then(|value| {
                                                        value.trim().parse::<usize>().ok()
                                                    })
                                            })
                                            .unwrap_or(0);
                                    }
                                }
                                if let Some(end) = header_end {
                                    if request.len() >= end + expected {
                                        break;
                                    }
                                }
                            }
                            thread_requests
                                .lock()
                                .unwrap()
                                .push(String::from_utf8_lossy(&request).into_owned());
                            let response = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = stream.write_all(response.as_bytes());
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                url: format!("http://{address}/nc-feedback/v1/feedback"),
                requests,
                stop,
                handle: Some(handle),
            }
        }

        fn requests(&self) -> Vec<String> {
            self.requests.lock().unwrap().clone()
        }

        fn finish(mut self) -> Vec<String> {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                handle.join().unwrap();
            }
            self.requests()
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn click(visual: &mut VisualTestContext, selector: &'static str) {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} should be rendered"));
        visual.simulate_click(bounds.center(), Default::default());
        visual.run_until_parked();
    }

    fn wait_until(
        visual: &mut VisualTestContext,
        window: gpui::WindowHandle<Shell>,
        done: impl Fn(&Shell, &App) -> bool,
    ) -> bool {
        for _ in 0..400 {
            visual.run_until_parked();
            if window
                .read_with(visual, |shell, cx| done(shell, cx))
                .unwrap()
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[gpui::test]
    fn default_off_cleans_stale_marker_and_shows_no_popup(cx: &mut TestAppContext) {
        let (window, _, _) = crate::shell::tests::window(cx);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        let dir = temp_dir("off");
        feedback::write_crash_marker(&dir, &marker()).unwrap();
        assert!(feedback::crash_marker_path(&dir).exists());
        window
            .update(visual, |shell, _, cx| {
                shell.feedback_data_dir = dir.clone();
                shell.workspace.preferences.voluntary_reports = false;
                shell.apply_preferences(cx);
                shell.prompt_pending_crash(cx);
            })
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(!feedback::crash_marker_path(&dir).exists());
        assert!(
            !window
                .read_with(visual, |shell, _| shell.feedback_dialog.is_some())
                .unwrap()
        );
        assert!(visual.debug_bounds("report-dialog").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn corrupt_marker_is_ignored_and_cleaned_without_a_popup(cx: &mut TestAppContext) {
        let (window, _, _) = crate::shell::tests::window(cx);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        let dir = temp_dir("corrupt");
        let path = feedback::crash_marker_path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{not valid json").unwrap();
        window
            .update(visual, |shell, _, cx| {
                shell.feedback_data_dir = dir.clone();
                shell.workspace.preferences.voluntary_reports = true;
                shell.apply_preferences(cx);
                shell.prompt_pending_crash(cx);
            })
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(!path.exists());
        assert!(
            !window
                .read_with(visual, |shell, _| shell.feedback_dialog.is_some())
                .unwrap()
        );
        assert!(visual.debug_bounds("report-dialog").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn opt_in_prompt_dont_send_removes_marker_without_posting(cx: &mut TestAppContext) {
        let (window, _, _) = crate::shell::tests::window(cx);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        let dir = temp_dir("dont-send");
        let server = MockServer::start();
        feedback::write_crash_marker(&dir, &marker()).unwrap();
        window
            .update(visual, |shell, _, cx| {
                shell.feedback_data_dir = dir.clone();
                shell.feedback_url_override = Some(server.url.clone());
                shell.workspace.preferences.voluntary_reports = true;
                shell.apply_preferences(cx);
                shell.prompt_pending_crash(cx);
            })
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("report-dialog").is_some());
        click(visual, "report-cancel");
        std::thread::sleep(Duration::from_millis(120));
        visual.run_until_parked();
        assert!(!feedback::crash_marker_path(&dir).exists());
        assert!(
            !window
                .read_with(visual, |shell, _| shell.feedback_dialog.is_some())
                .unwrap()
        );
        assert!(server.requests().is_empty(), "Don't send must not post");
        server.finish();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn opt_in_prompt_send_posts_once_schema_one_crash_and_deletes_marker(cx: &mut TestAppContext) {
        let (window, _, _) = crate::shell::tests::window(cx);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        let dir = temp_dir("send");
        let expected_id = feedback::ensure_install_id(&dir).unwrap();
        let server = MockServer::start();
        feedback::write_crash_marker(&dir, &marker()).unwrap();
        window
            .update(visual, |shell, _, cx| {
                shell.feedback_data_dir = dir.clone();
                shell.feedback_url_override = Some(server.url.clone());
                shell.workspace.preferences.voluntary_reports = true;
                shell.apply_preferences(cx);
                shell.prompt_pending_crash(cx);
            })
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("report-dialog").is_some());
        click(visual, "report-send");
        assert!(
            wait_until(visual, window, |shell, cx| {
                shell.feedback_dialog.as_ref().is_some_and(|(dialog, _)| {
                    matches!(dialog.read(cx).outcome.clone(), Some(Ok(_)))
                })
            }),
            "crash report should be accepted"
        );
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("report-success").is_some());
        assert!(!feedback::crash_marker_path(&dir).exists());
        let requests = server.finish();
        assert_eq!(requests.len(), 1, "exactly one POST");
        let (head, body) = requests[0].split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("POST "), "{head}");
        let body: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(body["schema"], 1);
        assert_eq!(body["kind"], "crash");
        assert_eq!(body["install_id"], expected_id);
        assert_eq!(body["details"]["crash"]["message"], "boom");
        assert_eq!(body["details"]["crash"]["backtrace"], "backtrace line");
        assert_eq!(body["details"]["crash"]["log_tail"], "log line");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn sidebar_feedback_button_opens_the_dialog(cx: &mut TestAppContext) {
        let (window, _, _) = crate::shell::tests::window(cx);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        let dir = temp_dir("entry");
        window
            .update(visual, |shell, _, _| {
                shell.feedback_data_dir = dir.clone();
            })
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        let bounds = visual
            .debug_bounds("icon-rail-feedback")
            .or_else(|| visual.debug_bounds("rail-feedback"))
            .expect("send feedback is visible in the sidebar footer without opening Settings");
        visual.simulate_click(bounds.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(
            window
                .read_with(visual, |shell, _| shell.feedback_dialog.is_some())
                .unwrap()
        );
        assert!(visual.debug_bounds("report-dialog").is_some());
        assert!(visual.debug_bounds("report-summary").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
