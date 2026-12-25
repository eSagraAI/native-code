//! DiagnosticsPage: persistent log location, log actions and the redacted
//! support summary.
use crate::{
    app_log,
    settings::{
        SettingsView,
        widgets::{note, secondary_button},
    },
};
use gpui::{AnyElement, Context, prelude::*};

impl SettingsView {
    pub(super) fn diagnostics_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let dir = app_log::log_dir();
        let current = app_log::current_log_path();
        let latest = app_log::latest_log_path();
        let latest_label = latest.as_deref().unwrap_or(&current).display().to_string();
        let copied = self.diagnostics_copied;

        let open_folder =
            secondary_button("diagnostics-open-folder", "Open logs folder", false, false)
                .debug_selector(|| "diagnostics-open-folder".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    match crate::app_log::ensure_log_dir() {
                        Ok(dir) => {
                            cx.open_with_system(&dir);
                            this.diagnostics_feedback = None;
                        }
                        Err(error) => {
                            log::error!("Could not create the logs folder: {error}");
                            this.diagnostics_feedback = Some(error);
                        }
                    }
                    cx.notify();
                }))
                .into_any_element();
        let open_log = secondary_button(
            "diagnostics-open-log",
            "Open latest log",
            false,
            latest.is_none(),
        )
        .debug_selector(|| "diagnostics-open-log".into())
        .on_click(cx.listener(|this, _, _, cx| {
            match crate::app_log::latest_log_path() {
                Some(path) => {
                    cx.open_with_system(&path);
                    this.diagnostics_feedback = None;
                }
                None => {
                    this.diagnostics_feedback = Some("No log file exists yet.".into());
                }
            }
            cx.notify();
        }))
        .into_any_element();
        let copy_summary = secondary_button(
            "diagnostics-copy-summary",
            if copied {
                "Copied"
            } else {
                "Copy diagnostic summary"
            },
            false,
            false,
        )
        .debug_selector(|| "diagnostics-copy-summary".into())
        .on_click(cx.listener(|this, _, _, cx| {
            let summary = crate::app_log::diagnostic_summary();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(summary));
            this.diagnostics_copied = true;
            this.diagnostics_feedback = None;
            cx.notify();
        }))
        .into_any_element();

        let mut logs = vec![
            self.row(
                Some("diagnostics-folder"),
                true,
                "Log folder",
                Some(dir.display().to_string().into()),
                vec![open_folder],
            ),
            self.row(
                Some("diagnostics-current"),
                false,
                "Latest log",
                Some(latest_label.into()),
                vec![open_log],
            ),
            self.row(
                Some("diagnostics-summary"),
                false,
                "Diagnostic summary",
                Some("Version, OS, logger state and the last redacted log lines.".into()),
                vec![copy_summary],
            ),
            note(
                "Logs redact tokens, API keys, passwords, cookies and Authorization headers. \
                 Files rotate at 5 MB and keep the 5 newest.",
            ),
        ];
        if let Some(feedback) = &self.diagnostics_feedback {
            logs.push(note(feedback.clone()));
        }
        vec![self.group(
            Some("diagnostics-logs"),
            true,
            "Diagnostic logs",
            Some("Stored in the app data folder; never uploaded.".into()),
            None,
            logs,
        )]
    }
}
