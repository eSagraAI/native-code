use super::*;
use gpui::{Div, ElementId, Stateful};
use serde_json::{Value, json};
pub(crate) struct CardAction(pub Value);
impl EventEmitter<CardAction> for crate::transcript::TranscriptView {}
/// The chat's one-line cards: a 12px-round outline that brightens on hover.
fn line_card(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .flex()
        .max_w(px(384.))
        .min_w_0()
        .items_center()
        .gap_2p5()
        .rounded_xl()
        .border_1()
        .border_color(content(0.1))
        .line_height(px(20.))
        .hover(|s| s.border_color(content(0.2)).bg(content(0.05)))
}
/// Suggested replies, one line card each. Picking one sends it; once any
/// reply follows, the picked one is checked and the rest step back.
fn choices(
    value: &Value,
    chosen: Option<&str>,
    cx: &mut Context<crate::transcript::TranscriptView>,
) -> AnyElement {
    let options: Vec<String> = value["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    let picked = chosen.and_then(|reply| options.iter().position(|o| o.trim() == reply.trim()));
    let answered = chosen.is_some();
    // Each card hugs its own label (items_start stops the stretch) and
    // wraps once it reaches 80% of the transcript's width.
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap_1p5()
        .children(options.into_iter().enumerate().map(|(ix, label)| {
            let checked = picked == Some(ix);
            let mark = if checked {
                // The chosen option reads as a filled neutral disc with an
                // ink check in the monochrome default; color palettes keep
                // the green "picked" mark.
                let (fill, check) = if crate::theme::accent_is_neutral() {
                    (content(0.9), black(0.85))
                } else {
                    (rgb(0x34d399).into(), rgb(0x062e22).into())
                };
                div()
                    .size(px(16.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(fill)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("check", 11.).text_color(check))
            } else {
                div()
                    .size(px(16.))
                    .flex_shrink_0()
                    .rounded_full()
                    .border(px(1.5))
                    .border_color(content(0.35))
                    .when(!answered, |d| {
                        d.group_hover("mono-choice", |s| s.border_color(content(0.7)))
                    })
            };
            let answer = label.clone();
            div()
                .id(("mono-choice", ix))
                .debug_selector(move || format!("mono-choice-{ix}"))
                .group("mono-choice")
                .role(Role::Button)
                .aria_label(label.clone())
                .aria_toggled(if checked {
                    gpui::Toggled::True
                } else {
                    gpui::Toggled::False
                })
                .flex()
                .max_w(gpui::relative(0.8))
                .min_w_0()
                .items_center()
                .gap_2p5()
                .rounded_xl()
                .border_1()
                .border_color(content(if checked { 0.2 } else { 0.1 }))
                .line_height(px(20.))
                .py(px(6.))
                .pl(px(10.))
                .pr_3()
                .when(answered && !checked, |d| d.opacity(0.45))
                .when(!answered, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.border_color(content(0.2)).bg(content(0.05)))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(CardAction(json!({"type":"choice","text":answer})))
                        }))
                })
                .child(mark)
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(13.))
                        .text_color(content(1.))
                        .child(label),
                )
        }))
        .into_any_element()
}
/// ArtifactCard: the document's icon and title, opening it in the reader.
fn artifact(value: &Value, cx: &mut Context<crate::transcript::TranscriptView>) -> AnyElement {
    let html = value["kind"] == "html";
    let label = if html { "visual" } else { "document" };
    let title = value["title"].as_str().unwrap_or("Document").to_string();
    let card = value.clone();
    div()
        .flex()
        .child(
            line_card(SharedString::from(format!(
                "mono-artifact-{}",
                value["id"].as_str().unwrap_or_default()
            )))
            .aria_label(format!("Open {label} {title}"))
            .debug_selector(|| "mono-artifact-card".into())
            .min_h(px(38.))
            .py_2()
            .pl_3()
            .pr(px(14.))
            .child(icon(if html { "chart-square" } else { "file" }, 16.).text_color(content(0.55)))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(content(1.))
                    .child(title),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(CardAction(card.clone())))),
        )
        .into_any_element()
}
fn elapsed_text(ms: u64, running: bool) -> String {
    if running {
        let secs = ms / 1000;
        return if secs < 60 {
            format!("{secs}s")
        } else {
            format!("{}m {}s", secs / 60, secs % 60)
        };
    }
    if ms < 60_000 {
        format!("{:.1}s", ms as f32 / 1000.)
    } else {
        format!("{}m {}s", ms / 60_000, (ms % 60_000) / 1000)
    }
}

/// LaunchedSessionCard: a rich event card for a thread started by a Bot or
/// agent, with its live state, timing, model/harness and project. Clicking
/// opens the launched thread; the whole card is keyboard-activatable.
pub(crate) fn launch(
    id: i64,
    view: Option<&crate::transcript::LaunchView>,
    cx: &mut Context<crate::transcript::TranscriptView>,
) -> AnyElement {
    let title = view.map_or("Agent session".to_string(), |v| v.title.clone());
    let state = view.map(|v| v.state).unwrap_or("");
    let header = match view.and_then(|v| v.bot_name.as_deref()) {
        Some(name) => format!("{name} started a thread"),
        None => "Thread started".to_string(),
    };
    let project = view
        .map(|v| {
            if v.cwd.trim().is_empty() {
                String::new()
            } else {
                std::path::Path::new(&v.cwd)
                    .file_name()
                    .map_or(v.cwd.clone(), |n| n.to_string_lossy().to_string())
            }
        })
        .unwrap_or_default();
    let harness = view.map(|v| v.harness.clone()).unwrap_or_default();
    let model = view.map(|v| v.model.clone()).unwrap_or_default();
    let runtime = match (model.trim().is_empty(), harness.trim().is_empty()) {
        (false, false) => format!("{model} · {harness}"),
        (false, true) => model.clone(),
        (true, false) => harness.clone(),
        _ => String::new(),
    };
    let running = state == "working";
    let (state_label, state_color, state_slug) = match state {
        "working" => ("Working…", content(0.82), "running"),
        "input" => ("Needs input", status_warn(), "waiting"),
        "draft" => ("Draft", content(0.45), "draft"),
        "failed" => ("Failed", status_fail(), "failed"),
        "stopped" => ("Stopped", content(0.45), "stopped"),
        "unavailable" => ("Unavailable", content(0.45), "unavailable"),
        "done" => ("Completed", status_ok(), "completed"),
        _ => ("", content(0.45), "unknown"),
    };
    let now = native_code_core::time::now_ms();
    let elapsed_ms = if running {
        view.and_then(|v| v.started_at)
            .map(|start| now.saturating_sub(start))
    } else {
        view.and_then(|v| v.duration_ms)
    };
    let elapsed = elapsed_ms.map(|ms| elapsed_text(ms, running));
    let error = view
        .and_then(|v| v.error.as_deref())
        .map(str::trim)
        .filter(|error| !error.is_empty())
        .map(str::to_owned);
    let reduced = cx.reduce_motion();
    let mark: AnyElement = match state {
        "working" if !reduced => crate::pulse::looping(
            gpui::SharedString::from(format!("launch-pulse-{id}")),
            std::time::Duration::from_millis(900),
            crate::pulse::Rate::Half,
            move |turn| {
                let wave = 0.5 - 0.5 * (turn * std::f32::consts::TAU).cos();
                let mut color: gpui::Hsla = content(0.88);
                color.a = 0.35 + 0.55 * wave;
                div()
                    .size(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(5. + 2. * wave)).rounded_full().bg(color))
            },
        )
        .into_any_element(),
        "working" => div()
            .size(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(px(5.)).rounded_full().bg(content(0.8)))
            .into_any_element(),
        "done" => icon("check-circle", 14.)
            .text_color(state_color)
            .into_any_element(),
        "failed" => icon("alert-circle", 14.)
            .text_color(state_color)
            .into_any_element(),
        "input" => icon("clock", 14.)
            .text_color(state_color)
            .into_any_element(),
        "draft" => icon("circle-dashed", 14.)
            .text_color(state_color)
            .into_any_element(),
        "stopped" => icon("circle-x", 14.)
            .text_color(state_color)
            .into_any_element(),
        _ => icon("chatting", 14.)
            .text_color(state_color)
            .into_any_element(),
    };
    let mut aria = format!("{header}. {title}. ");
    if !state_label.is_empty() {
        aria.push_str(state_label);
        if let Some(elapsed) = &elapsed {
            aria.push_str(&format!(" · {elapsed}"));
        }
        if let Some(error) = &error {
            aria.push_str(&format!(" · {error}"));
        }
        aria.push_str(". ");
    }
    aria.push_str("Open thread");
    let card = json!({"type":"session","sessionId":id});
    let key_card = card.clone();
    div()
        .id(SharedString::from(format!("mono-launch-card-{id}")))
        .debug_selector(move || format!("mono-launch-card-{id}"))
        .role(Role::Button)
        .aria_label(aria)
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .w_full()
        .max_w(px(384.))
        .min_w_0()
        .rounded_xl()
        .border_1()
        .border_color(content(0.1))
        .bg(content(0.03))
        .px_3()
        .pt(px(10.))
        .pb(px(9.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .hover(|s| s.border_color(content(0.22)).bg(content(0.05)))
        .on_key_down(cx.listener(move |_, event: &gpui::KeyDownEvent, _, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.emit(CardAction(key_card.clone()));
                cx.stop_propagation();
            }
        }))
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(CardAction(card.clone()))))
        .child(
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(8.))
                .child(match view.and_then(|v| v.bot_mascot.as_deref()) {
                    Some(mascot) => avatar::avatar(
                        mascot,
                        view.and_then(|v| v.bot_color).unwrap_or(0x8b63e9),
                        "idle",
                        20.,
                        true,
                    ),
                    None => crate::tab_tile::mark_tile(
                        &crate::tab_tile::ACTIVITY_TILE,
                        crate::tab_tile::Face::Neutral,
                        icon("chatting", 13.).text_color(content(0.6)),
                    )
                    .into_any_element(),
                })
                .child(
                    div()
                        .debug_selector(move || format!("mono-launch-header-{id}"))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(content(0.62))
                        .child(header),
                )
                .child(icon("chevron-right", 12.).text_color(content(0.28))),
        )
        .child(
            div()
                .debug_selector(move || format!("mono-launch-title-{id}"))
                .truncate()
                .text_size(px(14.))
                .line_height(px(20.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(content(0.96))
                .child(title),
        )
        .when(!project.is_empty() || !runtime.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_x(px(10.))
                    .gap_y(px(2.))
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(content(0.45))
                    .when(!project.is_empty(), |d| {
                        d.child(
                            div()
                                .debug_selector(move || format!("mono-launch-project-{id}"))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(icon("folder", 11.).text_color(content(0.4)))
                                .child(div().max_w(px(170.)).truncate().child(project.clone())),
                        )
                    })
                    .when(!runtime.is_empty(), |d| {
                        d.child(
                            div()
                                .debug_selector(move || format!("mono-launch-model-{id}"))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .min_w(px(0.))
                                .when(!harness.is_empty(), |d| {
                                    d.child(provider_icon(&harness, 12.0))
                                })
                                .child(div().min_w(px(0.)).truncate().child(runtime.clone())),
                        )
                    }),
            )
        })
        .when(!state_label.is_empty(), |d| {
            d.child(
                div()
                    .debug_selector(move || format!("mono-launch-status-{id}"))
                    .flex()
                    .min_w(px(0.))
                    .items_center()
                    .gap(px(6.))
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(content(0.06))
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .child(
                        div()
                            .debug_selector(move || format!("mono-launch-state-{id}-{state_slug}"))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(5.))
                            .text_color(if state == "done" || state == "failed" {
                                state_color
                            } else {
                                content(0.68)
                            })
                            .child(mark)
                            .child(state_label),
                    )
                    .when_some(elapsed, |d, elapsed| {
                        d.child(
                            div()
                                .debug_selector(move || format!("mono-launch-elapsed-{id}"))
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(content(0.42))
                                .font_features(crate::right_panel::tabular())
                                .child(format!("· {elapsed}")),
                        )
                    })
                    .when_some(error, |d, error| {
                        d.child(
                            div()
                                .debug_selector(move || format!("mono-launch-error-{id}"))
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(11.))
                                .text_color(if state == "failed" {
                                    status_fail()
                                } else {
                                    content(0.45)
                                })
                                .child(error),
                        )
                    }),
            )
        })
        .into_any_element()
}
/// Smooth entrance and status-transition progress for a delegation card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DelegationMotion {
    pub entered: f32,
    pub status: Option<f32>,
    pub animating: bool,
}
impl Default for DelegationMotion {
    fn default() -> Self {
        Self {
            entered: 1.,
            status: None,
            animating: false,
        }
    }
}
/// Seconds for a delegation card to settle in and for its status chip to
/// answer a state change.
pub(crate) const DELEGATION_ENTER_SECS: f32 = 0.32;
pub(crate) const DELEGATION_STATUS_SECS: f32 = 0.28;

fn delegation_status_label(status: &str) -> &'static str {
    match status {
        "working" => "Working",
        "replied" => "Replied",
        "failed" => "Failed",
        _ => "Sent",
    }
}

/// Failed-state ink that clears WCAG AA on the card surface in both themes.
fn delegation_fail_ink() -> gpui::Hsla {
    if crate::theme::is_light() {
        rgb(0xb91c1c).into()
    } else {
        status_fail()
    }
}

fn peer_avatar(mascot: &str, color: u32) -> AnyElement {
    div()
        .size(px(24.))
        .flex_shrink_0()
        .rounded_full()
        .bg(content(0.055))
        .border_1()
        .border_color(content(0.1))
        .flex()
        .items_center()
        .justify_center()
        .child(avatar::avatar(mascot, color, "idle", 18., true))
        .into_any_element()
}

fn status_chip(status: &str, card_id: &str, transition: Option<f32>) -> AnyElement {
    let label = delegation_status_label(status);
    let t = transition.unwrap_or(1.).clamp(0., 1.);
    let flash = if transition.is_some() { 1. - t } else { 0. };
    let pulse = if status == "replied" { flash } else { 0. };
    let failed = status == "failed";
    let fail = delegation_fail_ink();
    let (ink, bg_alpha, border_alpha) = match status {
        "working" => (content(0.88), 0.1, 0.18),
        "replied" => (content(0.92), 0.1, 0.2),
        "failed" => (fail, 0., 0.),
        _ => (content(0.74), 0.055, 0.13),
    };
    let (bg, border) = if failed {
        (
            fail.opacity(0.1 + 0.08 * flash),
            fail.opacity(0.24 + 0.16 * flash),
        )
    } else {
        (
            content(bg_alpha + 0.08 * pulse),
            content(border_alpha + 0.14 * pulse),
        )
    };
    let state_id = card_id.to_string();
    let state_slug = status.to_string();
    let wrapper_id = card_id.to_string();
    div()
        .debug_selector(move || format!("mono-delegation-status-{wrapper_id}"))
        .flex_shrink_0()
        .relative()
        .left(px(3. * flash))
        .opacity(if transition.is_some() {
            0.55 + 0.45 * t
        } else {
            1.
        })
        .child(
            div()
                .debug_selector(move || format!("mono-delegation-state-{state_id}-{state_slug}"))
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(22.))
                .px(px(8.))
                .rounded_full()
                .border_1()
                .border_color(border)
                .bg(bg)
                .text_size(px(10.5))
                .line_height(px(14.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(ink)
                .when(status == "replied", |d| {
                    d.child(icon("check", 11.).text_color(ink))
                })
                .when(status == "working", |d| {
                    d.child(div().size(px(5.)).rounded_full().bg(ink))
                })
                .child(label),
        )
        .into_any_element()
}

fn delegation_text_overflows(text: &str) -> bool {
    text.lines()
        .map(|line| line.chars().count().max(1).div_ceil(66))
        .sum::<usize>()
        > 4
}
fn delegation_peer(value: &Value) -> (String, String, u32) {
    (
        value["name"].as_str().unwrap_or("Bot").to_string(),
        value["mascot"].as_str().unwrap_or_default().to_string(),
        value["color"].as_u64().unwrap_or(0) as u32,
    )
}
/// Bot-to-Bot delegation cards: outgoing/incoming requests and reply
/// arrivals. Both Bloub avatars head the card, a status chip reports the
/// hand-off, the quoted message clamps with an explicit expand control, and
/// the footer carries its relative time and the affordance to open the other
/// Bot's chat. The whole card is the click target.
fn delegation_card(
    value: &Value,
    reply: bool,
    motion: DelegationMotion,
    expanded: bool,
    cx: &mut Context<crate::transcript::TranscriptView>,
) -> AnyElement {
    let (from_name, from_mascot, from_color) = delegation_peer(&value["from"]);
    let (to_name, to_mascot, to_color) = delegation_peer(&value["to"]);
    let outgoing = !reply && value["direction"].as_str() == Some("outgoing");
    let status = if reply {
        "replied"
    } else {
        value["status"].as_str().unwrap_or("sent")
    };
    let card_id = value["id"].as_str().unwrap_or_default().to_string();
    let header = if reply {
        format!("{from_name} replied to {to_name}")
    } else {
        format!("{from_name} sent to {to_name}")
    };
    let tag = if reply {
        "Delegation reply"
    } else if outgoing {
        "Bot delegation"
    } else {
        "From another Bot"
    };
    let (open_id, open_name) = if reply || !outgoing {
        (
            value["from"]["id"].as_str().unwrap_or_default().to_string(),
            from_name.clone(),
        )
    } else {
        (
            value["to"]["id"].as_str().unwrap_or_default().to_string(),
            to_name.clone(),
        )
    };
    let open = json!({"type": "open-bot", "botId": open_id});
    let text = value["text"].as_str().unwrap_or_default().to_string();
    let long = delegation_text_overflows(&text);
    let expanded = expanded && long;
    let error = value["error"]
        .as_str()
        .filter(|error| !error.trim().is_empty());
    let sent_at = value["sentAt"].as_u64().filter(|at| *at > 0);
    let entered = motion.entered.clamp(0., 1.);
    let flash = motion.status.map_or(0., |t| (1. - t).clamp(0., 1.));
    let shadow = vec![
        gpui::BoxShadow::new(
            px(0.),
            px(1. + 2. * entered),
            black((if crate::theme::is_light() { 0.07 } else { 0.22 }) * entered),
        )
        .blur_radius(px(3. + 7. * entered)),
    ];
    let state_label = if reply {
        "Replied"
    } else {
        delegation_status_label(status)
    };
    let toggle_id = card_id.clone();
    let time_label = sent_at.map(|at| {
        let relative = crate::artifacts::relative_time(at);
        if relative == "now" {
            "Just now".to_owned()
        } else {
            format!("Sent {relative}")
        }
    });
    let header_id = card_id.clone();
    let toggle_selector_id = card_id.clone();
    let open_selector_id = card_id.clone();
    let body = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .pl(px(11.))
        .pr(px(2.))
        .py(px(2.))
        .border_l_2()
        .border_color(content(0.18))
        .child(
            div()
                .when(!expanded && long, |d| d.line_clamp(4).text_ellipsis())
                .text_size(px(12.5))
                .line_height(px(19.))
                .text_color(content(0.84))
                .child(text),
        )
        .when(long, |d| {
            d.child(
                div()
                    .id(SharedString::from(format!(
                        "mono-delegation-toggle-{toggle_id}"
                    )))
                    .debug_selector(move || format!("mono-delegation-toggle-{toggle_selector_id}"))
                    .role(Role::Button)
                    .aria_label(if expanded {
                        "Show less of the delegated message"
                    } else {
                        "Show the full delegated message"
                    })
                    .aria_expanded(expanded)
                    .cursor_pointer()
                    .self_start()
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .h(px(20.))
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(content(0.68))
                    .hover(|s| s.text_color(content(1.)))
                    .child(if expanded { "Show less" } else { "Show more" })
                    .child(icon(
                        if expanded {
                            "chevron-up"
                        } else {
                            "chevron-down"
                        },
                        11.,
                    ))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_delegation_text(&toggle_id, cx)
                    })),
            )
        });
    let root_selector_id = card_id.clone();
    div()
        .id(SharedString::from(format!(
            "mono-delegation-card-{card_id}"
        )))
        .role(Role::Button)
        .aria_label(format!("{header}. {state_label}. Open {open_name}"))
        .debug_selector(move || format!("mono-delegation-card-{root_selector_id}"))
        .group("mono-delegation")
        .relative()
        .top(px((1. - entered) * 8.))
        .opacity(entered)
        .min_w_0()
        .max_w(px(480.))
        .flex()
        .flex_col()
        .gap(px(9.))
        .rounded(px(16.))
        .border_1()
        .border_color(content(0.12 + 0.1 * flash))
        .bg(content(0.035))
        .shadow(shadow)
        .px_3()
        .pt(px(11.))
        .pb(px(10.))
        .cursor_pointer()
        .hover(|s| s.border_color(content(0.24)).bg(content(0.055)))
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(CardAction(open.clone()))))
        .child(
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(9.))
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(3.))
                        .child(peer_avatar(&from_mascot, from_color))
                        .child(icon("chevron-right", 11.).text_color(content(0.45)))
                        .child(peer_avatar(&to_mascot, to_color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(
                            div()
                                .debug_selector(move || {
                                    format!("mono-delegation-header-{header_id}")
                                })
                                .truncate()
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(content(0.96))
                                .child(header),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(10.5))
                                .line_height(px(14.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(content(0.68))
                                .child(tag),
                        ),
                )
                .child(status_chip(status, &card_id, motion.status)),
        )
        .child(body)
        .when_some(error, |d, error| {
            d.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(5.))
                    .child(
                        icon("alert-circle", 12.)
                            .text_color(delegation_fail_ink())
                            .mt(px(1.)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(delegation_fail_ink())
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(error.to_string()),
                    ),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .text_color(content(0.66))
                        .when_some(time_label, |d, label| {
                            d.child(icon("clock", 11.).text_color(content(0.62)))
                                .child(label)
                        }),
                )
                .child(
                    div()
                        .debug_selector(move || format!("mono-delegation-open-{open_selector_id}"))
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(3.))
                        .h(px(24.))
                        .px(px(9.))
                        .rounded_full()
                        .bg(content(0.06))
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(content(0.82))
                        .group_hover("mono-delegation", |s| {
                            s.bg(content(0.12)).text_color(content(1.))
                        })
                        .child(format!("Open {open_name}"))
                        .child(icon("chevron-right", 12.)),
                ),
        )
        .into_any_element()
}
fn automation_status_label(status: Option<&str>) -> (&'static str, gpui::Hsla) {
    match status {
        Some("succeeded" | "completed") => ("Succeeded", content(0.72)),
        Some("failed") => ("Failed", status_fail()),
        Some("running") => ("Running", content(0.68)),
        Some("pending") => ("Queued", content(0.6)),
        Some("skipped") => ("Skipped", content(0.45)),
        Some("cancelled") => ("Cancelled", content(0.45)),
        _ => ("Never run", content(0.4)),
    }
}

fn automation_button(
    id: SharedString,
    label: impl Into<SharedString>,
    glyph: Option<&'static str>,
    primary: bool,
    action: &'static str,
    automation_id: String,
    cx: &mut Context<crate::transcript::TranscriptView>,
) -> Stateful<Div> {
    let label = label.into();
    let debug = id.clone();
    let event = json!({
        "type": "automation",
        "action": action,
        "automationId": automation_id,
    });
    let base = div()
        .id(id)
        .debug_selector(move || debug.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .tab_index(0)
        .focus(crate::primitives::focus_ring)
        .cursor_pointer()
        .h(px(28.))
        .px(px(10.))
        .flex_shrink_0()
        .rounded(px(8.))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .whitespace_nowrap();
    let base = if primary {
        base.bg(content(0.9))
            .text_color(black(0.88))
            .border_color(gpui::transparent_black())
            .hover(|style| style.bg(content(1.)))
    } else {
        base.bg(content(0.05))
            .text_color(content(0.78))
            .border_color(content(0.1))
            .hover(|style| style.bg(content(0.09)).text_color(content(1.)))
    };
    base.when_some(glyph, |d, glyph| {
        d.child(icon(glyph, 12.).text_color(if primary { black(0.88) } else { content(0.7) }))
    })
    .child(label)
    .on_click(cx.listener(move |_, _, _, cx| cx.emit(CardAction(event.clone()))))
}

/// WebhookCard: a compact record of an incoming webhook that woke this Bot.
/// The payload preview is already redacted and marked as untrusted data.
fn webhook_card(value: &Value) -> AnyElement {
    let name = value["name"]
        .as_str()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or("Webhook")
        .to_string();
    let event = value["event"].as_str().unwrap_or_default().to_string();
    let preview = value["preview"].as_str().unwrap_or_default().to_string();
    let delivery = value["deliveryId"].as_str().unwrap_or_default().to_string();
    let received = value["receivedAt"].as_u64().unwrap_or(0);
    let id = value["id"].as_str().unwrap_or_default().to_string();
    let when = if received > 0 {
        super::scheduler::when(received, native_code_core::time::now_ms())
    } else {
        String::new()
    };
    let mut meta = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(11.))
        .text_color(content(0.45))
        .child("Incoming webhook")
        .child(
            div()
                .rounded(px(4.))
                .bg(content(0.08))
                .px(px(5.))
                .py(px(1.))
                .text_color(content(0.62))
                .child("Untrusted data"),
        );
    if !event.trim().is_empty() {
        meta = meta.child(format!("· {}", event.trim()));
    }
    if !when.is_empty() {
        meta = meta.child(format!("· {when}"));
    }
    div()
        .id(SharedString::from(format!("mono-webhook-card-{id}")))
        .debug_selector({
            let id = id.clone();
            move || format!("mono-webhook-card-{id}")
        })
        .role(Role::Group)
        .aria_label(format!("Webhook delivery: {name}"))
        .max_w(px(460.))
        .min_w(px(280.))
        .rounded(px(14.))
        .border_1()
        .border_color(content(0.12))
        .bg(content(0.035))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .size(px(30.))
                        .flex_shrink_0()
                        .rounded(px(9.))
                        .bg(content(0.08))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("zap", 15.).text_color(content(0.75))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(content(0.95))
                                .child(name),
                        )
                        .child(meta),
                ),
        )
        .when(!preview.trim().is_empty(), |d| {
            d.child(
                div()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(content(0.07))
                    .bg(content(0.03))
                    .px_2p5()
                    .py_2()
                    .max_h(px(96.))
                    .overflow_hidden()
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(content(0.65))
                    .child(preview),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_size(px(11.))
                .text_color(content(0.4))
                .child("Delivered to this Bot's chat · marked as untrusted")
                .when(!delivery.is_empty(), |d| {
                    d.child(format!(
                        "Delivery {}",
                        delivery.chars().take(10).collect::<String>()
                    ))
                }),
        )
        .into_any_element()
}

/// AppEventCard: a compact record of a connected-app trigger event that ran a
/// Bot-owned automation. The preview is redacted and marked as untrusted data.
fn app_event_card(value: &Value) -> AnyElement {
    let app = value["app"].as_str().unwrap_or_default().to_string();
    let trigger = value["trigger"].as_str().unwrap_or_default().to_string();
    let automation = value["automationName"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let preview = value["preview"].as_str().unwrap_or_default().to_string();
    let delivery = value["deliveryId"].as_str().unwrap_or_default().to_string();
    let received = value["receivedAt"].as_u64().unwrap_or(0);
    let id = value["id"].as_str().unwrap_or_default().to_string();
    let when = if received > 0 {
        super::scheduler::when(received, native_code_core::time::now_ms())
    } else {
        String::new()
    };
    let title = if trigger.trim().is_empty() {
        "App event".to_string()
    } else {
        trigger.trim().to_string()
    };
    let mut meta = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(11.))
        .text_color(content(0.45))
        .child(if app.trim().is_empty() {
            "Connected app event".to_string()
        } else {
            format!("App event · {app}")
        })
        .child(
            div()
                .rounded(px(4.))
                .bg(content(0.08))
                .px(px(5.))
                .py(px(1.))
                .text_color(content(0.62))
                .child("Untrusted data"),
        );
    if !when.is_empty() {
        meta = meta.child(format!("· {when}"));
    }
    div()
        .id(SharedString::from(format!("mono-app-event-card-{id}")))
        .debug_selector({
            let id = id.clone();
            move || format!("mono-app-event-card-{id}")
        })
        .role(Role::Group)
        .aria_label(format!("App event delivery: {title}"))
        .max_w(px(460.))
        .min_w(px(280.))
        .rounded(px(14.))
        .border_1()
        .border_color(content(0.12))
        .bg(content(0.035))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .size(px(30.))
                        .flex_shrink_0()
                        .rounded(px(9.))
                        .bg(content(0.08))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("zap", 15.).text_color(content(0.75))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(content(0.95))
                                .child(title),
                        )
                        .child(meta),
                ),
        )
        .when(!automation.trim().is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(11.5))
                    .text_color(content(0.55))
                    .child(format!("Ran automation · {automation}")),
            )
        })
        .when(!preview.trim().is_empty(), |d| {
            d.child(
                div()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(content(0.07))
                    .bg(content(0.03))
                    .px_2p5()
                    .py_2()
                    .max_h(px(96.))
                    .overflow_hidden()
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(content(0.65))
                    .child(preview),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_size(px(11.))
                .text_color(content(0.4))
                .child("Delivered to this Bot's chat · marked as untrusted")
                .when(!delivery.is_empty(), |d| {
                    d.child(format!(
                        "Delivery {}",
                        delivery.chars().take(10).collect::<String>()
                    ))
                }),
        )
        .into_any_element()
}

/// AutomationCard: a live, interactive automation surface inside a Bot chat.
/// Its controls are real: toggle/pause/resume, run now, edit in Automations,
/// and undo for an automation deleted from this chat.
fn automation(value: &Value, cx: &mut Context<crate::transcript::TranscriptView>) -> AnyElement {
    let automation_id = value["automationId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let deleted = value["deleted"] == true;
    let undoable = value["undoable"] == true;
    let enabled = value["enabled"] == true;
    let title = value["title"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .unwrap_or("Automation")
        .to_string();
    let trigger = value["trigger"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .unwrap_or("Manual only")
        .to_string();
    let trigger_kind = value["triggerKind"].as_str().unwrap_or("time");
    let trigger_glyph: &'static str = match trigger_kind {
        "time" => "clock",
        "github" => "inbox-github",
        "linear" => "inbox-linear",
        "jira" => "inbox-jira",
        "azuredevops" => "inbox-azuredevops",
        "gitlab" => "inbox-gitlab",
        _ => "zap",
    };
    let now = native_code_core::time::now_ms();
    let next = value["nextRunAt"].as_u64().filter(|at| *at > 0);
    let last = value["lastRunAt"].as_u64().filter(|at| *at > 0);
    let status = value["lastRunStatus"].as_str();
    let (status_label, status_ink) = automation_status_label(status);
    let error = value["lastRunError"]
        .as_str()
        .filter(|text| !text.trim().is_empty());
    let project = value["cwd"]
        .as_str()
        .filter(|cwd| !cwd.trim().is_empty())
        .map(|cwd| {
            std::path::Path::new(cwd).file_name().map_or_else(
                || cwd.to_string(),
                |name| name.to_string_lossy().to_string(),
            )
        })
        .unwrap_or_default();
    let runtime = match value["runtimeMode"].as_str() {
        Some("read-only") => "Read-only",
        Some("supervised") => "Supervised",
        Some("auto-accept-edits") => "Auto-accept edits",
        Some("full-access") => "Full access",
        _ => "Auto",
    };
    let state = if deleted {
        ("Deleted", content(0.45))
    } else if enabled {
        ("Active", content(0.82))
    } else {
        ("Paused", content(0.5))
    };
    let next_label = if deleted {
        "No longer scheduled".to_string()
    } else if !enabled {
        "Paused · no next run".to_string()
    } else if let Some(at) = next {
        format!("Next {}", super::scheduler::when(at, now))
    } else {
        "No scheduled runs".to_string()
    };
    let last_label = match last {
        Some(at) => format!(
            "Last {} · {}",
            super::scheduler::when(at, now),
            status_label
        ),
        None => "Not run yet".to_string(),
    };
    let automation_id_for_toggle = automation_id.clone();
    let toggle = div()
        .id(SharedString::from(format!(
            "mono-automation-toggle-{automation_id}"
        )))
        .debug_selector({
            let id = automation_id.clone();
            move || format!("mono-automation-toggle-{id}")
        })
        .role(Role::Button)
        .aria_label(if enabled {
            "Pause automation"
        } else {
            "Resume automation"
        })
        .aria_toggled(if enabled {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .tab_index(0)
        .focus(crate::primitives::focus_ring)
        .cursor_pointer()
        .h(px(22.))
        .w(px(38.))
        .flex_shrink_0()
        .rounded_full()
        .border_1()
        .border_color(content(if enabled { 0.22 } else { 0.12 }))
        .bg(content(if enabled { 0.16 } else { 0.05 }))
        .px(px(3.))
        .flex()
        .items_center()
        .when(enabled, |d| d.justify_end())
        .when(!enabled, |d| d.justify_start())
        .hover(|style| style.border_color(content(0.32)))
        .child(
            div()
                .size(px(14.))
                .rounded_full()
                .bg(content(if enabled { 0.92 } else { 0.45 })),
        )
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(CardAction(json!({
                "type": "automation",
                "action": "toggle",
                "automationId": automation_id_for_toggle,
            })));
        }));

    let controls: AnyElement = if deleted {
        if undoable {
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(automation_button(
                    SharedString::from(format!("mono-automation-undo-{automation_id}")),
                    "Undo",
                    Some("undo"),
                    true,
                    "undo",
                    automation_id.clone(),
                    cx,
                ))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(content(0.4))
                        .child("Restores the automation and its schedule."),
                )
                .into_any_element()
        } else {
            div()
                .text_size(px(11.5))
                .text_color(content(0.4))
                .child("This automation is no longer available.")
                .into_any_element()
        }
    } else {
        let pause_action = if enabled { "pause" } else { "resume" };
        let pause_label = if enabled { "Pause" } else { "Resume" };
        let pause_glyph = if enabled { "queue-pause" } else { "play" };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .child(toggle)
            .child(automation_button(
                SharedString::from(format!("mono-automation-run-{automation_id}")),
                "Run now",
                Some("play"),
                true,
                "run",
                automation_id.clone(),
                cx,
            ))
            .child(automation_button(
                SharedString::from(format!("mono-automation-{pause_action}-{automation_id}")),
                pause_label,
                Some(pause_glyph),
                false,
                pause_action,
                automation_id.clone(),
                cx,
            ))
            .child(automation_button(
                SharedString::from(format!("mono-automation-edit-{automation_id}")),
                "Edit",
                Some("pencil-edit"),
                false,
                "edit",
                automation_id.clone(),
                cx,
            ))
            .into_any_element()
    };

    div()
        .id(SharedString::from(format!(
            "mono-automation-card-{automation_id}"
        )))
        .debug_selector({
            let id = automation_id.clone();
            move || format!("mono-automation-card-{id}")
        })
        .role(Role::Group)
        .aria_label(format!("Automation: {title}"))
        .max_w(px(460.))
        .min_w(px(280.))
        .rounded(px(14.))
        .border_1()
        .border_color(content(if deleted { 0.08 } else { 0.12 }))
        .bg(content(0.035))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .when(deleted, |d| d.opacity(0.78))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .size(px(30.))
                        .flex_shrink_0()
                        .rounded(px(9.))
                        .bg(content(0.06))
                        .border_1()
                        .border_color(content(0.08))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("zap", 14.).text_color(content(if deleted {
                            0.35
                        } else {
                            0.75
                        }))),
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
                                .debug_selector({
                                    let id = automation_id.clone();
                                    move || format!("mono-automation-title-{id}")
                                })
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.5))
                                .line_height(px(19.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(content(if deleted { 0.62 } else { 0.95 }))
                                .child(title),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .min_w_0()
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(content(0.5))
                                .child(icon(trigger_glyph, 12.).text_color(content(0.45)))
                                .child(div().min_w_0().truncate().child(if project.is_empty() {
                                    trigger.clone()
                                } else {
                                    format!("{trigger} · {project}")
                                })),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "mono-automation-state-{automation_id}"
                        )))
                        .debug_selector({
                            let id = automation_id.clone();
                            move || format!("mono-automation-state-{id}")
                        })
                        .role(Role::Status)
                        .aria_label(format!("{} · {}", state.0, runtime))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .h(px(22.))
                        .px_2()
                        .rounded_full()
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.045))
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(state.1)
                        .child(div().size(px(5.)).rounded_full().bg(state.1))
                        .child(state.0),
                ),
        )
        .child(
            div()
                .debug_selector({
                    let id = automation_id.clone();
                    move || format!("mono-automation-runs-{id}")
                })
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x_2()
                .gap_y_0p5()
                .text_size(px(11.5))
                .line_height(px(16.))
                .text_color(content(0.45))
                .child(next_label)
                .child(div().size(px(3.)).rounded_full().bg(content(0.2)))
                .child(div().text_color(status_ink.opacity(0.9)).child(last_label))
                .child(div().text_color(content(0.32)).child(runtime)),
        )
        .when_some(error, |d, error| {
            d.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(status_fail())
                    .child(format!("Last error: {error}")),
            )
        })
        .child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(content(0.06))
                .child(controls),
        )
        .into_any_element()
}

/// `chosen` is the reply sent after the card, if any, which answers it.
pub(crate) fn render(
    value: &Value,
    chosen: Option<&str>,
    motion: DelegationMotion,
    expanded: bool,
    cx: &mut Context<crate::transcript::TranscriptView>,
) -> AnyElement {
    let kind = value["type"].as_str().unwrap_or_default();
    match kind {
        "document" => return artifact(value, cx),
        "choices" => return choices(value, chosen, cx),
        "automation" => return automation(value, cx),
        "webhook" => return webhook_card(value),
        "app_event" => return app_event_card(value),
        "delegation" => return delegation_card(value, false, motion, expanded, cx),
        "delegation-reply" => return delegation_card(value, true, motion, expanded, cx),
        "session" => {
            let id = value["sessionId"].as_i64().unwrap_or_default();
            let view = value["state"]
                .as_str()
                .map(|state| crate::transcript::LaunchView {
                    title: value["title"].as_str().unwrap_or("Agent session").into(),
                    state: match state {
                        "working" => "working",
                        "input" => "input",
                        "draft" => "draft",
                        "failed" => "failed",
                        "stopped" => "stopped",
                        _ => "done",
                    },
                    harness: value["harness"].as_str().unwrap_or_default().into(),
                    cwd: value["cwd"].as_str().unwrap_or_default().into(),
                    ..Default::default()
                });
            return launch(id, view.as_ref(), cx);
        }
        _ => {}
    }
    let title = value["title"]
        .as_str()
        .or_else(|| value["name"].as_str())
        .unwrap_or(match kind {
            "pr" => "Pull request",
            "session" => "Session",
            "habit" => "Suggested habit",
            _ => "",
        })
        .to_string();
    let card = value.clone();
    let glyph = match kind {
        "pr" => "git-pull-request",
        "session" => "message-square",
        "habit" => "clock",
        _ => "file",
    };
    div()
        .rounded_lg()
        .border_1()
        .border_color(content(0.12))
        .bg(content(0.035))
        .p_3()
        .max_w(px(480.))
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(icon(glyph, 16.))
                .child(title),
        )
        .when_some(
            value["note"].as_str().or_else(|| value["summary"].as_str()),
            |d, n| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.55))
                        .child(n.to_string()),
                )
            },
        )
        .when(kind == "session", |d| {
            d.child(
                div()
                    .text_size(px(12.))
                    .text_color(content(0.5))
                    .child(value["state"].as_str().unwrap_or("Saved").to_string()),
            )
        })
        .when(kind == "pr", |d| {
            d.child(
                div()
                    .text_size(px(12.))
                    .text_color(content(0.5))
                    .child(format!(
                        "{} #{} · {}",
                        value["repo"].as_str().unwrap_or_default(),
                        value["number"],
                        value["state"].as_str().unwrap_or("GitHub")
                    )),
            )
        })
        .when(kind == "habit", |d| {
            d.child(
                div().text_size(px(12.)).text_color(content(0.5)).child(
                    serde_json::from_value::<habits::Schedule>(value["schedule"].clone())
                        .map(|s| s.label())
                        .unwrap_or_default(),
                ),
            )
        })
        .child(
            panels::button(
                "mono-card-open",
                if kind == "habit" && value["started"] != true {
                    "Start habit"
                } else {
                    "Open"
                },
            )
            .bg(content(0.08))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(CardAction(card.clone())))),
        )
        .into_any_element()
}
/// launchedSessionState: where a session the Mono started stands.
fn launched_state(session: &Conversation, cx: &App) -> &'static str {
    if session.needs_approval() {
        "input"
    } else if session.busy {
        "working"
    } else if !session.summary.has_messages {
        "draft"
    } else if !session.mono_history_ready() {
        // Loading history is transitional, never a settled failure.
        "working"
    } else {
        match session.external_outcome(cx) {
            (false, status) if status.starts_with("Stopped") => "stopped",
            (false, _) => "failed",
            _ => "done",
        }
    }
}
fn model_label_for(provider: &str, model: Option<&str>) -> String {
    model
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .map(|model| {
            crate::pickers::cached_model_name(Kind::from_id(provider), Some(model)).to_string()
        })
        .unwrap_or_default()
}

/// Builds one launched-thread card view from the live session when loaded,
/// falling back to the saved summary and persisted launch metadata. This is
/// what keeps cards accurate across reloads: the state always comes from the
/// session where it exists, not from the original message alone.
pub(crate) fn launch_view_for(
    id: i64,
    launch: Option<&mono::Launch>,
    bot: Option<(&str, &str, u32)>,
    summaries: &[crate::shell::monos::MonoSession],
    owner: &crate::shell::Shell,
    cx: &App,
) -> Option<crate::transcript::LaunchView> {
    let (bot_name, bot_mascot, bot_color) = match bot {
        Some((name, mascot, color)) => {
            (Some(name.to_owned()), Some(mascot.to_owned()), Some(color))
        }
        None => (None, None, None),
    };
    if let Some(view) = owner.mono_session_entity(id) {
        let session = view.read(cx);
        let state = launched_state(session, cx);
        let (started, completed, recorded) = session.latest_turn_timing();
        let persisted_start = launch.map(|launch| launch.started_at).filter(|at| *at > 0);
        let started_at = started.or(persisted_start);
        let duration_ms = if session.busy {
            None
        } else if recorded > 0 {
            Some(recorded)
        } else if let (Some(start), Some(end)) = (started_at, completed) {
            Some(end.saturating_sub(start))
        } else {
            launch
                .and_then(|launch| launch.completed_at)
                .zip(persisted_start)
                .map(|(end, start)| end.saturating_sub(start))
        };
        let error = match state {
            "failed" => session.error_line(cx),
            "stopped" => Some("Stopped".to_owned()),
            _ => None,
        };
        let title = {
            let title = session.summary.title.trim();
            if title.is_empty() {
                launch
                    .map(|launch| launch.title.clone())
                    .unwrap_or_else(|| "Agent session".to_owned())
            } else {
                title.to_owned()
            }
        };
        let mut model = session.mono_model_label().to_string();
        if model.trim().is_empty() {
            model = launch
                .and_then(|launch| launch.model.clone())
                .unwrap_or_default();
        }
        if model.trim().is_empty() {
            model = model_label_for(&session.summary.provider, None);
        }
        return Some(crate::transcript::LaunchView {
            title,
            state,
            harness: session.summary.provider.clone(),
            cwd: session.summary.cwd.clone(),
            model,
            started_at,
            duration_ms,
            error,
            bot_name,
            bot_mascot,
            bot_color,
        });
    }
    let launch = launch?;
    let persisted_start = (launch.started_at > 0).then_some(launch.started_at);
    let duration_ms = launch
        .completed_at
        .zip(persisted_start)
        .map(|(end, start)| end.saturating_sub(start));
    let model = launch
        .model
        .clone()
        .filter(|model| !model.trim().is_empty())
        .unwrap_or_else(|| {
            model_label_for(&launch.harness, owner.session_saved_model(id).as_deref())
        });
    if let Some(summary) = summaries.iter().find(|summary| summary.id == id) {
        let state = if summary.needs_input {
            "input"
        } else if summary.busy {
            "working"
        } else if !summary.has_messages {
            "draft"
        } else if launch.failed {
            "failed"
        } else {
            "done"
        };
        return Some(crate::transcript::LaunchView {
            title: if summary.title.trim().is_empty() {
                launch.title.clone()
            } else {
                summary.title.clone()
            },
            state,
            harness: launch.harness.clone(),
            cwd: if summary.cwd.is_empty() {
                launch.cwd.clone()
            } else {
                summary.cwd.clone()
            },
            model,
            started_at: persisted_start,
            duration_ms,
            error: launch.error.clone(),
            bot_name,
            bot_mascot,
            bot_color,
        });
    }
    Some(crate::transcript::LaunchView {
        title: launch.title.clone(),
        state: "unavailable",
        harness: launch.harness.clone(),
        cwd: launch.cwd.clone(),
        model,
        started_at: persisted_start,
        duration_ms,
        error: launch.error.clone(),
        bot_name,
        bot_mascot,
        bot_color,
    })
}

/// How each session a Mono started stands, for its cards in the chat and on
/// the phone.
pub(crate) fn launch_views(
    mono: &native_code_core::mono::Mono,
    owner: &crate::shell::Shell,
    cx: &App,
) -> HashMap<i64, crate::transcript::LaunchView> {
    // Saved summaries keep cards current without opening their providers.
    let summaries = owner.mono_session_views(cx);
    let label = mono.label();
    let bot = Some((label.as_str(), mono.mascot.as_str(), mono.color));
    mono.launches
        .iter()
        .filter_map(|launch| {
            let mut view =
                launch_view_for(launch.session_id, Some(launch), bot, &summaries, owner, cx)?;
            if view.state == "done" && launch.failed {
                view.state = "failed";
            }
            if view.error.is_none() && launch.failed {
                view.error = launch.error.clone();
            }
            if view.started_at.is_none() && launch.started_at > 0 {
                view.started_at = Some(launch.started_at);
            }
            if view.duration_ms.is_none() {
                view.duration_ms = launch
                    .completed_at
                    .zip(view.started_at)
                    .map(|(end, start)| end.saturating_sub(start));
            }
            if view.title.trim().is_empty() {
                view.title = launch.title.clone();
            }
            if view.model.trim().is_empty() {
                view.model = launch.model.clone().unwrap_or_default();
            }
            Some((launch.session_id, view))
        })
        .collect()
}

/// Live views for a caller transcript's launch cards outside a Bot roster:
/// the state comes from the session itself, so reloads keep working.
pub(crate) fn session_launch_views(
    ids: &[i64],
    owner: &crate::shell::Shell,
    cx: &App,
) -> HashMap<i64, crate::transcript::LaunchView> {
    if ids.is_empty() {
        return HashMap::new();
    }
    let summaries = owner.mono_session_views(cx);
    ids.iter()
        .filter_map(|id| {
            launch_view_for(*id, None, None, &summaries, owner, cx).map(|view| (*id, view))
        })
        .collect()
}
impl Monos {
    pub(super) fn refresh_cards(&mut self, cx: &mut Context<Self>) {
        let Some(mono) = self.current().cloned() else {
            return;
        };
        let Some(chat) = self.chat() else {
            return;
        };
        let now = native_code_core::time::now_ms();
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let (mut launches, summaries) = {
            let shell = owner.read(cx);
            (launch_views(&mono, shell, cx), shell.mono_session_views(cx))
        };
        let transcript = chat.read(cx).transcript.clone();
        let label = mono.label();
        let bot = Some((label.as_str(), mono.mascot.as_str(), mono.color));
        for id in transcript.read(cx).launch_ids() {
            if launches.contains_key(&id) {
                continue;
            }
            if let Some(view) = launch_view_for(id, None, bot, &summaries, owner.read(cx), cx) {
                launches.insert(id, view);
            }
        }
        self.apply_launch_views(&mono.id, launches, cx);
        // Only mutable cards need a snapshot; never clone the conversation's
        // prose or tool output while refreshing a few card states.
        let cards = chat
            .read(cx)
            .mono_rows(cx)
            .iter()
            .enumerate()
            .filter(|(_, r)| r.role == "mono-card")
            .map(|(index, row)| (index, row.text.clone()))
            .collect::<Vec<_>>();
        for (index, text) in cards {
            let Ok(mut value) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            // A retired card stays retired; refreshing it would bring it back.
            if value["dismissed"] == true {
                continue;
            }
            let original = value.clone();
            let Some(id) = value["id"].as_str().map(str::to_owned) else {
                continue;
            };
            if value["type"] == "session" {
                if let Some(session) = value["sessionId"].as_i64().and_then(|id| {
                    self.owner
                        .upgrade()
                        .and_then(|o| o.read(cx).mono_session_entity(id))
                }) {
                    let session = session.read(cx);
                    value["title"] = json!(session.summary.title);
                    value["state"] = json!(launched_state(session, cx));
                    value["harness"] = json!(session.summary.provider);
                    value["cwd"] = json!(session.summary.cwd);
                }
            } else if value["type"] == "habit" {
                value["started"] = json!(self.habits.iter().any(|h| h.id == format!("card-{id}")));
            } else if value["type"] == "document" {
                if let Some(document) = mono
                    .documents
                    .iter()
                    .find(|d| Some(d.id.as_str()) == value["documentId"].as_str())
                {
                    value["title"] = json!(document.title);
                    value["kind"] = json!(document.kind);
                    value["summary"] = json!(document.summary);
                }
            } else if value["type"] == "pr" {
                if self
                    .card_refresh
                    .get(&id)
                    .is_some_and(|at| now.saturating_sub(*at) < 60000)
                {
                    continue;
                }
                self.card_refresh.insert(id.clone(), now);
                let cwd = mono
                    .project(&self.root, None)
                    .unwrap_or_else(|_| mono.workspace(&self.root).to_string_lossy().into_owned());
                let repo = value["repo"].as_str().map(str::to_owned);
                let number = value["number"].as_u64().unwrap_or(0);
                let view = chat.clone();
                let work = cx
                    .background_executor()
                    .spawn(async move { mono::cards::pull_request(&cwd, repo.as_deref(), number) });
                cx.spawn(async move |_, cx| {
                    if let Ok(metadata) = work.await {
                        for key in ["title", "state", "url", "isDraft", "additions", "deletions"] {
                            value[key] = metadata[key].clone();
                        }
                        let _ = view.update(cx, |v, cx| v.mono_patch_card(index, &id, value, cx));
                    }
                })
                .detach();
                continue;
            } else if value["type"] == "automation" {
                let Some(automation_id) = value["automationId"].as_str().map(str::to_owned) else {
                    continue;
                };
                // A Bot-deleted card keeps its undo action until restored or
                // undone; everything else stays live from the automation store.
                if value["deleted"] == true && value["undoable"] == true {
                    continue;
                }
                if self
                    .card_refresh
                    .get(&id)
                    .is_some_and(|at| now.saturating_sub(*at) < 2000)
                {
                    continue;
                }
                self.card_refresh.insert(id.clone(), now);
                let store = self.store.clone();
                let view = chat.clone();
                let original_value = value.clone();
                let card_id = id.clone();
                let work = cx.background_executor().spawn(async move {
                    let path = {
                        let db = locked(&store)?;
                        db.database_path().to_path_buf()
                    };
                    let mut service = native_code_core::automations::Service::open(&path)?;
                    service.get(&automation_id)
                });
                cx.spawn(async move |_, cx| {
                    let Ok(automation) = work.await else {
                        return;
                    };
                    let next = match automation {
                        Some(automation) => {
                            native_code_core::mono::automations::card_view(&automation)
                        }
                        None => {
                            let mut card = original_value.clone();
                            card["deleted"] = json!(true);
                            card["undoable"] = json!(false);
                            card
                        }
                    };
                    if next != original_value {
                        let _ =
                            view.update(cx, |v, cx| v.mono_patch_card(index, &card_id, next, cx));
                    }
                })
                .detach();
                continue;
            }
            if value != original {
                let _ = chat.update(cx, |v, cx| v.mono_patch_card(index, &id, value, cx));
            }
        }
    }

    /// Refresh automation cards immediately after the automation engine
    /// starts or finishes a run, instead of waiting for the next tick.
    pub(crate) fn refresh_automation_cards_now(&mut self, cx: &mut Context<Self>) {
        self.card_refresh
            .retain(|id, _| !id.starts_with("automation-"));
        self.refresh_cards(cx);
    }

    /// Apply fresh launched-thread views to the Mono's chat transcript and
    /// remember settled outcomes/timing on its roster launches, so the cards
    /// stay correct after a reload. Safe to call from the Shell's session
    /// change handler: it never reads the Shell.
    pub(crate) fn apply_launch_views(
        &mut self,
        mono_id: &str,
        launches: HashMap<i64, crate::transcript::LaunchView>,
        cx: &mut Context<Self>,
    ) {
        let chats: Vec<_> = self
            .bot_chats(mono_id)
            .map(|(_, chat)| chat.clone())
            .collect();
        for chat in chats {
            let transcript = chat.read(cx).transcript.clone();
            transcript.update(cx, |t, cx| t.set_launches(launches.clone(), cx));
        }
        let now = native_code_core::time::now_ms();
        let mut persist = false;
        if let Some(mono) = self.roster.get_mut(mono_id) {
            for launch in &mut mono.launches {
                let Some(view) = launches.get(&launch.session_id) else {
                    continue;
                };
                if launch.started_at == 0
                    && let Some(start) = view.started_at
                {
                    launch.started_at = start;
                    persist = true;
                }
                if matches!(view.state, "done" | "failed" | "stopped") {
                    if launch.completed_at.is_none() {
                        let end = view
                            .started_at
                            .zip(view.duration_ms)
                            .map(|(start, duration)| start.saturating_add(duration))
                            .filter(|end| *end >= launch.started_at)
                            .unwrap_or(now);
                        launch.completed_at = Some(end);
                        launch.failed = view.state == "failed";
                        launch.error = view.error.clone();
                        persist = true;
                    } else if view.state == "failed" && !launch.failed {
                        launch.failed = true;
                        launch.error = view.error.clone();
                        persist = true;
                    }
                } else if matches!(view.state, "working" | "input" | "draft") {
                    if launch.completed_at.is_some() || launch.failed {
                        launch.completed_at = None;
                        launch.failed = false;
                        launch.error = None;
                        persist = true;
                    }
                    if launch.started_at == 0
                        && let Some(start) = view.started_at
                    {
                        launch.started_at = start;
                        persist = true;
                    }
                }
            }
        }
        if persist {
            self.save(cx);
        }
    }
    pub(super) fn hold_card(&mut self, session: i64, mono: &str, value: Value) {
        // One offer of replies at a time: a newer one replaces one still held.
        let choices = value["type"] == "choices";
        let is_choices = |card: &Value| choices && card["type"] == "choices";
        if let Some(run) = self.running.get_mut(&session) {
            run.cards.retain(|card| !is_choices(card));
            run.cards.push(value);
        } else if let Some(mono) = self.roster.get_mut(mono) {
            let thread = mono.thread_of_session(session).unwrap_or(MAIN_THREAD);
            let thread = mono.route_thread(Some(thread)).to_owned();
            let reports = mono.thread_reports_mut(&thread);
            reports.retain(|report| {
                !report
                    .strip_prefix("mono-card:")
                    .and_then(|text| serde_json::from_str::<Value>(text).ok())
                    .is_some_and(|card| is_choices(&card))
            });
            reports.push(format!("mono-card:{value}"));
        }
    }

    /// Runs a control of a card in the chat `key` (a Bot thread).
    pub(super) fn card_action(&mut self, key: &str, value: &Value, cx: &mut Context<Self>) {
        let mono = split_key(key).0;
        if value["type"] != "choice" {
            self.make_active(mono, cx);
            if let Some(handle) = self.parent_window {
                let app: &mut App = cx;
                app.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| window.activate_window());
                });
            }
        }
        match value["type"].as_str().unwrap_or_default() {
            "choice" => {
                if let Some(text) = value["text"].as_str() {
                    self.enqueue(key, text.into(), Vec::new(), false, cx);
                }
            }
            "session" => {
                if let Some(id) = value["sessionId"].as_i64() {
                    self.panel_check = None;
                    self.route = Some(Route::Session(id));
                    self.show_overview(cx);
                    self.overview_tab = OverviewTab::Sessions;
                    cx.notify();
                }
            }
            "document" => {
                if let Some(id) = value["documentId"].as_str() {
                    self.open_document(id, cx);
                    self.panel_check = None;
                    self.route = Some(Route::Document(id.into()));
                    self.show_overview(cx);
                    self.overview_tab = OverviewTab::Documents;
                    cx.notify();
                }
            }
            "habit" => {
                if value["started"] == true {
                    self.show_overview(cx);
                    self.overview_tab = OverviewTab::Habits;
                    self.route = Some(Route::Habit(format!(
                        "card-{}",
                        value["id"].as_str().unwrap_or_default()
                    )));
                    cx.notify();
                    return;
                }
                let result = serde_json::from_value::<habits::Schedule>(value["schedule"].clone())
                    .map_err(|e| e.to_string())
                    .and_then(|schedule| {
                        Habit::new(
                            value["name"].as_str().unwrap_or_default().into(),
                            value["instructions"].as_str().unwrap_or_default().into(),
                            schedule,
                            native_code_core::time::now_ms(),
                        )
                    });
                match result {
                    Ok(mut habit) => {
                        habit.id = format!("card-{}", value["id"].as_str().unwrap_or_default());
                        let root = self.root.clone();
                        let id = mono.to_string();
                        self.file_work(
                            id.clone(),
                            move || {
                                habits::update(&root, &id, |all| {
                                    if !all.iter().any(|h| h.id == habit.id) {
                                        all.push(habit.clone());
                                    }
                                    Ok(())
                                })
                            },
                            cx,
                        );
                        self.show_overview(cx);
                        self.overview_tab = OverviewTab::Habits;
                        self.route = None;
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            "pr" => {
                if let Some(url) = value["url"]
                    .as_str()
                    .filter(|s| s.starts_with("https://github.com/"))
                {
                    cx.open_url(url);
                } else if let (Some(repo), Some(number)) =
                    (value["repo"].as_str(), value["number"].as_u64())
                {
                    cx.open_url(&format!("https://github.com/{repo}/pull/{number}"));
                }
            }
            "open-bot" => {
                if let Some(id) = value["botId"].as_str().filter(|id| !id.is_empty()) {
                    self.open_from_card(id.to_owned(), cx);
                }
            }
            "automation" => self.automation_card_action(key, value, cx),
            _ => (),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn composite(fg: gpui::Hsla, bg: gpui::Hsla) -> gpui::Hsla {
        let (f, b) = (fg.to_rgb(), bg.to_rgb());
        let a = fg.a + bg.a * (1. - fg.a);
        gpui::Rgba {
            r: (f.r * fg.a + b.r * bg.a * (1. - fg.a)) / a,
            g: (f.g * fg.a + b.g * bg.a * (1. - fg.a)) / a,
            b: (f.b * fg.a + b.b * bg.a * (1. - fg.a)) / a,
            a,
        }
        .into()
    }

    fn luminance(color: gpui::Hsla) -> f32 {
        let rgb = color.to_rgb();
        let channel = |value: f32| {
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(rgb.r) + 0.7152 * channel(rgb.g) + 0.0722 * channel(rgb.b)
    }

    fn contrast(a: gpui::Hsla, b: gpui::Hsla) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn delegation_card_tones_clear_wcag_aa_in_dark_and_light_themes() {
        let _restore = crate::theme::configure_for_test();
        let mut preferences = crate::settings::Preferences::default();
        for theme in ["dark", "light"] {
            preferences.theme = theme.into();
            crate::theme::configure(&preferences, false);
            let surface = crate::theme::chat_surface();
            let surface = gpui::Hsla { a: 1., ..surface };
            let card = composite(content(0.035), surface);
            for (alpha, what) in [
                (0.96, "header"),
                (0.84, "quoted body"),
                (0.82, "open action"),
                (0.74, "sent chip"),
                (0.68, "tag and toggle"),
                (0.66, "relative time"),
            ] {
                let ratio = contrast(composite(content(alpha), card), card);
                assert!(
                    ratio >= 4.5,
                    "{theme} delegation {what} contrast {ratio:.2} is below AA"
                );
            }
            let fail = composite(delegation_fail_ink(), card);
            assert!(
                contrast(fail, card) >= 4.5,
                "{theme} delegation error text is below AA"
            );
            let fail_chip = composite(delegation_fail_ink().opacity(0.1), card);
            assert!(
                contrast(delegation_fail_ink(), fail_chip) >= 4.5,
                "{theme} delegation Failed chip is below AA"
            );
            let replied_chip = composite(content(0.1), card);
            assert!(
                contrast(composite(content(0.92), replied_chip), replied_chip) >= 4.5,
                "{theme} delegation Replied chip is below AA"
            );
        }
    }
}
