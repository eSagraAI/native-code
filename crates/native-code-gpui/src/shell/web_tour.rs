//! Photographs the chat's native cards on isolated fixtures, in dark and light
//! at 1600 and 860 px:
//! `NATIVE_CODE_WEB_TOUR=<folder> native-code --dev-data --web-fixture` visits
//! the web threads and `NATIVE_CODE_JOBS_TOUR=<folder> … --jobs-fixture` the
//! background job, launched thread and split search ones. Each screen leaves
//! `<theme>-<width>-<page>.ready`; removing the file moves on so a script can
//! save one screenshot per screen. `NATIVE_CODE_WEB_TOUR_LOOK` limits themes
//! and widths.
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};
use std::time::Duration;

type Page = (&'static str, &'static str);
const WEB_PAGES: [Page; 6] = [
    ("Web · Search results", "search"),
    ("Web · Page read", "fetch"),
    ("Web · Empty and error", "states"),
    ("Web · Loading and guide", "guide"),
    ("Web · Grouped searches", "grouped"),
    ("Web · Grouped states", "grouped-states"),
];
const JOB_PAGES: [Page; 5] = [
    ("Jobs · Results", "results"),
    ("Jobs · Results", "results-open"),
    ("Jobs · Running", "running"),
    ("Threads · Steered", "steered"),
    ("Web · Split searches", "searches"),
];

fn tour_folder(name: &str) -> Option<std::path::PathBuf> {
    std::env::var_os(name)
        .filter(|path| !path.is_empty())
        .map(Into::into)
}

impl Shell {
    pub(crate) fn perf_web(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (folder, pages): (_, &'static [Page]) =
            if let Some(folder) = tour_folder("NATIVE_CODE_WEB_TOUR") {
                (folder, &WEB_PAGES)
            } else if let Some(folder) = tour_folder("NATIVE_CODE_JOBS_TOUR") {
                (folder, &JOB_PAGES)
            } else {
                return;
            };
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = tour(&this, cx, &folder, pages).await;
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
    }

    /// Live states a saved fixture cannot hold: tasks still running, a
    /// launched thread at work and an open job.
    fn stage_page(&mut self, id: i64, page: &str, cx: &mut Context<Self>) {
        let Some(chat) = self.bot_session_entity(id) else {
            return;
        };
        chat.update(cx, |chat, cx| match page {
            "running" => chat.fixture_running_jobs(cx),
            "results-open" => {
                let failed = chat
                    .transcript
                    .read(cx)
                    .source_rows()
                    .len()
                    .saturating_sub(3);
                chat.open_worker_detail(failed, cx);
            }
            "steered" => chat.transcript.update(cx, |transcript, cx| {
                let now = native_code_core::time::now_ms();
                let views = transcript
                    .launch_ids()
                    .into_iter()
                    .map(|id| {
                        let view = crate::transcript::LaunchView {
                            title: "Performance: remaining audit checklist (items 4, 10 and 12)"
                                .into(),
                            state: "working",
                            harness: "codex".into(),
                            cwd: "/work/native-code".into(),
                            model: "GPT-6".into(),
                            started_at: Some(now - 2_079_000),
                            bot_name: Some("Leader".into()),
                            bot_mascot: Some("cat".into()),
                            bot_color: Some(0x8b63e9),
                            ..Default::default()
                        };
                        (id, view)
                    })
                    .collect();
                transcript.set_launches(views, cx);
            }),
            _ => {}
        });
    }
}

async fn tour(
    shell: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    folder: &std::path::Path,
    pages: &[Page],
) -> Option<()> {
    let look = std::env::var("NATIVE_CODE_WEB_TOUR_LOOK").unwrap_or_default();
    let wants = |name: &str| {
        look.is_empty()
            || look
                .split(',')
                .any(|item| item.trim().eq_ignore_ascii_case(name))
    };
    let themes: Vec<&str> = ["dark", "light"]
        .into_iter()
        .filter(|name| wants(name))
        .collect();
    let widths: Vec<(&str, f32)> = [("1600", 1600.), ("860", 860.)]
        .into_iter()
        .filter(|(name, _)| wants(name))
        .collect();
    for theme in &themes {
        for (width_name, width) in &widths {
            shell
                .update_in(cx, |shell, window, cx| {
                    shell.error = None;
                    shell.workspace.preferences.theme = (*theme).into();
                    shell.apply_preferences(cx);
                    let height = window.viewport_size().height.max(px(1050.));
                    window.resize(gpui::size(px(*width), height));
                    cx.notify();
                })
                .ok()?;
            for &(title, page) in pages {
                let id = shell
                    .update(cx, |shell, _| {
                        shell
                            .session_summaries
                            .values()
                            .find(|session| session.title == title)
                            .map(|session| session.id)
                    })
                    .ok()
                    .flatten()?;
                shell
                    .update_in(cx, |shell, window, cx| {
                        shell.activate_session(id, window, cx);
                        shell.error = None;
                        cx.notify();
                    })
                    .ok()?;
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                shell
                    .update(cx, |shell, cx| shell.stage_page(id, page, cx))
                    .ok()?;
                cx.background_executor()
                    .timer(Duration::from_millis(800))
                    .await;
                let ready = folder.join(format!("{theme}-{width_name}-{page}.ready"));
                std::fs::write(&ready, "").ok()?;
                for _ in 0..200 {
                    if !ready.exists() {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                }
            }
        }
    }
    Some(())
}
