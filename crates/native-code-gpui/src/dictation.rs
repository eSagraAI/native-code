//! Composer dictation UI controller: drives TinyASR capture/transcription on
//! a worker thread, model downloads with progress, live partials and insertion
//! into the composer without sending the message.
use crate::conversation::Conversation;
use crate::theme::{accent_color, content, icon};
use gpui::{AnyElement, App, Context, Role, Task, div, prelude::*, px};
use native_code_core::stt::{
    self, DictationConfig, DictationEvent, DictationHandle, DictationPhase, DownloadProgress,
    SttError, SttPaths,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum DictationUi {
    #[default]
    Idle,
    Starting,
    Recording,
    Transcribing,
    Downloading {
        label: String,
        downloaded: u64,
        total: u64,
    },
    Error(String),
}

impl DictationUi {
    pub(crate) fn is_active(&self) -> bool {
        matches!(
            self,
            DictationUi::Starting
                | DictationUi::Recording
                | DictationUi::Transcribing
                | DictationUi::Downloading { .. }
        )
    }
}

#[derive(Default)]
pub(crate) struct DictationState {
    pub ui: DictationUi,
    pub partial: String,
    pub notice: Option<String>,
    pub language: Option<String>,
    control: Option<Arc<stt::DictationControl>>,
    task: Option<Task<()>>,
    download_cancel: Option<Arc<AtomicBool>>,
    download_task: Option<Task<()>>,
    generation: u64,
}

impl DictationState {
    pub(crate) fn cancel_silently(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(control) = self.control.take() {
            control.cancel();
        }
        if let Some(cancel) = self.download_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.task = None;
        self.download_task = None;
        self.ui = DictationUi::Idle;
    }

    /// Icon and accessible label of the composer microphone button.
    pub(crate) fn button_face(&self) -> (&'static str, &'static str, bool) {
        match &self.ui {
            DictationUi::Idle => ("microphone", "Dictate with your voice", false),
            DictationUi::Starting | DictationUi::Recording => ("square", "Stop dictation", true),
            DictationUi::Transcribing => ("loader", "Transcribing… (Esc to cancel)", true),
            DictationUi::Downloading { .. } => (
                "loader",
                "Downloading speech models… (click to cancel)",
                true,
            ),
            DictationUi::Error(_) => ("microphone", "Retry dictation", false),
        }
    }
}

enum DictDownloadMessage {
    Progress(DownloadProgress),
    Done(Result<(), SttError>),
}

fn format_percent(downloaded: u64, total: u64) -> String {
    if total == 0 {
        return String::new();
    }
    format!(
        "{:.0}%",
        (downloaded as f64 / total as f64 * 100.0).clamp(0.0, 100.0)
    )
}

impl Conversation {
    fn dictation_prefs(cx: &App) -> (bool, String, String) {
        match cx.try_global::<crate::settings::Preferences>() {
            Some(prefs) => (
                prefs.dictation,
                prefs.dictation_pack.clone(),
                prefs.dictation_language.clone(),
            ),
            None => (true, stt::DEFAULT_PACK.into(), "auto".into()),
        }
    }

    fn dictation_paths(&self) -> SttPaths {
        SttPaths::new(self.data_folder().unwrap_or_else(crate::data_dir))
    }

    pub(crate) fn dictation_active(&self) -> bool {
        self.dictation.ui.is_active()
    }

    pub(crate) fn toggle_dictation(&mut self, cx: &mut Context<Self>) {
        let (enabled, _, _) = Self::dictation_prefs(cx);
        if !enabled {
            self.dictation.notice = Some(
                "Dictation is off. Enable it in Settings → Voice to use the microphone.".into(),
            );
            cx.notify();
            return;
        }
        match self.dictation.ui.clone() {
            DictationUi::Idle | DictationUi::Error(_) => {
                self.dictation.notice = None;
                self.begin_dictation(cx);
            }
            DictationUi::Starting | DictationUi::Recording => self.stop_dictation(cx),
            DictationUi::Transcribing => {}
            DictationUi::Downloading { .. } => self.cancel_dictation(cx),
        }
    }

    fn begin_dictation(&mut self, cx: &mut Context<Self>) {
        let paths = self.dictation_paths();
        let (_, pack_pref, _) = Self::dictation_prefs(cx);
        let pack = if stt::catalog::pack(&pack_pref).is_some() {
            pack_pref
        } else {
            stt::DEFAULT_PACK.into()
        };
        if stt::missing_models(&paths, &pack).is_empty() {
            self.start_dictation_session(cx);
        } else {
            self.start_dictation_download(paths, pack, cx);
        }
    }

    fn start_dictation_session(&mut self, cx: &mut Context<Self>) {
        let paths = self.dictation_paths();
        let (enabled, pack_pref, language_pref) = Self::dictation_prefs(cx);
        if !enabled {
            return;
        }
        let pack = if stt::catalog::pack(&pack_pref).is_some() {
            pack_pref
        } else {
            stt::DEFAULT_PACK.into()
        };
        let pack_def = stt::catalog::pack(&pack);
        let language = {
            let trimmed = language_pref.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
                None
            } else {
                Some(trimmed.to_string())
            }
        };
        let preferred = pack_def.and_then(|def| {
            if def.languages.contains(&"en") {
                Some("en".to_string())
            } else {
                def.languages.first().map(|l| (*l).to_string())
            }
        });
        let config = DictationConfig {
            paths,
            pack,
            language,
            preferred_language: preferred,
            threads: stt::default_threads(),
            auto_stop: true,
            max_seconds: 120.0,
        };
        match stt::start_dictation(config) {
            Ok(DictationHandle { events, control }) => {
                self.dictation.control = Some(control);
                self.dictation.ui = DictationUi::Starting;
                self.dictation.partial.clear();
                self.dictation.notice = None;
                self.dictation.generation = self.dictation.generation.wrapping_add(1);
                let generation = self.dictation.generation;
                self.dictation.task = Some(cx.spawn(async move |this, cx| {
                    while let Ok(event) = events.recv().await {
                        let final_event = matches!(
                            event,
                            DictationEvent::Final { .. } | DictationEvent::Error(_)
                        );
                        let applied = this
                            .update(cx, |this, cx| {
                                if this.dictation.generation != generation {
                                    return false;
                                }
                                this.apply_dictation_event(event, cx);
                                true
                            })
                            .unwrap_or(false);
                        if !applied || final_event {
                            break;
                        }
                    }
                }));
            }
            Err(error) => {
                self.dictation.control = None;
                self.dictation.ui = DictationUi::Error(error.user_message());
            }
        }
        cx.notify();
    }

    fn start_dictation_download(&mut self, paths: SttPaths, pack: String, cx: &mut Context<Self>) {
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let (tx, rx) = async_channel::unbounded::<DictDownloadMessage>();
        let worker_pack = pack.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("native-code-stt-download".into())
            .spawn(move || {
                let mut progress = |p: DownloadProgress| {
                    let _ = tx.try_send(DictDownloadMessage::Progress(p));
                };
                let result =
                    stt::ensure_pack_ready(&paths, &worker_pack, &mut progress, &worker_cancel);
                let _ = tx.try_send(DictDownloadMessage::Done(result));
            })
        {
            self.dictation.ui = DictationUi::Error(format!(
                "Could not start the speech model download: {error}"
            ));
            cx.notify();
            return;
        }
        self.dictation.download_cancel = Some(cancel);
        self.dictation.notice = None;
        self.dictation.partial.clear();
        self.dictation.ui = DictationUi::Downloading {
            label: "Preparing speech models…".into(),
            downloaded: 0,
            total: 0,
        };
        self.dictation.generation = self.dictation.generation.wrapping_add(1);
        let generation = self.dictation.generation;
        let _ = pack;
        self.dictation.download_task = Some(cx.spawn(async move |this, cx| {
            while let Ok(message) = rx.recv().await {
                let done = matches!(message, DictDownloadMessage::Done(_));
                let applied = this
                    .update(cx, |this, cx| {
                        if this.dictation.generation != generation {
                            return false;
                        }
                        match message {
                            DictDownloadMessage::Progress(progress) => {
                                this.dictation.ui = DictationUi::Downloading {
                                    label: if progress.total > 0 {
                                        format!(
                                            "Downloading speech models · {} ({})",
                                            progress.file,
                                            format_percent(progress.downloaded, progress.total)
                                        )
                                    } else {
                                        format!("Downloading speech models · {}", progress.file)
                                    },
                                    downloaded: progress.downloaded,
                                    total: progress.total,
                                };
                                cx.notify();
                            }
                            DictDownloadMessage::Done(result) => {
                                this.dictation.download_cancel = None;
                                this.dictation.download_task = None;
                                match result {
                                    Ok(()) => {
                                        this.dictation.ui = DictationUi::Idle;
                                        this.start_dictation_session(cx);
                                    }
                                    Err(SttError::Cancelled) => {
                                        this.dictation.ui = DictationUi::Idle;
                                    }
                                    Err(error) => {
                                        this.dictation.ui =
                                            DictationUi::Error(error.user_message());
                                    }
                                }
                            }
                        }
                        true
                    })
                    .unwrap_or(false);
                if !applied || done {
                    break;
                }
            }
        }));
        cx.notify();
    }

    pub(crate) fn stop_dictation(&mut self, cx: &mut Context<Self>) {
        if let Some(control) = self.dictation.control.as_ref() {
            control.stop();
            self.dictation.ui = DictationUi::Transcribing;
            cx.notify();
        }
    }

    pub(crate) fn cancel_dictation(&mut self, cx: &mut Context<Self>) {
        self.dictation.cancel_silently();
        self.dictation.partial.clear();
        self.dictation.notice = None;
        cx.notify();
    }

    /// Apply one event from the dictation worker. Called from the async
    /// receiver task (and from tests without touching the microphone).
    pub(crate) fn apply_dictation_event(&mut self, event: DictationEvent, cx: &mut Context<Self>) {
        match event {
            DictationEvent::Phase(DictationPhase::Starting) => {
                self.dictation.ui = DictationUi::Starting;
            }
            DictationEvent::Phase(DictationPhase::Listening) => {
                self.dictation.ui = DictationUi::Recording;
                self.dictation.notice = None;
            }
            DictationEvent::Phase(DictationPhase::Transcribing) => {
                self.dictation.ui = DictationUi::Transcribing;
            }
            DictationEvent::Partial(text) => {
                self.dictation.partial = text;
            }
            DictationEvent::Final { text, language } => {
                self.dictation.control = None;
                self.dictation.ui = DictationUi::Idle;
                self.dictation.partial.clear();
                self.dictation.language = Some(language);
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    self.dictation.notice = Some("No speech detected.".into());
                } else {
                    self.dictation.notice = None;
                    let text = trimmed.to_string();
                    self.input
                        .update(cx, |input, cx| input.insert_dictated_text(&text, cx));
                }
            }
            DictationEvent::Error(error) => {
                self.dictation.control = None;
                self.dictation.ui = DictationUi::Error(error.user_message());
                self.dictation.partial.clear();
            }
        }
        cx.notify();
    }

    pub(crate) fn dismiss_dictation_notice(&mut self, cx: &mut Context<Self>) {
        self.dictation.notice = None;
        cx.notify();
    }

    /// The live status strip inside the composer (recording/partial/
    /// transcribing/downloading/error/no-speech).
    pub(crate) fn dictation_status(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ui = self.dictation.ui.clone();
        let notice = self.dictation.notice.clone();
        if matches!(ui, DictationUi::Idle) && notice.is_none() {
            return None;
        }
        let partial = self.dictation.partial.clone();
        let reduce_motion = cx.reduce_motion();
        let (icon_path, icon_tone, title, detail): (&'static str, gpui::Hsla, String, String) =
            match &ui {
                DictationUi::Idle => ("alert-circle", content(0.5), String::new(), String::new()),
                DictationUi::Starting => (
                    "loader",
                    accent_color(),
                    "Opening microphone…".into(),
                    String::new(),
                ),
                DictationUi::Recording => (
                    "microphone",
                    accent_color(),
                    "Listening…".into(),
                    if partial.is_empty() {
                        "Speak now · click the mic or press Esc to stop".into()
                    } else {
                        partial.clone()
                    },
                ),
                DictationUi::Transcribing => (
                    "loader",
                    accent_color(),
                    "Transcribing on this PC…".into(),
                    if partial.is_empty() {
                        String::new()
                    } else {
                        partial.clone()
                    },
                ),
                DictationUi::Downloading {
                    label,
                    downloaded,
                    total,
                } => (
                    "loader",
                    accent_color(),
                    label.clone(),
                    if *total > 0 {
                        format!("{} downloaded", format_bytes(*downloaded, *total))
                    } else {
                        String::new()
                    },
                ),
                DictationUi::Error(message) => (
                    "alert-circle",
                    content(0.85),
                    message.clone(),
                    String::new(),
                ),
            };
        let title = if matches!(ui, DictationUi::Idle) {
            notice.clone().unwrap_or_default()
        } else {
            title
        };
        let is_error = matches!(ui, DictationUi::Error(_)) || notice.is_some();
        let recording = matches!(ui, DictationUi::Recording);
        let mut row = div()
            .id("composer-dictation-status")
            .debug_selector(|| "composer-dictation-status".into())
            .role(Role::Status)
            .aria_label(title.clone())
            .px_3()
            .pt(px(8.))
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(12.))
            .text_color(content(0.75))
            .child(
                icon(icon_path, 14.)
                    .text_color(icon_tone)
                    .when(recording, |i| i.when(!reduce_motion, |i| i.opacity(0.9))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .text_color(if is_error {
                                content(0.9)
                            } else {
                                content(0.78)
                            })
                            .child(title),
                    )
                    .when(!detail.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(content(0.55))
                                .line_clamp(2)
                                .child(detail),
                        )
                    }),
            );
        if let DictationUi::Downloading {
            downloaded, total, ..
        } = &ui
        {
            let percent = if *total > 0 {
                (*downloaded as f32 / *total as f32).clamp(0., 1.)
            } else {
                0.
            };
            row = row.child(
                div()
                    .debug_selector(|| "composer-dictation-progress".into())
                    .w(px(86.))
                    .h(px(4.))
                    .rounded_full()
                    .bg(content(0.12))
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(px(86. * percent))
                            .rounded_full()
                            .bg(accent_color()),
                    ),
            );
        }
        if is_error || notice.is_some() {
            row = row.child(
                div()
                    .id("composer-dictation-dismiss")
                    .role(Role::Button)
                    .aria_label("Dismiss dictation message")
                    .cursor_pointer()
                    .rounded_md()
                    .p_1()
                    .hover(|s| s.bg(content(0.1)))
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss_dictation_notice(cx)))
                    .child(icon("close", 12.).text_color(content(0.5))),
            );
        } else if !matches!(ui, DictationUi::Idle) {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(10.5))
                    .text_color(content(0.35))
                    .child("Esc"),
            );
        }
        Some(row.into_any_element())
    }

    /// Microphone button for the composer toolbar.
    pub(crate) fn dictation_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let (icon_path, label, active) = self.dictation.button_face();
        let recording = matches!(
            self.dictation.ui,
            DictationUi::Recording | DictationUi::Starting
        );
        div()
            .id("composer-dictation")
            .debug_selector(|| "composer-dictation".into())
            .role(Role::Button)
            .aria_label(label)
            .aria_description("On-device dictation with TinyASR")
            .tab_index(0)
            .focus_visible(crate::primitives::focus_ring)
            .cursor_pointer()
            .flex_shrink_0()
            .h(px(26.))
            .w(px(26.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(if active {
                accent_color().opacity(0.2)
            } else {
                content(0.05)
            })
            .when(!active, |d| d.hover(|s| s.bg(content(0.12))))
            .when(active, |d| d.hover(|s| s.bg(accent_color().opacity(0.3))))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_dictation(cx)))
            .child(
                icon(icon_path, 14.)
                    .text_color(if active || recording {
                        accent_color()
                    } else {
                        content(0.6)
                    })
                    .when(active, |i| i.when(cx.reduce_motion(), |i| i.opacity(1.))),
            )
            .into_any_element()
    }
}

fn format_bytes(downloaded: u64, total: u64) -> String {
    let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
    if total > 0 {
        format!("{:.1} / {:.1} MiB", mb(downloaded), mb(total))
    } else {
        format!("{:.1} MiB", mb(downloaded))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_face_tracks_dictation_state() {
        let mut state = DictationState::default();
        assert_eq!(
            state.button_face(),
            ("microphone", "Dictate with your voice", false)
        );
        state.ui = DictationUi::Starting;
        assert_eq!(state.button_face(), ("square", "Stop dictation", true));
        state.ui = DictationUi::Recording;
        assert_eq!(state.button_face(), ("square", "Stop dictation", true));
        state.ui = DictationUi::Transcribing;
        let (icon_path, label, active) = state.button_face();
        assert_eq!(icon_path, "loader");
        assert!(label.starts_with("Transcribing"));
        assert!(active);
        state.ui = DictationUi::Downloading {
            label: "Downloading".into(),
            downloaded: 1,
            total: 2,
        };
        let (icon_path, label, active) = state.button_face();
        assert_eq!(icon_path, "loader");
        assert!(label.starts_with("Downloading"));
        assert!(active);
        state.ui = DictationUi::Error("denied".into());
        assert_eq!(
            state.button_face(),
            ("microphone", "Retry dictation", false)
        );
    }
}
