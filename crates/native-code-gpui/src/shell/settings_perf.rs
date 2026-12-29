//! Profiles Settings without a mouse or a keyboard: launched on isolated data
//! with `NATIVE_CODE_PERF_SETTINGS=<file>`, the window opens and closes
//! Settings, visits every page, moves the pointer, scrolls, types in the
//! search and resizes, then writes one line per phase and quits.
//! `scripts/perf/settings-run.ps1` drives it.
//!
//! `NATIVE_CODE_SETTINGS_TOUR=<folder>` visits every page instead and leaves
//! `<page>-<screen>.ready` there; removing the file moves on, so the same
//! script can take a screenshot of each screen.
//!
//! Input goes through `Window::dispatch_event`, so hit testing, hover state
//! and listeners cost what they cost for a person.
use super::*;
use crate::settings::Section;
use gpui::{
    AsyncWindowContext, MouseMoveEvent, PlatformInput, ScrollDelta, ScrollWheelEvent, TouchPhase,
    WeakEntity,
};
use std::{fmt::Write as _, time::Duration, time::Instant};

/// One measured phase: how many updates it made, what they cost on the main
/// thread and what the frames they caused cost to draw.
#[derive(Default)]
struct Phase {
    steps: u32,
    handler: Duration,
    slowest_handler: Duration,
}

fn path_from(variable: &str) -> Option<std::path::PathBuf> {
    std::env::var_os(variable)
        .filter(|path| !path.is_empty())
        .map(Into::into)
}
/// The profile's output file, when this launch asked for one.
fn output() -> Option<std::path::PathBuf> {
    path_from("NATIVE_CODE_PERF_SETTINGS")
}
fn tour_folder() -> Option<std::path::PathBuf> {
    path_from("NATIVE_CODE_SETTINGS_TOUR")
}
/// Whether this launch profiles or tours Settings, on a busy fixture.
pub(crate) fn requested() -> bool {
    output().is_some() || tour_folder().is_some()
}

/// Runs `step`, then waits until the frame it asked for has been drawn.
async fn step(
    phase: &mut Phase,
    cx: &mut AsyncWindowContext,
    step: impl FnOnce(&mut Window, &mut App),
) -> Option<()> {
    let (sender, drawn) = async_channel::bounded::<()>(1);
    let spent = cx
        .update(|window, cx| {
            let started = Instant::now();
            step(window, cx);
            let spent = started.elapsed();
            window.on_next_frame(move |window, _| {
                // The frame draws after its callbacks, so the next one is the
                // first moment it is known to be on screen.
                window.on_next_frame(move |_, _| {
                    let _ = sender.try_send(());
                });
            });
            spent
        })
        .ok()?;
    phase.steps += 1;
    phase.handler += spent;
    phase.slowest_handler = phase.slowest_handler.max(spent);
    drawn.recv().await.ok()
}

fn report(out: &mut String, name: &str, phase: &Phase) {
    let stats = gpui::frame_stats::take();
    let ms = |d: Duration| d.as_secs_f64() * 1000.;
    let shapes = stats
        .counters
        .iter()
        .filter(|(name, _)| matches!(*name, "shape:lines" | "render:shell"))
        .map(|(name, count)| format!("\t{name}={count}"))
        .collect::<String>();
    let steps = f64::from(phase.steps.max(1));
    let _ = writeln!(
        out,
        "{name}\tsteps={}\thandler={:.3}/{:.3}ms\tframes={}\tdraw={:.3}/{:.3}ms\tcost={:.3}ms\tviews={}/{}{shapes}",
        phase.steps,
        ms(phase.handler) / steps,
        ms(phase.slowest_handler),
        stats.frames,
        ms(stats.draw_time) / f64::from(stats.frames.max(1)),
        ms(stats.max_draw),
        // Main-thread time each step cost in total.
        (ms(phase.handler) + ms(stats.draw_time)) / steps,
        stats.views_rendered,
        stats.views_reused,
    );
}

impl Shell {
    pub(crate) fn perf_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(folder) = tour_folder() {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let _ = tour(&this, cx, &folder).await;
                let _ = cx.update(|_, cx| cx.quit());
            })
            .detach();
            return;
        }
        let Some(path) = output() else { return };
        gpui::frame_stats::enable();
        cx.spawn_in(window, async move |this, cx| {
            // Startup work settles first.
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let mut out = String::new();
            if run(&this, cx, &mut out).await.is_none() {
                out.push_str("aborted\n");
            }
            let _ = std::fs::write(path, out);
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
    let pages = std::env::var("NATIVE_CODE_SETTINGS_PAGES").unwrap_or_default();
    let visited = |section: &Section| {
        pages.is_empty() || pages.split(',').any(|page| page.trim() == section.id())
    };
    let look = std::env::var("NATIVE_CODE_SETTINGS_LOOK").unwrap_or_default();
    let wants = |name: &str| look.split(',').any(|item| item.trim() == name);
    let (open, light) = (wants("open"), wants("light"));
    let width = [("narrow", 760.), ("wide", 1800.)]
        .into_iter()
        .find_map(|(name, width)| wants(name).then_some(width));
    shell
        .update_in(cx, |shell, window, cx| {
            if light {
                shell.workspace.preferences.theme = "light".into();
                shell.apply_preferences(cx);
            }
            if let Some(width) = width {
                let height = window.viewport_size().height;
                window.resize(gpui::size(px(width), height));
            }
        })
        .ok()?;
    for section in Section::ALL.into_iter().filter(visited) {
        shell
            .update_in(cx, |shell, window, cx| {
                shell.open_settings(section, window, cx);
                if open && let Some(settings) = &shell.settings {
                    settings.update(cx, |view, cx| view.open_disclosures(true, cx));
                }
            })
            .ok()?;
        // Pages that read the disk, a CLI or a machine show what they found.
        let settling = if section == Section::Connections {
            3_000
        } else {
            900
        };
        cx.background_executor()
            .timer(Duration::from_millis(settling))
            .await;
        if open {
            shell
                .update_in(cx, |shell, _, cx| {
                    if let Some(settings) = &shell.settings {
                        settings.update(cx, |view, cx| view.open_disclosures(true, cx));
                    }
                })
                .ok()?;
            cx.background_executor()
                .timer(Duration::from_millis(600))
                .await;
        }
        // A notice about this computer would hide part of the page.
        shell
            .update(cx, |shell, cx| {
                shell.error = None;
                cx.notify();
            })
            .ok()?;
        for screen in 1..=4 {
            cx.background_executor()
                .timer(Duration::from_millis(800))
                .await;
            let ready = folder.join(format!("{}-{screen}.ready", section.id()));
            std::fs::write(&ready, "").ok()?;
            for _ in 0..200 {
                if !ready.exists() {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
            }
            let more = shell
                .update(cx, |shell, cx| {
                    shell.settings.clone().is_some_and(|settings| {
                        settings.update(cx, |view, cx| view.scroll_page(640., cx))
                    })
                })
                .ok()?;
            if !more {
                break;
            }
        }
    }
    Some(())
}

async fn run(
    shell: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    out: &mut String,
) -> Option<()> {
    let open = |section: Section| {
        let shell = shell.clone();
        move |window: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| shell.open_settings(section, window, cx));
        }
    };
    let select = |section: Section| {
        let shell = shell.clone();
        move |_: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| shell.select_settings(section, cx));
        }
    };

    gpui::frame_stats::take();
    let mut phase = Phase::default();
    let mut closing = Phase::default();
    for _ in 0..8 {
        step(&mut phase, cx, open(Section::General)).await?;
        let shell = shell.clone();
        step(&mut closing, cx, move |window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.close_settings(window, cx));
        })
        .await?;
    }
    report(out, "open+close", &phase);

    step(&mut Phase::default(), cx, open(Section::General)).await?;
    // The first visit loads each page's data; later ones only navigate.
    for round in ["first", "again"] {
        let mut total = Phase::default();
        gpui::frame_stats::take();
        for section in Section::ALL {
            step(&mut total, cx, select(section)).await?;
        }
        report(out, &format!("navigate:{round}"), &total);
        cx.background_executor().timer(Duration::from_secs(2)).await;
    }

    for section in Section::ALL {
        step(&mut Phase::default(), cx, select(section)).await?;
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
        gpui::frame_stats::take();
        let mut hover = Phase::default();
        for at in 0..16u32 {
            step(&mut hover, cx, move |window, cx| {
                let view = window.viewport_size();
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: gpui::point(
                            view.width * if at % 2 == 0 { 0.92 } else { 0.55 },
                            view.height * (0.15 + 0.05 * at as f32),
                        ),
                        ..Default::default()
                    }),
                    cx,
                );
            })
            .await?;
        }
        report(out, &format!("hover:{}", section.id()), &hover);
        let mut scroll = Phase::default();
        for at in 0..16u32 {
            step(&mut scroll, cx, move |window, cx| {
                let view = window.viewport_size();
                let delta = if at < 8 { -90. } else { 90. };
                window.dispatch_event(
                    PlatformInput::ScrollWheel(ScrollWheelEvent {
                        position: gpui::point(view.width * 0.6, view.height * 0.6),
                        delta: ScrollDelta::Pixels(gpui::point(px(0.), px(delta))),
                        touch_phase: TouchPhase::Moved,
                        ..Default::default()
                    }),
                    cx,
                );
            })
            .await?;
        }
        report(out, &format!("scroll:{}", section.id()), &scroll);
    }

    step(&mut Phase::default(), cx, select(Section::General)).await?;
    gpui::frame_stats::take();
    let mut typing = Phase::default();
    for _ in 0..3 {
        for length in (1..=13).chain([0]) {
            let shell = shell.clone();
            step(&mut typing, cx, move |_, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    if let Some(settings) = &shell.settings {
                        settings.update(cx, |view, cx| {
                            view.type_search(&"notifications"[..length], cx)
                        });
                    }
                });
            })
            .await?;
        }
    }
    report(out, "search:type", &typing);

    step(&mut Phase::default(), cx, select(Section::Appearance)).await?;
    gpui::frame_stats::take();
    let mut slider = Phase::default();
    for at in 0..24u32 {
        let shell = shell.clone();
        step(&mut slider, cx, move |_, cx| {
            let _ = shell.update(cx, |shell, cx| {
                if let Some(settings) = &shell.settings {
                    settings.update(cx, |view, cx| view.nudge_tint(20 + at, cx));
                }
            });
        })
        .await?;
    }
    report(out, "slider:drag", &slider);
    step(&mut Phase::default(), cx, select(Section::General)).await?;

    let size = cx.update(|window, _| window.viewport_size()).ok()?;
    let mut resize = Phase::default();
    for at in 0..24u32 {
        step(&mut resize, cx, move |window, _| {
            window.resize(gpui::size(
                size.width - px(12. * (at % 12) as f32),
                size.height,
            ));
        })
        .await?;
    }
    report(out, "resize", &resize);
    step(&mut Phase::default(), cx, move |window, _| {
        window.resize(size)
    })
    .await?;

    // Left alone, a page should not draw at all.
    for section in [Section::General, Section::Connections, Section::ComputerUse] {
        step(&mut Phase::default(), cx, select(section)).await?;
        cx.background_executor().timer(Duration::from_secs(2)).await;
        gpui::frame_stats::take();
        cx.background_executor().timer(Duration::from_secs(3)).await;
        report(out, &format!("idle3s:{}", section.id()), &Phase::default());
    }
    Some(())
}
