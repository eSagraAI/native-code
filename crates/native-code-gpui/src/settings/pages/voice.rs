//! Settings → Voice: on-device dictation with TinyASR, speech packs and
//! download/storage management. All downloads run on a worker thread and
//! verify pinned SHA-256 digests before installing.
use super::keybindings::BINDINGS;
use crate::settings::{
    SettingsView,
    widgets::{Tone, note, notice, primary_button, secondary_button, titled},
};
use crate::theme::*;
use gpui::{AnyElement, Context, SharedString, Task, div, prelude::*, px};
use native_code_core::stt::{self, DownloadProgress, SttPaths, SttStatus};
use std::sync::atomic::AtomicBool;

#[derive(Clone, Debug)]
pub(crate) struct VoiceDownload {
    pub label: String,
    pub downloaded: u64,
    pub total: u64,
}

#[derive(Default)]
pub(crate) struct VoiceState {
    pub loaded: bool,
    pub status: Option<SttStatus>,
    pub download: Option<VoiceDownload>,
    pub error: Option<String>,
    pub task: Option<Task<()>>,
}

enum VoiceMessage {
    Progress(DownloadProgress),
    Done(Result<(), stt::SttError>),
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    let value = bytes as f64;
    if value >= MIB {
        format!("{:.1} MiB", value / MIB)
    } else if value >= KIB {
        format!("{:.0} KiB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Friendly pack name and download size for selects.
fn pack_option_label(pack: &stt::SpeechPack) -> String {
    format!(
        "{} · {:.0} MB",
        pack.label,
        pack.gz_size as f64 / (1024.0 * 1024.0)
    )
}

impl SettingsView {
    fn voice_paths(&self) -> Option<SttPaths> {
        self.runtime_data_dir.clone().map(SttPaths::new)
    }

    pub(crate) fn refresh_voice(&mut self, cx: &mut Context<Self>) {
        self.voice.status = self.voice_paths().map(|paths| stt::status(&paths));
        self.voice.loaded = true;
        cx.notify();
    }

    fn apply_voice_message(&mut self, message: VoiceMessage, cx: &mut Context<Self>) {
        match message {
            VoiceMessage::Progress(progress) => {
                if let Some(download) = self.voice.download.as_mut() {
                    download.label = format!("{} · {}", progress.label, progress.file);
                    download.downloaded = progress.downloaded;
                    download.total = progress.total;
                }
            }
            VoiceMessage::Done(result) => {
                self.voice.download = None;
                match result {
                    Ok(()) => {
                        self.voice.error = None;
                    }
                    Err(error) => {
                        self.voice.error = Some(error.user_message());
                    }
                }
                self.refresh_voice(cx);
            }
        }
        cx.notify();
    }

    fn start_voice_download(&mut self, pack_id: &'static str, cx: &mut Context<Self>) {
        if self.voice.download.is_some() {
            return;
        }
        let Some(paths) = self.voice_paths() else {
            self.voice.error = Some("The app data folder is unavailable.".into());
            cx.notify();
            return;
        };
        let (tx, rx) = async_channel::unbounded::<VoiceMessage>();
        let pack = pack_id.to_string();
        let label = stt::catalog::pack(pack_id)
            .map(|p| p.label.to_string())
            .unwrap_or_else(|| pack_id.to_string());
        let spawned = std::thread::Builder::new()
            .name("native-code-stt-download".into())
            .spawn(move || {
                let cancel = AtomicBool::new(false);
                let mut progress = |p: DownloadProgress| {
                    let _ = tx.try_send(VoiceMessage::Progress(p));
                };
                let result = stt::ensure_pack_ready(&paths, &pack, &mut progress, &cancel);
                let _ = tx.try_send(VoiceMessage::Done(result));
            });
        if let Err(error) = spawned {
            self.voice.error = Some(format!("Could not start the download: {error}"));
            cx.notify();
            return;
        }
        self.voice.error = None;
        self.voice.download = Some(VoiceDownload {
            label: format!("{label} · preparing…"),
            downloaded: 0,
            total: 0,
        });
        self.voice.task = Some(cx.spawn(async move |this, cx| {
            while let Ok(message) = rx.recv().await {
                let done = matches!(message, VoiceMessage::Done(_));
                if this
                    .update(cx, |this, cx| this.apply_voice_message(message, cx))
                    .is_err()
                {
                    break;
                }
                if done {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn delete_voice_pack(&mut self, pack_id: String, cx: &mut Context<Self>) {
        if self.voice.download.is_some() {
            return;
        }
        let Some(paths) = self.voice_paths() else {
            return;
        };
        match stt::delete_pack(&paths, &pack_id) {
            Ok(()) => self.voice.error = None,
            Err(error) => self.voice.error = Some(error.user_message()),
        }
        self.refresh_voice(cx);
    }

    fn delete_all_voice(&mut self, cx: &mut Context<Self>) {
        if self.voice.download.is_some() {
            return;
        }
        let Some(paths) = self.voice_paths() else {
            return;
        };
        match stt::delete_all(&paths) {
            Ok(()) => self.voice.error = None,
            Err(error) => self.voice.error = Some(error.user_message()),
        }
        self.refresh_voice(cx);
    }

    pub(super) fn voice_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.voice.loaded {
            self.refresh_voice(cx);
        }
        let mut page: Vec<AnyElement> = Vec::new();
        if let Some(error) = self.voice.error.clone() {
            page.push(notice("voice-error", Tone::Bad, error, None));
        }
        let Some(paths) = self.voice_paths() else {
            page.push(note("The app data folder is unavailable on this machine."));
            return page;
        };
        let status = self
            .voice
            .status
            .clone()
            .unwrap_or_else(|| stt::status(&paths));
        let p = self.prefs.clone();
        let active_pack =
            stt::catalog::pack(&p.dictation_pack).unwrap_or_else(stt::catalog::default_pack);
        let pack_installed = status.pack_installed(active_pack.id);
        let download = self.voice.download.clone();

        // Language choices: Auto plus the active pack's languages (and any
        // other installed pack, so switching models keeps the selection).
        let mut languages: Vec<&'static str> = active_pack.languages.to_vec();
        for pack in stt::catalog::PACKS
            .iter()
            .filter(|pack| status.pack_installed(pack.id))
        {
            for lang in pack.languages {
                if !languages.contains(lang) {
                    languages.push(lang);
                }
            }
        }
        let mut language_options = vec![(
            "auto".to_string(),
            SharedString::from("Detect automatically"),
            None,
        )];
        for lang in &languages {
            language_options.push((
                (*lang).to_string(),
                SharedString::from(stt::language_name(lang)),
                None,
            ));
        }
        let language = if p.dictation_language == "auto"
            || languages.contains(&p.dictation_language.as_str())
        {
            p.dictation_language.clone()
        } else {
            "auto".into()
        };
        let language_select = self.select(
            "dictation-language",
            "Dictation language",
            &language,
            language_options,
            Some(210.),
            cx,
            |this, value, cx| this.update(cx, |p| p.dictation_language = value),
        );
        let dictation_rows = vec![
            self.toggle_row(
                "dictation",
                true,
                "Dictation",
                Some("On-device speech-to-text in the composer (TinyASR, Apache-2.0)."),
                p.dictation,
                cx,
                |p, on| p.dictation = on,
            ),
            self.row(
                Some("dictation-language"),
                false,
                "Language",
                Some("Auto uses tinylid on this PC to pick a language from the pack.".into()),
                vec![language_select],
            ),
        ];
        page.push(self.group(None, true, "Dictation", None, None, dictation_rows));

        // Speech pack selector + download/delete.
        let choices: Vec<_> = stt::catalog::PACKS
            .iter()
            .map(|pack| {
                (
                    pack.id.to_string(),
                    SharedString::from(pack_option_label(pack)),
                    None,
                )
            })
            .collect();
        let pack_select = self.select(
            "dictation-pack",
            "Speech pack",
            active_pack.id,
            choices,
            Some(320.),
            cx,
            |this, value, cx| {
                this.update(cx, |p| {
                    if let Some(pack) = stt::catalog::pack(&value)
                        && p.dictation_language != "auto"
                        && !pack.languages.contains(&p.dictation_language.as_str())
                    {
                        p.dictation_language = "auto".into();
                    }
                    p.dictation_pack = value;
                });
            },
        );
        let mut pack_controls: Vec<AnyElement> = vec![pack_select];
        if let Some(download) = download.as_ref() {
            let percent = if download.total > 0 {
                (download.downloaded as f64 / download.total as f64 * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            let label = format!("{} · {percent:.0}%", download.label);
            pack_controls.push(
                div()
                    .debug_selector(|| "voice-download-state".into())
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(content(0.65))
                            .child(label),
                    )
                    .child(
                        div()
                            .w(px(180.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(content(0.12))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(px(180.0 * percent as f32 / 100.0))
                                    .bg(accent_color())
                                    .rounded_full(),
                            ),
                    )
                    .into_any_element(),
            );
        } else if pack_installed {
            pack_controls.push(
                div()
                    .text_size(px(12.))
                    .text_color(content(0.55))
                    .child(format!(
                        "Installed · {}",
                        format_bytes(status.pack(active_pack.id).map_or(0, |p| p.bytes))
                    ))
                    .into_any_element(),
            );
            let id = active_pack.id.to_string();
            pack_controls.push(
                secondary_button("voice-pack-delete", "Delete", true, false)
                    .debug_selector(|| "voice-pack-delete".into())
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.delete_voice_pack(id.clone(), cx)),
                    )
                    .into_any_element(),
            );
        } else {
            let id = active_pack.id;
            pack_controls.push(
                primary_button(
                    "voice-pack-download",
                    format!(
                        "Download ({:.0} MB)",
                        active_pack.gz_size as f64 / 1_048_576.0
                    ),
                    false,
                )
                .debug_selector(|| "voice-pack-download".into())
                .on_click(cx.listener(move |this, _, _, cx| this.start_voice_download(id, cx)))
                .into_any_element(),
            );
        }
        let mut model_rows =
            vec![
                self.row(
                    Some("dictation-pack"),
                    true,
                    "Speech pack",
                    Some(
                        "TinyASR INT4 model, verified by SHA-256 and kept offline once downloaded."
                            .into(),
                    ),
                    pack_controls,
                ),
            ];
        for shared in catalog_shared_rows(&status) {
            model_rows.push(self.row(
                None,
                false,
                shared.label,
                Some(shared.description.into()),
                vec![
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.55))
                        .child(shared.status)
                        .into_any_element(),
                ],
            ));
        }
        let total = format_bytes(status.total_bytes);
        model_rows.push(self.row(
            Some("dictation-storage"),
            false,
            "Storage",
            Some("Models live in the app data folder under stt/models.".into()),
            vec![
                div()
                    .text_size(px(12.))
                    .text_color(content(0.55))
                    .child(if status.total_bytes > 0 {
                        format!("{total} on disk")
                    } else {
                        "No models on disk".into()
                    })
                    .into_any_element(),
                secondary_button("voice-delete-all", "Delete all", true, status.total_bytes == 0)
                    .debug_selector(|| "voice-delete-all".into())
                    .on_click(cx.listener(|this, _, _, cx| this.delete_all_voice(cx)))
                    .into_any_element(),
            ],
        ));
        page.push(self.group(None, false, "Speech models", None, None, model_rows));

        if let Some(binding) = BINDINGS
            .iter()
            .find(|r| r.command == "Chat: Toggle Dictation")
            .copied()
        {
            let shortcut = div()
                .h(px(42.))
                .child(self.shortcut_row(binding, cx))
                .into_any_element();
            page.push(self.group(
                None,
                false,
                titled(
                    "Shortcut",
                    "Click the keys to rebind; Delete turns it off, Escape cancels.",
                ),
                None,
                None,
                vec![shortcut],
            ));
        }
        page.push(note(
            "Speech recognition runs locally with TinyASR (Apache-2.0) and Silero VAD (MIT). Audio never leaves this computer. Models were trained primarily on YODAS v3 (CC BY 3.0).",
        ));
        page
    }
}

struct SharedRow {
    label: &'static str,
    description: &'static str,
    status: String,
}

fn catalog_shared_rows(status: &SttStatus) -> Vec<SharedRow> {
    status
        .shared
        .iter()
        .map(|shared| SharedRow {
            label: shared.label,
            description: shared.description,
            status: if shared.installed {
                format!("Installed · {}", format_bytes(shared.bytes))
            } else {
                format!(
                    "Downloads with the pack ({})",
                    format_bytes(shared.download_size)
                )
            },
        })
        .collect()
}
