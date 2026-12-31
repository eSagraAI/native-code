//! Installed-update card and bundled What's new content. The app updater itself
//! is a separate backend concern; a successful installer records the marker.
use crate::{
    interaction_ui::{self, ButtonKind, Header},
    markdown::{self, MarkdownRow, Tone},
    markdown_model,
    notifications::updater::{self, NoticePhase},
    theme::*,
};
use gpui::{
    App, Context, Entity, EventEmitter, FontWeight, Render, Role, Subscription, Window, div, img,
    prelude::*, px,
};
use native_code_core::store::Store;
use std::time::Instant;
const MARKER: &str = "native-code.installedUpdate";

/// Show the marker once, after the expected version is actually running. The
/// settings abstraction has no delete operation, so an empty value is cleared.
pub(crate) fn consume_installed_update(store: &Store) -> Result<Option<String>, String> {
    let Some(raw) = store.setting(MARKER)? else {
        return Ok(None);
    };
    if raw.is_empty() {
        return Ok(None);
    }
    let parsed = serde_json::from_str::<serde_json::Value>(&raw).ok();
    let version = parsed
        .as_ref()
        .and_then(|v| v["version"].as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned);
    // A cancelled/failed installer must never claim that the app was updated.
    if version.as_deref() != Some(super::updater::version()) {
        return Ok(None);
    }
    store.save_setting(MARKER, "")?;
    Ok(version)
}
pub(crate) enum AppUpdateEvent {
    Open(String),
    Dismiss,
}
pub(crate) struct InstalledUpdateNotice {
    version: Option<String>,
}
impl EventEmitter<AppUpdateEvent> for InstalledUpdateNotice {}
impl InstalledUpdateNotice {
    pub(crate) fn new(version: Option<String>) -> Self {
        Self { version }
    }
    pub(crate) fn set_version(&mut self, version: Option<String>, cx: &mut Context<Self>) {
        if self.version != version {
            self.version = version;
            cx.notify();
        }
    }
    pub(crate) fn is_visible(&self) -> bool {
        self.version.is_some()
    }
}
impl Render for InstalledUpdateNotice {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(version) = self.version.clone() else {
            return div().into_any_element();
        };
        let label = format!("Updated to {version}");
        div()
            .id("installed-update-notice")
            .role(Role::Status)
            .relative()
            .overflow_hidden()
            .rounded(px(8.))
            .bg(content(0.12))
            .child(
                div()
                    .id("open-installed-update")
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .cursor_pointer()
                    .flex()
                    .w_full()
                    .items_start()
                    .gap(px(8.))
                    .rounded(px(8.))
                    .p(px(8.))
                    .pr(px(32.))
                    .hover(|s| {
                        let mut accent = accent_color();
                        accent.a = 0.1;
                        s.bg(accent)
                    })
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(AppUpdateEvent::Open(version.clone()))
                    }))
                    .child(
                        div()
                            .mt(px(2.))
                            .size(px(18.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(img("native-code.png").size(px(16.))),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(label),
                            )
                            .child(
                                div()
                                    .mt(px(2.))
                                    .text_size(px(11.))
                                    .text_color(content(0.5))
                                    .child("What's new"),
                            ),
                    ),
            )
            .child(
                div()
                    .id("dismiss-installed-update")
                    .role(Role::Button)
                    .aria_label("Dismiss update notification")
                    .debug_selector(|| "dismiss-installed-update".into())
                    // The X sits over the clickable card; keep its click from opening What's new.
                    .block_mouse_except_scroll()
                    .absolute()
                    .right(px(4.))
                    .top(px(4.))
                    .size(px(24.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(content(0.45))
                    .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AppUpdateEvent::Dismiss)))
                    .child(icon("x", 14.)),
            )
            .into_any_element()
    }
}
struct ReleaseNotes {
    date: Option<String>,
    markdown: String,
}
fn release_notes(version: &str) -> Option<ReleaseNotes> {
    release_notes_in(include_str!("../../../../CHANGELOG.md"), version)
}
fn release_notes_in(source: &str, version: &str) -> Option<ReleaseNotes> {
    let version = version.trim();
    if version.is_empty() || version == "Unreleased" {
        return None;
    }
    let heading = format!("## [{version}]");
    let mut found = false;
    let mut date = None;
    let mut body = Vec::new();
    for line in source.lines() {
        if !found {
            let Some(suffix) = line.strip_prefix(&heading) else {
                continue;
            };
            if suffix.is_empty() {
                found = true;
            } else if let Some(iso) = suffix.strip_prefix(" - ")
                && iso.len() == 10
                && iso.bytes().enumerate().all(|(i, b)| {
                    if i == 4 || i == 7 {
                        b == b'-'
                    } else {
                        b.is_ascii_digit()
                    }
                })
            {
                date = Some(format_date(iso));
                found = true;
            }
        } else if line.starts_with("## ") {
            break;
        } else {
            body.push(line);
        }
    }
    found.then(|| ReleaseNotes {
        date,
        markdown: body.join("\n").trim().to_owned(),
    })
}
fn format_date(iso: &str) -> String {
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = iso[5..7]
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|n| months.get(n));
    match month {
        Some(month) => format!(
            "{} {month} {}",
            iso[8..10].parse::<u32>().unwrap_or(0),
            &iso[..4]
        ),
        None => iso.into(),
    }
}
pub(crate) enum WhatsNewEvent {
    Close,
}
pub(crate) struct WhatsNew {
    version: String,
    date: Option<String>,
    rows: Vec<MarkdownRow>,
}
impl EventEmitter<WhatsNewEvent> for WhatsNew {}
impl WhatsNew {
    pub(crate) fn set_release_notes(&mut self, body: &str, cx: &mut Context<Self>) {
        if !body.trim().is_empty() {
            self.rows = markdown_model::parse_full(body)
                .blocks
                .iter()
                .flat_map(|b| markdown::rows(&b.block))
                .collect();
            cx.notify();
        }
    }
    pub(crate) fn new(version: String) -> Self {
        let notes = release_notes(&version);
        let date = notes.as_ref().and_then(|n| n.date.clone());
        let rows = notes
            .map(|notes| {
                markdown_model::parse_full(&notes.markdown)
                    .blocks
                    .iter()
                    .flat_map(|b| markdown::rows(&b.block))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            version,
            date,
            rows,
        }
    }
}

impl Render for WhatsNew {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let description = format!(
            "Native Code {}{}",
            self.version,
            self.date
                .as_ref()
                .map(|d| format!(" · {d}"))
                .unwrap_or_default()
        );
        let mut body = div()
            .id("whats-new-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(20.))
            .py(px(16.));
        if self.rows.is_empty() {
            body = body.child(
                div()
                    .text_size(px(13.))
                    .text_color(content(0.6))
                    .child("Release notes for this version are not available in this build."),
            );
        }
        for (ix, row) in self.rows.iter().enumerate() {
            body = body.child(div().pt(px(if ix == 0 { 0. } else { row.gap })).child(
                markdown::body(
                    row,
                    format!("whats-new-row-{ix}").into(),
                    Tone::Normal,
                    None,
                    Instant::now(),
                ),
            ));
        }
        div()
            .id("whats-new-dialog")
            .role(Role::Dialog)
            .aria_label("What's new")
            .relative()
            .w(px(512.))
            .max_w_full()
            .h((window.viewport_size().height * 0.72).min(px(640.)))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(12.))
            .border_1()
            .border_color(content(0.1))
            .text_color(content(1.))
            .shadow_lg()
            .child(super::surface::backdrop(12.))
            .child(
                div()
                    .relative()
                    .px(px(20.))
                    .py(px(16.))
                    .border_b_1()
                    .border_color(content(0.1))
                    .flex()
                    .items_start()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("What's new"),
                            )
                            .child(
                                div()
                                    .mt(px(4.))
                                    .text_size(px(12.))
                                    .text_color(content(0.6))
                                    .child(description),
                            ),
                    )
                    .child(
                        div()
                            .id("close-whats-new")
                            .role(Role::Button)
                            .aria_label("Close")
                            .cursor_pointer()
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(WhatsNewEvent::Close)))
                            .child(icon("x", 14.)),
                    ),
            )
            .child(body.relative())
            .into_any_element()
    }
}

/// Proactive card shown when the shared updater has a newer release. It reads
/// the same entity as Settings and the sidebar row, so progress/errors stay in
/// sync everywhere. No focus is requested; the notification stack owns placement.
pub(crate) struct AvailableUpdateNotice {
    updater: Entity<updater::Updater>,
    _observe: Subscription,
    expanded: bool,
}
impl AvailableUpdateNotice {
    pub(crate) fn new(updater: Entity<updater::Updater>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&updater, |_, _, cx| cx.notify());
        Self {
            updater,
            _observe: observe,
            expanded: false,
        }
    }
    pub(crate) fn is_visible(&self, cx: &App) -> bool {
        updater::notice(&self.updater, cx).is_some()
    }
}
impl Render for AvailableUpdateNotice {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(notice) = updater::notice(&self.updater, cx) else {
            return div().into_any_element();
        };
        let items = note_items(&notice.notes);
        let available = matches!(notice.phase, NoticePhase::Available { .. });
        let (overline, glyph) = match notice.phase {
            NoticePhase::Available { .. } => ("UPDATE AVAILABLE", "arrow-down-circle"),
            NoticePhase::Downloading { .. } => ("DOWNLOADING UPDATE", "arrow-down-circle"),
            NoticePhase::Installing => ("INSTALLING UPDATE", "loader"),
        };
        let close = available.then(|| {
            icon_button("dismiss-update-notice", "Dismiss update", "close")
                .debug_selector(|| "dismiss-update-notice".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.expanded = false;
                    let updater = this.updater.clone();
                    updater.update(cx, |updater, cx| updater.dismiss(cx));
                    cx.notify();
                }))
                .into_any_element()
        });
        let mut card = super::surface::glass_frame()
            .id("app-update-notice")
            .debug_selector(|| "app-update-notice".into())
            .role(Role::Status)
            .aria_label(format!("Native Code {} is available", notice.version))
            .w_full()
            .occlude()
            .border_color(content(0.12))
            .bg(if is_light() {
                floating_fill()
            } else {
                content(0.03)
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .child(interaction_ui::header(
                        Header {
                            overline: Some(overline.into()),
                            title: format!("Native Code {}", notice.version).into(),
                            subtitle: Some(format!("You’re on {}.", updater::version()).into()),
                            glyph,
                            glyph_tone: accent_color(),
                            right: close,
                        },
                        true,
                    )),
            );
        if !items.is_empty() {
            let shown = if self.expanded {
                items.len()
            } else {
                items.len().min(3)
            };
            let mut list = div().flex().flex_col().gap(px(5.));
            for item in items.iter().take(shown) {
                list = list.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(7.))
                        .child(
                            div()
                                .mt(px(6.5))
                                .size(px(4.))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(accent_color().opacity(0.85)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_size(px(12.))
                                .line_height(px(17.5))
                                .text_color(content(0.72))
                                .child(item.clone()),
                        ),
                );
            }
            let mut notes = div()
                .id("update-release-notes")
                .debug_selector(|| "app-update-notes".into())
                .px(px(12.))
                .pb(px(6.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(list);
            if self.expanded {
                notes = notes.max_h(px(160.)).overflow_y_scroll();
            }
            card = card.child(notes);
            if items.len() > 3 {
                let label = if self.expanded {
                    "Show less"
                } else {
                    "What’s new"
                };
                card = card.child(
                    div().px(px(12.)).pb(px(4.)).child(
                        interaction_ui::button("update-whats-new", label, ButtonKind::Quiet, false)
                            .h(px(24.))
                            .px(px(6.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.expanded = !this.expanded;
                                cx.notify();
                            })),
                    ),
                );
            }
        }
        if let NoticePhase::Available { error: Some(error) } = &notice.phase {
            card = card.child(
                div()
                    .px(px(12.))
                    .pb(px(6.))
                    .flex()
                    .items_start()
                    .gap(px(7.))
                    .child(
                        icon("circle-alert", 14.)
                            .flex_shrink_0()
                            .text_color(status_fail()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(11.5))
                            .line_height(px(17.))
                            .text_color(status_fail())
                            .child(error.clone()),
                    ),
            );
        }
        let progress = match &notice.phase {
            NoticePhase::Downloading { percent } => Some(("Downloading update…", *percent, true)),
            NoticePhase::Installing => Some(("Installing update…", Some(100), false)),
            NoticePhase::Available { .. } => None,
        };
        if let Some((label, percent, show_percent)) = progress {
            let fraction = (percent.unwrap_or(0) as f32 / 100.).clamp(0., 1.);
            let mut label_row = div().flex().items_center().justify_between().child(
                div()
                    .text_size(px(11.5))
                    .text_color(content(0.78))
                    .child(label),
            );
            if show_percent && let Some(percent) = percent {
                label_row = label_row.child(
                    div()
                        .font_family(crate::fonts::mono())
                        .text_size(px(11.))
                        .text_color(content(0.55))
                        .child(format!("{percent}%")),
                );
            }
            card = card.child(
                div()
                    .px(px(12.))
                    .pb(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .child(label_row)
                    .child(
                        div()
                            .id("update-progress-track")
                            .debug_selector(|| "update-progress-track".into())
                            .h(px(4.))
                            .w_full()
                            .rounded_full()
                            .bg(content(0.1))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(accent_color())
                                    .w(gpui::relative(fraction)),
                            ),
                    ),
            );
        }
        match &notice.phase {
            NoticePhase::Available { error } => {
                let label = if error.is_some() {
                    "Try again"
                } else {
                    "Update now"
                };
                let install =
                    interaction_ui::button("update-now", label, ButtonKind::Primary, false)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let updater = this.updater.clone();
                            updater::install(&updater, cx);
                        }));
                let later =
                    interaction_ui::button("update-later", "Later", ButtonKind::Secondary, false)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.expanded = false;
                            let updater = this.updater.clone();
                            updater.update(cx, |updater, cx| updater.dismiss(cx));
                            cx.notify();
                        }));
                card = card.child(interaction_ui::footer(
                    None,
                    vec![later.into_any_element(), install.into_any_element()],
                    12.,
                ));
            }
            NoticePhase::Downloading { .. } => {
                card = card.child(interaction_ui::footer(
                    Some(
                        div()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(content(0.48))
                            .child("You can keep working while it downloads.")
                            .into_any_element(),
                    ),
                    vec![],
                    12.,
                ));
            }
            NoticePhase::Installing => {
                card = card.child(interaction_ui::footer(
                    Some(
                        div()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(content(0.48))
                            .child("Native Code restarts to finish.")
                            .into_any_element(),
                    ),
                    vec![],
                    12.,
                ));
            }
        }
        card.into_any_element()
    }
}

/// Turn release-note Markdown into short, plain bullets for the update card.
fn note_items(notes: &str) -> Vec<String> {
    const MAX_ITEMS: usize = 12;
    const MAX_CHARS: usize = 160;
    let mut items = Vec::new();
    for line in notes.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let text = list_body(line).unwrap_or(line);
        let cleaned = clean_note(text);
        if cleaned.is_empty() {
            continue;
        }
        items.push(truncate_note(&cleaned, MAX_CHARS));
        if items.len() == MAX_ITEMS {
            break;
        }
    }
    items
}
fn list_body(line: &str) -> Option<&str> {
    for marker in ["- ", "* ", "+ ", "• "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return Some(rest.trim());
        }
    }
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &line[digits..];
        if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some(rest.trim());
        }
    }
    matches!(line, "-" | "*" | "+").then_some("")
}
fn clean_note(text: &str) -> String {
    let mut out = text.replace("**", "").replace("__", "");
    out = out.replace('`', "");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn truncate_note(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    let trimmed = out.trim_end().to_owned();
    out = trimmed;
    out.push('…');
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_note_bullets_are_plain_and_limited() {
        let notes = "### Added\n\n- **Faster** `startup` with a much longer explanation that keeps going past the card width so it has to be shortened cleanly and still has more words after that to exceed the character budget for the preview row\n- Fixed sync\n  * Nested item\n1. Numbered item\n\nPlain closing line.";
        let items = note_items(notes);
        assert_eq!(items.len(), 5);
        assert!(items[0].starts_with("Faster startup with"));
        assert!(!items[0].contains(['*', '`']));
        assert!(items[0].ends_with('…'));
        assert_eq!(items[0].chars().count(), 160);
        assert_eq!(items[1], "Fixed sync");
        assert_eq!(items[2], "Nested item");
        assert_eq!(items[3], "Numbered item");
        assert_eq!(items[4], "Plain closing line.");
        assert!(note_items("   \n### Fixed\n").is_empty());
        let many = (0..20)
            .map(|n| format!("- Item {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(note_items(&many).len(), 12);
    }
    #[test]
    fn release_notes_parse_keep_a_changelog_sections() {
        let fixture = "# Changelog

## [Unreleased]

### Añadido

- Next work.

## [1.2.3] - 2026-01-02

### Corregido

- Fixed thing.
- Second line.

## [1.2.2] - 2025-12-31

- Older.
";
        let notes = release_notes_in(fixture, "1.2.3").unwrap();
        assert_eq!(notes.date.as_deref(), Some("2 Jan 2026"));
        assert_eq!(
            notes.markdown,
            "### Corregido\n\n- Fixed thing.\n- Second line."
        );
        let notes = release_notes_in(fixture, "1.2.2").unwrap();
        assert_eq!(notes.date.as_deref(), Some("31 Dec 2025"));
        assert_eq!(notes.markdown, "- Older.");
        assert!(release_notes_in(fixture, "1.2.1").is_none());
        assert!(release_notes_in(fixture, "Unreleased").is_none());
        // A heading prefix such as [1.2.30] must not match [1.2.3].
        assert!(release_notes_in("## [1.2.30] - 2026-01-02\n- Nope\n", "1.2.3").is_none());
        // Malformed dates are not headings.
        assert!(release_notes_in("## [1.2.3] - soon\n- Nope\n", "1.2.3").is_none());

        // The bundled CHANGELOG keeps the shipped 0.1.0 notes parseable.
        let shipped = release_notes("0.1.0").expect("0.1.0 notes are bundled");
        assert_eq!(shipped.date.as_deref(), Some("19 Dec 2026"));
        assert!(shipped.markdown.contains("Servidor MCP externo"));
        assert!(release_notes("9.9.9").is_none());
    }

    #[test]
    fn installed_notice_requires_the_running_version_and_is_consumed_once() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        store
            .save_setting(MARKER, r#"{"version":"99.0.0-preview.1"}"#)
            .unwrap();
        assert!(consume_installed_update(&store).unwrap().is_none());
        store
            .save_setting(
                MARKER,
                &serde_json::json!({"version": super::super::updater::version()}).to_string(),
            )
            .unwrap();
        assert_eq!(
            consume_installed_update(&store).unwrap().as_deref(),
            Some(super::super::updater::version())
        );
        assert!(consume_installed_update(&store).unwrap().is_none());
    }
}
