//! Semantic cards for provider notices: OMP `<system-notice>` jobs and
//! supervised-process updates, advisor notes and plain interjections.
use super::{TranscriptView, tasks};
use crate::theme::*;
use gpui::{AnyElement, Context, Hsla, Role, Transformation, div, percentage, prelude::*, px, rgb};
use native_code_core::transcript::{Interjection, NoticeKind, NoticeStatus};

fn tone(status: NoticeStatus) -> Hsla {
    let light = is_light();
    match status {
        NoticeStatus::Completed => {
            if light {
                rgb(0x0f7a56).into()
            } else {
                rgb(0x4ade80).into()
            }
        }
        NoticeStatus::Failed => {
            if light {
                rgb(0xb42318).into()
            } else {
                rgb(0xf87171).into()
            }
        }
        NoticeStatus::Running => accent_text(),
        NoticeStatus::Cancelled | NoticeStatus::Warning => {
            if light {
                rgb(0x8a5a00).into()
            } else {
                rgb(0xfbbf24).into()
            }
        }
        NoticeStatus::Info => content(if light { 0.7 } else { 0.6 }),
    }
}

fn glyph(status: NoticeStatus, kind: NoticeKind) -> &'static str {
    match status {
        NoticeStatus::Completed => "check-circle",
        NoticeStatus::Failed => "circle-x",
        NoticeStatus::Running => "loader-03",
        NoticeStatus::Cancelled => "cancel-01",
        NoticeStatus::Warning => "alert-circle",
        NoticeStatus::Info => match kind {
            NoticeKind::Job => "terminal",
            NoticeKind::Process => "play",
            NoticeKind::Advisor => "ai-idea",
            NoticeKind::Reminder => "alert-circle",
            NoticeKind::Info => "sparkles",
        },
    }
}

fn chip(label: &str, color: Hsla) -> gpui::Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(7.))
        .py(px(2.))
        .rounded_full()
        .bg(color.opacity(if is_light() { 0.1 } else { 0.16 }))
        .text_size(px(11.))
        .line_height(px(14.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(color)
        .child(div().size(px(5.)).rounded_full().bg(color))
        .child(label.to_owned())
}

impl TranscriptView {
    pub(super) fn notice_card(
        &mut self,
        note: &Interjection,
        start: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = note.card();
        let structured = matches!(card.kind, NoticeKind::Job | NoticeKind::Process);
        let color = tone(card.status);
        let detail_lines = card.detail.lines().count();
        let detail_chars = card.detail.chars().count();
        let long_detail = detail_lines > 4 || detail_chars > 320;
        let command_multiline = card
            .command
            .as_ref()
            .is_some_and(|command| command.contains('\n'));
        let expandable = if structured {
            !card.detail.is_empty() || command_multiline
        } else {
            long_detail
        };
        let key = format!("notice:{start}");
        let open = self.agent_panels.part_open(&key, false);
        let toggle_key = key.clone();
        let expanded_visible = self.agent_panels.part_visible(&key, open);
        let width = tasks::panel_width(self, start);

        // Header: status tile, human title, semantic chip, exit badge and a
        // concise summary. XML tags never reach this layer.
        let mark: AnyElement = if card.status == NoticeStatus::Running && !cx.reduce_motion() {
            div()
                .size(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .child(crate::session_mark::spinner(
                    ("notice-spinner", start),
                    crate::pulse::Rate::Smooth,
                ))
                .into_any_element()
        } else {
            icon(glyph(card.status, card.kind), 15.)
                .text_color(color)
                .into_any_element()
        };
        let tile = div()
            .size(px(28.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .bg(color.opacity(if is_light() { 0.1 } else { 0.14 }))
            .border_1()
            .border_color(color.opacity(if is_light() { 0.16 } else { 0.22 }))
            .child(mark);

        let mut header_text = div()
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_w_0()
                    .child(
                        div()
                            .debug_selector(move || format!("notice-title-{start}"))
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(13.5))
                            .line_height(px(18.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.94))
                            .child(card.title.clone()),
                    )
                    .child(chip(&card.status_label, color))
                    .when_some(
                        card.exit_code.filter(|_| card.kind == NoticeKind::Process),
                        |d, code| {
                            d.child(
                                div()
                                    .debug_selector(move || format!("notice-exit-{start}"))
                                    .flex_shrink_0()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(color.opacity(0.24))
                                    .font_family(crate::fonts::mono())
                                    .text_size(px(11.))
                                    .line_height(px(14.))
                                    .text_color(color)
                                    .child(format!("exit {code}")),
                            )
                        },
                    ),
            )
            .when(!card.summary.is_empty(), |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("notice-summary-{start}"))
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5))
                        .line_height(px(18.))
                        .text_color(content(0.72))
                        .child(card.summary.clone()),
                )
            })
            .when_some(card.hint.clone(), |d, hint| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(color.opacity(0.9))
                        .child(icon("alert-circle", 12.).text_color(color))
                        .child(div().min_w_0().truncate().child(hint)),
                )
            })
            .when_some(card.meta.clone(), |d, meta| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(content(0.68))
                        .child(icon("search-01", 12.).text_color(content(0.55)))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(format!("Matched /{meta}/")),
                        ),
                )
            });

        // Structured notices keep the shell command visible in one quiet
        // monospace line; the full text opens with the details disclosure.
        let preview = card.command.as_ref().and_then(|command| {
            let first = command.lines().next().unwrap_or("").trim();
            if first.is_empty() {
                return None;
            }
            let rest = command.lines().count().saturating_sub(1);
            Some((first.to_owned(), rest))
        });
        if let Some((line, rest)) = preview {
            header_text = header_text.child(
                div()
                    .debug_selector(move || format!("notice-command-preview-{start}"))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_w_0()
                    .mt(px(1.))
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(7.))
                    .bg(content(0.045))
                    .border_1()
                    .border_color(content(0.06))
                    .child(icon("terminal", 12.).text_color(content(0.42)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_family(crate::fonts::mono())
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(content(0.72))
                            .child(line),
                    )
                    .when(rest > 0, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(content(0.68))
                                .child(format!("+{rest} lines")),
                        )
                    }),
            );
        }

        let header = div()
            .flex()
            .items_start()
            .gap(px(10.))
            .px(px(12.))
            .py(px(10.))
            .child(tile)
            .child(header_text);

        let mut card_el = div()
            .id(("interjection", start))
            .debug_selector(move || format!("notice-{start}"))
            .role(Role::Group)
            .aria_label(if card.summary.is_empty() {
                format!("{} · {}", card.title, card.status_label)
            } else {
                format!("{}: {} · {}", card.title, card.summary, card.status_label)
            })
            .w_full()
            .min_w_0()
            .rounded(px(12.))
            .border_1()
            .border_color(content(if is_light() { 0.095 } else { 0.085 }))
            .bg(content(if is_light() { 0.028 } else { 0.035 }))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header);

        // Plain notes (advisor, custom notices) show their body directly.
        // Long ones keep the historical inline clamp without a disclosure dump.
        if !structured && !card.detail.is_empty() {
            let open_plain = !long_detail || self.expanded.contains(&start);
            card_el = card_el.child(
                div()
                    .debug_selector(move || format!("notice-body-{start}"))
                    .min_w_0()
                    .px(px(12.))
                    .pb(px(10.))
                    .pl(px(12. + 28. + 10.))
                    .when(!open_plain, |d| d.max_h(px(58.)).overflow_hidden())
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(content(0.78))
                    .child(card.detail.clone()),
            );
            if long_detail {
                let toggle_start = start;
                card_el = card_el.child(
                    div()
                        .id(("interjection-expand", start))
                        .debug_selector(move || format!("notice-plain-expand-{start}"))
                        .role(Role::Button)
                        .aria_expanded(open_plain)
                        .aria_label(if open_plain { "Show less" } else { "Show more" })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .px(px(12.))
                        .py(px(7.))
                        .border_t_1()
                        .border_color(content(0.05))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(content(0.68))
                        .hover(|s| s.bg(content(0.05)).text_color(content(0.95)))
                        .child(
                            icon(
                                if open_plain {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                },
                                12.,
                            )
                            .text_color(content(0.58)),
                        )
                        .child(if open_plain { "Show less" } else { "Show more" })
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle(toggle_start, cx);
                        })),
                );
            }
        }

        // Structured notices open their command/output through the shared
        // disclosure motion, so height and opacity ease without a layout snap.
        if structured && expanded_visible {
            let mut body = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(12.))
                .pb(px(10.));
            if command_multiline && let Some(command) = card.command.clone() {
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(14.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(content(0.68))
                                .child("Command"),
                        )
                        .child(
                            div()
                                .debug_selector(move || format!("notice-command-{start}"))
                                .min_w_0()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(content(0.07))
                                .bg(content(0.045))
                                .px(px(10.))
                                .py(px(8.))
                                .font_family(crate::fonts::mono())
                                .text_size(px(12.))
                                .line_height(px(19.))
                                .text_color(content(0.76))
                                .child(command),
                        ),
                );
            }
            if !card.detail.is_empty() {
                let lines = card.detail.lines().count();
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(11.))
                                .line_height(px(14.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(content(0.68))
                                .child(if card.status == NoticeStatus::Failed {
                                    "Error output"
                                } else {
                                    "Output"
                                })
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::NORMAL)
                                        .text_color(content(0.68))
                                        .child(format!(
                                            "{lines} {}",
                                            if lines == 1 { "line" } else { "lines" }
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .id(("notice-output", start))
                                .debug_selector(move || format!("notice-detail-{start}"))
                                .min_w_0()
                                .max_h(px(320.))
                                .overflow_y_scroll()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(if card.status == NoticeStatus::Failed {
                                    color.opacity(0.2)
                                } else {
                                    content(0.07)
                                })
                                .bg(content(0.045))
                                .px(px(10.))
                                .py(px(8.))
                                .font_family(crate::fonts::mono())
                                .text_size(px(12.))
                                .line_height(px(19.))
                                .text_color(content(0.76))
                                .child(card.detail.clone()),
                        ),
                );
            }
            card_el = card_el.child(tasks::disclosure(
                self,
                &key,
                open,
                width,
                body.into_any_element(),
            ));
        }

        // Plain notes already render their own clamp toggle above; only
        // structured notices use the animated disclosure button.
        if structured && expandable {
            let label = if open {
                "Hide details"
            } else if command_multiline && card.detail.is_empty() {
                "Show command"
            } else {
                "Show details"
            };
            let rotation = self.agent_panels.progress(&key, open).2;
            card_el = card_el.child(
                div()
                    .id(("notice-expand", start))
                    .debug_selector(move || format!("notice-expand-{start}"))
                    .role(Role::Button)
                    .aria_expanded(open)
                    .aria_label(label)
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(12.))
                    .py(px(7.))
                    .border_t_1()
                    .border_color(content(0.05))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(content(0.68))
                    .hover(|s| s.bg(content(0.05)).text_color(content(0.95)))
                    .child(
                        icon("chevron-right", 12.)
                            .text_color(content(0.58))
                            .with_transformation(Transformation::rotate(percentage(
                                rotation * 0.25,
                            ))),
                    )
                    .child(label)
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_agent_part(toggle_key.clone(), !open, start, cx);
                    })),
            );
        }

        div()
            .w_full()
            .min_w_0()
            .py_1()
            .child(card_el)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Bounds, TestAppContext, WindowBounds, WindowOptions, point, size};
    use native_code_core::transcript::Row;

    fn row(role: &str, text: impl Into<String>) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }

    fn note(custom_type: &str, text: &str) -> Row {
        let note = Interjection {
            text: text.into(),
            custom_type: custom_type.into(),
            severity: None,
        };
        row("interjection", serde_json::to_string(&note).unwrap())
    }

    fn render(window: gpui::WindowHandle<TranscriptView>, cx: &mut TestAppContext) {
        window.update(cx, |_, _, cx| cx.notify()).unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
    }

    #[gpui::test]
    fn omp_notices_render_as_semantic_cards_and_expand_details(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(900.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| TranscriptView::new()),
            )
            .unwrap()
        });
        let async_result = "<system-notice>\nBackground job cargo-check (cargo check -p native-code-core\ncargo test -p native-code-core transcript::notice) has completed.\nResume your work using the result below.\nrunning 6 tests\ntest one ... ok\ntest two ... ok\n\nexit=0\n</system-notice>";
        window
            .update(cx, |view, _, cx| {
                view.smooth_reveal = false;
                view.patch(
                    0,
                    vec![
                        row("user", "Check the build and launch the app"),
                        note("async-result", async_result),
                        note(
                            "launch-completion",
                            "Supervised process nc-app failed with exit code 255.",
                        ),
                        note("custom", "Plain note stays exactly as written."),
                        note(
                            "custom",
                            "A long plain note that clamps after four lines or 320 characters. Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur.",
                        ),
                    ],
                    cx,
                );
                view.work_folds.insert(1, true);
            })
            .unwrap();
        render(window, cx);
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        // Structured cards hide their output until asked; plain notes stay visible.
        assert!(visual.debug_bounds("notice-1").is_some());
        assert!(visual.debug_bounds("notice-title-1").is_some());
        assert!(visual.debug_bounds("notice-command-preview-1").is_some());
        assert!(visual.debug_bounds("notice-detail-1").is_none());
        assert!(visual.debug_bounds("notice-exit-2").is_some());
        assert!(visual.debug_bounds("notice-body-3").is_some());
        assert!(visual.debug_bounds("notice-expand-2").is_none());
        // Long plain notes have exactly one clamp toggle (no duplicate
        // "Show more" disclosure) and it expands the body in place.
        let plain_toggle = visual
            .debug_bounds("notice-plain-expand-4")
            .expect("plain note clamp toggle");
        assert!(visual.debug_bounds("notice-expand-4").is_none());
        let clamped = visual.debug_bounds("notice-body-4").expect("plain body");
        visual.simulate_click(plain_toggle.center(), Default::default());
        render(window, cx);
        let expanded = visual
            .debug_bounds("notice-body-4")
            .expect("expanded plain body");
        assert!(expanded.size.height > clamped.size.height);
        let plain_less = visual
            .debug_bounds("notice-plain-expand-4")
            .expect("plain note collapse toggle");
        visual.simulate_click(plain_less.center(), Default::default());
        render(window, cx);
        // Expanding the job reveals its multiline command and output.
        let expand = visual
            .debug_bounds("notice-expand-1")
            .expect("expand button");
        // (plain note check above already exercised its own toggle)
        visual.simulate_click(expand.center(), Default::default());
        render(window, cx);
        let detail = visual
            .debug_bounds("notice-detail-1")
            .expect("output panel after expanding");
        let command = visual
            .debug_bounds("notice-command-1")
            .expect("multiline command after expanding");
        assert!(detail.size.height > px(20.));
        assert!(command.size.height >= px(20.));
        assert!(visual.debug_bounds("notice-summary-2").is_some());
        // Collapsing removes the animated body from layout.
        let collapse = visual.debug_bounds("notice-expand-1").expect("hide button");
        visual.simulate_click(collapse.center(), Default::default());
        render(window, cx);
        assert!(visual.debug_bounds("notice-detail-1").is_none());
    }

    fn luminance(color: Hsla) -> f32 {
        let rgba = color.to_rgb();
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(rgba.r) + 0.7152 * linear(rgba.g) + 0.0722 * linear(rgba.b)
    }

    fn contrast_over(foreground: Hsla, background: Hsla) -> f32 {
        let fg = foreground.to_rgb();
        let bg = background.to_rgb();
        let alpha = fg.a.clamp(0., 1.);
        let mixed: Hsla = gpui::Rgba {
            r: fg.r * alpha + bg.r * (1. - alpha),
            g: fg.g * alpha + bg.g * (1. - alpha),
            b: fg.b * alpha + bg.b * (1. - alpha),
            a: 1.,
        }
        .into();
        let (a, b) = (luminance(mixed), luminance(background));
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn notice_status_tones_meet_wcag_aa_in_dark_and_light_themes() {
        for theme in ["dark", "light"] {
            let preferences = crate::settings::Preferences {
                theme: theme.into(),
                ..Default::default()
            };
            crate::theme::configure(&preferences, false);
            let background = background_base();
            for status in [
                NoticeStatus::Completed,
                NoticeStatus::Failed,
                NoticeStatus::Running,
                NoticeStatus::Cancelled,
                NoticeStatus::Warning,
                NoticeStatus::Info,
            ] {
                let ratio = contrast_over(tone(status), background);
                assert!(
                    ratio >= 4.5,
                    "{theme} {status:?} contrast {ratio:.2} is below AA"
                );
            }
        }
    }
}
