//! Profiles and photographs Marketplace on isolated data without a mouse or a
//! keyboard: launched with `NATIVE_CODE_PERF_MARKETPLACE=<file>`, the window
//! opens and closes Marketplace, scrolls and hovers Apps/Skills/Templates,
//! types in each search, changes category and sort, opens and closes detail,
//! switches tabs, resizes and idles, then writes one line per phase and quits.
//! `scripts/perf/marketplace-run.ps1` drives it with a large remote catalog and
//! a populated skill folder.
//!
//! `NATIVE_CODE_MARKETPLACE_TOUR=<folder>` visits every tab (and its detail)
//! in dark/light at 1600/860 px and leaves `<look>-<page>.ready` there; removing
//! the file moves on, so the same script can photograph each screen.
//!
//! Input goes through `Window::dispatch_event` and the view's own handlers, so
//! hit testing, hover state, listeners and background work cost what they cost
//! for a person.
use super::*;
use crate::marketplace::{AppSort, Marketplace, MarketplaceTab};
use gpui::{
    AsyncWindowContext, MouseMoveEvent, PlatformInput, ScrollDelta, ScrollWheelEvent, TouchPhase,
    WeakEntity,
};
use native_code_core::automations::templates::TemplateSort;
use native_code_core::skills::catalog::SkillSort;
use std::{fmt::Write as _, time::Duration, time::Instant};

/// One measured phase: how many updates it made, what they cost on the main
/// thread and what the frames they caused cost to draw.
struct Phase {
    steps: u32,
    handler: Duration,
    slowest_handler: Duration,
    started: Instant,
}

impl Default for Phase {
    fn default() -> Self {
        Self {
            steps: 0,
            handler: Duration::ZERO,
            slowest_handler: Duration::ZERO,
            started: Instant::now(),
        }
    }
}

fn path_from(variable: &str) -> Option<std::path::PathBuf> {
    std::env::var_os(variable)
        .filter(|path| !path.is_empty())
        .map(Into::into)
}

fn output() -> Option<std::path::PathBuf> {
    path_from("NATIVE_CODE_PERF_MARKETPLACE")
}

fn tour_folder() -> Option<std::path::PathBuf> {
    path_from("NATIVE_CODE_MARKETPLACE_TOUR")
}

/// Whether this launch profiles or tours Marketplace.
pub(crate) fn requested() -> bool {
    output().is_some() || tour_folder().is_some()
}

/// Runs `step`, then waits until the frame it asked for has been drawn (or a
/// short grace passes, so a no-op step never stalls the run).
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
    if drawn.try_recv().is_err() {
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if drawn.try_recv().is_ok() {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(5))
                .await;
        }
    }
    Some(())
}

fn report(out: &mut String, name: &str, phase: &Phase) {
    let stats = gpui::frame_stats::take();
    let ms = |d: Duration| d.as_secs_f64() * 1000.;
    let list = |entries: &[(&'static str, u32)]| {
        entries
            .iter()
            .map(|(name, count)| format!("{name}={count}"))
            .collect::<Vec<_>>()
            .join(",")
    };
    let steps = f64::from(phase.steps.max(1));
    let _ = writeln!(
        out,
        "{name}\tsteps={}\telapsed={:.0}ms\thandler={:.3}/{:.3}ms\tframes={}\tdraw={:.3}/{:.3}ms\tcost={:.3}ms\tviews={}/{}\tby={}\tcounters={}",
        phase.steps,
        ms(phase.started.elapsed()),
        ms(phase.handler) / steps,
        ms(phase.slowest_handler),
        stats.frames,
        ms(stats.draw_time) / f64::from(stats.frames.max(1)),
        ms(stats.max_draw),
        // Main-thread time each step cost in total.
        (ms(phase.handler) + ms(stats.draw_time)) / steps,
        stats.views_rendered,
        stats.views_reused,
        list(&stats.origins),
        list(&stats.counters),
    );
}

#[derive(Clone, Copy)]
enum Load {
    Connectors,
    Skills,
}

async fn wait_loaded(
    shell: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    load: Load,
) -> Option<()> {
    for _ in 0..500 {
        let ready = shell
            .update(cx, |shell, cx| {
                shell.marketplace.as_ref().is_some_and(|view| {
                    let view = view.read(cx);
                    match load {
                        Load::Connectors => view.connectors.loaded && !view.connectors.loading,
                        Load::Skills => view.skills.loaded && !view.skills.loading,
                    }
                })
            })
            .ok()?;
        if ready {
            return Some(());
        }
        cx.background_executor()
            .timer(Duration::from_millis(10))
            .await;
    }
    None
}

fn with_view(
    shell: &WeakEntity<Shell>,
    op: impl FnOnce(&mut Marketplace, &mut Context<Marketplace>) + 'static,
) -> impl FnOnce(&mut Window, &mut App) + 'static {
    let shell = shell.clone();
    move |_, cx| {
        let _ = shell.update(cx, |shell, cx| {
            if let Some(view) = &shell.marketplace {
                view.update(cx, op);
            }
        });
    }
}

/// A sweep across both card columns from the toolbar down past the fold, so
/// the pointer crosses real cards in every tab and viewport.
fn hover_point(window: &Window, step: u32) -> gpui::Point<gpui::Pixels> {
    let view = window.viewport_size();
    let x = if step.is_multiple_of(2) { 0.28 } else { 0.72 };
    let row = (step / 2) as f32 / 11.;
    let y = 0.50 + 0.36 * row;
    gpui::point(view.width * x, view.height * y)
}

fn scroll_point(window: &Window) -> gpui::Point<gpui::Pixels> {
    let view = window.viewport_size();
    gpui::point(view.width * 0.5, view.height * 0.62)
}

impl Shell {
    pub(crate) fn perf_marketplace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            let _ = this.update(cx, |shell, cx| {
                shell.error = None;
                cx.notify();
            });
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

/// Hover, scroll, search, category, sort, detail, tab and resize phases shared
/// by the three tabs (only the state fields differ).
async fn measure_tab(
    shell: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    out: &mut String,
    tab: MarketplaceTab,
) -> Option<()> {
    let label = tab.id();
    step(
        &mut Phase::default(),
        cx,
        with_view(shell, move |view, cx| view.select_tab(tab, cx)),
    )
    .await?;
    if matches!(tab, MarketplaceTab::Skills) {
        wait_loaded(shell, cx, Load::Skills).await?;
    }
    cx.background_executor()
        .timer(Duration::from_millis(350))
        .await;

    // Hover between two cards so each move changes the hovered hitbox and
    // repaints the view the way a real pointer does.
    gpui::frame_stats::take();
    let mut hover = Phase::default();
    for at in 0..24u32 {
        step(&mut hover, cx, move |window, cx| {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: hover_point(window, at),
                    ..Default::default()
                }),
                cx,
            );
        })
        .await?;
    }
    report(out, &format!("hover:{label}"), &hover);

    // Scroll down and back up inside the catalog.
    gpui::frame_stats::take();
    let mut scroll = Phase::default();
    for at in 0..16u32 {
        step(&mut scroll, cx, move |window, cx| {
            let delta = if at % 2 == 0 { -120. } else { 120. };
            window.dispatch_event(
                PlatformInput::ScrollWheel(ScrollWheelEvent {
                    position: scroll_point(window),
                    delta: ScrollDelta::Pixels(gpui::point(px(0.), px(delta))),
                    touch_phase: TouchPhase::Moved,
                    ..Default::default()
                }),
                cx,
            );
        })
        .await?;
    }
    report(out, &format!("scroll:{label}"), &scroll);

    // Type a search query one character at a time, then clear it.
    let queries: &[&str] = match tab {
        MarketplaceTab::Apps => &[
            "c", "ca", "cal", "cale", "calen", "calend", "calenda", "calendar", "e", "en", "eng",
            "engineer", "tool", "remote", "",
        ],
        MarketplaceTab::Skills => &[
            "s", "sk", "ski", "skil", "skill", "skill ", "skill 1", "skill 12", "a", "au", "auto",
            "",
        ],
        MarketplaceTab::Templates => &[
            "f", "fi", "fin", "find", "find ", "find c", "review", "security", "",
        ],
    };
    gpui::frame_stats::take();
    let mut typing = Phase::default();
    for _ in 0..2 {
        for query in queries {
            let query = (*query).to_owned();
            step(
                &mut typing,
                cx,
                with_view(shell, move |view, cx| {
                    match tab {
                        MarketplaceTab::Apps => view.connectors.query = query,
                        MarketplaceTab::Skills => view.skills.query = query,
                        MarketplaceTab::Templates => view.template_query = query,
                    }
                    cx.notify();
                }),
            )
            .await?;
        }
    }
    report(out, &format!("search:{label}"), &typing);

    // Cycle categories.
    let categories: &[&str] = match tab {
        MarketplaceTab::Apps => &["developer", "google", "communication", "finance", "all"],
        MarketplaceTab::Skills => &["installed", "project", "personal", "all"],
        MarketplaceTab::Templates => &["popular", "review", "security", "all"],
    };
    gpui::frame_stats::take();
    let mut category = Phase::default();
    for _ in 0..2 {
        for value in categories {
            let value = (*value).to_owned();
            step(
                &mut category,
                cx,
                with_view(shell, move |view, cx| {
                    match tab {
                        MarketplaceTab::Apps => view.connectors.category = value,
                        MarketplaceTab::Skills => view.skills.category = value,
                        MarketplaceTab::Templates => view.template_category = value,
                    }
                    cx.notify();
                }),
            )
            .await?;
        }
    }
    // Put the catalog back to all categories for the next phases.
    step(
        &mut Phase::default(),
        cx,
        with_view(shell, move |view, cx| {
            match tab {
                MarketplaceTab::Apps => view.connectors.category = "all".into(),
                MarketplaceTab::Skills => view.skills.category = "all".into(),
                MarketplaceTab::Templates => view.template_category = "all".into(),
            }
            cx.notify();
        }),
    )
    .await?;
    report(out, &format!("category:{label}"), &category);

    // Cycle sort order.
    gpui::frame_stats::take();
    let mut sort = Phase::default();
    for _ in 0..3 {
        match tab {
            MarketplaceTab::Apps => {
                for next in [AppSort::Name, AppSort::Connected, AppSort::Curated] {
                    step(
                        &mut sort,
                        cx,
                        with_view(shell, move |view, cx| {
                            view.app_sort = next;
                            cx.notify();
                        }),
                    )
                    .await?;
                }
            }
            MarketplaceTab::Skills => {
                for next in [SkillSort::Name, SkillSort::Default] {
                    step(
                        &mut sort,
                        cx,
                        with_view(shell, move |view, cx| {
                            view.skills.sort = next;
                            cx.notify();
                        }),
                    )
                    .await?;
                }
            }
            MarketplaceTab::Templates => {
                for next in [TemplateSort::Name, TemplateSort::Featured] {
                    step(
                        &mut sort,
                        cx,
                        with_view(shell, move |view, cx| {
                            view.template_sort = next;
                            cx.notify();
                        }),
                    )
                    .await?;
                }
            }
        }
    }
    report(out, &format!("sort:{label}"), &sort);

    // Open and close the detail view of the first item.
    let detail_id = shell
        .update(cx, |shell, cx| {
            let view = shell.marketplace.as_ref()?.read(cx);
            Some(match tab {
                MarketplaceTab::Apps => "github".to_owned(),
                MarketplaceTab::Skills => view.skills.items.first()?.id.clone(),
                MarketplaceTab::Templates => view.templates.first()?.id.clone(),
            })
        })
        .ok()?;
    if let Some(id) = detail_id {
        gpui::frame_stats::take();
        let mut detail = Phase::default();
        for _ in 0..3 {
            let open_id = id.clone();
            step(
                &mut detail,
                cx,
                with_view(shell, move |view, cx| match tab {
                    MarketplaceTab::Apps => view.start_app_detail(open_id, cx),
                    MarketplaceTab::Skills => view.start_skill_detail(open_id, cx),
                    MarketplaceTab::Templates => view.start_template_detail(open_id, cx),
                }),
            )
            .await?;
            if matches!(tab, MarketplaceTab::Skills) {
                // The file-backed skill detail reads its body off-thread.
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
            }
            step(
                &mut detail,
                cx,
                with_view(shell, |view, cx| view.close_detail(cx)),
            )
            .await?;
        }
        report(out, &format!("detail:{label}"), &detail);
    }
    Some(())
}

async fn run(
    shell: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    out: &mut String,
) -> Option<()> {
    let open = {
        let shell = shell.clone();
        move |window: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| shell.open_marketplace(window, cx));
        }
    };
    let close = {
        let shell = shell.clone();
        move |window: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| shell.close_app_view(window, cx));
        }
    };

    // Cold open: create the view, load the connectors snapshot and draw.
    gpui::frame_stats::take();
    let mut cold = Phase::default();
    step(&mut cold, cx, open.clone()).await?;
    wait_loaded(shell, cx, Load::Connectors).await?;
    cx.background_executor()
        .timer(Duration::from_millis(200))
        .await;
    report(out, "open:cold", &cold);

    // Close and reopen: the view already exists and refreshes on each open.
    gpui::frame_stats::take();
    let mut closing = Phase::default();
    let mut reopening = Phase::default();
    for _ in 0..5 {
        step(&mut closing, cx, close.clone()).await?;
        step(&mut reopening, cx, open.clone()).await?;
        wait_loaded(shell, cx, Load::Connectors).await?;
    }
    report(out, "close", &closing);
    report(out, "reopen", &reopening);

    // First visit of each tab pays its initial load; later switches do not.
    gpui::frame_stats::take();
    let mut loading_tabs = Phase::default();
    for tab in [
        MarketplaceTab::Skills,
        MarketplaceTab::Templates,
        MarketplaceTab::Apps,
    ] {
        step(
            &mut loading_tabs,
            cx,
            with_view(shell, move |view, cx| view.select_tab(tab, cx)),
        )
        .await?;
        if matches!(tab, MarketplaceTab::Skills) {
            wait_loaded(shell, cx, Load::Skills).await?;
        }
    }
    report(out, "tabs:load", &loading_tabs);

    gpui::frame_stats::take();
    let mut switching = Phase::default();
    for _ in 0..2 {
        for tab in [
            MarketplaceTab::Skills,
            MarketplaceTab::Templates,
            MarketplaceTab::Apps,
        ] {
            step(
                &mut switching,
                cx,
                with_view(shell, move |view, cx| view.select_tab(tab, cx)),
            )
            .await?;
        }
    }
    report(out, "tabs:switch", &switching);

    for tab in [
        MarketplaceTab::Apps,
        MarketplaceTab::Skills,
        MarketplaceTab::Templates,
    ] {
        measure_tab(shell, cx, out, tab).await?;
    }

    // Resize across the grid breakpoints and back to the starting width.
    let size = cx.update(|window, _| window.viewport_size()).ok()?;
    let widths = [
        size.width,
        px(1400.),
        px(1100.),
        px(900.),
        px(860.),
        px(1200.),
    ];
    gpui::frame_stats::take();
    let mut resize = Phase::default();
    for at in 0..24u32 {
        let width = widths[at as usize % widths.len()];
        step(&mut resize, cx, move |window, _| {
            window.resize(gpui::size(width, size.height));
        })
        .await?;
    }
    step(&mut Phase::default(), cx, move |window, _| {
        window.resize(size)
    })
    .await?;
    report(out, "resize", &resize);

    // Left alone, no tab should draw at all.
    for tab in [
        MarketplaceTab::Apps,
        MarketplaceTab::Skills,
        MarketplaceTab::Templates,
    ] {
        step(
            &mut Phase::default(),
            cx,
            with_view(shell, move |view, cx| view.select_tab(tab, cx)),
        )
        .await?;
        cx.background_executor().timer(Duration::from_secs(2)).await;
        gpui::frame_stats::take();
        cx.background_executor().timer(Duration::from_secs(3)).await;
        report(out, &format!("idle3s:{}", tab.id()), &Phase::default());
    }
    Some(())
}

async fn tour(
    shell: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    folder: &std::path::Path,
) -> Option<()> {
    let look = std::env::var("NATIVE_CODE_MARKETPLACE_TOUR_LOOK").unwrap_or_default();
    let tokens: Vec<&str> = look
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect();
    let wants = |name: &str| tokens.iter().any(|item| item.eq_ignore_ascii_case(name));
    // A list that only names themes still photographs every width (and vice
    // versa); listing both dimensions narrows each one.
    let has_themes = tokens.iter().any(|item| {
        ["dark", "light"]
            .iter()
            .any(|theme| item.eq_ignore_ascii_case(theme))
    });
    let has_widths = tokens
        .iter()
        .any(|item| ["1600", "860"].iter().any(|w| item.eq_ignore_ascii_case(w)));
    let themes: Vec<&str> = ["dark", "light"]
        .into_iter()
        .filter(|name| !has_themes || wants(name))
        .collect();
    let widths: Vec<(&str, f32)> = [("1600", 1600.), ("860", 860.)]
        .into_iter()
        .filter(|(name, _)| !has_widths || wants(name))
        .collect();

    for theme in &themes {
        for (width_name, width) in &widths {
            shell
                .update_in(cx, |shell, window, cx| {
                    shell.error = None;
                    shell.workspace.preferences.theme = (*theme).into();
                    shell.apply_preferences(cx);
                    let height = window.viewport_size().height.max(px(900.));
                    window.resize(gpui::size(px(*width), height));
                    shell.open_marketplace(window, cx);
                    cx.notify();
                })
                .ok()?;
            wait_loaded(shell, cx, Load::Connectors).await?;
            cx.background_executor()
                .timer(Duration::from_millis(600))
                .await;
            for page in [
                "apps",
                "app-detail",
                "skills",
                "skill-detail",
                "templates",
                "template-detail",
            ] {
                shell
                    .update(cx, |shell, cx| {
                        if let Some(view) = &shell.marketplace {
                            view.update(cx, |view, cx| match page {
                                "apps" => {
                                    view.close_detail(cx);
                                    view.select_tab(MarketplaceTab::Apps, cx);
                                }
                                "app-detail" => view.start_app_detail("github".into(), cx),
                                "skills" => {
                                    view.close_detail(cx);
                                    view.select_tab(MarketplaceTab::Skills, cx);
                                }
                                "skill-detail" => {
                                    if let Some(id) =
                                        view.skills.items.first().map(|s| s.id.clone())
                                    {
                                        view.start_skill_detail(id, cx);
                                    }
                                }
                                "templates" => {
                                    view.close_detail(cx);
                                    view.select_tab(MarketplaceTab::Templates, cx);
                                }
                                "template-detail" => {
                                    if let Some(template) = view.templates.first() {
                                        let id = template.id.clone();
                                        view.start_template_detail(id, cx);
                                    }
                                }
                                _ => {}
                            });
                        }
                    })
                    .ok()?;
                if matches!(page, "skills" | "skill-detail") {
                    wait_loaded(shell, cx, Load::Skills).await?;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(500))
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
