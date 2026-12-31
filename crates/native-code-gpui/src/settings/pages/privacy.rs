//! Settings → Privacy & feedback: the voluntary reports opt-in, the random
//! anonymous install id and the manual feedback entry point.
use crate::settings::{
    SettingsEvent, SettingsView,
    widgets::{note, secondary_button, titled},
};
use gpui::{AnyElement, Context, prelude::*};

impl SettingsView {
    pub(super) fn privacy_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let enabled = self.prefs.voluntary_reports;
        let toggle = self.toggle_row(
            "voluntary-reports",
            true,
            "Voluntary reports",
            Some(
                "Native Code never sends anything automatically. When enabled, you can send feedback and, after a crash, an optional report. You preview what is sent and only Send sends it. Toggling this never sends anything.",
            ),
            enabled,
            cx,
            |p, on| p.voluntary_reports = on,
        );
        let data_dir = self
            .runtime_data_dir
            .clone()
            .or_else(|| self.ctx.data_dir.clone());
        let install_id = self
            .privacy_install_id
            .get_or_insert_with(|| {
                data_dir
                    .as_deref()
                    .map(native_code_core::feedback::ensure_install_id)
                    .unwrap_or_else(|| {
                        Err("Available once the app data folder is configured.".into())
                    })
            })
            .clone();
        let id_row = match &install_id {
            Ok(id) => self.row(
                Some("install-id"),
                false,
                titled(
                    "Anonymous install ID",
                    "Random UUID generated on this PC. It is only included, in full, when you press Send.",
                ),
                Some(gpui::SharedString::from(id.clone())),
                vec![],
            ),
            Err(error) => self.row(
                Some("install-id"),
                false,
                "Anonymous install ID",
                Some(gpui::SharedString::from(error.clone())),
                vec![],
            ),
        };
        let send_feedback =
            secondary_button("feedback-from-settings", "Send feedback…", false, false)
                .debug_selector(|| "settings-send-feedback".into())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::SendFeedback)))
                .into_any_element();
        let crash_state = if enabled {
            "On: the next crash, if any, saves a sanitized marker on this PC and the next launch offers to send it. Nothing is sent unless you press Send report."
        } else {
            "Off: no crash marker is written and no crash prompt is shown. Stale markers are ignored and removed."
        };
        let rows = vec![
            toggle,
            self.row(
                Some("crash-reports-state"),
                false,
                "Crash reports",
                Some(crash_state.into()),
                vec![],
            ),
            id_row,
            self.row(
                Some("feedback-manual"),
                false,
                titled(
                    "Send feedback",
                    "Opens the feedback dialog. You see every field before sending; Send is always your click.",
                ),
                Some("Manual feedback never includes logs, files or account data.".into()),
                vec![send_feedback],
            ),
        ];
        let mut page = Vec::new();
        page.push(self.group(
            Some("privacy-reports"),
            true,
            titled(
                "Voluntary reports",
                "Everything here is optional and off by default.",
            ),
            Some("Nothing leaves this PC unless you press Send.".into()),
            None,
            rows,
        ));
        page.push(self.lead(vec![note(
            "No automatic telemetry: there are no background pings, no usage uploads and no crash uploads. Website analytics on zeryn.pro are self-hosted, cookieless and aggregate only; see docs/PRIVACY.md.",
        )]));
        page
    }
}
