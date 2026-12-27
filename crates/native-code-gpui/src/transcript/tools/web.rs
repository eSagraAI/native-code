//! Native card for the built-in `web_search` / `web_fetch` tools: running,
//! completed results, failures and cancellations, with clickable result links
//! that open in the user's browser. Web content is rendered as plain text
//! only — never as HTML.
use crate::theme::*;
use crate::transcript::TranscriptView;
use gpui::{
    AnyElement, BoxShadow, Context, FontWeight, IntoElement, Render, Role, SharedString, Window,
    div, prelude::*, px,
};
use native_code_core::tool::{ToolCall, ToolState, WebStep};
use native_code_core::web::{FetchProvider, SearchProvider};
use serde::Deserialize;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, Deserialize)]
struct SearchResultView {
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    snippet: Option<String>,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    source: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct SearchView {
    #[serde(default)]
    provider: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    results: Vec<SearchResultView>,
    #[serde(default)]
    next_offset: Option<usize>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct FetchView {
    #[serde(default)]
    provider: String,
    #[serde(default)]
    final_url: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    content_type: String,
    #[serde(default)]
    markdown: String,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    total_chars: Option<usize>,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    next_offset: Option<usize>,
    #[serde(default)]
    word_count: Option<usize>,
    #[serde(default)]
    note: Option<String>,
}

fn format_elapsed(duration: Duration) -> String {
    let ms = duration.as_millis();
    if ms < 1000 {
        return format!("{}ms", ms.max(1));
    }
    let secs = duration.as_secs_f32();
    if secs < 60. {
        if secs < 10. {
            format!("{secs:.1}s")
        } else {
            format!("{:.0}s", secs)
        }
    } else {
        let whole = duration.as_secs();
        format!("{}m {}s", whole / 60, whole % 60)
    }
}

/// Some CLI fallbacks wrap the tool text in `{"tool": ..., "text": ...}`;
/// unwrap that before looking for the tool's JSON.
fn unwrap_output(text: &str) -> String {
    let trimmed = text.trim();
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed)
        && let Some(inner) = value.get("text").and_then(|text| text.as_str())
        && value
            .get("tool")
            .and_then(|tool| tool.as_str())
            .is_some_and(|tool| tool.starts_with("web_"))
    {
        return inner.to_owned();
    }
    trimmed.to_owned()
}

fn parse_json<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    let trimmed = text.trim();
    if let Ok(value) = serde_json::from_str::<T>(trimmed) {
        return Some(value);
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if start >= end {
        return None;
    }
    serde_json::from_str::<T>(&trimmed[start..=end]).ok()
}

fn error_text(text: &str) -> String {
    let trimmed = unwrap_output(text);
    if trimmed.is_empty() {
        return "The web tool failed without a message.".into();
    }
    let message = serde_json::from_str::<serde_json::Value>(&trimmed)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(|error| {
                    error
                        .as_str()
                        .or_else(|| error.get("message").and_then(|message| message.as_str()))
                })
                .or_else(|| value.get("message").and_then(|message| message.as_str()))
                .map(str::to_owned)
        })
        .unwrap_or(trimmed);
    let chars: Vec<char> = message.chars().collect();
    if chars.len() > 600 {
        let mut out: String = chars.into_iter().take(599).collect();
        out.push('…');
        out
    } else {
        message
    }
}

fn parse_input(call: &ToolCall) -> serde_json::Value {
    serde_json::from_str(&call.input).unwrap_or(serde_json::Value::Null)
}

fn host_label(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host);
    host.trim_start_matches("www.").to_owned()
}

fn http_url(url: &str) -> Option<String> {
    let url = url.trim();
    (url.starts_with("http://") || url.starts_with("https://")).then(|| url.to_owned())
}

fn provider_label(step: WebStep, id: &str) -> Option<String> {
    let id = id.trim();
    if id.is_empty() {
        return None;
    }
    match step {
        WebStep::Search => Some(
            SearchProvider::from_id(id)
                .map(|provider| provider.label().to_owned())
                .unwrap_or_else(|| id.to_owned()),
        ),
        WebStep::Fetch => Some(
            FetchProvider::from_id(id)
                .map(|provider| provider.label().to_owned())
                .unwrap_or_else(|| id.to_owned()),
        ),
        WebStep::Docs => None,
    }
}

fn input_provider(call: &ToolCall) -> Option<String> {
    let input = parse_input(call);
    input
        .get("provider")
        .and_then(|provider| provider.as_str())
        .map(str::trim)
        .filter(|provider| !provider.is_empty() && !provider.eq_ignore_ascii_case("auto"))
        .map(str::to_owned)
}

fn request_target(call: &ToolCall, step: WebStep) -> String {
    let input = parse_input(call);
    let direct = match step {
        WebStep::Search => input
            .get("query")
            .and_then(|query| query.as_str())
            .map(str::trim)
            .filter(|query| !query.is_empty())
            .map(str::to_owned),
        WebStep::Fetch => input
            .get("url")
            .and_then(|url| url.as_str())
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(str::to_owned),
        WebStep::Docs => None,
    };
    direct.unwrap_or_else(|| call.presentation().target)
}

fn request_page(call: &ToolCall) -> u64 {
    parse_input(call)
        .get("page")
        .and_then(|page| page.as_u64())
        .unwrap_or(0)
}

pub(crate) struct WebCard {
    call: ToolCall,
    start: usize,
    started_at: Instant,
    finished_elapsed: Option<Duration>,
}

impl WebCard {
    pub(crate) fn new(call: ToolCall, start: usize, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            call,
            start,
            started_at: Instant::now(),
            finished_elapsed: None,
        };
        this.settle(cx);
        this
    }

    pub(crate) fn set_call(&mut self, call: ToolCall, cx: &mut Context<Self>) {
        if self.call == call {
            return;
        }
        if self.call.id != call.id {
            self.started_at = Instant::now();
            self.finished_elapsed = None;
        }
        self.call = call;
        self.settle(cx);
        cx.notify();
    }

    fn settle(&mut self, _cx: &mut Context<Self>) {
        if self.call.state != ToolState::Running && self.finished_elapsed.is_none() {
            self.finished_elapsed = Some(self.started_at.elapsed());
        }
    }

    fn step(&self) -> WebStep {
        self.call.web_step().unwrap_or(WebStep::Search)
    }

    fn meta_chip(&self, text: impl Into<SharedString>) -> AnyElement {
        div()
            .flex_shrink_0()
            .rounded(px(5.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.05))
            .px(px(6.))
            .py(px(2.))
            .text_size(px(10.5))
            .line_height(px(14.))
            .text_color(content(0.55))
            .child(text.into())
            .into_any_element()
    }

    fn status_icon(&self, state: &ToolState, cx: &Context<Self>) -> AnyElement {
        match state {
            ToolState::Running => {
                if cx.reduce_motion() {
                    icon("search-01", 14.)
                        .text_color(content(0.5))
                        .into_any_element()
                } else {
                    div()
                        .size(px(14.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::session_mark::spinner(
                            SharedString::from(format!("web-card-spinner-{}", self.start)),
                            crate::pulse::Rate::Half,
                        ))
                        .into_any_element()
                }
            }
            ToolState::Completed => icon("check", 14.)
                .text_color(status_ok())
                .into_any_element(),
            ToolState::Failed => icon("alert-circle", 14.)
                .text_color(status_fail())
                .into_any_element(),
            ToolState::Cancelled => icon("minus", 14.)
                .text_color(content(0.45))
                .into_any_element(),
        }
    }

    fn title(&self, state: &ToolState) -> String {
        match (self.step(), state) {
            (_, ToolState::Running) if self.step() == WebStep::Fetch => "Reading the page…".into(),
            (_, ToolState::Running) => "Searching the web…".into(),
            (WebStep::Fetch, ToolState::Completed) => "Read the page".into(),
            (_, ToolState::Completed) => "Searched the web".into(),
            (WebStep::Fetch, ToolState::Failed) => "Page read failed".into(),
            (_, ToolState::Failed) => "Web search failed".into(),
            (WebStep::Fetch, ToolState::Cancelled) => "Reading cancelled".into(),
            (_, ToolState::Cancelled) => "Web search cancelled".into(),
        }
    }

    fn result_row(&self, index: usize, result: &SearchResultView) -> AnyElement {
        let start = self.start;
        let selector = format!("web-result-{start}-{index}");
        let element_id = SharedString::from(selector.clone());
        let url = http_url(&result.url);
        let title = if result.title.trim().is_empty() {
            result.url.clone()
        } else {
            result.title.clone()
        };
        let host = result
            .source
            .clone()
            .filter(|source| !source.trim().is_empty())
            .unwrap_or_else(|| host_label(&result.url));
        let meta = match (&result.date, host.is_empty()) {
            (Some(date), false) => format!("{host} · {date}"),
            (Some(date), true) => date.clone(),
            (None, false) => host,
            (None, true) => String::new(),
        };
        let open = url.clone();
        div()
            .id(element_id)
            .debug_selector({
                let selector = selector.clone();
                move || selector.clone()
            })
            .role(Role::Button)
            .aria_label(title.clone())
            .tab_index(0)
            .focusable()
            .focus(crate::primitives::focus_ring)
            .when_some(url, |d, _| d.cursor_pointer())
            .w_full()
            .min_w_0()
            .rounded(px(8.))
            .px(px(8.))
            .py(px(6.))
            .hover(|style| style.bg(content(0.055)))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(open, |d, url| d.on_click(move |_, _, cx| cx.open_url(&url)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(12.5))
                            .line_height(px(17.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.92))
                            .line_clamp(1)
                            .child(title),
                    )
                    .when(result.url.starts_with("http"), |d| {
                        d.child(
                            icon("external-link", 11.)
                                .flex_shrink_0()
                                .text_color(content(0.35)),
                        )
                    }),
            )
            .when(!meta.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(1.))
                        .text_size(px(10.5))
                        .line_height(px(14.))
                        .text_color(content(0.45))
                        .line_clamp(1)
                        .child(meta),
                )
            })
            .when_some(
                result
                    .snippet
                    .clone()
                    .filter(|snippet| !snippet.trim().is_empty()),
                |d, snippet| {
                    d.child(
                        div()
                            .mt(px(3.))
                            .text_size(px(11.5))
                            .line_height(px(16.5))
                            .text_color(content(0.64))
                            .line_clamp(2)
                            .child(snippet),
                    )
                },
            )
            .into_any_element()
    }

    fn header(
        &self,
        title: String,
        state: &ToolState,
        output: Option<&str>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let step = self.step();
        let mut chips: Vec<AnyElement> = Vec::new();
        let provider = output
            .and_then(|text| match step {
                WebStep::Search => parse_json::<SearchView>(&unwrap_output(text)),
                WebStep::Fetch => None,
                WebStep::Docs => None,
            })
            .map(|view| view.provider)
            .or_else(|| {
                output.and_then(|text| {
                    parse_json::<FetchView>(&unwrap_output(text)).map(|view| view.provider)
                })
            })
            .filter(|provider| !provider.trim().is_empty())
            .or_else(|| input_provider(&self.call));
        if let Some(provider) = provider.and_then(|id| provider_label(step, &id)) {
            chips.push(self.meta_chip(provider));
        }
        if *state == ToolState::Completed
            && let Some(text) = output
        {
            match step {
                WebStep::Search => {
                    if let Some(view) = parse_json::<SearchView>(&unwrap_output(text)) {
                        let count = view.results.len();
                        chips.push(self.meta_chip(format!(
                            "{count} result{}",
                            if count == 1 { "" } else { "s" }
                        )));
                        let page = request_page(&self.call);
                        if page > 0 {
                            chips.push(self.meta_chip(format!("page {}", page + 1)));
                        }
                    }
                }
                WebStep::Fetch => {
                    if let Some(view) = parse_json::<FetchView>(&unwrap_output(text)) {
                        if let Some(words) = view.word_count.filter(|words| *words > 0) {
                            chips.push(self.meta_chip(format!("{words} words")));
                        }
                        if view.truncated {
                            chips.push(self.meta_chip("excerpt"));
                        }
                        if !view.content_type.is_empty() && view.content_type != "text/markdown" {
                            chips.push(self.meta_chip(view.content_type.clone()));
                        }
                    }
                }
                WebStep::Docs => {}
            }
        }
        let elapsed = self
            .finished_elapsed
            .map(format_elapsed)
            .filter(|_| *state == ToolState::Completed);
        let glyph = if step == WebStep::Fetch {
            "globe"
        } else {
            "search-01"
        };
        let status = self.status_icon(state, cx);
        div()
            .flex()
            .items_center()
            .gap(px(9.))
            .child(
                div()
                    .size(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(content(0.12))
                    .bg(content(0.07))
                    .child(icon(glyph, 15.).text_color(content(0.82))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .debug_selector({
                                let start = self.start;
                                move || format!("web-card-title-{start}")
                            })
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if *state == ToolState::Failed {
                                content(0.85)
                            } else {
                                content(0.95)
                            })
                            .child(title),
                    )
                    .when(!chips.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(5.))
                                .children(chips),
                        )
                    }),
            )
            .child(status)
            .when_some(elapsed, |d, elapsed| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .text_color(content(0.4))
                        .font_features(crate::right_panel::tabular())
                        .child(elapsed),
                )
            })
            .into_any_element()
    }

    fn running_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let step = self.step();
        let provider = input_provider(&self.call).and_then(|id| provider_label(step, &id));
        let target = request_target(&self.call, step);
        let label = match step {
            WebStep::Fetch => {
                let host = host_label(&target);
                let target = if host.is_empty() { target } else { host };
                match provider {
                    Some(provider) => format!("Reading {target} with {provider}…"),
                    None => format!("Reading {target}…"),
                }
            }
            _ => match (provider, target.is_empty()) {
                (Some(provider), false) => {
                    format!("Searching with {provider} for \u{201c}{target}\u{201d}…")
                }
                (Some(provider), true) => format!("Searching with {provider}…"),
                (None, false) => format!("Searching for \u{201c}{target}\u{201d}…"),
                (None, true) => "Searching the web…".to_owned(),
            },
        };
        let loader: AnyElement = if cx.reduce_motion() {
            div()
                .size(px(16.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(icon("search-01", 14.).text_color(content(0.45)))
                .into_any_element()
        } else {
            crate::session_mark::spinner(
                SharedString::from(format!("web-card-loading-{}", self.start)),
                crate::pulse::Rate::Half,
            )
            .into_any_element()
        };
        div()
            .debug_selector({
                let start = self.start;
                move || format!("web-card-{start}-loading")
            })
            .flex()
            .items_center()
            .gap(px(9.))
            .w_full()
            .min_w_0()
            .rounded(px(10.))
            .border_1()
            .border_color(content(0.07))
            .bg(content(0.03))
            .px(px(11.))
            .py(px(11.))
            .child(loader)
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(content(0.52))
                    .line_clamp(2)
                    .child(label),
            )
            .into_any_element()
    }

    fn search_body(&self, view: SearchView) -> AnyElement {
        let mut children: Vec<AnyElement> = Vec::new();
        if !view.query.trim().is_empty() {
            children.push(
                div()
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(content(0.48))
                    .line_clamp(1)
                    .child(format!("\u{201c}{}\u{201d}", view.query.trim()))
                    .into_any_element(),
            );
        }
        if view.results.is_empty() {
            children.push(
                div()
                    .w_full()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.025))
                    .px(px(10.))
                    .py(px(10.))
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(content(0.5))
                    .child("No results were returned for this query.")
                    .into_any_element(),
            );
        } else {
            children.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .children(
                        view.results
                            .iter()
                            .enumerate()
                            .map(|(index, result)| self.result_row(index, result)),
                    )
                    .into_any_element(),
            );
        }
        if let Some(next) = view.next_offset {
            children.push(
                div()
                    .text_size(px(10.5))
                    .line_height(px(15.))
                    .text_color(content(0.42))
                    .child(format!("More results available · next_offset {next}"))
                    .into_any_element(),
            );
        }
        div()
            .debug_selector({
                let start = self.start;
                move || format!("web-card-{start}-ok")
            })
            .flex()
            .flex_col()
            .gap(px(4.))
            .w_full()
            .min_w_0()
            .children(children)
            .into_any_element()
    }

    fn fetch_body(&self, view: FetchView) -> AnyElement {
        let start = self.start;
        let final_url = if view.final_url.trim().is_empty() {
            view.url.trim().to_owned()
        } else {
            view.final_url.trim().to_owned()
        };
        let title = if view.title.trim().is_empty() {
            if final_url.is_empty() {
                "Read page".to_owned()
            } else {
                host_label(&final_url)
            }
        } else {
            view.title.trim().to_owned()
        };
        let open_url = http_url(&final_url);
        let link_selector = format!("web-open-{start}");
        let open = open_url.clone();
        let mut children: Vec<AnyElement> = Vec::new();
        let header = div()
            .id(("web-open", start))
            .debug_selector(move || link_selector.clone())
            .role(Role::Button)
            .aria_label(format!("Open {final_url}"))
            .tab_index(0)
            .focusable()
            .focus(crate::primitives::focus_ring)
            .when_some(open_url, |d, _| d.cursor_pointer())
            .flex()
            .items_start()
            .gap(px(7.))
            .w_full()
            .min_w_0()
            .rounded(px(8.))
            .px(px(4.))
            .py(px(3.))
            .hover(|style| style.bg(content(0.055)))
            .when_some(open, |d, url| d.on_click(move |_, _, cx| cx.open_url(&url)))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(17.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.92))
                            .line_clamp(1)
                            .child(title),
                    )
                    .when(!final_url.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(10.5))
                                .line_height(px(14.))
                                .text_color(content(0.45))
                                .line_clamp(1)
                                .child(final_url.clone()),
                        )
                    }),
            )
            .when(final_url.starts_with("http"), |d| {
                d.child(
                    icon("external-link", 11.)
                        .mt(px(3.))
                        .flex_shrink_0()
                        .text_color(content(0.35)),
                )
            });
        children.push(header.into_any_element());

        if view.markdown.trim().is_empty() {
            children.push(
                div()
                    .w_full()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.025))
                    .px(px(10.))
                    .py(px(10.))
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(content(0.5))
                    .child("The page had no readable text.")
                    .into_any_element(),
            );
        } else {
            // The card shows a bounded preview; the model gets the full
            // requested window in the tool output.
            const PREVIEW_CHARS: usize = 1400;
            let mut preview: String = view.markdown.chars().take(PREVIEW_CHARS).collect();
            if view.markdown.chars().count() > PREVIEW_CHARS {
                preview.push('…');
            }
            children.push(
                div()
                    .debug_selector({
                        let start = self.start;
                        move || format!("web-card-{start}-content")
                    })
                    .w_full()
                    .min_w_0()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(content(0.07))
                    .bg(content(0.025))
                    .px(px(10.))
                    .py(px(8.))
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(content(0.76))
                    .line_clamp(9)
                    .child(preview)
                    .into_any_element(),
            );
        }

        let mut footer_parts: Vec<String> = Vec::new();
        if let Some(total) = view.total_chars.filter(|total| *total > 0) {
            let shown_end = view
                .offset
                .saturating_add(view.markdown.chars().count())
                .min(total);
            footer_parts.push(format!(
                "Characters {}\u{2013}{} of {total}",
                view.offset + usize::from(view.offset < total),
                shown_end
            ));
        }
        if view.truncated
            && let Some(next) = view.next_offset
        {
            footer_parts.push(format!("next_offset {next}"));
        }
        if let Some(note) = view.note.clone().filter(|note| !note.trim().is_empty()) {
            footer_parts.push(note.trim().to_owned());
        }
        let footer = (!footer_parts.is_empty()).then(|| footer_parts.join(" · "));
        div()
            .debug_selector({
                let start = self.start;
                move || format!("web-card-{start}-ok")
            })
            .flex()
            .flex_col()
            .gap(px(6.))
            .w_full()
            .min_w_0()
            .children(children)
            .when_some(footer, |d, footer| {
                d.child(
                    div()
                        .text_size(px(10.5))
                        .line_height(px(15.))
                        .text_color(content(0.42))
                        .child(footer),
                )
            })
            .into_any_element()
    }
}

impl Render for WebCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.step();
        let state = self.call.state.clone();
        let title = self.title(&state);
        let output = (state != ToolState::Running).then_some(self.call.output.as_str());
        let header = self.header(title.clone(), &state, output, cx);
        let body: AnyElement = match &state {
            ToolState::Running => self.running_body(cx),
            ToolState::Failed => {
                let error = error_text(&self.call.output);
                div()
                    .debug_selector({
                        let start = self.start;
                        move || format!("web-card-{start}-error")
                    })
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .w_full()
                    .min_w_0()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(status_fail().opacity(0.24))
                    .bg(status_fail().opacity(if is_light() { 0.045 } else { 0.08 }))
                    .px(px(10.))
                    .py(px(9.))
                    .child(
                        icon("alert-circle", 14.)
                            .mt(px(1.))
                            .text_color(status_fail())
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(content(0.8))
                            .child(error),
                    )
                    .into_any_element()
            }
            ToolState::Cancelled => div()
                .debug_selector({
                    let start = self.start;
                    move || format!("web-card-{start}-cancelled")
                })
                .w_full()
                .rounded(px(10.))
                .border_1()
                .border_color(content(0.08))
                .bg(content(0.025))
                .px(px(10.))
                .py(px(10.))
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(content(0.5))
                .child("The web request was cancelled before it finished.")
                .into_any_element(),
            ToolState::Completed => match step {
                WebStep::Search => {
                    match parse_json::<SearchView>(&unwrap_output(&self.call.output)) {
                        Some(view) => self.search_body(view),
                        None => {
                            self.unparsed_body("The search finished without parseable results.")
                        }
                    }
                }
                WebStep::Fetch => {
                    match parse_json::<FetchView>(&unwrap_output(&self.call.output)) {
                        Some(view) => self.fetch_body(view),
                        None => self.unparsed_body("The page was read without parseable content."),
                    }
                }
                WebStep::Docs => self.unparsed_body("Web guide ready."),
            },
        };
        let start = self.start;
        div()
            .id(("web-card", start))
            .debug_selector(move || format!("web-card-{start}"))
            .role(Role::Group)
            .aria_label(title)
            .w_full()
            .min_w_0()
            .rounded(px(14.))
            .border_1()
            .border_color(if state == ToolState::Failed {
                status_fail().opacity(0.28)
            } else {
                content(0.09)
            })
            .bg(if state == ToolState::Failed {
                status_fail().opacity(if is_light() { 0.025 } else { 0.05 })
            } else {
                content(0.03)
            })
            .shadow(vec![
                BoxShadow::new(px(0.), px(1.), black(0.16)).blur_radius(px(2.)),
                BoxShadow::new(px(0.), px(6.), black(0.1))
                    .blur_radius(px(16.))
                    .spread_radius(px(-6.)),
            ])
            .overflow_hidden()
            .child(
                div()
                    .px(px(12.))
                    .py(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .child(header)
                    .child(body),
            )
    }
}

impl WebCard {
    fn unparsed_body(&self, message: &str) -> AnyElement {
        div()
            .debug_selector({
                let start = self.start;
                move || format!("web-card-{start}-ok")
            })
            .w_full()
            .rounded(px(10.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.025))
            .px(px(10.))
            .py(px(10.))
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(content(0.5))
            .child(message.to_owned())
            .into_any_element()
    }
}

impl TranscriptView {
    pub(super) fn web_tool_card(
        &mut self,
        tool: ToolCall,
        start: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = if let Some(card) = self.web_cards.get(&start) {
            card.update(cx, |card, cx| card.set_call(tool, cx));
            card.clone()
        } else {
            let card = cx.new(|cx| WebCard::new(tool, start, cx));
            self.web_cards.insert(start, card.clone());
            card
        };
        div()
            .w_full()
            .min_w_0()
            .py_2()
            .child(card)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::Body;
    use gpui::{
        Bounds, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, point, size,
    };
    use native_code_core::transcript::Row;

    fn row(role: &str, text: &str) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }

    fn search_call(state: ToolState, output: &str) -> ToolCall {
        ToolCall {
            id: "web-call-1".into(),
            name: "mcp__native_code_web__web_search".into(),
            input: serde_json::json!({"query": "rust programming language", "limit": 3})
                .to_string(),
            output: output.into(),
            state,
            panel: None,
            display: None,
        }
    }

    fn fetch_call(state: ToolState, output: &str) -> ToolCall {
        ToolCall {
            id: "web-call-2".into(),
            name: "mcp__native_code_web__web_fetch".into(),
            input: serde_json::json!({"url": "https://example.com/"}).to_string(),
            output: output.into(),
            state,
            panel: None,
            display: None,
        }
    }

    fn search_output(count: usize) -> String {
        let results: Vec<serde_json::Value> = (0..count)
            .map(|index| {
                serde_json::json!({
                    "title": format!("Result {index}"),
                    "url": format!("https://example{index}.com/page"),
                    "snippet": format!("Snippet for result {index} with <b>no</b> markup."),
                    "source": format!("example{index}.com"),
                    "date": "2026-01-02"
                })
            })
            .collect();
        serde_json::json!({
            "provider": "brave",
            "query": "rust programming language",
            "count": results.len(),
            "results": results
        })
        .to_string()
    }

    #[gpui::test]
    fn search_card_shows_loading_ok_error_cancelled_and_opens_results(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (root, transcript) = cx.update(|cx| {
            let transcript = cx.new(|cx| {
                let mut view = TranscriptView::new();
                view.patch(
                    0,
                    vec![
                        row("user", "Search the web"),
                        row(
                            "tool",
                            &serde_json::to_string(&search_call(ToolState::Running, "")).unwrap(),
                        ),
                    ],
                    cx,
                );
                view
            });
            (transcript.clone(), transcript)
        });
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(1100.)),
                    ))),
                    ..Default::default()
                },
                |_, _| root.clone(),
            )
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        for _ in 0..4 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-card-1").is_some());
        assert!(visual.debug_bounds("web-card-1-loading").is_some());
        assert!(visual.debug_bounds("web-card-title-1").is_some());

        let ok_output = search_output(2);
        transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Search the web"),
                    row(
                        "tool",
                        &serde_json::to_string(&search_call(ToolState::Completed, &ok_output))
                            .unwrap(),
                    ),
                ],
                cx,
            );
        });
        for _ in 0..8 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-card-1-ok").is_some());
        assert!(visual.debug_bounds("web-card-1-loading").is_none());
        assert!(visual.debug_bounds("web-result-1-0").is_some());
        assert!(visual.debug_bounds("web-result-1-1").is_some());
        assert!(visual.debug_bounds("web-result-1-2").is_none());
        transcript.read_with(cx, |view, _| {
            assert!(
                view.rows
                    .iter()
                    .any(|row| matches!(row.body, Body::Tool { .. }))
            );
        });
        let first = visual.debug_bounds("web-result-1-0").unwrap();
        visual.simulate_click(first.center(), Default::default());
        visual.run_until_parked();
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://example0.com/page")
        );

        transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Search the web"),
                    row(
                        "tool",
                        &serde_json::to_string(&search_call(
                            ToolState::Failed,
                            "Brave Search request failed (HTTP 401): invalid key [redacted]. Check Settings -> Web.",
                        ))
                        .unwrap(),
                    ),
                ],
                cx,
            );
        });
        for _ in 0..4 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-card-1-error").is_some());
        assert!(visual.debug_bounds("web-card-1-ok").is_none());

        transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Search the web"),
                    row(
                        "tool",
                        &serde_json::to_string(&search_call(ToolState::Cancelled, "")).unwrap(),
                    ),
                ],
                cx,
            );
        });
        for _ in 0..4 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-card-1-cancelled").is_some());

        // A valid empty result set renders the ok state without rows.
        transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Search the web"),
                    row(
                        "tool",
                        &serde_json::to_string(&search_call(
                            ToolState::Completed,
                            r#"{"provider":"duckduckgo","query":"zzzz","count":0,"results":[]}"#,
                        ))
                        .unwrap(),
                    ),
                ],
                cx,
            );
        });
        for _ in 0..4 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-card-1-ok").is_some());
        assert!(visual.debug_bounds("web-result-1-0").is_none());
    }

    #[gpui::test]
    fn fetch_card_shows_content_truncation_and_opens_the_final_url(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (root, transcript) = cx.update(|cx| {
            let transcript = cx.new(|cx| {
                let mut view = TranscriptView::new();
                view.patch(
                    0,
                    vec![
                        row("user", "Read a page"),
                        row(
                            "tool",
                            &serde_json::to_string(&fetch_call(ToolState::Running, "")).unwrap(),
                        ),
                    ],
                    cx,
                );
                view
            });
            (transcript.clone(), transcript)
        });
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(1100.)),
                    ))),
                    ..Default::default()
                },
                |_, _| root.clone(),
            )
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        for _ in 0..4 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-card-1-loading").is_some());

        let fetch_output = serde_json::json!({
            "url": "https://example.com/",
            "final_url": "https://example.com/final",
            "title": "Example Domain",
            "provider": "http",
            "content_type": "text/html",
            "markdown": "# Example Domain\n\nThis domain is for use in documentation examples.\n\n```html\n<script>alert(1)</script>\n```",
            "offset": 0,
            "max_chars": 8000,
            "total_chars": 320,
            "truncated": true,
            "next_offset": 300,
            "word_count": 42,
            "note": "Little readable text was found."
        })
        .to_string();
        transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Read a page"),
                    row(
                        "tool",
                        &serde_json::to_string(&fetch_call(ToolState::Completed, &fetch_output))
                            .unwrap(),
                    ),
                ],
                cx,
            );
        });
        for _ in 0..8 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-card-1-ok").is_some());
        assert!(visual.debug_bounds("web-card-1-content").is_some());
        assert!(visual.debug_bounds("web-open-1").is_some());
        let open = visual.debug_bounds("web-open-1").unwrap();
        visual.simulate_click(open.center(), Default::default());
        visual.run_until_parked();
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://example.com/final")
        );

        transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Read a page"),
                    row(
                        "tool",
                        &serde_json::to_string(&fetch_call(
                            ToolState::Failed,
                            "Blocked URL: 127.0.0.1 is not a public internet address.",
                        ))
                        .unwrap(),
                    ),
                ],
                cx,
            );
        });
        for _ in 0..4 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-card-1-error").is_some());
    }

    #[gpui::test]
    fn bot_chat_renders_web_card_inline_instead_of_folding_it_into_activity(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let output = search_output(1);
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut view = TranscriptView::new();
                    view.bot_mode("blob", 0x888888, "Bot");
                    view.patch(
                        0,
                        vec![
                            row("user", "Search the web"),
                            row(
                                "tool",
                                &serde_json::to_string(&search_call(ToolState::Completed, &output))
                                    .unwrap(),
                            ),
                            row("assistant", "Done."),
                        ],
                        cx,
                    );
                    view
                })
            })
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        for _ in 0..8 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("web-card-1-ok").is_some());
        assert!(visual.debug_bounds("web-result-1-0").is_some());
    }

    #[test]
    fn parsers_handle_cli_wrapped_and_prefixed_json() {
        let output = search_output(2);
        assert_eq!(parse_json::<SearchView>(&output).unwrap().results.len(), 2);
        let prefixed = format!("CLI noise\n{output}\n");
        assert_eq!(
            parse_json::<SearchView>(&prefixed).unwrap().provider,
            "brave"
        );
        let wrapped = serde_json::json!({"tool": "web_search", "text": output}).to_string();
        assert_eq!(
            parse_json::<SearchView>(&unwrap_output(&wrapped))
                .unwrap()
                .results
                .len(),
            2
        );
        assert!(parse_json::<SearchView>("not json").is_none());
        assert!(error_text(r#"{"error":"bad key"}"#).contains("bad key"));
        assert!(error_text(r#"{"error":{"message":"bad key"}}"#).contains("bad key"));
        assert_eq!(
            provider_label(WebStep::Search, "brave").as_deref(),
            Some("Brave Search")
        );
        assert_eq!(
            provider_label(WebStep::Fetch, "http").as_deref(),
            Some("Built-in HTTP")
        );
        assert!(host_label("https://www.example.com/a").contains("example.com"));
        assert!(http_url("javascript:alert(1)").is_none());
    }
}
