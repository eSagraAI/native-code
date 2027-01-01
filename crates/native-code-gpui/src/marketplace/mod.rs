//! Marketplace: apps (Composio + direct MCP connectors), installed/discovered
//! skills and bundled automation templates under one tabbed catalog with
//! search, filters, sorting, detail views and real actions. All network, Vault,
//! skill-library and file work runs on the background executor; the page keeps
//! snapshots of statuses and never holds secrets beyond the input.
use crate::input::Input;
use crate::popover::{Align, Anchor, AnchorSlot, Side, popover};
use crate::pulse::{self, Rate};
use crate::settings::Section;
use crate::settings::skill_document::SkillDocument;
use crate::settings::widgets::{
    note, primary_button, primary_button_with_leading, secondary_button,
    secondary_button_with_leading, status_badge,
};
use crate::theme::*;
use gpui::{
    AnyElement, Context, Div, ElementId, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    Hsla, KeyDownEvent, ListAlignment, ListOffset, ListState, Render, Role, SharedString, Stateful,
    Subscription, Task, Window, div, list, prelude::*, px, relative, rgb,
};
use native_code_core::automations::templates::{
    self as automation_templates, AutomationTemplate, TemplateSort,
};
use native_code_core::connectors::{
    self, AppView, Backend, BackendPreference, CATEGORIES, ConnectOutcome, ConnectorsService,
    Snapshot,
};
use native_code_core::skills::catalog::{SkillScope, collection_label};
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

mod detail;
mod skills;
mod templates;

/// Apps shown per category before "See all" narrows the catalog to that
/// category. Keeping sections short makes the default view scannable.
pub(crate) const SECTION_PREVIEW_LIMIT: usize = 4;
/// Maximum cards rendered for a full-catalog search (curated matches always
/// come first). The summary still reports the total match count.
pub(crate) const SEARCH_RESULT_LIMIT: usize = 60;

/// Top-level tabs of the Marketplace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarketplaceTab {
    Apps,
    Skills,
    Templates,
}

impl MarketplaceTab {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Apps => "apps",
            Self::Skills => "skills",
            Self::Templates => "templates",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Apps => "Apps",
            Self::Skills => "Skills",
            Self::Templates => "Templates",
        }
    }
}

/// Detail view currently open in the tab that owns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MarketplaceDetail {
    App(String),
    Skill(String),
    Template(String),
}

/// Order applied to the Apps catalog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AppSort {
    #[default]
    Curated,
    Name,
    Connected,
}

impl AppSort {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Curated => "Curated",
            Self::Name => "A–Z",
            Self::Connected => "Connected first",
        }
    }

    pub(crate) fn next(self) -> Self {
        match self {
            Self::Curated => Self::Name,
            Self::Name => Self::Connected,
            Self::Connected => Self::Curated,
        }
    }
}

/// Requests the shell fulfils for the Marketplace view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MarketplaceEvent {
    /// Jump to a Settings page (MCP custom servers, Vault unlock, Skills).
    OpenSettings(Section),
    /// Open the Automations view on its catalog or list.
    OpenAutomations,
    /// Open the Automations editor pre-filled from a template id.
    UseAutomationTemplate(String),
    /// Persist a skill's global enabled state (`disabled_skill_paths`).
    SetSkillEnabled { path: String, enabled: bool },
}

pub(crate) struct Marketplace {
    pub(crate) connectors: ConnectorsState,
    fields: HashMap<String, Entity<Input>>,
    focus: FocusHandle,
    /// Virtualized page: only rows near the viewport are built and laid out.
    list: ListState,
    /// Row model backing `list`; rebuilt when content or columns change.
    rows: Vec<MarketRow>,
    /// Cards built since the last reset (virtualization regressions).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) cards_built: u64,
    /// Header action disclosure with Composio key + direct MCP detection.
    connection_settings_open: bool,
    pub(crate) tab: MarketplaceTab,
    pub(crate) detail: Option<MarketplaceDetail>,
    pub(crate) app_sort: AppSort,
    pub(crate) skills: skills::SkillsState,
    skill_scope: SkillScope,
    pub(crate) templates: Vec<AutomationTemplate>,
    pub(crate) template_query: String,
    pub(crate) template_category: String,
    pub(crate) template_sort: TemplateSort,
    pub(crate) skill_doc: Option<(String, Entity<SkillDocument>)>,
    /// Measured page viewport for the responsive grids and padding.
    surface_anchor: AnchorSlot,
    /// Last viewport width seen by `render`, for first-frame grid estimates.
    viewport_width: f32,
    /// Derived Apps catalog for the last (snapshot, query, category, sort).
    apps_derived: Option<Rc<AppsDerived>>,
    /// Lowercased search index for the current snapshot, built on first search.
    apps_index: Option<Rc<AppsIndex>>,
    /// How many times the Apps derivation was rebuilt (cache tests).
    pub(crate) apps_builds: u64,
    /// Derived Skills catalog for the last (items, query, collection, sort, page).
    skills_derived: Option<Rc<skills::SkillsDerived>>,
    /// Lowercased search index for the current Skills items.
    skills_index: Option<Rc<skills::SkillsIndex>>,
    /// How many times the Skills derivation was rebuilt (cache tests).
    pub(crate) skills_builds: u64,
    /// Derived Templates catalog for the last (query, category, sort).
    templates_derived: Option<Rc<templates::TemplatesDerived>>,
    /// How many times the Templates derivation was rebuilt (cache tests).
    pub(crate) templates_builds: u64,
    /// Cards shown per page in a long Skills collection ("Show more").
    pub(crate) skills_page: usize,
    _subscriptions: Vec<Subscription>,
}

/// One row of the virtualized Marketplace page. Rows are cheap identifiers:
/// only the ones near the viewport are built into elements and laid out.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MarketRow {
    Header,
    AppsTop,
    AppsPreamble,
    AppsBody,
    AppsSectionHeader {
        section: usize,
    },
    AppsCards {
        section: usize,
        row: usize,
        cols: usize,
        revision: u64,
    },
    AppsDetail,
    SkillsTop,
    SkillsBody,
    SkillsSectionHeader {
        section: usize,
    },
    SkillsCards {
        section: usize,
        row: usize,
        cols: usize,
        revision: u64,
    },
    SkillsMore,
    SkillsDetail,
    TemplatesTop,
    TemplatesBody,
    TemplatesSectionHeader {
        section: usize,
    },
    TemplatesCards {
        section: usize,
        row: usize,
        cols: usize,
        revision: u64,
    },
    TemplatesDetail,
    Footer,
}

/// Lowercased search index over the current Apps snapshot.
struct AppsIndex {
    snapshot: Arc<Snapshot>,
    haystacks: Vec<String>,
}

/// Everything the Apps catalog derives from its inputs. Rebuilt only when the
/// snapshot, the normalized query, the active category or the sort changes.
struct AppsDerived {
    snapshot: Arc<Snapshot>,
    query: String,
    category: String,
    sort: AppSort,
    counts: Vec<(&'static str, &'static str, usize)>,
    curated_total: usize,
    filtered_count: usize,
    visible_filtered_count: usize,
    sections: Vec<CatalogSection>,
    has_query: bool,
    active_category: String,
}

#[derive(Default)]
pub(crate) struct ConnectorsState {
    /// Shared so redrawing the catalog never deep-clones every app entry.
    pub snapshot: Option<Arc<Snapshot>>,
    pub loading: bool,
    pub loaded: bool,
    pub busy: Option<String>,
    /// App whose card should show the busy spinner, when an app action runs.
    pub busy_app: Option<String>,
    pub notice: Option<(String, bool)>,
    /// Per-card error from the last failed action, cleared on the next action.
    pub card_error: Option<(String, String)>,
    pub error: Option<String>,
    pub query: String,
    pub category: String,
    /// App id whose connection-actions popover is open, if any.
    pub open_menu: Option<String>,
    pub menu_anchors: HashMap<String, AnchorSlot>,
    /// Last successful "Test key" answer (e.g. "… (2582 toolkits available).").
    pub composio_validated: Option<String>,
    /// Last successful Cloudflare MCP probe answer.
    pub cloudflare_validated: Option<String>,
    pub generation: u64,
    pub task: Option<Task<()>>,
    pub oauth_url: Option<String>,
}

fn service() -> Option<std::sync::Arc<ConnectorsService>> {
    connectors::global()
}

/// Static curated catalog used while the background snapshot is still loading.
/// Built once instead of on every animated skeleton frame.
fn fallback_snapshot() -> Arc<Snapshot> {
    static FALLBACK: OnceLock<Arc<Snapshot>> = OnceLock::new();
    FALLBACK
        .get_or_init(|| Arc::new(ConnectorsService::default_snapshot()))
        .clone()
}

fn field_spec(key: &str) -> (&'static str, &'static str, bool) {
    match key {
        "connectors-filter" => (
            "Search apps",
            "Search all apps (curated and full catalog)",
            false,
        ),
        "skills-filter" => (
            "Search skills",
            "Search skills by name, tag or source",
            false,
        ),
        "templates-filter" => (
            "Search templates",
            "Search templates by name, trigger or prompt",
            false,
        ),
        "connectors-composio-key" => ("Composio API key", "Paste Composio API key", true),
        "connectors-cloudflare-token" => {
            ("Cloudflare API token", "Paste a Cloudflare API token", true)
        }
        _ => ("Value", "Value", false),
    }
}

pub(crate) fn catalog_collection_label(collection: &str) -> &'static str {
    collection_label(collection)
}

/// 3/2/1 columns for the Skills and Templates card grids.
fn grid_columns_for_width(width: f32) -> u16 {
    if width >= 960. {
        3
    } else if width >= 640. {
        2
    } else {
        1
    }
}

/// Padded content width inside the centered, 1120 px-capped page.
fn content_width_for(container: f32) -> f32 {
    if container > 0. {
        let padding = if container < 560. { 40. } else { 64. };
        (container.min(1120.) - padding).max(0.)
    } else {
        0.
    }
}

/// Sorts the already-filtered apps according to the toolbar order.
pub(crate) fn sort_apps<T: std::borrow::Borrow<AppView>>(apps: &mut [T], sort: AppSort) {
    match sort {
        AppSort::Curated => {}
        AppSort::Name => apps.sort_by_cached_key(|app| {
            let app = app.borrow();
            (app.name.to_lowercase(), app.id.clone())
        }),
        AppSort::Connected => apps.sort_by_key(|app| !app.borrow().connected),
    }
}

fn normalize_query(query: &str) -> String {
    query.trim().to_lowercase()
}

fn category_position(category: &str) -> Option<usize> {
    CATEGORIES.iter().position(|(id, _)| *id == category)
}

/// The rows of a fixed-column card grid built from flex rows. CSS grid in
/// Taffy re-measures every card subtree several times; equal-width flex rows
/// look the same and lay out once.
fn card_rows(cards: Vec<AnyElement>, cols: usize) -> Vec<AnyElement> {
    crate::primitives::grid_rows(cards, cols, px(12.))
}

fn card_row(cards: Vec<AnyElement>, cols: usize) -> AnyElement {
    crate::primitives::grid_row(cards, cols, px(12.))
}

/// AA-friendly green ink for connected/validated labels in both themes.
fn ok_ink() -> Hsla {
    if is_light() {
        rgb(0x047857).into()
    } else {
        status_ok()
    }
}

/// Ink for filled primary buttons (the button paints with inverted content).
fn primary_ink() -> Hsla {
    let mut ink = shell_fill();
    ink.a = 1.;
    ink
}

fn activated(event: &KeyDownEvent) -> bool {
    matches!(event.keystroke.key.as_str(), "enter" | "space" | " ")
}

struct ConnectorsTooltip(String);

impl Render for ConnectorsTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(pane_fill())
            .border_1()
            .border_color(content(0.15))
            .text_size(px(11.5))
            .line_height(px(16.))
            .text_color(content(1.))
            .child(self.0.clone())
    }
}

fn tooltip(
    text: impl Into<String>,
) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| ConnectorsTooltip(text.clone())).into()
}

/// Adds keyboard activation (Enter/Space), a visible focus ring and the click
/// handler to a stateful button. Buttons should carry a 1px border so the
/// focus ring does not shift layout.
fn activate_on_key<F>(
    element: Stateful<Div>,
    cx: &mut Context<Marketplace>,
    handle: F,
) -> Stateful<Div>
where
    F: Fn(&mut Marketplace, &mut Context<Marketplace>) + Clone + 'static,
{
    let click = handle.clone();
    element
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .focus(|s| s.border_color(accent_color()))
        .on_click(cx.listener(move |this, _, _, cx| click(this, cx)))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
            if activated(event) {
                handle(this, cx);
                cx.stop_propagation();
            }
        }))
}

fn spinner_icon(id: impl Into<ElementId>, color: Hsla, side: f32) -> impl IntoElement {
    pulse::looping(id, Duration::from_millis(900), Rate::Smooth, move |phase| {
        icon("refresh-cw", side)
            .text_color(color)
            .with_transformation(gpui::Transformation::rotate(gpui::percentage(phase)))
    })
}

fn skeleton_bar(id: impl Into<ElementId>, width: f32, height: f32) -> impl IntoElement {
    pulse::looping(id, Duration::from_millis(1600), Rate::Half, move |phase| {
        let alpha = 0.05 + 0.035 * (0.5 - 0.5 * (phase * TAU).cos());
        div()
            .w(px(width))
            .h(px(height))
            .rounded(px(5.))
            .bg(content(alpha))
    })
}

fn skeleton_tile(id: impl Into<ElementId>) -> impl IntoElement {
    pulse::looping(id, Duration::from_millis(1600), Rate::Half, move |phase| {
        let alpha = 0.05 + 0.035 * (0.5 - 0.5 * (phase * TAU).cos());
        div()
            .size(px(40.))
            .flex_shrink_0()
            .rounded(px(11.))
            .bg(content(alpha))
    })
}

/// Parsed "2582" from "Composio API key is valid (2582 toolkits available).".
fn toolkit_count(message: &str) -> Option<String> {
    let words: Vec<&str> = message
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    words
        .windows(2)
        .find(|pair| pair[1].eq_ignore_ascii_case("toolkits"))
        .map(|pair| pair[0].to_owned())
}

/// The app's brand logo on a neutral tile; unknown/future apps fall back to a
/// quiet monogram with the app's initial.
fn app_icon_sized(app: &AppView, side: f32, icon_side: f32) -> AnyElement {
    let monogram = if app.monogram.trim().is_empty() {
        &app.name
    } else {
        &app.monogram
    };
    let mark = crate::brand_marks::mark(&app.id, monogram, icon_side);
    div()
        .size(px(side))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(if side >= 56. { 16. } else { 11. }))
        .border_1()
        .border_color(content(0.09))
        .bg(content(0.045))
        .child(mark)
        .into_any_element()
}

fn app_icon(app: &AppView) -> AnyElement {
    app_icon_sized(app, 40., 22.)
}

fn app_status_detail(app: &AppView) -> Option<String> {
    if !app.connected {
        return None;
    }
    match app.effective_backend {
        Some(Backend::Direct) => Some("Direct MCP".into()),
        Some(Backend::Composio) => {
            let base = match app.composio_account.as_deref() {
                Some(account) if !account.is_empty() => format!("Composio · {account}"),
                _ => "Composio".into(),
            };
            Some(if app.fallback {
                format!("{base} · fallback")
            } else {
                base
            })
        }
        None => None,
    }
}

fn cloudflare_status_label(ready: bool, saved: bool, source: Option<&str>) -> &'static str {
    if ready {
        if source == Some("Vault") {
            "Connected direct · token in Vault"
        } else {
            "Connected direct · environment token"
        }
    } else if saved {
        "Token saved in Vault"
    } else {
        "Not connected"
    }
}

fn backend_line_text(app: &AppView) -> String {
    match (app.effective_backend, app.fallback) {
        (Some(Backend::Direct), _) => "Backend: Direct MCP".to_owned(),
        (Some(Backend::Composio), true) => {
            "Backend: Composio (automatic fallback; direct MCP unavailable)".to_owned()
        }
        (Some(Backend::Composio), false) => "Backend: Composio".to_owned(),
        (None, _) => "Backend: not available yet".to_owned(),
    }
}

/// One category section of the catalog: id, visible label and matching apps.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CatalogSection {
    pub id: String,
    pub label: String,
    /// Number of matching apps in the category before the preview cap.
    pub total: usize,
    pub apps: Vec<AppView>,
}

#[cfg(test)]
pub(crate) fn matches_query(app: &AppView, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    [
        app.id.as_str(),
        app.name.as_str(),
        app.description.as_str(),
        app.category.as_str(),
        app.category_label.as_str(),
        app.composio_slug.as_str(),
    ]
    .iter()
    .any(|value| value.to_lowercase().contains(&query))
}

pub(crate) fn normalize_category(category: &str) -> String {
    let category = category.trim();
    if category.is_empty() || category == "all" || !CATEGORIES.iter().any(|(id, _)| *id == category)
    {
        "all".to_owned()
    } else {
        category.to_owned()
    }
}

#[cfg(test)]
pub(crate) fn filter_catalog<'a>(
    apps: &'a [AppView],
    query: &str,
    category: &str,
) -> Vec<&'a AppView> {
    let category = normalize_category(category);
    let searching = !query.trim().is_empty();
    let mut matched: Vec<&AppView> = apps
        .iter()
        // Default/category browsing stays curated; search covers the full
        // cached catalog with curated matches first.
        .filter(|app| searching || app.featured)
        .filter(|app| category == "all" || app.category == category)
        .filter(|app| matches_query(app, query))
        .collect();
    if searching {
        matched.sort_by_key(|app| !app.featured);
    }
    matched
}

/// Groups apps into sections in catalog order (categories without matches are
/// omitted) and appends any future unknown category at the end.
#[cfg(test)]
pub(crate) fn group_sections(apps: Vec<AppView>) -> Vec<CatalogSection> {
    let refs: Vec<&AppView> = apps.iter().collect();
    group_sections_refs(&refs, None)
}

/// Grouping over borrowed catalog entries, cloning only the visible preview
/// when `limit` caps each category.
pub(crate) fn group_sections_refs(apps: &[&AppView], limit: Option<usize>) -> Vec<CatalogSection> {
    let mut sections: Vec<CatalogSection> = Vec::new();
    for (id, label) in CATEGORIES.iter().skip(1) {
        let matching: Vec<&AppView> = apps
            .iter()
            .copied()
            .filter(|app| app.category == *id)
            .collect();
        if !matching.is_empty() {
            let total = matching.len();
            let apps = matching
                .into_iter()
                .take(limit.unwrap_or(usize::MAX))
                .cloned()
                .collect();
            sections.push(CatalogSection {
                id: (*id).to_owned(),
                label: (*label).to_owned(),
                total,
                apps,
            });
        }
    }
    let mut others: Vec<String> = Vec::new();
    for app in apps {
        if !CATEGORIES.iter().any(|(id, _)| *id == app.category) && !others.contains(&app.category)
        {
            others.push(app.category.clone());
        }
    }
    for category in others {
        let matching: Vec<&AppView> = apps
            .iter()
            .copied()
            .filter(|app| app.category == category)
            .collect();
        let total = matching.len();
        let label = matching
            .first()
            .map(|app| app.category_label.clone())
            .unwrap_or_else(|| "Other".into());
        let apps = matching
            .into_iter()
            .take(limit.unwrap_or(usize::MAX))
            .cloned()
            .collect();
        sections.push(CatalogSection {
            id: category,
            label,
            total,
            apps,
        });
    }
    sections
}

/// Chip counts: "All" plus one entry per known category for the apps in scope.
#[cfg(test)]
pub(crate) fn category_counts<T: std::borrow::Borrow<AppView>>(
    apps: &[T],
) -> Vec<(&'static str, &'static str, usize)> {
    CATEGORIES
        .iter()
        .map(|(id, label)| {
            let count = if *id == "all" {
                apps.len()
            } else {
                apps.iter()
                    .filter(|app| app.borrow().category == *id)
                    .count()
            };
            (*id, *label, count)
        })
        .collect()
}

fn popover_action(
    id: impl Into<ElementId>,
    selector: String,
    label: impl Into<SharedString>,
    icon_path: &'static str,
    danger: bool,
    disabled: bool,
) -> Stateful<Div> {
    let label = label.into();
    let tint = if danger { status_fail() } else { content(0.8) };
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .gap_2()
        .w_full()
        .h(px(32.))
        .px_2()
        .rounded_lg()
        .border_1()
        .border_color(content(0.0))
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(tint)
        .when(disabled, |d| d.opacity(0.4))
        .when(!disabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(content(0.07)))
        })
        .focus(|s| s.border_color(accent_color()))
        .child(icon(icon_path, 14.).text_color(if danger { status_fail() } else { content(0.64) }))
        .child(label)
}

fn backend_option(
    app_id: &str,
    preference: BackendPreference,
    selected: bool,
    disabled: bool,
) -> Stateful<Div> {
    let selector = format!(
        "marketplace-connectors-backend-{}-{}",
        app_id,
        preference.id()
    );
    div()
        .id(SharedString::from(format!(
            "connectors-backend-{}-{}",
            app_id,
            preference.id()
        )))
        .debug_selector(move || selector.clone())
        .role(gpui::Role::Button)
        .aria_label(format!("Backend preference: {}", preference.label()))
        .aria_selected(selected)
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .h(px(28.))
        .rounded_md()
        .border_1()
        .border_color(content(if selected { 0.2 } else { 0.06 }))
        .when(selected, |d| d.bg(content(0.1)).text_color(content(1.)))
        .when(!selected, |d| {
            d.text_color(content(0.66))
                .hover(|s| s.bg(content(0.05)).text_color(content(0.9)))
        })
        .when(disabled, |d| d.opacity(0.5))
        .focus(|s| s.border_color(accent_color()))
        .text_size(px(11.))
        .line_height(px(15.))
        .child(preference.label())
}

fn mode_card(id: &'static str, title: &'static str, description: &'static str) -> AnyElement {
    let selector = format!("marketplace-connectors-mode-{id}");
    div()
        .debug_selector(move || selector.clone())
        .flex_1()
        .min_w(px(180.))
        .rounded_lg()
        .border_1()
        .border_color(content(0.06))
        .bg(content(0.02))
        .px_3()
        .py_2()
        .child(
            div()
                .text_size(px(11.5))
                .line_height(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(content(0.85))
                .child(title),
        )
        .child(
            div()
                .mt(px(2.))
                .text_size(px(11.))
                .line_height(px(15.))
                .text_color(content(0.66))
                .child(description),
        )
        .into_any_element()
}

impl Marketplace {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            connectors: ConnectorsState::default(),
            fields: HashMap::new(),
            focus: cx.focus_handle(),
            list: ListState::new(0, ListAlignment::Top, px(240.)),
            rows: Vec::new(),
            cards_built: 0,
            connection_settings_open: false,
            tab: MarketplaceTab::Apps,
            detail: None,
            app_sort: AppSort::Curated,
            skills: skills::SkillsState::default(),
            skill_scope: SkillScope::default(),
            templates: automation_templates::templates(),
            template_query: String::new(),
            template_category: "all".into(),
            template_sort: TemplateSort::Featured,
            skill_doc: None,
            surface_anchor: AnchorSlot::default(),
            viewport_width: 0.,
            apps_derived: None,
            apps_index: None,
            apps_builds: 0,
            skills_derived: None,
            skills_index: None,
            skills_builds: 0,
            templates_derived: None,
            templates_builds: 0,
            skills_page: SEARCH_RESULT_LIMIT,
            _subscriptions: Vec::new(),
        };
        this.refresh_connectors(cx);
        this
    }

    /// Updates the project, library root and disabled paths used by Skills.
    pub(crate) fn set_context(
        &mut self,
        cwd: String,
        library_root: Option<std::path::PathBuf>,
        disabled_paths: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let scope = SkillScope::for_project(cwd, library_root, disabled_paths);
        self.apply_skill_scope(scope, cx);
    }

    /// Sets an explicit Skills scope (tests inject temporary folders here).
    #[cfg(test)]
    pub(crate) fn set_skill_scope(&mut self, scope: SkillScope, cx: &mut Context<Self>) {
        self.apply_skill_scope(scope, cx);
    }

    fn apply_skill_scope(&mut self, scope: SkillScope, cx: &mut Context<Self>) {
        if self.skill_scope == scope {
            if self.skills.disabled_paths != scope.disabled_paths {
                self.skills.disabled_paths = scope.disabled_paths.clone();
            }
            return;
        }
        self.skill_scope = scope;
        self.skills.disabled_paths = self.skill_scope.disabled_paths.clone();
        self.skills.generation = self.skills.generation.wrapping_add(1);
        self.skills.loading = false;
        self.skills.loaded = false;
        self.skills.revision = self.skills.revision.wrapping_add(1);
        self.skills.items.clear();
        self.skills.detail_text = None;
        self.skill_doc = None;
        self.skills_page = SEARCH_RESULT_LIMIT;
        if matches!(self.detail, Some(MarketplaceDetail::Skill(_))) {
            self.detail = None;
        }
        if self.tab == MarketplaceTab::Skills {
            self.refresh_skills(cx);
        }
    }

    pub(crate) fn select_tab(&mut self, tab: MarketplaceTab, cx: &mut Context<Self>) {
        if self.tab == tab && self.detail.is_none() {
            return;
        }
        self.tab = tab;
        self.detail = None;
        self.connectors.open_menu = None;
        self.scroll_to_top();
        if tab == MarketplaceTab::Skills && !self.skills.loaded && !self.skills.loading {
            self.refresh_skills(cx);
        }
        cx.notify();
    }

    pub(crate) fn close_detail(&mut self, cx: &mut Context<Self>) {
        if self.detail.is_none() {
            return;
        }
        self.detail = None;
        self.skill_doc = None;
        self.skills.confirm_uninstall = None;
        self.connectors.open_menu = None;
        self.scroll_to_top();
        cx.notify();
    }

    fn detail_back(&self, crumbs: &[String], cx: &mut Context<Self>) -> AnyElement {
        let back = div()
            .id("marketplace-detail-back")
            .debug_selector(|| "marketplace-detail-back".into())
            .role(Role::Button)
            .aria_label("Back to the catalog list")
            .flex()
            .items_center()
            .gap_1p5()
            .h(px(30.))
            .px_2p5()
            .rounded_full()
            .border_1()
            .border_color(content(0.09))
            .bg(content(0.025))
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(0.71))
            .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
            .child(icon("arrow-left", 13.).text_color(content(0.66)))
            .child("Back");
        let back = activate_on_key(back, cx, |this, cx| this.close_detail(cx));
        let mut row = div()
            .debug_selector(|| "marketplace-detail-breadcrumbs".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(back);
        for (ix, crumb) in crumbs.iter().enumerate() {
            let last = ix + 1 == crumbs.len();
            row = row
                .child(icon("chevron-right", 11.).text_color(content(0.28)))
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .font_weight(if last {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(content(if last { 0.88 } else { 0.52 }))
                        .child(crumb.clone()),
                );
        }
        row.into_any_element()
    }

    /// Width of the page viewport (the list area) from the last measurement.
    fn container_width(&self) -> f32 {
        self.surface_anchor
            .get()
            .map(|bounds| bounds.size.width.as_f32())
            .filter(|width| *width > 0.)
            .unwrap_or(self.viewport_width)
    }

    /// Whether the page uses the narrow padding and type scale.
    fn is_narrow(&self) -> bool {
        let width = self.container_width();
        width > 0. && width < 560.
    }

    /// Padded content width inside the centered, 1120 px-capped page.
    fn estimated_content_width(&self) -> f32 {
        content_width_for(self.container_width())
    }

    /// Columns for the Skills/Templates grids from the measured width.
    pub(crate) fn grid_columns(&self) -> u16 {
        grid_columns_for_width(self.estimated_content_width())
    }

    /// Catalog columns (2 above 720 px, 1 below), so the first paint already
    /// picks the right one from the viewport estimate.
    fn catalog_columns(&self) -> u16 {
        let width = self.estimated_content_width();
        if width <= 0. || width >= 720. { 2 } else { 1 }
    }

    fn scroll_to_top(&self) {
        self.list.scroll_to(ListOffset::default());
    }

    fn sync_rows(&mut self) {
        let rows = self.build_rows();
        if rows != self.rows {
            self.rows = rows;
            self.list.reset(self.rows.len());
        }
    }

    fn build_rows(&mut self) -> Vec<MarketRow> {
        let mut rows = vec![MarketRow::Header];
        match self.tab {
            MarketplaceTab::Apps => self.push_apps_rows(&mut rows),
            MarketplaceTab::Skills => self.push_skills_rows(&mut rows),
            MarketplaceTab::Templates => self.push_templates_rows(&mut rows),
        }
        rows.push(MarketRow::Footer);
        rows
    }

    /// Builds one virtualized row inside the centered, padded page.
    fn marketplace_row(&mut self, row: MarketRow, cx: &mut Context<Self>) -> AnyElement {
        let narrow = self.is_narrow();
        if matches!(row, MarketRow::Footer) {
            return div()
                .w_full()
                .h(px(if narrow { 48. } else { 56. }))
                .into_any_element();
        }
        let (top, bottom) = match &row {
            MarketRow::Header => (if narrow { 20. } else { 28. }, 0.),
            MarketRow::AppsPreamble => (0., 16.),
            MarketRow::AppsSectionHeader { section } => (if *section > 0 { 28. } else { 0. }, 0.),
            MarketRow::AppsCards { .. } => (12., 0.),
            MarketRow::SkillsTop => (0., 12.),
            MarketRow::SkillsSectionHeader { section } => (if *section > 0 { 28. } else { 0. }, 0.),
            MarketRow::SkillsCards { .. } => (12., 0.),
            MarketRow::SkillsMore => (12., 0.),
            MarketRow::TemplatesSectionHeader { section } => {
                (if *section > 0 { 28. } else { 0. }, 0.)
            }
            MarketRow::TemplatesCards { .. } => (12., 0.),
            _ => (0., 0.),
        };
        let content = match &row {
            MarketRow::Header => self.page_header(cx),
            MarketRow::AppsTop
            | MarketRow::AppsPreamble
            | MarketRow::AppsBody
            | MarketRow::AppsSectionHeader { .. }
            | MarketRow::AppsCards { .. }
            | MarketRow::AppsDetail => self.apps_row(&row, cx),
            MarketRow::SkillsTop
            | MarketRow::SkillsBody
            | MarketRow::SkillsSectionHeader { .. }
            | MarketRow::SkillsCards { .. }
            | MarketRow::SkillsMore
            | MarketRow::SkillsDetail => self.skills_row(&row, cx),
            MarketRow::TemplatesTop
            | MarketRow::TemplatesBody
            | MarketRow::TemplatesSectionHeader { .. }
            | MarketRow::TemplatesCards { .. }
            | MarketRow::TemplatesDetail => self.templates_row(&row, cx),
            MarketRow::Footer => div().into_any_element(),
        };
        div()
            .w_full()
            .min_w_0()
            .mx_auto()
            .max_w(px(1120.))
            .map(|d| if narrow { d.px_5() } else { d.px_8() })
            .pt(px(top))
            .pb(px(bottom))
            .child(content)
            .into_any_element()
    }

    /// Lowercased search index over the current snapshot, built lazily the
    /// first time a query is non-empty and reused until the snapshot changes.
    fn apps_index(&mut self, snapshot: &Arc<Snapshot>) -> Rc<AppsIndex> {
        if let Some(index) = &self.apps_index
            && Arc::ptr_eq(&index.snapshot, snapshot)
        {
            return index.clone();
        }
        let haystacks = snapshot
            .apps
            .iter()
            .map(|app| {
                let mut text = String::with_capacity(
                    app.id.len()
                        + app.name.len()
                        + app.description.len()
                        + app.category.len()
                        + app.category_label.len()
                        + app.composio_slug.len(),
                );
                for field in [
                    app.id.as_str(),
                    app.name.as_str(),
                    app.description.as_str(),
                    app.category.as_str(),
                    app.category_label.as_str(),
                    app.composio_slug.as_str(),
                ] {
                    text.push_str(&field.to_lowercase());
                    text.push('\0');
                }
                text
            })
            .collect();
        let index = Rc::new(AppsIndex {
            snapshot: snapshot.clone(),
            haystacks,
        });
        self.apps_index = Some(index.clone());
        index
    }

    /// Apps catalog derivations shared by every render with the same inputs.
    fn apps_derived(&mut self, snapshot: &Arc<Snapshot>) -> Rc<AppsDerived> {
        let query = normalize_query(&self.connectors.query);
        let category = normalize_category(&self.connectors.category);
        let sort = self.app_sort;
        if let Some(cached) = &self.apps_derived
            && Arc::ptr_eq(&cached.snapshot, snapshot)
            && cached.query == query
            && cached.category == category
            && cached.sort == sort
        {
            return cached.clone();
        }
        let has_query = !query.is_empty();
        let index = has_query.then(|| self.apps_index(snapshot));
        let mut tally = vec![0usize; CATEGORIES.len()];
        let mut scope: Vec<&AppView> = Vec::new();
        if let Some(index) = &index {
            for (ix, app) in snapshot.apps.iter().enumerate() {
                if !index.haystacks[ix].contains(&query) {
                    continue;
                }
                scope.push(app);
                if let Some(pos) = category_position(&app.category)
                    && pos > 0
                {
                    tally[pos] += 1;
                }
            }
        } else {
            for app in &snapshot.apps {
                if !app.featured {
                    continue;
                }
                scope.push(app);
                if let Some(pos) = category_position(&app.category)
                    && pos > 0
                {
                    tally[pos] += 1;
                }
            }
        }
        tally[0] = scope.len();
        let counts = CATEGORIES
            .iter()
            .enumerate()
            .map(|(ix, (id, label))| (*id, *label, tally[ix]))
            .collect();
        let curated_total = snapshot.apps.iter().filter(|app| app.featured).count();
        let mut filtered: Vec<&AppView> = scope
            .into_iter()
            .filter(|app| category == "all" || app.category == category)
            .collect();
        if has_query {
            filtered.sort_by_key(|app| !app.featured);
        }
        sort_apps(&mut filtered, sort);
        let filtered_count = filtered.len();
        let visible_filtered_count = filtered_count.min(SEARCH_RESULT_LIMIT);
        let sections = if has_query {
            if filtered.is_empty() {
                Vec::new()
            } else {
                let apps: Vec<AppView> = filtered
                    .iter()
                    .take(SEARCH_RESULT_LIMIT)
                    .map(|app| (*app).clone())
                    .collect();
                let total = apps.len();
                vec![CatalogSection {
                    id: "search".into(),
                    label: "Results".into(),
                    total,
                    apps,
                }]
            }
        } else {
            let capped = category == "all";
            group_sections_refs(&filtered, capped.then_some(SECTION_PREVIEW_LIMIT))
        };
        self.apps_builds += 1;
        let derived = Rc::new(AppsDerived {
            snapshot: snapshot.clone(),
            query,
            category,
            sort,
            counts,
            curated_total,
            filtered_count,
            visible_filtered_count,
            sections,
            has_query,
            active_category: normalize_category(&self.connectors.category),
        });
        self.apps_derived = Some(derived.clone());
        derived
    }

    /// Re-reads apps, Composio status and direct-MCP detection only when the
    /// snapshot has not loaded yet, and Skills only when that tab needs them.
    /// Reopening Marketplace with the same context starts no background work.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.connectors.loaded && !self.connectors.loading {
            self.refresh_connectors(cx);
        }
        if self.tab == MarketplaceTab::Skills && !self.skills.loaded && !self.skills.loading {
            self.refresh_skills(cx);
        }
    }

    fn refresh_connectors(&mut self, cx: &mut Context<Self>) {
        let generation = self.connectors.generation.wrapping_add(1);
        self.connectors.generation = generation;
        self.connectors.loading = true;
        self.connectors.error = None;
        cx.notify();
        let Some(service) = service() else {
            self.connectors.snapshot = Some(fallback_snapshot());
            self.connectors.loading = false;
            self.connectors.loaded = true;
            cx.notify();
            return;
        };
        let work = cx
            .background_executor()
            .spawn(async move { service.snapshot_with_catalog_refresh() });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let snapshot = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.snapshot = Some(Arc::new(snapshot));
                this.connectors.loading = false;
                this.connectors.loaded = true;
                cx.notify();
            });
        }));
    }

    fn connectors_input(&mut self, key: &'static str, cx: &mut Context<Self>) -> Entity<Input> {
        match self.fields.get(key) {
            Some(input) => input.clone(),
            None => {
                let (label, placeholder, secret) = field_spec(key);
                let is_filter = matches!(
                    key,
                    "connectors-filter" | "skills-filter" | "templates-filter"
                );
                let input = cx.new(|cx| {
                    let mut input = Input::field(
                        label,
                        placeholder,
                        if is_filter {
                            content(0.55)
                        } else {
                            content(0.42)
                        },
                        cx,
                    );
                    input.set_font_size(if is_filter { 13. } else { 12. });
                    input.set_secret(secret);
                    input
                });
                match key {
                    "connectors-filter" => self._subscriptions.push(cx.subscribe(
                        &input,
                        |this, input, _: &crate::input::Changed, cx| {
                            this.connectors.query = input.read(cx).content.to_string();
                            cx.notify();
                        },
                    )),
                    "skills-filter" => self._subscriptions.push(cx.subscribe(
                        &input,
                        |this, input, _: &crate::input::Changed, cx| {
                            this.skills.query = input.read(cx).content.to_string();
                            cx.notify();
                        },
                    )),
                    "templates-filter" => self._subscriptions.push(cx.subscribe(
                        &input,
                        |this, input, _: &crate::input::Changed, cx| {
                            this.template_query = input.read(cx).content.to_string();
                            cx.notify();
                        },
                    )),
                    _ => self._subscriptions.push(
                        cx.subscribe(&input, |_, _, _: &crate::input::Changed, cx| cx.notify()),
                    ),
                }
                self.fields.insert(key.to_owned(), input.clone());
                input
            }
        }
    }

    /// The masked Composio API key field.
    fn connectors_field(&mut self, key: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let input = self.connectors_input(key, cx);
        let selector = format!("marketplace-{key}");
        div()
            .debug_selector(move || selector.clone())
            .w(px(220.))
            .max_w_full()
            .h(px(32.))
            .flex()
            .items_center()
            .rounded_lg()
            .border_1()
            .border_color(content(0.12))
            .bg(content(0.03))
            .px(px(10.))
            .child(input)
            .into_any_element()
    }

    fn connectors_value(&self, key: &str, cx: &Context<Self>) -> String {
        self.fields
            .get(key)
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_default()
    }

    fn connectors_clear_field(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(input) = self.fields.get(key) {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
    }

    fn connectors_alias_input(&mut self, app_id: &str, cx: &mut Context<Self>) -> Entity<Input> {
        let key = format!("connectors-alias-{app_id}");
        if let Some(input) = self.fields.get(&key) {
            return input.clone();
        }
        let input = cx.new(|cx| {
            let mut input = Input::field(
                "Account label",
                "Label (optional), e.g. Work or Personal",
                content(0.55),
                cx,
            );
            input.set_font_size(12.);
            input
        });
        self._subscriptions
            .push(cx.subscribe(&input, |_, _, _: &crate::input::Changed, cx| cx.notify()));
        self.fields.insert(key, input.clone());
        input
    }

    fn connectors_clear_key(&mut self, cx: &mut Context<Self>) {
        if let Some(input) = self.fields.get("connectors-composio-key") {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
    }

    fn connectors_clear_field_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(input) = self.fields.get(key) {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
    }

    fn save_cloudflare_token(&mut self, cx: &mut Context<Self>) {
        if self.connectors.busy.is_some() {
            return;
        }
        let token = self.connectors_value("connectors-cloudflare-token", cx);
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        if token.trim().is_empty() {
            self.connectors_set_notice("Paste a Cloudflare API token first.", true);
            cx.notify();
            return;
        }
        self.connectors.busy = Some("Saving Cloudflare API token in the Vault…".into());
        self.connectors.busy_app = Some("cloudflare".into());
        self.connectors.card_error = None;
        self.connectors.cloudflare_validated = None;
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.save_cloudflare_token(&token) });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                this.connectors.busy_app = None;
                match result {
                    Ok(()) => {
                        this.connectors_clear_field_key("connectors-cloudflare-token", cx);
                        this.connectors_set_notice(
                            "Cloudflare API token saved in the Vault.",
                            false,
                        );
                        this.refresh_connectors(cx);
                    }
                    Err(error) => this.connectors_set_notice(error, true),
                }
                cx.notify();
            });
        }));
    }

    fn test_cloudflare_token(&mut self, cx: &mut Context<Self>) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        self.connectors.busy = Some("Probing the Cloudflare MCP server…".into());
        self.connectors.busy_app = Some("cloudflare".into());
        self.connectors.card_error = None;
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.cloudflare_test() });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                this.connectors.busy_app = None;
                match result {
                    Ok(message) => {
                        this.connectors.cloudflare_validated = Some(message.clone());
                        this.connectors_set_notice(message, false);
                    }
                    Err(error) => {
                        this.connectors.cloudflare_validated = None;
                        this.connectors_set_notice(error, true);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn forget_cloudflare_token(&mut self, cx: &mut Context<Self>) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        self.connectors.busy = Some("Removing the Cloudflare API token from the Vault…".into());
        self.connectors.busy_app = Some("cloudflare".into());
        self.connectors.card_error = None;
        self.connectors.open_menu = None;
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.forget_cloudflare_token() });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                this.connectors.busy_app = None;
                match result {
                    Ok(()) => {
                        this.connectors.cloudflare_validated = None;
                        this.connectors_set_notice(
                            "Cloudflare API token removed from the Vault.",
                            false,
                        );
                        this.refresh_connectors(cx);
                    }
                    Err(error) => this.connectors_set_notice(error, true),
                }
                cx.notify();
            });
        }));
    }

    fn connectors_clear_search(&mut self, cx: &mut Context<Self>) {
        if let Some(input) = self.fields.get("connectors-filter") {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
        self.connectors.query.clear();
        cx.notify();
    }

    fn connectors_clear_filters(&mut self, cx: &mut Context<Self>) {
        self.connectors.category.clear();
        self.connectors_clear_search(cx);
    }

    fn connectors_open_section(&mut self, section: Section, cx: &mut Context<Self>) {
        cx.emit(MarketplaceEvent::OpenSettings(section));
    }

    fn connectors_set_notice(&mut self, message: impl Into<String>, error: bool) {
        self.connectors.notice = Some((message.into(), error));
    }

    fn save_composio_key(&mut self, cx: &mut Context<Self>) {
        if self.connectors.busy.is_some() {
            return;
        }
        let key = self.connectors_value("connectors-composio-key", cx);
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        if key.trim().is_empty() {
            self.connectors_set_notice("Paste a Composio API key first.", true);
            cx.notify();
            return;
        }
        self.connectors.busy = Some("Saving Composio API key in the Vault…".into());
        self.connectors.busy_app = None;
        self.connectors.card_error = None;
        self.connectors.composio_validated = None;
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.save_composio_key(&key) });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                match result {
                    Ok(()) => {
                        this.connectors_clear_key(cx);
                        this.connectors_set_notice("Composio API key saved in the Vault.", false);
                        this.refresh_connectors(cx);
                    }
                    Err(error) => this.connectors_set_notice(error, true),
                }
                cx.notify();
            });
        }));
    }

    fn test_composio_key(&mut self, cx: &mut Context<Self>) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        self.connectors.busy = Some("Testing the Composio API key…".into());
        self.connectors.busy_app = None;
        self.connectors.card_error = None;
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.composio_test() });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                match result {
                    Ok(message) => {
                        this.connectors.composio_validated = Some(message.clone());
                        this.connectors_set_notice(message, false);
                    }
                    Err(error) => {
                        this.connectors.composio_validated = None;
                        this.connectors_set_notice(error, true);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn forget_composio_key(&mut self, cx: &mut Context<Self>) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        self.connectors.busy = Some("Removing the Composio API key from the Vault…".into());
        self.connectors.busy_app = None;
        self.connectors.card_error = None;
        self.connectors.open_menu = None;
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let work = cx
            .background_executor()
            .spawn(async move { service.forget_composio_key() });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                match result {
                    Ok(()) => {
                        this.connectors.composio_validated = None;
                        this.connectors.oauth_url = None;
                        this.connectors_set_notice(
                            "Composio API key removed from the Vault.",
                            false,
                        );
                        this.refresh_connectors(cx);
                    }
                    Err(error) => this.connectors_set_notice(error, true),
                }
                cx.notify();
            });
        }));
    }

    fn connectors_connect(&mut self, app_id: String, cx: &mut Context<Self>) {
        self.connectors_connect_with_alias(app_id, None, cx);
    }

    fn connectors_connect_another(&mut self, app_id: String, cx: &mut Context<Self>) {
        let key = format!("connectors-alias-{app_id}");
        let alias = self.connectors_value(&key, cx).trim().to_owned();
        self.connectors_clear_field(&key, cx);
        self.connectors_connect_with_alias(app_id, (!alias.is_empty()).then_some(alias), cx);
    }

    fn connectors_connect_with_alias(
        &mut self,
        app_id: String,
        alias: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        let busy_text = match alias.as_deref() {
            Some(alias) => format!("Connecting another {app_id} account ({alias})…"),
            None => format!("Starting the connection for {app_id}…"),
        };
        self.connectors.busy = Some(busy_text);
        self.connectors.busy_app = Some(app_id.clone());
        self.connectors.card_error = None;
        self.connectors.open_menu = None;
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let error_app = app_id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.connect_with_alias(&app_id, alias.as_deref()) });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                this.connectors.busy_app = None;
                match result {
                    Ok(ConnectOutcome::Direct { detail, .. }) => {
                        this.connectors_set_notice(detail, false);
                        this.refresh_connectors(cx);
                    }
                    Ok(ConnectOutcome::OAuth {
                        app, redirect_url, ..
                    }) => {
                        this.connectors.oauth_url = Some(redirect_url.clone());
                        cx.open_url(&redirect_url);
                        this.connectors_set_notice(
                            format!(
                                "Complete the sign-in for {app} in your browser, then press Test."
                            ),
                            false,
                        );
                        this.refresh_connectors(cx);
                    }
                    Err(error) => {
                        this.connectors.card_error = Some((error_app.clone(), error.clone()));
                        this.connectors_set_notice(error, true);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn connectors_set_active_account(
        &mut self,
        app_id: String,
        account_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        self.connectors.busy = Some(format!("Switching the active account for {app_id}…"));
        self.connectors.busy_app = Some(app_id.clone());
        self.connectors.card_error = None;
        self.connectors.open_menu = None;
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let error_app = app_id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.set_active_account(&app_id, &account_id) });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                this.connectors.busy_app = None;
                match result {
                    Ok(label) => {
                        this.connectors_set_notice(
                            format!("Active account set to {label}."),
                            false,
                        );
                        this.refresh_connectors(cx);
                    }
                    Err(error) => {
                        this.connectors.card_error = Some((error_app.clone(), error.clone()));
                        this.connectors_set_notice(error, true);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn connectors_disconnect(&mut self, app_id: String, cx: &mut Context<Self>) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        self.connectors.busy = Some(format!("Disconnecting {app_id} from Composio…"));
        self.connectors.busy_app = Some(app_id.clone());
        self.connectors.card_error = None;
        self.connectors.open_menu = None;
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let error_app = app_id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.disconnect(&app_id) });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                this.connectors.busy_app = None;
                match result {
                    Ok(0) => this.connectors_set_notice(
                        "No active Composio connection to remove for this app.",
                        false,
                    ),
                    Ok(_) => {
                        this.connectors.oauth_url = None;
                        this.connectors_set_notice("Disconnected from Composio.", false);
                        this.refresh_connectors(cx);
                    }
                    Err(error) => {
                        this.connectors.card_error = Some((error_app.clone(), error.clone()));
                        this.connectors_set_notice(error, true);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn connectors_test_app(&mut self, app_id: String, cx: &mut Context<Self>) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        self.connectors.busy = Some(format!("Testing {app_id}…"));
        self.connectors.busy_app = Some(app_id.clone());
        self.connectors.card_error = None;
        self.connectors.open_menu = None;
        self.connectors.notice = None;
        cx.notify();
        let generation = self.connectors.generation;
        let error_app = app_id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.test(&app_id) });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                this.connectors.busy_app = None;
                match result {
                    Ok(message) => this.connectors_set_notice(message, false),
                    Err(error) => {
                        this.connectors.card_error = Some((error_app.clone(), error.clone()));
                        this.connectors_set_notice(error, true);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn connectors_set_backend(
        &mut self,
        app_id: String,
        preference: BackendPreference,
        cx: &mut Context<Self>,
    ) {
        if self.connectors.busy.is_some() {
            return;
        }
        let Some(service) = service() else {
            self.connectors_set_notice("The connectors service is not available.", true);
            cx.notify();
            return;
        };
        self.connectors.notice = None;
        self.connectors.card_error = None;
        self.connectors.open_menu = None;
        self.connectors.busy = Some(format!(
            "Switching {app_id} backend to {}…",
            preference.label()
        ));
        self.connectors.busy_app = Some(app_id.clone());
        cx.notify();
        let generation = self.connectors.generation;
        let error_app = app_id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.set_preference(&app_id, preference) });
        self.connectors.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.connectors.generation != generation {
                    return;
                }
                this.connectors.busy = None;
                this.connectors.busy_app = None;
                match result {
                    Ok(()) => {
                        this.connectors_set_notice(
                            format!("Backend preference set to {}.", preference.label()),
                            false,
                        );
                        this.refresh_connectors(cx);
                    }
                    Err(error) => {
                        this.connectors.card_error = Some((error_app.clone(), error.clone()));
                        this.connectors_set_notice(error, true);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn connectors_notice_banner(&self) -> Option<AnyElement> {
        let (message, error) = self.connectors.notice.clone()?;
        let tint = if error { status_fail() } else { status_ok() };
        Some(
            div()
                .id("connectors-notice")
                .debug_selector(|| "marketplace-connectors-notice".into())
                .role(if error {
                    gpui::Role::Alert
                } else {
                    gpui::Role::Status
                })
                .mb_4()
                .rounded_lg()
                .border_1()
                .border_color(tint.opacity(0.35))
                .bg(tint.opacity(0.08))
                .px_3()
                .py_2()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(if error { tint } else { content(0.8) })
                .child(message)
                .into_any_element(),
        )
    }

    fn connectors_busy_banner(&self) -> Option<AnyElement> {
        let busy = self.connectors.busy.clone()?;
        Some(
            div()
                .id("connectors-busy")
                .debug_selector(|| "marketplace-connectors-busy".into())
                .role(gpui::Role::Status)
                .mb_4()
                .flex()
                .items_center()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(content(0.08))
                .bg(content(0.025))
                .px_3()
                .py_2()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(content(0.67))
                .child(spinner_icon("connectors-busy-spinner", content(0.65), 13.))
                .child(busy)
                .into_any_element(),
        )
    }

    fn connectors_snapshot_error(&self, error: &str, cx: &mut Context<Self>) -> AnyElement {
        let retry = secondary_button("connectors-retry", "Try again", false, false)
            .debug_selector(|| "marketplace-connectors-retry".into());
        let retry = activate_on_key(retry, cx, |this, cx| this.refresh_connectors(cx));
        div()
            .id("connectors-snapshot-error")
            .debug_selector(|| "marketplace-connectors-snapshot-error".into())
            .role(gpui::Role::Alert)
            .mb_4()
            .rounded_lg()
            .border_1()
            .border_color(status_fail().opacity(0.35))
            .bg(status_fail().opacity(0.08))
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .child(icon("alert-circle", 15.).text_color(status_fail()))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(status_fail())
                    .child(error.to_owned()),
            )
            .child(retry)
            .into_any_element()
    }

    fn connectors_oauth_banner(&self) -> Option<AnyElement> {
        let url = self.connectors.oauth_url.clone()?;
        let open_url = url.clone();
        Some(
            div()
                .debug_selector(|| "marketplace-connectors-oauth".into())
                .mb_4()
                .flex()
                .items_center()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(content(0.1))
                .bg(content(0.03))
                .px_3()
                .py_2()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(content(0.67))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .child(format!("OAuth link: {url}")),
                )
                .child(
                    secondary_button_with_leading(
                        "connectors-open-oauth",
                        "Open in browser",
                        icon("external-link", 13.),
                        false,
                        false,
                    )
                    .debug_selector(|| "marketplace-connectors-open-oauth".into())
                    .on_click(move |_, _, cx| cx.open_url(&open_url)),
                )
                .into_any_element(),
        )
    }

    fn connectors_composio_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self
            .connectors
            .snapshot
            .clone()
            .unwrap_or_else(fallback_snapshot);
        let key_saved = snapshot.composio_key_saved;
        let busy = self.connectors.busy.is_some();
        let validation = self.connectors.composio_validated.clone();
        let validated = key_saved && (snapshot.composio_ready || validation.is_some());
        let badge_label = if let Some(message) = validation.as_deref() {
            match toolkit_count(message) {
                Some(count) => format!("Validated · {count} toolkits"),
                None => "Validated".into(),
            }
        } else if key_saved && snapshot.composio_ready {
            "Validated".into()
        } else if key_saved {
            "Saved in Vault".into()
        } else {
            "Not configured".into()
        };
        let badge_tint = if validated {
            ok_ink()
        } else if key_saved {
            status_warn()
        } else {
            content(0.66)
        };
        let badge = status_badge(badge_label, badge_tint, validated);
        let key_field = self.connectors_field("connectors-composio-key", cx);
        let save = primary_button("connectors-composio-save", "Save key", busy)
            .debug_selector(|| "marketplace-connectors-save".into())
            .border_1()
            .border_color(content(0.0));
        let save = if busy {
            save
        } else {
            activate_on_key(save, cx, |this, cx| this.save_composio_key(cx))
                .focus(|s| s.bg(content(0.8)).border_color(accent_color()))
        };
        let test = secondary_button("connectors-composio-test", "Test", false, busy)
            .debug_selector(|| "marketplace-connectors-test".into());
        let test = if busy {
            test.opacity(0.4)
        } else {
            activate_on_key(test, cx, |this, cx| this.test_composio_key(cx))
        };
        let forget = secondary_button(
            "connectors-composio-forget",
            "Forget key",
            true,
            busy || !key_saved,
        )
        .debug_selector(|| "marketplace-connectors-forget".into())
        .tooltip(tooltip("Remove the saved key from the Vault"));
        let forget = if busy || !key_saved {
            forget
        } else {
            activate_on_key(forget, cx, |this, cx| this.forget_composio_key(cx))
        };
        let mut children: Vec<AnyElement> = Vec::new();
        children.push(
            div()
                .relative()
                .debug_selector(|| "marketplace-row-composio-key".into())
                .px_4()
                .py_4()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .line_height(px(19.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(content(1.))
                                        .child("Composio API key"),
                                )
                                .child(badge),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(19.5))
                                .text_color(content(0.66))
                                .child(
                                    "Stored in the encrypted Vault as \"Composio API key\" and never shown in clear. Unlock Settings → Vault to use it after a restart.",
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(key_field)
                        .child(save)
                        .child(test)
                        .child(forget),
                )
                .when_some(validation, |d, message| {
                    d.child(
                        div()
                            .debug_selector(|| "marketplace-connectors-validated".into())
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(ok_ink())
                            .child(message),
                    )
                })
                .into_any_element(),
        );
        if let Some(error) = snapshot.composio_error.clone() {
            let vault_issue = error.to_lowercase().contains("vault");
            let tint = if vault_issue {
                status_warn()
            } else {
                status_fail()
            };
            let mut error_row = div()
                .id("connectors-composio-error")
                .debug_selector(|| "marketplace-connectors-composio-error".into())
                .role(gpui::Role::Alert)
                .mx_4()
                .mb_4()
                .rounded_lg()
                .border_1()
                .border_color(tint.opacity(0.35))
                .bg(tint.opacity(0.08))
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .gap_3()
                .child(icon("alert-circle", 15.).text_color(tint))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(content(0.75))
                        .child(error),
                );
            if vault_issue {
                let open = secondary_button("connectors-open-vault", "Open Vault", false, busy)
                    .debug_selector(|| "marketplace-connectors-open-vault".into());
                let open = if busy {
                    open.opacity(0.4)
                } else {
                    activate_on_key(open, cx, |this, cx| {
                        this.connectors_open_section(Section::Vault, cx)
                    })
                };
                error_row = error_row.child(open);
            }
            children.push(error_row.into_any_element());
        }
        children.push(
            div()
                .border_t_1()
                .border_color(content(0.05))
                .child(note(
                    "Composio is the default aggregator for most apps. Get an API key at dashboard.composio.dev and paste it above; it is sent only to backend.composio.dev.",
                ))
                .into_any_element(),
        );
        self.group(
            Some("connectors-composio"),
            false,
            "Composio",
            Some(
                "Default backend for most apps, with managed OAuth and a bounded action catalog."
                    .into(),
            ),
            None,
            children,
        )
    }

    /// Cloudflare API token controls: masked field, Save/Test/Forget, status
    /// badge, hint and a link to create a token. Shared by Connection settings
    /// and the Cloudflare app detail page.
    fn cloudflare_token_block(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self
            .connectors
            .snapshot
            .clone()
            .unwrap_or_else(fallback_snapshot);
        let direct = snapshot.direct.clone();
        let saved = snapshot.cloudflare_token_saved;
        let busy = self.connectors.busy.is_some();
        let validation = self.connectors.cloudflare_validated.clone();
        let badge_label = cloudflare_status_label(
            direct.cloudflare_ready,
            saved,
            direct.cloudflare_source.as_deref(),
        );
        let badge_tint = if direct.cloudflare_ready {
            ok_ink()
        } else if saved {
            status_warn()
        } else {
            content(0.66)
        };
        let badge = status_badge(badge_label, badge_tint, direct.cloudflare_ready);
        let field = self.connectors_field("connectors-cloudflare-token", cx);
        let save = primary_button("connectors-cloudflare-save", "Save token", busy)
            .debug_selector(|| "marketplace-connectors-cloudflare-save".into())
            .border_1()
            .border_color(content(0.0));
        let save = if busy {
            save
        } else {
            activate_on_key(save, cx, |this, cx| this.save_cloudflare_token(cx))
                .focus(|s| s.bg(content(0.8)).border_color(accent_color()))
        };
        let test = secondary_button("connectors-cloudflare-test", "Test", false, busy)
            .debug_selector(|| "marketplace-connectors-cloudflare-test".into());
        let test = if busy {
            test.opacity(0.4)
        } else {
            activate_on_key(test, cx, |this, cx| this.test_cloudflare_token(cx))
        };
        let forget = secondary_button(
            "connectors-cloudflare-forget",
            "Forget token",
            true,
            busy || !saved,
        )
        .debug_selector(|| "marketplace-connectors-cloudflare-forget".into())
        .tooltip(tooltip(
            "Remove the saved Cloudflare API token from the Vault",
        ));
        let forget = if busy || !saved {
            forget
        } else {
            activate_on_key(forget, cx, |this, cx| this.forget_cloudflare_token(cx))
        };
        let link = secondary_button_with_leading(
            "connectors-cloudflare-link",
            "Create API token",
            icon("external-link", 13.),
            false,
            false,
        )
        .debug_selector(|| "marketplace-connectors-cloudflare-link".into());
        let link = activate_on_key(link, cx, |_, cx| {
            cx.open_url("https://dash.cloudflare.com/profile/api-tokens")
        });
        div()
            .debug_selector(|| "marketplace-connectors-cloudflare".into())
            .px_4()
            .py_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .line_height(px(19.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(content(1.))
                                    .child("Cloudflare"),
                            )
                            .child(
                                div()
                                    .debug_selector(|| {
                                        "marketplace-connectors-cloudflare-status".into()
                                    })
                                    .child(badge),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(19.5))
                            .text_color(content(0.66))
                            .child(direct.cloudflare_hint.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(field)
                    .child(save)
                    .child(test)
                    .child(forget)
                    .child(link),
            )
            .when_some(validation, |d, message| {
                d.child(
                    div()
                        .debug_selector(|| "marketplace-connectors-cloudflare-validated".into())
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(ok_ink())
                        .child(message),
                )
            })
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(content(0.62))
                    .child(
                        "Stored in the encrypted Vault as \"Cloudflare API token\" and never shown in clear. Create a token at dash.cloudflare.com/profile/api-tokens (account tokens also need Account Resources: Read); Client IP Address Filtering is not supported by the MCP server.",
                    ),
            )
            .into_any_element()
    }

    fn connectors_direct_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self
            .connectors
            .snapshot
            .clone()
            .unwrap_or_else(fallback_snapshot);
        let direct = snapshot.direct.clone();
        let busy = self.connectors.busy.is_some();
        let cloudflare = div()
            .border_t_1()
            .border_color(content(0.05))
            .child(self.cloudflare_token_block(cx))
            .into_any_element();
        let github_badge = if direct.github_ready {
            status_badge("Ready", ok_ink(), true)
        } else {
            status_badge("Not detected", content(0.66), false)
        };
        let google_badge = if direct.google_ready {
            status_badge("Ready", ok_ink(), true)
        } else {
            status_badge("Not detected", content(0.66), false)
        };
        let github_detail = if let Some(source) = &direct.github_source {
            format!("{} ({source})", direct.github_hint)
        } else {
            direct.github_hint.clone()
        };
        let mut google_detail = direct.google_hint.clone();
        if let Some(adc) = &direct.google_adc {
            google_detail.push_str(&format!(" ADC: {adc}."));
        }
        if direct.google_gcloud {
            google_detail.push_str(" gcloud CLI detected.");
        }
        let refresh = secondary_button_with_leading(
            "connectors-redetect",
            "Re-detect",
            icon("refresh-cw", 14.),
            false,
            busy,
        )
        .debug_selector(|| "marketplace-connectors-redetect".into());
        let refresh = if busy {
            refresh.opacity(0.4)
        } else {
            activate_on_key(refresh, cx, |this, cx| this.refresh_connectors(cx))
        };
        self.group(
            Some("connectors-direct"),
            false,
            "Direct MCP detection",
            Some(
                "Local credentials Native Code can use without Composio. When missing, apps fall back to Composio."
                    .into(),
            ),
            Some(refresh.into_any_element()),
            vec![
                div()
                    .debug_selector(|| "marketplace-connectors-direct-github".into())
                    .child(self.row(
                        Some("connectors-direct-github"),
                        true,
                        "GitHub",
                        Some(github_detail.into()),
                        vec![github_badge],
                    ))
                    .into_any_element(),
                div()
                    .debug_selector(|| "marketplace-connectors-direct-google".into())
                    .child(self.row(
                        Some("connectors-direct-google"),
                        false,
                        "Google Cloud / Workspace",
                        Some(google_detail.into()),
                        vec![google_badge],
                    ))
                    .into_any_element(),
                cloudflare,
                div()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(content(0.05))
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(mode_card(
                        "auto",
                        "Auto",
                        "Prefers direct MCP when local credentials are ready; otherwise falls back to Composio.",
                    ))
                    .child(mode_card(
                        "direct",
                        "Direct MCP",
                        "Uses direct credentials only: GitHub via gh/token, Cloudflare via API token, Google via workspace-mcp.",
                    ))
                    .child(mode_card(
                        "composio",
                        "Composio",
                        "Always uses your Composio account and API key.",
                    ))
                    .into_any_element(),
                div()
                    .border_t_1()
                    .border_color(content(0.05))
                    .child(note(
                        "GitHub direct uses `gh auth token` or GITHUB_PERSONAL_ACCESS_TOKEN / GITHUB_TOKEN / GH_TOKEN with the official remote GitHub MCP server. Cloudflare direct uses a Cloudflare API token (Vault > CLOUDFLARE_API_TOKEN > CF_API_TOKEN) with https://mcp.cloudflare.com/mcp. Google Workspace direct uses workspace-mcp (`uvx workspace-mcp`) with GOOGLE_OAUTH_CLIENT_ID + GOOGLE_OAUTH_CLIENT_SECRET or ~/.config/workspace-mcp/client_secret.json.",
                    ))
                    .into_any_element(),
            ],
        )
    }

    fn connectors_search_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let input = self.connectors_input("connectors-filter", cx);
        let has_query = !self.connectors.query.trim().is_empty();
        let clear = div()
            .id("connectors-search-clear")
            .debug_selector(|| "marketplace-connectors-clear-search".into())
            .role(gpui::Role::Button)
            .aria_label("Clear app search")
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(content(0.0))
            .text_color(content(0.66))
            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
            .tooltip(tooltip("Clear search"))
            .child(icon("x", 12.));
        let clear = activate_on_key(clear, cx, |this, cx| this.connectors_clear_search(cx));
        div()
            .debug_selector(|| "marketplace-connectors-filter".into())
            .flex()
            .items_center()
            .gap_2()
            .h(px(42.))
            .min_w(px(220.))
            .flex_1()
            .rounded_full()
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.03))
            .pl(px(14.))
            .pr(px(8.))
            .child(icon("search-01", 16.).text_color(content(0.64)))
            .child(div().min_w_0().flex_1().child(input))
            .when(has_query, |d| d.child(clear))
            .into_any_element()
    }

    fn connectors_sort_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let sort = self.app_sort;
        let button = div()
            .id("marketplace-connectors-sort")
            .debug_selector(|| "marketplace-connectors-sort".into())
            .role(Role::Button)
            .aria_label(format!(
                "Sort apps: {}. Press to switch to {}.",
                sort.label(),
                sort.next().label()
            ))
            .flex()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .h(px(42.))
            .px(px(14.))
            .rounded_full()
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.02))
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(0.74))
            .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
            .child(icon("chevrons-up-down", 14.).text_color(content(0.72)))
            .child(format!("Sort: {}", sort.label()));
        activate_on_key(button, cx, |this, cx| {
            this.app_sort = this.app_sort.next();
            cx.notify();
        })
        .into_any_element()
    }

    fn connectors_add_custom_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let button = div()
            .id("connectors-add-custom")
            .debug_selector(|| "marketplace-connectors-add-custom".into())
            .role(gpui::Role::Button)
            .aria_label("Add a custom MCP connector in Settings → MCP")
            .flex()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .h(px(42.))
            .px(px(16.))
            .rounded_full()
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.02))
            .text_size(px(12.5))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(0.74))
            .hover(|s| {
                s.bg(content(0.08))
                    .text_color(content(1.))
                    .border_color(content(0.18))
            })
            .tooltip(tooltip("Connect custom MCP servers in Settings → MCP"))
            .child(icon("plus", 14.).text_color(content(0.68)))
            .child("Add custom");
        activate_on_key(button, cx, |this, cx| {
            this.connectors_open_section(Section::Mcp, cx)
        })
        .into_any_element()
    }

    fn connectors_loading_skeleton(&self, cols: u16) -> AnyElement {
        let cards: Vec<AnyElement> = (0..4)
            .map(|ix| {
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.07))
                    .bg(content(0.02))
                    .px_3()
                    .py_3()
                    .child(skeleton_tile(SharedString::from(format!(
                        "connectors-skeleton-tile-{ix}"
                    ))))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(skeleton_bar(
                                SharedString::from(format!("connectors-skeleton-name-{ix}")),
                                128.,
                                9.,
                            ))
                            .child(skeleton_bar(
                                SharedString::from(format!("connectors-skeleton-desc-{ix}")),
                                190.,
                                8.,
                            )),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .id("connectors-loading")
            .debug_selector(|| "marketplace-connectors-loading".into())
            .role(gpui::Role::Status)
            .aria_label("Checking apps and connections")
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.68))
                    .child("Checking apps and connections…"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(card_rows(cards, usize::from(cols))),
            )
            .into_any_element()
    }

    fn connectors_empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.connectors.query.trim().to_owned();
        let active_category = normalize_category(&self.connectors.category);
        let filtering = !query.is_empty() || active_category != "all";
        let empty = if filtering {
            let (title, detail) = if !query.is_empty() {
                (
                    format!("No apps match “{query}”"),
                    "Try another name, category or action in the curated and full catalog, or clear the filters."
                        .to_owned(),
                )
            } else {
                (
                    "No apps in this category yet".to_owned(),
                    "Pick another category or clear the filters to see every app.".to_owned(),
                )
            };
            crate::primitives::EmptyState::new("search-01", title, detail).action(
                crate::primitives::action_button(
                    "connectors-empty-clear",
                    "Clear filters",
                    true,
                    cx.listener(|this, _, _, cx| this.connectors_clear_filters(cx)),
                )
                .debug_selector(|| "marketplace-connectors-clear-filters".into()),
            )
        } else {
            crate::primitives::EmptyState::new(
                "globe",
                "No apps available yet",
                "The app catalog is empty or could not be loaded. Refresh the catalog or add a custom MCP server in Settings → MCP.",
            )
            .action(
                crate::primitives::action_button(
                    "connectors-empty-refresh",
                    "Refresh catalog",
                    true,
                    cx.listener(|this, _, _, cx| this.refresh_connectors(cx)),
                )
                .debug_selector(|| "marketplace-connectors-refresh".into()),
            )
            .action(
                crate::primitives::action_button(
                    "connectors-empty-mcp",
                    "Open MCP settings",
                    false,
                    cx.listener(|this, _, _, cx| this.connectors_open_section(Section::Mcp, cx)),
                )
                .debug_selector(|| "marketplace-connectors-open-mcp".into()),
            )
        };
        div()
            .id("connectors-empty")
            .debug_selector(|| "marketplace-connectors-empty".into())
            .role(gpui::Role::Status)
            .flex()
            .flex_col()
            .items_center()
            .rounded_xl()
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.02))
            .py_4()
            .child(empty.build())
            .into_any_element()
    }

    fn connectors_card_menu(
        &mut self,
        app: &AppView,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let anchor = self
            .connectors
            .menu_anchors
            .entry(app.id.clone())
            .or_default()
            .clone();
        let weak = cx.weak_entity();
        let open_id = app.id.clone();
        let mut children: Vec<AnyElement> = Vec::new();
        children.push(
            div()
                .px_1()
                .pb_1()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .line_height(px(17.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(1.))
                        .child(app.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .text_color(content(0.68))
                        .child(backend_line_text(app)),
                )
                .when_some(
                    app.composio_account
                        .clone()
                        .filter(|_| app.composio_connected),
                    |d, account| {
                        d.child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .line_height(px(15.))
                                .text_color(content(0.66))
                                .child(format!("Account: {account}")),
                        )
                    },
                )
                .into_any_element(),
        );
        if !app.composio_accounts.is_empty() {
            let mut account_rows: Vec<AnyElement> = Vec::new();
            for account in &app.composio_accounts {
                let selector = format!("marketplace-connectors-account-{}-{}", app.id, account.id);
                let active_selector = format!(
                    "marketplace-connectors-account-active-{}-{}",
                    app.id, account.id
                );
                let active = account.active;
                let can_select = !active
                    && account.status.eq_ignore_ascii_case("ACTIVE")
                    && !account.disabled
                    && !busy;
                let detail = if let Some(display) = account
                    .display_name
                    .as_ref()
                    .filter(|display| !display.is_empty() && **display != account.label)
                {
                    Some(display.clone())
                } else if !account.status.eq_ignore_ascii_case("ACTIVE") {
                    Some(account.status.clone())
                } else if account.disabled {
                    Some("Disabled".to_owned())
                } else {
                    None
                };
                let row =
                    div()
                        .id(SharedString::from(format!(
                            "connectors-account-{}-{}",
                            app.id, account.id
                        )))
                        .debug_selector(move || selector.clone())
                        .role(gpui::Role::Button)
                        .aria_label(format!("Use account {} for {}", account.label, app.name))
                        .aria_selected(active)
                        .flex()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .min_h(px(30.))
                        .px_2()
                        .py(px(4.))
                        .rounded_md()
                        .border_1()
                        .border_color(content(if active { 0.12 } else { 0.0 }))
                        .when(active, |d| d.bg(content(0.07)))
                        .when(can_select, |d| {
                            d.cursor_pointer().hover(|s| s.bg(content(0.06)))
                        })
                        .when(!can_select && !active, |d| d.opacity(0.55))
                        .focus(|s| s.border_color(accent_color()))
                        .child(
                            icon(if active { "check" } else { "circle" }, 12.)
                                .text_color(if active { ok_ink() } else { content(0.62) }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.5))
                                        .line_height(px(15.))
                                        .text_color(content(if active { 0.95 } else { 0.7 }))
                                        .font_weight(if active {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .child(account.label.clone()),
                                )
                                .when_some(detail, |d, detail| {
                                    d.child(
                                        div()
                                            .truncate()
                                            .text_size(px(10.5))
                                            .line_height(px(14.))
                                            .text_color(content(0.62))
                                            .child(detail),
                                    )
                                }),
                        )
                        .when(active, |d| {
                            d.child(
                                div()
                                    .debug_selector(move || active_selector.clone())
                                    .flex_shrink_0()
                                    .text_size(px(10.))
                                    .line_height(px(13.))
                                    .text_color(ok_ink())
                                    .child("Active"),
                            )
                        });
                let row = if can_select {
                    let id = app.id.clone();
                    let account_id = account.id.clone();
                    activate_on_key(row, cx, move |this, cx| {
                        this.connectors_set_active_account(id.clone(), account_id.clone(), cx)
                    })
                } else {
                    row
                };
                account_rows.push(row.into_any_element());
            }
            children.push(
                div()
                    .mt_1()
                    .pt_2()
                    .border_t_1()
                    .border_color(content(0.06))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .px_1()
                            .text_size(px(10.5))
                            .line_height(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.66))
                            .child(format!("Accounts ({})", app.composio_accounts.len())),
                    )
                    .children(account_rows)
                    .into_any_element(),
            );
        }
        let show_connect_another = app.effective_backend != Some(Backend::Direct);
        if show_connect_another {
            let alias_app_id = app.id.clone();
            let alias_input = self.connectors_alias_input(&app.id, cx);
            let alias_box = div()
                .debug_selector(move || format!("marketplace-connectors-alias-{alias_app_id}"))
                .flex_1()
                .min_w(px(110.))
                .h(px(30.))
                .flex()
                .items_center()
                .rounded_lg()
                .border_1()
                .border_color(content(0.12))
                .bg(content(0.03))
                .px(px(8.))
                .child(alias_input);
            let label_app_id = app.id.clone();
            let connect_another = secondary_button_with_leading(
                SharedString::from(format!("connectors-connect-another-{}", app.id)),
                "Connect another",
                icon("plus", 12.),
                false,
                busy,
            )
            .debug_selector(move || {
                format!("marketplace-connectors-connect-another-{label_app_id}")
            });
            let connect_another = if busy {
                connect_another.opacity(0.4)
            } else {
                let id = app.id.clone();
                activate_on_key(connect_another, cx, move |this, cx| {
                    this.connectors_connect_another(id.clone(), cx)
                })
            };
            children.push(
                div()
                    .mt_1()
                    .pt_2()
                    .border_t_1()
                    .border_color(content(0.06))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .px_1()
                            .text_size(px(10.5))
                            .line_height(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.66))
                            .child("Connect another account"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .child(alias_box)
                            .child(connect_another),
                    )
                    .into_any_element(),
            );
        }
        let test = popover_action(
            SharedString::from(format!("connectors-menu-test-{}", app.id)),
            format!("marketplace-connectors-test-{}", app.id),
            "Test connection",
            "test-tube",
            false,
            busy,
        );
        let test = if busy {
            test
        } else {
            let id = app.id.clone();
            activate_on_key(test, cx, move |this, cx| {
                this.connectors_test_app(id.clone(), cx)
            })
        };
        children.push(test.into_any_element());
        let show_disconnect = app.connected
            && (app.effective_backend == Some(Backend::Composio) || app.composio_connected);
        if show_disconnect {
            let label = if app.effective_backend == Some(Backend::Composio) {
                "Disconnect"
            } else {
                "Disconnect Composio"
            };
            let disconnect = popover_action(
                SharedString::from(format!("connectors-menu-disconnect-{}", app.id)),
                format!("marketplace-connectors-disconnect-{}", app.id),
                label,
                "logout-01",
                true,
                busy,
            );
            let disconnect = if busy {
                disconnect
            } else {
                let id = app.id.clone();
                activate_on_key(disconnect, cx, move |this, cx| {
                    this.connectors_disconnect(id.clone(), cx)
                })
            };
            children.push(disconnect.into_any_element());
        }
        if app.direct_supported {
            let mut choices: Vec<AnyElement> = Vec::new();
            for preference in BackendPreference::ALL {
                let selected = app.preference == preference;
                let option = backend_option(&app.id, preference, selected, busy);
                let option = if busy {
                    option
                } else {
                    let id = app.id.clone();
                    activate_on_key(option, cx, move |this, cx| {
                        this.connectors_set_backend(id.clone(), preference, cx)
                    })
                };
                choices.push(option.into_any_element());
            }
            children.push(
                div()
                    .mt_1()
                    .pt_2()
                    .border_t_1()
                    .border_color(content(0.06))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .px_1()
                            .text_size(px(10.5))
                            .line_height(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.66))
                            .child("Backend preference"),
                    )
                    .child(div().flex().items_center().gap_1().children(choices))
                    .child(
                        div()
                            .px_1()
                            .text_size(px(10.5))
                            .line_height(px(15.))
                            .text_color(content(0.62))
                            .child(
                                "Auto prefers direct MCP when ready and falls back to Composio.",
                            ),
                    )
                    .into_any_element(),
            );
        }
        popover(
            SharedString::from(format!("connectors-card-menu-{}", app.id)),
            Anchor::Slot(anchor),
        )
        .side(Side::Bottom)
        .align(Align::End)
        .width(280.)
        .max_height(560.)
        .padding(6.)
        .on_dismiss(move |_, cx| {
            let _ = weak.update(cx, |this, cx| {
                if this.connectors.open_menu.as_deref() == Some(open_id.as_str()) {
                    this.connectors.open_menu = None;
                    cx.notify();
                }
            });
        })
        .child(div().flex().flex_col().gap(px(2.)).children(children))
        .into_any_element()
    }

    fn connectors_app_card(
        &mut self,
        app: &AppView,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app_id = app.id.clone();
        let busy_here = busy && self.connectors.busy_app.as_deref() == Some(app.id.as_str());
        let open = self.connectors.open_menu.as_deref() == Some(app.id.as_str());
        let card_error = self
            .connectors
            .card_error
            .as_ref()
            .filter(|(id, _)| id == &app.id)
            .map(|(_, message)| message.clone());
        let anchor = self
            .connectors
            .menu_anchors
            .entry(app.id.clone())
            .or_default()
            .clone();
        let status_area = if app.connected {
            let pill = div()
                .id(SharedString::from(format!(
                    "connectors-status-btn-{}",
                    app.id
                )))
                .role(gpui::Role::Button)
                .aria_label(format!(
                    "{}: {}. Open connection actions.",
                    app.name,
                    app.status_label()
                ))
                .aria_expanded(open)
                .relative()
                .flex()
                .items_center()
                .gap(px(5.))
                .h(px(30.))
                .px(px(11.))
                .rounded_full()
                .border_1()
                .border_color(ok_ink().opacity(0.35))
                .bg(ok_ink().opacity(if is_light() { 0.1 } else { 0.12 }))
                .text_size(px(12.))
                .line_height(px(16.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ok_ink())
                .child(anchor.probe())
                .when(busy_here, |d| {
                    d.opacity(0.7)
                        .child(spinner_icon(
                            SharedString::from(format!("connectors-card-spin-{}", app.id)),
                            ok_ink(),
                            13.,
                        ))
                        .child("Working…")
                })
                .when(!busy_here, |d| {
                    d.hover(|s| {
                        s.bg(ok_ink().opacity(if is_light() { 0.16 } else { 0.18 }))
                            .border_color(ok_ink().opacity(0.55))
                    })
                    .tooltip(tooltip("Manage connection, test or switch backend"))
                    .child(icon("check", 13.).text_color(ok_ink()))
                    .child("Connected")
                    .child(icon("chevron-down-hi", 12.).text_color(ok_ink().opacity(0.75)))
                });
            let pill = if busy_here || busy {
                pill.when(busy && !busy_here, |d| d.opacity(0.6))
            } else {
                let id = app_id.clone();
                activate_on_key(pill, cx, move |this, cx| {
                    this.connectors.open_menu =
                        if this.connectors.open_menu.as_deref() == Some(id.as_str()) {
                            None
                        } else {
                            Some(id.clone())
                        };
                    cx.notify();
                })
            };
            let status_id = app_id.clone();
            div()
                .relative()
                .debug_selector(move || format!("marketplace-connectors-status-{status_id}"))
                .flex()
                .items_center()
                .child(pill)
                .into_any_element()
        } else {
            let connect_label = if busy_here {
                "Connecting…"
            } else {
                "Connect"
            };
            let connect_leading = if busy_here {
                spinner_icon(
                    SharedString::from(format!("connectors-connect-spin-{}", app.id)),
                    primary_ink(),
                    12.,
                )
                .into_any_element()
            } else {
                icon("plus", 12.)
                    .text_color(primary_ink())
                    .into_any_element()
            };
            let connect = primary_button_with_leading(
                SharedString::from(format!("connectors-connect-{}", app.id)),
                connect_label,
                connect_leading,
                busy,
            )
            .rounded_full()
            .h(px(30.))
            .px(px(12.))
            .gap(px(4.))
            .border_1()
            .border_color(content(0.0))
            .debug_selector({
                let selector = format!("marketplace-connectors-connect-{}", app.id);
                move || selector.clone()
            });
            let connect = if busy {
                connect
            } else {
                let id = app_id.clone();
                activate_on_key(connect, cx, move |this, cx| {
                    this.connectors_connect(id.clone(), cx)
                })
                .focus(|s| s.bg(content(0.8)).border_color(accent_color()))
            };
            let menu = div()
                .id(SharedString::from(format!("connectors-menu-{}", app.id)))
                .debug_selector({
                    let selector = format!("marketplace-connectors-menu-{}", app.id);
                    move || selector.clone()
                })
                .role(gpui::Role::Button)
                .aria_label(format!("More actions for {}", app.name))
                .aria_expanded(open)
                .relative()
                .size(px(30.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(content(0.1))
                .bg(content(0.02))
                .text_color(content(0.66))
                .hover(|s| {
                    s.bg(content(0.08))
                        .border_color(content(0.18))
                        .text_color(content(1.))
                })
                .tooltip(tooltip("Connection actions"))
                .child(anchor.probe())
                .child(icon("more-horizontal", 14.).text_color(content(0.66)));
            let menu = if busy {
                menu.opacity(0.5)
            } else {
                let id = app_id.clone();
                activate_on_key(menu, cx, move |this, cx| {
                    this.connectors.open_menu =
                        if this.connectors.open_menu.as_deref() == Some(id.as_str()) {
                            None
                        } else {
                            Some(id.clone())
                        };
                    cx.notify();
                })
            };
            let status_id = app_id.clone();
            div()
                .relative()
                .debug_selector(move || format!("marketplace-connectors-status-{status_id}"))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(connect)
                .when(!busy_here, |d| d.child(menu))
                .into_any_element()
        };
        let mut right = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(4.))
            .child(status_area);
        if let Some(detail) = app_status_detail(app) {
            right = right.child(
                div()
                    .max_w(px(180.))
                    .truncate()
                    .text_size(px(10.5))
                    .line_height(px(14.))
                    .text_color(content(0.66))
                    .child(detail),
            );
        }
        let top_row = div()
            .flex()
            .items_center()
            .gap_3()
            .min_w_0()
            .child(app_icon(app))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.96))
                            .child(app.name.clone()),
                    )
                    .child(
                        div()
                            .line_clamp(2)
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(content(0.66))
                            .child(app.description.clone()),
                    ),
            )
            .child(right);
        let details_name = app.name.clone();
        let details = div()
            .id(SharedString::from(format!("connectors-details-{}", app.id)))
            .debug_selector({
                let id = app.id.clone();
                move || format!("marketplace-connectors-details-{id}")
            })
            .role(Role::Button)
            .aria_label(format!("View details for {details_name}"))
            .flex()
            .items_center()
            .gap_1()
            .h(px(26.))
            .px_2()
            .rounded_full()
            .border_1()
            .border_color(content(0.0))
            .text_size(px(11.))
            .line_height(px(15.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(0.74))
            .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
            .child("Details")
            .child(icon("chevron-right", 12.).text_color(content(0.65)));
        let details = activate_on_key(details, cx, {
            let id = app_id.clone();
            move |this, cx| this.start_app_detail(id.clone(), cx)
        });
        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .pt_1()
            .border_t_1()
            .border_color(content(0.05))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .h(px(22.))
                            .px_2()
                            .rounded_full()
                            .border_1()
                            .border_color(content(0.07))
                            .bg(content(0.03))
                            .flex()
                            .items_center()
                            .text_size(px(10.5))
                            .text_color(content(0.68))
                            .child(app.category_label.clone()),
                    )
                    .when(app.direct_supported && !app.connected, |d| {
                        d.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(content(0.62))
                                .child("Direct MCP"),
                        )
                    }),
            )
            .child(details);
        div()
            .id(SharedString::from(format!("connectors-app-{}", app.id)))
            .debug_selector({
                let id = app.id.clone();
                move || format!("marketplace-connectors-app-{id}")
            })
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_xl()
            .border_1()
            .border_color(content(0.09))
            .bg(content(0.025))
            .px_3()
            .py_3()
            .hover(|s| s.border_color(content(0.18)).bg(content(0.04)))
            .child(top_row)
            .child(footer)
            .when_some(card_error, |d, error| {
                d.child(
                    div()
                        .id(SharedString::from(format!("connectors-error-{}", app.id)))
                        .debug_selector({
                            let selector = format!("marketplace-connectors-error-{}", app.id);
                            move || selector.clone()
                        })
                        .role(gpui::Role::Alert)
                        .flex()
                        .items_start()
                        .gap_2()
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .text_color(status_fail())
                        .child(icon("alert-circle", 13.).text_color(status_fail()))
                        .child(div().min_w_0().flex_1().line_clamp(2).child(error)),
                )
            })
            .when(open, |d| d.child(self.connectors_card_menu(app, busy, cx)))
            .into_any_element()
    }

    fn push_apps_rows(&mut self, rows: &mut Vec<MarketRow>) {
        let snapshot = self
            .connectors
            .snapshot
            .clone()
            .unwrap_or_else(fallback_snapshot);
        let detail = matches!(
            &self.detail,
            Some(MarketplaceDetail::App(id)) if snapshot.apps.iter().any(|app| &app.id == id)
        );
        if detail {
            rows.push(MarketRow::AppsDetail);
            return;
        }
        rows.push(MarketRow::AppsTop);
        rows.push(MarketRow::AppsPreamble);
        let initial_loading = self.connectors.loading && self.connectors.snapshot.is_none();
        let derived = self.apps_derived(&snapshot);
        if initial_loading || derived.sections.is_empty() {
            rows.push(MarketRow::AppsBody);
            return;
        }
        let revision = self.apps_builds;
        let cols = self.catalog_columns() as usize;
        for (section, group) in derived.sections.iter().enumerate() {
            rows.push(MarketRow::AppsSectionHeader { section });
            let grid_cols = if group.apps.len() == 1 { 1 } else { cols };
            let count = group.apps.len().div_ceil(grid_cols.max(1)).max(1);
            for row in 0..count {
                rows.push(MarketRow::AppsCards {
                    section,
                    row,
                    cols: grid_cols,
                    revision,
                });
            }
        }
    }

    fn apps_row(&mut self, row: &MarketRow, cx: &mut Context<Self>) -> AnyElement {
        match row {
            MarketRow::AppsTop => self.apps_top(cx),
            MarketRow::AppsPreamble => self.connectors_preamble(cx),
            MarketRow::AppsBody => self.connectors_body(cx),
            MarketRow::AppsSectionHeader { section } => {
                self.connectors_section_header(*section, cx)
            }
            MarketRow::AppsCards {
                section, row, cols, ..
            } => self.connectors_section_cards(*section, *row, *cols, cx),
            MarketRow::AppsDetail => self.apps_detail_section(cx),
            _ => div().into_any_element(),
        }
    }

    fn apps_header(&self, snapshot: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        let total = snapshot.apps.len();
        let connected = snapshot.apps.iter().filter(|app| app.connected).count();
        let summary = format!("{connected} connected · {total} apps");
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .pb_4()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.78))
                            .child("Apps"),
                    )
                    .child(
                        div()
                            .debug_selector(|| "marketplace-apps-count".into())
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(content(0.64))
                            .child(summary),
                    ),
            )
            .when(self.detail.is_none(), |d| {
                d.child(self.connection_settings_button(cx))
                    .child(self.connectors_add_custom_button(cx))
            })
            .into_any_element()
    }

    fn apps_banners(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut banners = Vec::new();
        if let Some(banner) = self.connectors_notice_banner() {
            banners.push(banner);
        }
        if let Some(banner) = self.connectors_busy_banner() {
            banners.push(banner);
        }
        if let Some(error) = self.connectors.error.clone() {
            banners.push(self.connectors_snapshot_error(&error, cx));
        }
        if let Some(banner) = self.connectors_oauth_banner() {
            banners.push(banner);
        }
        banners
    }

    fn apps_top(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self
            .connectors
            .snapshot
            .clone()
            .unwrap_or_else(fallback_snapshot);
        let header = self.apps_header(&snapshot, cx);
        let banners = self.apps_banners(cx);
        div()
            .debug_selector(|| "marketplace-apps-section".into())
            .flex()
            .flex_col()
            .child(header)
            .children(banners)
            .when(self.connection_settings_open, |d| {
                d.child(self.connection_settings_panel(cx))
            })
            .into_any_element()
    }

    fn apps_detail_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self
            .connectors
            .snapshot
            .clone()
            .unwrap_or_else(fallback_snapshot);
        let busy = self.connectors.busy.is_some();
        let detail_app = match &self.detail {
            Some(MarketplaceDetail::App(id)) => {
                snapshot.apps.iter().find(|app| &app.id == id).cloned()
            }
            _ => None,
        };
        let Some(app) = detail_app else {
            return div().into_any_element();
        };
        let related: Vec<AppView> = snapshot
            .apps
            .iter()
            .filter(|other| other.category == app.category && other.id != app.id)
            .take(4)
            .cloned()
            .collect();
        let header = self.apps_header(&snapshot, cx);
        let banners = self.apps_banners(cx);
        let detail = self.app_detail(&app, &related, busy, cx);
        div()
            .debug_selector(|| "marketplace-apps-section".into())
            .flex()
            .flex_col()
            .child(header)
            .children(banners)
            .child(detail)
            .into_any_element()
    }

    fn connectors_toolbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .debug_selector(|| "marketplace-connectors-toolbar".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .w_full()
            .child(self.connectors_search_bar(cx))
            .child(self.connectors_sort_button(cx))
            .into_any_element()
    }

    /// Everything in the catalog above the card sections: toolbar, notices,
    /// hint, category chips and the visible-results summary.
    fn connectors_preamble(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let initial_loading = self.connectors.loading && self.connectors.snapshot.is_none();
        let snapshot = self
            .connectors
            .snapshot
            .clone()
            .unwrap_or_else(fallback_snapshot);
        let busy = self.connectors.busy.is_some();
        let derived = self.apps_derived(&snapshot);
        let has_query = derived.has_query;
        let active_category = derived.active_category.clone();
        let counts = &derived.counts;
        let curated_total = derived.curated_total;
        let filtered_count = derived.filtered_count;
        let visible_filtered_count = derived.visible_filtered_count;
        let toolbar = self.connectors_toolbar(cx);
        let mut body: Vec<AnyElement> = Vec::new();
        if !initial_loading {
            if self.connectors.loading && self.connectors.snapshot.is_some() {
                body.push(
                    div()
                        .id("connectors-catalog-loading")
                        .debug_selector(|| "marketplace-connectors-catalog-loading".into())
                        .role(gpui::Role::Status)
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(content(0.66))
                        .child(spinner_icon(
                            "connectors-catalog-spinner",
                            content(0.64),
                            13.,
                        ))
                        .child("Updating apps and the remote catalog…")
                        .into_any_element(),
                );
            }
            if let Some(error) = snapshot.catalog_error.clone() {
                let retry = secondary_button("connectors-catalog-retry", "Retry", false, busy)
                    .debug_selector(|| "marketplace-connectors-catalog-retry".into());
                let retry = if busy {
                    retry.opacity(0.4)
                } else {
                    activate_on_key(retry, cx, |this, cx| this.refresh_connectors(cx))
                };
                body.push(
                    div()
                        .id("connectors-catalog-error")
                        .debug_selector(|| "marketplace-connectors-catalog-error".into())
                        .role(gpui::Role::Alert)
                        .rounded_lg()
                        .border_1()
                        .border_color(status_warn().opacity(0.35))
                        .bg(status_warn().opacity(0.08))
                        .px_3()
                        .py_2()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(icon("alert-circle", 14.).text_color(status_warn()))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(content(0.78))
                                .child(format!(
                                    "Full app catalog unavailable: {error}. Showing cached and curated apps."
                                )),
                        )
                        .child(retry)
                        .into_any_element(),
                );
            }
            if !has_query {
                let hint = if snapshot.catalog_remote_apps > 0 {
                    Some(format!(
                        "Showing curated apps. Search to explore {} more apps from the cached catalog.",
                        snapshot.catalog_remote_apps
                    ))
                } else if snapshot.catalog_stale
                    && !snapshot.composio_key_saved
                    && snapshot.catalog_error.is_none()
                {
                    Some(
                        "Showing curated apps. Add a Composio API key in Connection settings to load the full catalog."
                            .to_owned(),
                    )
                } else {
                    None
                };
                if let Some(hint) = hint {
                    body.push(
                        div()
                            .debug_selector(|| "marketplace-connectors-catalog-hint".into())
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(content(0.66))
                            .child(hint)
                            .into_any_element(),
                    );
                }
            }
            let matching_categories = counts
                .iter()
                .filter(|(id, _, count)| *id != "all" && *count > 0)
                .count();
            let show_chips = !has_query || matching_categories > 1;
            if show_chips {
                let mut chips: Vec<AnyElement> = Vec::new();
                for &(id, label, count) in counts.iter() {
                    if count == 0 {
                        continue;
                    }
                    let selected = active_category == id;
                    let chip = div()
                        .id(SharedString::from(format!("connectors-chip-{id}")))
                        .debug_selector(move || format!("marketplace-connectors-category-{id}"))
                        .role(gpui::Role::Button)
                        .aria_label(format!("Filter by {label}: {count} apps"))
                        .aria_selected(selected)
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .h(px(28.))
                        .px(px(10.))
                        .rounded_full()
                        .border_1()
                        .border_color(if selected {
                            content(0.0)
                        } else {
                            content(0.09)
                        })
                        .when(selected, |d| {
                            d.bg(content(0.92)).text_color(background_base())
                        })
                        .when(!selected, |d| {
                            d.bg(content(0.02))
                                .text_color(content(0.65))
                                .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
                        })
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label)
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(if selected {
                                    background_base().opacity(0.65)
                                } else {
                                    content(0.62)
                                })
                                .child(count.to_string()),
                        );
                    let id_owned = id.to_owned();
                    let chip = activate_on_key(chip, cx, move |this, cx| {
                        this.connectors.category = id_owned.clone();
                        cx.notify();
                    })
                    .when(selected, |d| {
                        d.focus(|s| s.bg(content(0.82)).border_color(accent_color()))
                    });
                    chips.push(chip.into_any_element());
                }
                body.push(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(chips)
                        .into_any_element(),
                );
            }
            if has_query || active_category != "all" {
                let clear_inline = secondary_button(
                    "connectors-clear-filters-inline",
                    "Clear filters",
                    false,
                    false,
                )
                .debug_selector(|| "marketplace-connectors-clear-filters-inline".into());
                let clear_inline = activate_on_key(clear_inline, cx, |this, cx| {
                    this.connectors_clear_filters(cx)
                });
                let summary_text = if has_query {
                    format!(
                        "Showing {} of {} matching apps",
                        visible_filtered_count, filtered_count
                    )
                } else {
                    format!(
                        "Showing {} of {} curated apps",
                        filtered_count, curated_total
                    )
                };
                body.push(
                    div()
                        .id("connectors-summary")
                        .debug_selector(|| "marketplace-connectors-summary".into())
                        .role(gpui::Role::Status)
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(content(0.66))
                        .child(summary_text)
                        .child(clear_inline)
                        .into_any_element(),
                );
            }
        }
        div()
            .pt_6()
            .flex()
            .flex_col()
            .gap_4()
            .child(toolbar)
            .children(body)
            .into_any_element()
    }

    fn connectors_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let initial_loading = self.connectors.loading && self.connectors.snapshot.is_none();
        if initial_loading {
            let cols = self.catalog_columns();
            return self.connectors_loading_skeleton(cols);
        }
        self.connectors_empty_state(cx)
    }

    fn connectors_section_header(&mut self, section: usize, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self
            .connectors
            .snapshot
            .clone()
            .unwrap_or_else(fallback_snapshot);
        let derived = self.apps_derived(&snapshot);
        let Some(group) = derived.sections.get(section) else {
            return div().into_any_element();
        };
        let total_in_section = group.total;
        let active_category = derived.active_category.clone();
        let has_query = derived.has_query;
        let section_id = group.id.clone();
        let is_active = active_category == section_id;
        let see_all = if has_query {
            None
        } else {
            let see_all_label = if is_active {
                "‹ All apps"
            } else {
                "See all ›"
            };
            let see_all_selector_id = section_id.clone();
            let see_all = div()
                .id(SharedString::from(format!(
                    "connectors-see-all-{section_id}"
                )))
                .debug_selector(move || {
                    format!("marketplace-connectors-see-all-{see_all_selector_id}")
                })
                .role(gpui::Role::Button)
                .aria_label(if is_active {
                    format!("Show all categories instead of {}", group.label)
                } else {
                    format!("Show all {} apps", group.label)
                })
                .flex()
                .items_center()
                .h(px(26.))
                .px_2()
                .rounded_md()
                .border_1()
                .border_color(content(0.0))
                .text_size(px(11.5))
                .line_height(px(16.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(0.74))
                .hover(|s| s.bg(content(0.06)).text_color(content(1.)))
                .child(see_all_label);
            let next_category = if is_active {
                "all".to_owned()
            } else {
                section_id.clone()
            };
            Some(activate_on_key(see_all, cx, move |this, cx| {
                this.connectors.category = next_category.clone();
                cx.notify();
            }))
        };
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.95))
                            .child(group.label.clone()),
                    )
                    .child(
                        div()
                            .debug_selector({
                                let section_id = section_id.clone();
                                move || format!("marketplace-connectors-count-{section_id}")
                            })
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(content(0.64))
                            .child(total_in_section.to_string()),
                    ),
            )
            .when_some(see_all, |d, see_all| d.child(see_all));
        div()
            .debug_selector(move || format!("marketplace-connectors-section-{section_id}"))
            .child(header)
            .into_any_element()
    }

    fn connectors_section_cards(
        &mut self,
        section: usize,
        row: usize,
        cols: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let snapshot = self
            .connectors
            .snapshot
            .clone()
            .unwrap_or_else(fallback_snapshot);
        let derived = self.apps_derived(&snapshot);
        let Some(group) = derived.sections.get(section) else {
            return div().into_any_element();
        };
        let busy = self.connectors.busy.is_some();
        let cols = cols.max(1);
        let start = row.saturating_mul(cols);
        let end = (start + cols).min(group.apps.len());
        if start >= end {
            return div().into_any_element();
        }
        let mut cards = Vec::with_capacity(end - start);
        for app in &group.apps[start..end] {
            self.cards_built += 1;
            cards.push(self.connectors_app_card(app, busy, cx));
        }
        let grid_id = group.id.clone();
        div()
            .debug_selector(move || format!("marketplace-connectors-grid-{grid_id}"))
            .w_full()
            .child(card_row(cards, cols))
            .into_any_element()
    }

    /// A titled card inside the Marketplace page.
    fn group(
        &self,
        _id: Option<&'static str>,
        _first: bool,
        title: impl IntoElement,
        description: Option<SharedString>,
        action: Option<AnyElement>,
        children: Vec<AnyElement>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_4()
                    .pb(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .line_height(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(0.85))
                                    .child(title),
                            )
                            .when_some(description, |d, text| {
                                d.child(
                                    div()
                                        .mt(px(2.))
                                        .text_size(px(11.5))
                                        .line_height(px(17.))
                                        .text_color(content(0.64))
                                        .child(text),
                                )
                            }),
                    )
                    .when_some(action, |d, action| {
                        d.child(div().flex_shrink_0().child(action))
                    }),
            )
            .child(
                div()
                    .overflow_hidden()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.09))
                    .bg(content(0.025))
                    .flex()
                    .flex_col()
                    .children(children),
            )
            .into_any_element()
    }

    /// A label/description row with trailing controls.
    fn row(
        &self,
        id: Option<&'static str>,
        first: bool,
        label: impl IntoElement,
        description: Option<SharedString>,
        controls: Vec<AnyElement>,
    ) -> AnyElement {
        div()
            .debug_selector(|| format!("marketplace-row-{}", id.unwrap_or("anonymous")))
            .flex()
            .items_start()
            .gap_6()
            .px_3p5()
            .py(px(12.))
            .when(!first, |d| d.border_t_1().border_color(content(0.05)))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(19.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.95))
                            .child(label),
                    )
                    .when_some(description, |d, text| {
                        d.child(
                            div()
                                .mt(px(2.))
                                .text_size(px(11.5))
                                .line_height(px(17.))
                                .text_color(content(0.64))
                                .child(text),
                        )
                    }),
            )
            .child(
                div()
                    .max_w(relative(0.6))
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .children(controls),
            )
            .into_any_element()
    }

    fn connection_settings_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.connection_settings_open;
        let snapshot = self
            .connectors
            .snapshot
            .clone()
            .unwrap_or_else(fallback_snapshot);
        let configured = snapshot.composio_key_saved
            || snapshot.composio_ready
            || snapshot.direct.cloudflare_ready
            || snapshot.cloudflare_token_saved;
        let button = div()
            .id("marketplace-connection-settings")
            .debug_selector(|| "marketplace-connection-settings".into())
            .role(Role::Button)
            .aria_label("Connection settings: Composio API key and direct MCP")
            .aria_expanded(open)
            .flex()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .h(px(34.))
            .px_3()
            .rounded_full()
            .border_1()
            .border_color(if open { content(0.2) } else { content(0.1) })
            .bg(if open { content(0.07) } else { content(0.02) })
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(if open { 1. } else { 0.68 }))
            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
            .child(icon("settings", 14.).text_color(content(0.66)))
            .child("Connection settings")
            .child(div().size(px(6.)).rounded_full().bg(if configured {
                ok_ink()
            } else {
                content(0.3)
            }));
        activate_on_key(button, cx, |this, cx| {
            this.connection_settings_open = !this.connection_settings_open;
            cx.notify();
        })
        .focus(|s| s.border_color(accent_color()))
        .into_any_element()
    }

    fn connection_settings_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("marketplace-connection-panel")
            .debug_selector(|| "marketplace-connection-panel".into())
            .flex()
            .flex_col()
            .gap_5()
            .pt_5()
            .child(self.connectors_composio_group(cx))
            .child(self.connectors_direct_group(cx))
            .into_any_element()
    }

    fn tab_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let apps_count = self
            .connectors
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.apps.len());
        let skills_count = self.skills.loaded.then_some(self.skills.items.len());
        let templates_count = Some(self.templates.len());
        let mut tabs: Vec<AnyElement> = Vec::new();
        for (tab, count) in [
            (MarketplaceTab::Apps, apps_count),
            (MarketplaceTab::Skills, skills_count),
            (MarketplaceTab::Templates, templates_count),
        ] {
            let selected = self.tab == tab;
            let selector = format!("marketplace-tab-{}", tab.id());
            let count_selector = format!("marketplace-tab-count-{}", tab.id());
            let label = tab.label();
            let aria = match count {
                Some(count) => format!("{label}: {count} items"),
                None => label.to_owned(),
            };
            let chip = div()
                .id(SharedString::from(format!(
                    "marketplace-tab-chip-{}",
                    tab.id()
                )))
                .debug_selector(move || selector.clone())
                .role(Role::Tab)
                .aria_label(aria)
                .aria_selected(selected)
                .flex()
                .items_center()
                .gap_1p5()
                .h(px(32.))
                .px(px(14.))
                .rounded_full()
                .border_1()
                .border_color(content(0.0))
                .when(selected, |d| {
                    d.bg(content(0.92)).text_color(background_base())
                })
                .when(!selected, |d| {
                    d.text_color(content(0.66))
                        .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
                })
                .text_size(px(12.5))
                .line_height(px(16.))
                .font_weight(FontWeight::MEDIUM)
                .child(label)
                .when_some(count, |d, count| {
                    d.child(
                        div()
                            .debug_selector(move || count_selector.clone())
                            .text_size(px(10.5))
                            .line_height(px(14.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(if selected {
                                background_base().opacity(0.62)
                            } else {
                                content(0.62)
                            })
                            .child(count.to_string()),
                    )
                });
            let chip = activate_on_key(chip, cx, move |this, cx| this.select_tab(tab, cx))
                .when(selected, |d| {
                    d.focus(|s| s.bg(content(0.84)).border_color(accent_color()))
                });
            tabs.push(chip.into_any_element());
        }
        div()
            .id("marketplace-tabs")
            .debug_selector(|| "marketplace-tabs".into())
            .role(Role::TabList)
            .aria_label("Marketplace sections")
            .flex()
            .self_start()
            .items_center()
            .gap(px(2.))
            .p(px(4.))
            .rounded_full()
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.035))
            .children(tabs)
            .into_any_element()
    }

    fn page_header(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let tabs = self.tab_bar(cx);
        div()
            .debug_selector(|| "marketplace-header".into())
            .pb_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(26.))
                            .line_height(px(32.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(1.))
                            .child("Marketplace"),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(19.))
                            .text_color(content(0.64))
                            .child(
                                "Apps, skills and templates that extend what your agents can do.",
                            ),
                    ),
            )
            .child(tabs)
            .into_any_element()
    }
}

impl Render for Marketplace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        gpui::frame_stats::count("render:marketplace");
        self.viewport_width = window.viewport_size().width.as_f32();
        self.sync_rows();
        let rendered = (
            self.is_narrow(),
            self.catalog_columns(),
            self.grid_columns(),
        );
        let anchor = self.surface_anchor.clone();
        let weak = cx.weak_entity();
        let width_probe = gpui::canvas(
            move |bounds, window, _| {
                let container = bounds.size.width.as_f32();
                let content = content_width_for(container);
                let signature = (
                    container > 0. && container < 560.,
                    if content <= 0. || content >= 720. {
                        2
                    } else {
                        1
                    },
                    grid_columns_for_width(content),
                );
                anchor.set(Some(bounds));
                if signature != rendered {
                    let weak = weak.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = weak.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let entity = cx.entity();
        let list = list(self.list.clone(), move |ix, _window, cx| {
            entity.update(cx, |this, cx| {
                let row = this.rows.get(ix).cloned().unwrap_or(MarketRow::Footer);
                this.marketplace_row(row, cx)
            })
        })
        .size_full();
        div()
            .id("marketplace")
            .debug_selector(|| "marketplace".into())
            .role(Role::Region)
            .aria_label("Marketplace")
            .track_focus(&self.focus)
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .text_color(content(1.))
            .child(
                div()
                    .id("marketplace-scroll")
                    .relative()
                    .min_w_0()
                    .min_h_0()
                    .flex_1()
                    .child(width_probe)
                    .child(list),
            )
    }
}

impl Focusable for Marketplace {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<MarketplaceEvent> for Marketplace {}

#[cfg(test)]
mod gpui_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot_apps() -> Vec<AppView> {
        ConnectorsService::default_snapshot().apps
    }

    /// A/B micro-benchmark of the per-render catalog work with a cache-sized
    /// remote catalog. No timing assertion: run with `--nocapture`.
    #[test]
    fn probe_catalog_filtering_and_skill_cloning() {
        use std::time::Instant;
        let base = ConnectorsService::default_snapshot();
        let mut apps = base.apps.clone();
        for i in 0..2500 {
            let mut app = base.apps[i % base.apps.len()].clone();
            app.id = format!("remote_{i}");
            app.name = format!("Remote tool {i}");
            app.description = format!("Remote catalog entry {i} for integrations");
            app.featured = false;
            app.connected = false;
            apps.push(app);
        }
        let iterations = 20u32;
        for query in ["", "remote tool 12"] {
            let started = Instant::now();
            let mut checksum = 0usize;
            for _ in 0..iterations {
                let snapshot = apps.clone();
                let mut filtered: Vec<AppView> = snapshot
                    .iter()
                    .filter(|app| !query.is_empty() || app.featured)
                    .filter(|app| matches_query(app, query))
                    .cloned()
                    .collect();
                sort_apps(&mut filtered, AppSort::Curated);
                let sections = group_sections(filtered);
                checksum += snapshot.len() + sections.iter().map(|s| s.apps.len()).sum::<usize>();
            }
            let old_ms = started.elapsed().as_secs_f64() * 1e3 / f64::from(iterations);
            let snapshot = Arc::new(apps.clone());
            let started = Instant::now();
            let mut checksum_new = 0usize;
            for _ in 0..iterations {
                let snapshot = snapshot.clone();
                let mut filtered = filter_catalog(&snapshot, query, "all");
                sort_apps(&mut filtered, AppSort::Curated);
                let sections = group_sections_refs(&filtered, Some(SECTION_PREVIEW_LIMIT));
                checksum_new +=
                    snapshot.len() + sections.iter().map(|s| s.apps.len()).sum::<usize>();
            }
            let new_ms = started.elapsed().as_secs_f64() * 1e3 / f64::from(iterations);
            assert_eq!(checksum > 0, checksum_new > 0);
            println!(
                "PROBE marketplace::apps(query={query:?}, 2500 apps): antes {old_ms:.3} ms/render -> ahora {new_ms:.3} ms/render"
            );
        }
        let instructions = "Follow the project conventions.\n".repeat(160);
        let skills: Vec<native_code_core::skills::catalog::CatalogSkill> = (0..150)
            .map(|i| native_code_core::skills::catalog::CatalogSkill {
                id: format!("library-skill-{i}"),
                name: format!("Skill {i}"),
                description: format!("Skill number {i} for the catalog"),
                version: Some("1.0.0".into()),
                tags: vec!["catalog".into()],
                author: Some("Native Code".into()),
                source: Some("local".into()),
                provider: "library".into(),
                scope: "library".into(),
                collection: if i % 3 == 0 { "project" } else { "installed" }.into(),
                path: format!("/skills/skill-{i}/SKILL.md"),
                enabled: true,
                installed_at: Some(1),
                updated_at: Some(1),
                instructions: Some(instructions.clone()),
                resources: Vec::new(),
            })
            .collect();
        let started = Instant::now();
        let mut checksum = 0usize;
        for _ in 0..iterations {
            let items = skills.clone();
            let query_scope = native_code_core::skills::catalog::filter_skills(
                &items,
                "skill 1",
                "all",
                native_code_core::skills::catalog::SkillSort::Default,
            );
            let filtered = native_code_core::skills::catalog::filter_skills(
                &items,
                "skill 1",
                "all",
                native_code_core::skills::catalog::SkillSort::Default,
            );
            let sections =
                native_code_core::skills::catalog::group_skill_sections(filtered.clone());
            checksum += query_scope.len() + sections.iter().map(|s| s.skills.len()).sum::<usize>();
        }
        let old_ms = started.elapsed().as_secs_f64() * 1e3 / f64::from(iterations);
        let started = Instant::now();
        let mut checksum_new = 0usize;
        for _ in 0..iterations {
            let query_scope = native_code_core::skills::catalog::filter_skill_refs(
                &skills,
                "skill 1",
                "all",
                native_code_core::skills::catalog::SkillSort::Default,
            );
            let filtered = native_code_core::skills::catalog::filter_skill_refs(
                &skills,
                "skill 1",
                "all",
                native_code_core::skills::catalog::SkillSort::Default,
            );
            let visible: Vec<native_code_core::skills::catalog::CatalogSkill> = filtered
                .iter()
                .take(12)
                .map(|skill| (*skill).clone())
                .collect();
            checksum_new += query_scope.len() + visible.len();
        }
        let new_ms = started.elapsed().as_secs_f64() * 1e3 / f64::from(iterations);
        assert_eq!(checksum > 0, checksum_new > 0);
        println!(
            "PROBE marketplace::skills(150 skills con {:.0} KiB de instrucciones): antes {old_ms:.3} ms/render -> ahora {new_ms:.3} ms/render",
            instructions.len() as f64 / 1024.
        );
    }

    #[test]
    fn fallback_snapshot_is_built_once_for_every_loading_frame() {
        let first = fallback_snapshot();
        let second = fallback_snapshot();
        assert!(Arc::ptr_eq(&first, &second));
        assert!(!first.apps.is_empty());
    }

    #[test]
    fn every_catalog_app_has_a_brand_mark_and_unknown_apps_fall_back() {
        let apps = snapshot_apps();
        for app in &apps {
            assert!(
                crate::brand_marks::asset(&app.id).is_some(),
                "missing brand mark for {}",
                app.id
            );
        }
        assert!(crate::brand_marks::asset("future_app").is_none());
    }

    #[test]
    fn grouping_keeps_catalog_order_and_real_counts() {
        let apps = snapshot_apps();
        let total = apps.len();
        let sections = group_sections(apps.clone());
        let ids: Vec<&str> = sections.iter().map(|section| section.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "developer",
                "google",
                "communication",
                "productivity",
                "project",
                "design",
                "storage",
                "crm",
                "support",
                "finance"
            ]
        );
        assert_eq!(sections.iter().map(|s| s.apps.len()).sum::<usize>(), total);
        let developer = sections.iter().find(|s| s.id == "developer").unwrap();
        assert_eq!(developer.label, "Developer");
        assert_eq!(developer.apps.len(), 6);
        assert!(developer.apps.iter().any(|app| app.id == "github"));
        assert!(developer.apps.iter().any(|app| app.id == "cloudflare"));
        // Counts reported for the category chips match the sections.
        let counts = category_counts(&apps);
        let all = counts.iter().find(|(id, _, _)| *id == "all").unwrap();
        assert_eq!(all.2, total);
        for section in &sections {
            let count = counts.iter().find(|(id, _, _)| *id == section.id).unwrap();
            assert_eq!(count.2, section.apps.len());
        }
    }

    #[test]
    fn unknown_future_categories_are_grouped_at_the_end() {
        let mut apps = snapshot_apps();
        let mut future = apps[0].clone();
        future.id = "future".into();
        future.name = "Future".into();
        future.category = "future_cat".into();
        future.category_label = "Future Category".into();
        apps.push(future);
        let sections = group_sections(apps);
        let last = sections.last().unwrap();
        assert_eq!(last.id, "future_cat");
        assert_eq!(last.label, "Future Category");
        assert_eq!(last.apps.len(), 1);
    }

    #[test]
    fn search_and_category_filters_apply_live_across_fields() {
        let apps = snapshot_apps();
        // Name/id match.
        let gmail = filter_catalog(&apps, "gmail", "all");
        assert_eq!(gmail.len(), 1);
        assert_eq!(gmail[0].id, "gmail");
        // Description match (case-insensitive).
        let issues = filter_catalog(&apps, "PULL REQUESTS", "all");
        assert!(issues.iter().any(|app| app.id == "github"));
        // Category label match returns the whole Google Workspace section.
        let google = filter_catalog(&apps, "google workspace", "all");
        assert_eq!(google.len(), 5);
        assert!(google.iter().all(|app| app.category == "google"));
        // Category filter combines with query.
        let developer_google = filter_catalog(&apps, "google", "developer");
        assert!(developer_google.is_empty());
        assert_eq!(filter_catalog(&apps, "", "developer").len(), 6);
        assert_eq!(
            filter_catalog(&apps, "", "not-a-category").len(),
            apps.len()
        );
        assert_eq!(filter_catalog(&apps, "", "all").len(), apps.len());
    }

    #[test]
    fn normalized_category_rejects_unknown_values() {
        assert_eq!(normalize_category(""), "all");
        assert_eq!(normalize_category("bogus"), "all");
        assert_eq!(normalize_category("google"), "google");
        assert_eq!(normalize_category("other"), "other");
        assert_eq!(normalize_category(" all "), "all");
    }

    #[test]
    fn search_covers_remote_catalog_and_keeps_curated_first() {
        let mut apps = snapshot_apps();
        let base = apps
            .iter()
            .find(|app| app.id == "googlecalendar")
            .unwrap()
            .clone();
        let mut remote = base.clone();
        remote.id = "calendar_sync".into();
        remote.name = "Calendar Sync".into();
        remote.description = "Syncs calendars across tools.".into();
        remote.composio_slug = "calendar_sync".into();
        remote.featured = false;
        apps.push(remote);
        // Default browsing hides remote apps until the user searches.
        assert!(
            !filter_catalog(&apps, "", "all")
                .iter()
                .any(|app| app.id == "calendar_sync")
        );
        let results = filter_catalog(&apps, "calendar", "all");
        let ids: Vec<&str> = results.iter().map(|app| app.id.as_str()).collect();
        let curated = ids.iter().position(|id| *id == "googlecalendar").unwrap();
        let remote = ids.iter().position(|id| *id == "calendar_sync").unwrap();
        assert!(curated < remote);
    }

    #[test]
    fn cloudflare_status_label_covers_ready_vault_env_saved_and_missing() {
        assert_eq!(
            cloudflare_status_label(true, true, Some("Vault")),
            "Connected direct · token in Vault"
        );
        assert_eq!(
            cloudflare_status_label(true, false, Some("CLOUDFLARE_API_TOKEN")),
            "Connected direct · environment token"
        );
        assert_eq!(
            cloudflare_status_label(false, true, None),
            "Token saved in Vault"
        );
        assert_eq!(cloudflare_status_label(false, false, None), "Not connected");
    }

    #[test]
    fn toolkit_count_reads_the_validation_message() {
        assert_eq!(
            toolkit_count("Composio API key is valid (2582 toolkits available)."),
            Some("2582".into())
        );
        assert_eq!(
            toolkit_count("Composio API key is valid (42 toolkits available)."),
            Some("42".into())
        );
        assert_eq!(toolkit_count("Composio API key is valid."), None);
    }

    #[test]
    fn app_sort_cycles_and_orders_by_name_or_connection() {
        assert_eq!(AppSort::Curated.next(), AppSort::Name);
        assert_eq!(AppSort::Name.next(), AppSort::Connected);
        assert_eq!(AppSort::Connected.next(), AppSort::Curated);
        assert_eq!(MarketplaceTab::Apps.id(), "apps");
        assert_eq!(MarketplaceTab::Skills.label(), "Skills");
        assert_eq!(MarketplaceTab::Templates.id(), "templates");

        let mut apps = snapshot_apps();
        let original: Vec<String> = apps.iter().map(|app| app.id.clone()).collect();
        sort_apps(&mut apps, AppSort::Curated);
        assert_eq!(
            apps.iter().map(|app| app.id.clone()).collect::<Vec<_>>(),
            original
        );
        sort_apps(&mut apps, AppSort::Name);
        let names: Vec<String> = apps.iter().map(|app| app.name.to_lowercase()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        let slack = apps.iter_mut().find(|app| app.id == "slack").unwrap();
        slack.connected = true;
        sort_apps(&mut apps, AppSort::Connected);
        assert_eq!(apps[0].id, "slack");
        assert!(
            apps[1..].windows(2).all(|pair| !pair[0].connected),
            "unconnected apps keep their relative order"
        );
    }
}
