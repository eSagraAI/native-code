//! DiagnosticsPage: persistent log location, log actions and the redacted
//! support summary.
use crate::{
    app_log,
    settings::{
        SettingsEvent, SettingsView,
        widgets::{Tone, notice, secondary_button, titled},
    },
};
use gpui::{AnyElement, Context, prelude::*};

impl SettingsView {
    pub(super) fn diagnostics_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let dir = app_log::log_dir();
        let current = app_log::current_log_path();
        let latest = self.latest_log();
        let latest_label = latest.as_deref().unwrap_or(&current).display().to_string();
        let copied = self.diagnostics_copied;

        let open_folder = secondary_button("diagnostics-open-folder", "Open folder", false, false)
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
        let open_log = secondary_button("diagnostics-open-log", "Open", false, latest.is_none())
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
            if copied { "Copied" } else { "Copy summary" },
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

        let report_problem = secondary_button(
            "diagnostics-report-problem",
            "Report a problem",
            false,
            false,
        )
        .debug_selector(|| "diagnostics-report-problem".into())
        .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::SendFeedback)))
        .into_any_element();

        let logs = vec![
            self.row(
                Some("diagnostics-report"),
                true,
                titled(
                    "Report a problem",
                    "Opens the feedback dialog. Logs are never attached automatically; you review and edit everything before Send.",
                ),
                None,
                vec![report_problem],
            ),
            self.row(
                Some("diagnostics-folder"),
                false,
                titled("Log folder", dir.display().to_string()),
                None,
                vec![open_folder],
            ),
            self.row(
                Some("diagnostics-current"),
                false,
                titled("Latest log", latest_label),
                None,
                vec![open_log],
            ),
            self.row(
                Some("diagnostics-summary"),
                false,
                titled(
                    "Diagnostic summary",
                    "Version, OS, logger state and the last log lines.",
                ),
                Some("Ready to paste into a bug report.".into()),
                vec![copy_summary],
            ),
        ];
        let mut page = Vec::new();
        if let Some(feedback) = &self.diagnostics_feedback {
            page.push(notice(
                "diagnostics-feedback",
                Tone::Bad,
                feedback.clone(),
                None,
            ));
        }
        page.push(self.group(
            Some("diagnostics-logs"),
            true,
            titled(
                "Logs",
                "Tokens, keys, passwords and cookies are redacted. Files rotate at 5 MB; the 5 newest stay.",
            ),
            Some("Kept on this PC, never uploaded.".into()),
            None,
            logs,
        ));
        page
    }
}
