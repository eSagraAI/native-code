//! Photographs the native web cards on isolated fixtures:
//! `NATIVE_CODE_WEB_TOUR=<folder> native-code --dev-data --web-fixture` visits
//! every web fixture thread in dark/light at 1600/860 px and leaves
//! `<theme>-<width>-<page>.ready`; removing the file moves on so a script can
//! save one screenshot per screen.
use super::*;
use gpui::{AsyncWindowContext, WeakEntity};
use std::time::Duration;

const PAGES: [(&str, &str); 6] = [
    ("Web · Search results", "search"),
    ("Web · Page read", "fetch"),
    ("Web · Empty and error", "states"),
    ("Web · Loading and guide", "guide"),
    ("Web · Grouped searches", "grouped"),
    ("Web · Grouped states", "grouped-states"),
];

fn tour_folder() -> Option<std::path::PathBuf> {
    std::env::var_os("NATIVE_CODE_WEB_TOUR")
        .filter(|path| !path.is_empty())
        .map(Into::into)
}

impl Shell {
    pub(crate) fn perf_web(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = tour_folder() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = tour(&this, cx, &folder).await;
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
    }
}

async fn tour(
    shell: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    folder: &std::path::Path,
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
            for (title, page) in PAGES {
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
