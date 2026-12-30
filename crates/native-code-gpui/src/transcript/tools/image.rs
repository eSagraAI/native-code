//! Premium image card for `generate_image` / `edit_image` tool calls in
//! threads and Bots: loading, error, cancelled and completed states, decoded
//! image previews, model/size metadata, lightbox open and native download.
use crate::theme::*;
use crate::transcript::TranscriptView;
use gpui::{
    AnyElement, BoxShadow, Context, Entity, FontWeight, ImageSource, IntoElement, ObjectFit,
    Render, Role, SharedString, Window, div, img, prelude::*, px,
};
use native_code_core::image::{GeneratedImage, ImageToolOutput, Provider};
use native_code_core::tool::{ImageStep, ToolCall, ToolState};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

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

fn output_json(text: &str) -> Option<ImageToolOutput> {
    let trimmed = text.trim();
    if let Ok(output) = serde_json::from_str::<ImageToolOutput>(trimmed)
        && !output.images.is_empty()
    {
        return Some(output);
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if start >= end {
        return None;
    }
    serde_json::from_str::<ImageToolOutput>(&trimmed[start..=end])
        .ok()
        .filter(|output| !output.images.is_empty())
}

fn error_text(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "The provider returned an error without a message.".into();
    }
    let value = serde_json::from_str::<serde_json::Value>(trimmed).ok();
    let message = value
        .as_ref()
        .and_then(|value| {
            value
                .get("error")
                .and_then(|error| error.get("message").or(Some(error)))
                .and_then(|error| {
                    error
                        .as_str()
                        .or_else(|| error.get("message").and_then(|m| m.as_str()))
                })
                .or_else(|| value.get("message").and_then(|m| m.as_str()))
        })
        .unwrap_or(trimmed);
    let chars: Vec<char> = message.chars().collect();
    if chars.len() > 600 {
        let mut out: String = chars.into_iter().take(599).collect();
        out.push('…');
        out
    } else {
        message.to_owned()
    }
}

fn parse_input(call: &ToolCall) -> serde_json::Value {
    serde_json::from_str(&call.input).unwrap_or(serde_json::Value::Null)
}

fn requested_meta(call: &ToolCall) -> (Option<String>, Option<u64>) {
    let input = parse_input(call);
    if input.get("prompt").is_none() {
        return (None, None);
    }
    let size = input
        .get("size")
        .and_then(|size| size.as_str())
        .filter(|size| !size.trim().is_empty())
        .map(str::to_owned);
    let n = input.get("n").and_then(|n| n.as_u64());
    (size, n)
}

fn downloads_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    if let Some(home) = &home {
        let downloads = home.join("Downloads");
        if downloads.is_dir() {
            return downloads;
        }
        return home.clone();
    }
    std::env::temp_dir()
}

fn photo_box(shape: Option<(u32, u32)>, max_side: f32, max_height: f32) -> (f32, f32) {
    match shape {
        Some((w, h)) if w > 0 && h > 0 => {
            let scale = (max_side / w as f32).min(max_height / h as f32);
            (
                (w as f32 * scale).round().max(64.),
                (h as f32 * scale).round().max(64.),
            )
        }
        _ => (max_side.min(320.), (max_height * 0.8).min(220.)),
    }
}

struct GeneratedPhoto {
    source: Option<ImageSource>,
    shape: Option<(u32, u32)>,
    max_side: f32,
    pending: bool,
    failed: bool,
}

impl GeneratedPhoto {
    fn new(path: PathBuf, max_side: f32, cx: &mut Context<Self>) -> Self {
        let work = cx.background_executor().spawn(async move {
            let metadata = std::fs::metadata(&path).map_err(|error| error.to_string())?;
            if metadata.len() > native_code_core::image::MAX_IMAGE_BYTES {
                return Err("Image is larger than the size limit.".to_string());
            }
            let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
            let pixels = native_code_core::composer::fit_bgra(&bytes, 1024)?;
            let shape = (pixels.width(), pixels.height());
            Ok::<_, String>((
                shape,
                Arc::new(gpui::RenderImage::new(vec![image::Frame::new(pixels)])),
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                match result {
                    Ok((shape, image)) => {
                        this.shape = Some(shape);
                        this.source = Some(ImageSource::Render(image));
                    }
                    Err(_) => this.failed = true,
                }
                cx.notify();
            });
        })
        .detach();
        cx.on_release(|this, cx| {
            if let Some(source) = this.source.take() {
                source.evict(cx);
            }
        })
        .detach();
        Self {
            source: None,
            shape: None,
            max_side,
            pending: true,
            failed: false,
        }
    }
}

impl Render for GeneratedPhoto {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (width, height) = photo_box(
            self.shape,
            self.max_side,
            if self.max_side > 300. { 360. } else { 220. },
        );
        div()
            .relative()
            .w(px(width))
            .h(px(height))
            .flex_shrink_0()
            .rounded(px(10.))
            .overflow_hidden()
            .bg(content(0.05))
            .when_some(self.source.clone(), |d, source| {
                d.child(img(source).size_full().object_fit(ObjectFit::Contain))
            })
            .when(self.pending, |d| {
                d.flex()
                    .items_center()
                    .justify_center()
                    .child(crate::session_mark::spinner(
                        "generated-image-loader",
                        crate::pulse::Rate::Half,
                    ))
            })
            .when(self.failed, |d| {
                d.flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .child(icon("alert-circle", 18.).text_color(content(0.4)))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(content(0.45))
                            .child("Image unavailable"),
                    )
            })
    }
}

pub(crate) struct GeneratedImageCard {
    call: std::sync::Arc<ToolCall>,
    start: usize,
    photos: HashMap<String, Entity<GeneratedPhoto>>,
    feedback: Option<(String, bool)>,
    feedback_serial: u64,
    started_at: Instant,
    finished_elapsed: Option<Duration>,
}

impl GeneratedImageCard {
    pub(crate) fn new(
        call: std::sync::Arc<ToolCall>,
        start: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            call,
            start,
            photos: HashMap::new(),
            feedback: None,
            feedback_serial: 0,
            started_at: Instant::now(),
            finished_elapsed: None,
        };
        this.sync_photos(cx);
        this
    }

    pub(crate) fn set_call(&mut self, call: std::sync::Arc<ToolCall>, cx: &mut Context<Self>) {
        if std::sync::Arc::ptr_eq(&self.call, &call) || self.call == call {
            return;
        }
        if self.call.id != call.id {
            self.started_at = Instant::now();
            self.finished_elapsed = None;
            self.feedback = None;
        }
        if call.state != ToolState::Running && self.finished_elapsed.is_none() {
            self.finished_elapsed = Some(self.started_at.elapsed());
        }
        self.call = call;
        self.sync_photos(cx);
        cx.notify();
    }

    fn sync_photos(&mut self, cx: &mut Context<Self>) {
        if self.call.state != ToolState::Completed {
            return;
        }
        let Some(output) = output_json(&self.call.output) else {
            return;
        };
        let keys: HashSet<String> = output.images.iter().map(photo_key).collect();
        self.photos.retain(|key, _| keys.contains(key));
        let max_side = if output.images.len() == 1 { 420. } else { 250. };
        for image in &output.images {
            let key = photo_key(image);
            if let std::collections::hash_map::Entry::Vacant(entry) = self.photos.entry(key) {
                let path = native_code_core::image::local_file(image);
                let photo = cx.new(|cx| GeneratedPhoto::new(path, max_side, cx));
                entry.insert(photo);
            }
        }
    }

    fn download(&mut self, image: GeneratedImage, cx: &mut Context<Self>) {
        let source = native_code_core::image::local_file(&image);
        let filename = source
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("image.png")
            .to_owned();
        let directory = downloads_dir();
        let receiver = cx.prompt_for_new_path(&directory, Some(&filename));
        self.feedback_serial = self.feedback_serial.wrapping_add(1);
        let serial = self.feedback_serial;
        self.feedback = Some((format!("Choose where to save {filename}…"), false));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let destination = match receiver.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => {
                    let _ = this.update(cx, |this, cx| {
                        if this.feedback_serial == serial {
                            this.feedback = None;
                            cx.notify();
                        }
                    });
                    return;
                }
                _ => {
                    let _ = this.update(cx, |this, cx| {
                        if this.feedback_serial == serial {
                            this.feedback = Some(("Could not open the save dialog.".into(), true));
                            cx.notify();
                        }
                    });
                    return;
                }
            };
            let target = destination.clone();
            let work = cx.background_executor().spawn(async move {
                std::fs::copy(&source, &target)
                    .map(|_| target)
                    .map_err(|error| error.to_string())
            });
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.feedback_serial != serial {
                    return;
                }
                match result {
                    Ok(path) => {
                        let name = path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| filename.clone());
                        this.feedback = Some((format!("Downloaded to {name}"), false));
                    }
                    Err(error) => {
                        this.feedback = Some((format!("Could not download: {error}"), true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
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

    fn action_button(
        &self,
        id: SharedString,
        selector: String,
        label: &'static str,
        glyph: &'static str,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        div()
            .id(id)
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(label)
            .tab_index(0)
            .focusable()
            .focus(crate::primitives::focus_ring)
            .cursor_pointer()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(5.))
            .h(px(26.))
            .px(px(8.))
            .rounded(px(7.))
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.04))
            .text_size(px(11.5))
            .line_height(px(15.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(0.78))
            .hover(|style| style.bg(content(0.08)).border_color(content(0.2)))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
            .child(icon(glyph, 12.).text_color(content(0.6)))
            .child(label)
            .into_any_element()
    }

    fn image_tile(&self, ix: usize, image: &GeneratedImage, cx: &mut Context<Self>) -> AnyElement {
        let key = photo_key(image);
        let photo = self.photos.get(&key).cloned();
        let photo_el: AnyElement = photo.map_or_else(
            || {
                div()
                    .w(px(220.))
                    .h(px(180.))
                    .rounded(px(10.))
                    .bg(content(0.05))
                    .into_any_element()
            },
            |photo| photo.into_any_element(),
        );
        let path = native_code_core::image::local_file(image);
        let alt: SharedString = format!("Generated image {}", image.id).into();
        let open = self.action_button(
            SharedString::from(format!("image-open-{}-{ix}", self.start)),
            format!("image-open-{}-{ix}", self.start),
            "Open",
            "maximize-2",
            cx,
            move |_, window, cx| {
                cx.stop_propagation();
                window.dispatch_action(
                    Box::new(crate::image_lightbox::Open {
                        source: crate::image_lightbox::Source::Path(path.clone()),
                        alt: alt.clone(),
                    }),
                    cx,
                );
            },
        );
        let download_image = image.clone();
        let download = self.action_button(
            SharedString::from(format!("image-download-{}-{ix}", self.start)),
            format!("image-download-{}-{ix}", self.start),
            "Download",
            "browser-download",
            cx,
            move |this, _, cx| this.download(download_image.clone(), cx),
        );
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .min_w_0()
            .child(
                div()
                    .rounded(px(11.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.045))
                    .child(photo_el),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(open)
                    .child(download),
            )
            .into_any_element()
    }

    fn render_header(&self, title: String, images: &[GeneratedImage]) -> AnyElement {
        let editing = matches!(self.call.image_step(), Some(ImageStep::Edit));
        let state = self.call.state.clone();
        let status: AnyElement = match &state {
            ToolState::Running => div()
                .size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .child(crate::session_mark::spinner(
                    SharedString::from(format!("image-card-spinner-{}", self.start)),
                    crate::pulse::Rate::Half,
                ))
                .into_any_element(),
            ToolState::Completed => icon("check", 14.)
                .text_color(status_ok())
                .into_any_element(),
            ToolState::Failed => icon("alert-circle", 14.)
                .text_color(status_fail())
                .into_any_element(),
            ToolState::Cancelled => icon("minus", 14.)
                .text_color(content(0.45))
                .into_any_element(),
        };
        let mut chips = Vec::new();
        if let Some(first) = images.first() {
            if let Some(provider) = Provider::from_id(&first.provider) {
                chips.push(self.meta_chip(provider.label()));
            } else if !first.provider.is_empty() {
                chips.push(self.meta_chip(first.provider.clone()));
            }
            if !first.model.is_empty() {
                chips.push(self.meta_chip(first.model.clone()));
            }
            if !first.size.is_empty() {
                chips.push(self.meta_chip(first.size.clone()));
            }
            if images.len() > 1 {
                chips.push(self.meta_chip(format!("{} images", images.len())));
            }
        } else if state == ToolState::Running {
            let (size, n) = requested_meta(&self.call);
            if let Some(size) = size {
                chips.push(self.meta_chip(size));
            }
            if let Some(n) = n.filter(|n| *n > 1) {
                chips.push(self.meta_chip(format!("{n} images")));
            }
        }
        let elapsed = self
            .finished_elapsed
            .map(format_elapsed)
            .filter(|_| state == ToolState::Completed);
        let title = if state == ToolState::Failed {
            if editing {
                "Image edit failed".to_owned()
            } else {
                "Image generation failed".to_owned()
            }
        } else {
            title
        };
        let header = div()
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
                    .child(
                        icon(if editing { "image-add" } else { "sparkles" }, 15.)
                            .text_color(content(0.82)),
                    ),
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
                                move || format!("image-card-title-{start}")
                            })
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if state == ToolState::Failed {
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
            );
        header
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
}

fn photo_key(image: &GeneratedImage) -> String {
    format!("{}:{}", image.path, image.mime)
}

impl Render for GeneratedImageCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.call.image_step().unwrap_or(ImageStep::Generate);
        let state = self.call.state.clone();
        let editing = matches!(step, ImageStep::Edit);
        let completed_images = if state == ToolState::Completed {
            output_json(&self.call.output)
                .map(|output| output.images)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let title = match &state {
            ToolState::Running => {
                if editing {
                    "Editing image…".to_owned()
                } else {
                    "Generating image…".to_owned()
                }
            }
            ToolState::Completed => {
                if editing {
                    "Edited image".to_owned()
                } else {
                    "Generated image".to_owned()
                }
            }
            ToolState::Failed => {
                if editing {
                    "Image edit failed".to_owned()
                } else {
                    "Image generation failed".to_owned()
                }
            }
            ToolState::Cancelled => {
                if editing {
                    "Image edit cancelled".to_owned()
                } else {
                    "Image generation cancelled".to_owned()
                }
            }
        };
        let header = self.render_header(title.clone(), &completed_images);

        let body: AnyElement = match &state {
            ToolState::Running => {
                let (size, n) = requested_meta(&self.call);
                let label = if editing {
                    match size {
                        Some(size) => format!("Editing image · {size}"),
                        None => "Editing image…".to_owned(),
                    }
                } else {
                    let count = n.unwrap_or(1);
                    let noun = if count == 1 { "image" } else { "images" };
                    match size {
                        Some(size) => format!("Creating {count} {noun} · {size}"),
                        None => format!("Creating {count} {noun}…"),
                    }
                };
                div()
                    .debug_selector({
                        let start = self.start;
                        move || format!("image-card-{start}-loading")
                    })
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .w_full()
                    .h(px(170.))
                    .rounded(px(11.))
                    .border_1()
                    .border_color(content(0.07))
                    .bg(content(0.03))
                    .child(crate::session_mark::spinner(
                        SharedString::from(format!("image-card-loading-{}", self.start)),
                        crate::pulse::Rate::Half,
                    ))
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(content(0.48))
                            .child(label),
                    )
                    .into_any_element()
            }
            ToolState::Failed => {
                let error = error_text(&self.call.output);
                div()
                    .debug_selector({
                        let start = self.start;
                        move || format!("image-card-{start}-error")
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
                    move || format!("image-card-{start}-cancelled")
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
                .child("The image request was cancelled before it finished.")
                .into_any_element(),
            ToolState::Completed => {
                if completed_images.is_empty() {
                    div()
                        .debug_selector({
                            let start = self.start;
                            move || format!("image-card-{start}-empty")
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
                        .child("The tool finished without image references.")
                        .into_any_element()
                } else {
                    div()
                        .debug_selector({
                            let start = self.start;
                            move || format!("image-card-{start}-ok")
                        })
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap(px(10.))
                        .children(
                            completed_images
                                .iter()
                                .enumerate()
                                .map(|(ix, image)| self.image_tile(ix, image, cx)),
                        )
                        .into_any_element()
                }
            }
        };

        let feedback = self.feedback.clone();
        let start = self.start;
        div()
            .id(("image-card", start))
            .debug_selector(move || format!("image-card-{start}"))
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
                    .gap(px(10.))
                    .child(header)
                    .child(body)
                    .when_some(feedback, |d, (message, error)| {
                        d.child(
                            div()
                                .debug_selector(move || format!("image-feedback-{start}"))
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(if error { status_fail() } else { content(0.55) })
                                .child(message),
                        )
                    }),
            )
    }
}

impl TranscriptView {
    pub(super) fn image_tool_card(
        &mut self,
        tool: std::sync::Arc<ToolCall>,
        start: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = if let Some(card) = self.image_cards.get(&start) {
            card.update(cx, |card, cx| card.set_call(tool, cx));
            card.clone()
        } else {
            let card = cx.new(|cx| GeneratedImageCard::new(tool, start, cx));
            self.image_cards.insert(start, card.clone());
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
    use crate::image_lightbox::{Open, Source};
    use crate::transcript::Body;
    use base64::Engine as _;
    use gpui::{
        Bounds, Entity, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, point, size,
    };
    use native_code_core::transcript::Row;
    use std::{cell::RefCell, rc::Rc};

    fn row(role: &str, text: &str) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }

    fn image_call(state: ToolState, output: &str) -> ToolCall {
        ToolCall {
            id: "image-call-1".into(),
            name: "mcp__native_code_image__generate_image".into(),
            input: serde_json::json!({"prompt": "monochrome desk", "size": "1536x1024", "n": 1})
                .to_string(),
            output: output.into(),
            state,
            panel: None,
            display: None,
        }
    }

    fn image_output(path: &std::path::Path) -> String {
        serde_json::to_string(&ImageToolOutput {
            images: vec![GeneratedImage {
                id: "img-test".into(),
                path: path.to_string_lossy().into_owned(),
                url: format!("file://{}", path.display()),
                mime: "image/png".into(),
                width: 1,
                height: 1,
                provider: "openai".into(),
                model: "gpt-image-1".into(),
                size: "1536x1024".into(),
            }],
            count: 1,
            partial: false,
        })
        .unwrap()
    }

    struct Root {
        transcript: Entity<TranscriptView>,
        opened: Rc<RefCell<Vec<Open>>>,
        focus: gpui::FocusHandle,
    }

    impl Render for Root {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .track_focus(&self.focus)
                .on_action(cx.listener(|this, open: &Open, _, cx| {
                    this.opened.borrow_mut().push(open.clone());
                    cx.stop_propagation();
                }))
                .child(self.transcript.clone())
        }
    }

    #[gpui::test]
    fn image_card_shows_loading_error_cancelled_and_ok_and_opens_lightbox(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::image_lightbox::bind(cx);
            cx.set_reduce_motion(true);
        });
        let png = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
            .unwrap();
        let path = std::env::temp_dir().join(format!(
            "native-code-image-card-{}.png",
            native_code_core::bot::new_id()
        ));
        std::fs::write(&path, png).unwrap();
        let opened = Rc::new(RefCell::new(Vec::new()));
        let (root, transcript) = cx.update(|cx| {
            let transcript = cx.new(|cx| {
                let mut view = TranscriptView::new();
                view.patch(
                    0,
                    vec![
                        row("user", "Draw a desk"),
                        row(
                            "tool",
                            &serde_json::to_string(&image_call(ToolState::Running, "")).unwrap(),
                        ),
                    ],
                    cx,
                );
                view
            });
            (
                cx.new(|cx| Root {
                    transcript: transcript.clone(),
                    opened: opened.clone(),
                    focus: cx.focus_handle(),
                }),
                transcript,
            )
        });
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(900.)),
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
        window
            .update(visual, |root, window, cx| {
                window.focus(&root.focus, cx);
            })
            .unwrap();
        assert!(visual.debug_bounds("image-card-1").is_some());
        assert!(visual.debug_bounds("image-card-1-loading").is_some());

        let ok_output = image_output(&path);
        transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Draw a desk"),
                    row(
                        "tool",
                        &serde_json::to_string(&image_call(ToolState::Completed, &ok_output))
                            .unwrap(),
                    ),
                ],
                cx,
            );
        });
        for _ in 0..8 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("image-card-1-ok").is_some());
        assert!(visual.debug_bounds("image-card-1-loading").is_none());
        assert!(visual.debug_bounds("image-open-1-0").is_some());
        assert!(visual.debug_bounds("image-download-1-0").is_some());
        transcript.read_with(cx, |view, _| {
            assert!(
                view.rows
                    .iter()
                    .any(|row| matches!(row.body, Body::Tool { .. }))
            );
        });
        let open = visual.debug_bounds("image-open-1-0").unwrap();
        visual.simulate_click(open.center(), Default::default());
        visual.run_until_parked();
        assert_eq!(opened.borrow().len(), 1);
        assert_eq!(opened.borrow()[0].alt.as_ref(), "Generated image img-test");
        assert_eq!(opened.borrow()[0].source, Source::Path(path.clone()));

        transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Draw a desk"),
                    row(
                        "tool",
                        &serde_json::to_string(&image_call(
                            ToolState::Failed,
                            "OpenAI Images HTTP 401: check the Vault entry referenced in Settings -> Images.",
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
        assert!(visual.debug_bounds("image-card-1-error").is_some());
        assert!(visual.debug_bounds("image-card-1-ok").is_none());

        transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Draw a desk"),
                    row(
                        "tool",
                        &serde_json::to_string(&image_call(ToolState::Cancelled, "")).unwrap(),
                    ),
                ],
                cx,
            );
        });
        for _ in 0..4 {
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("image-card-1-cancelled").is_some());
        let _ = std::fs::remove_file(path);
    }

    #[gpui::test]
    fn bot_chat_renders_image_card_inline_instead_of_folding_it_into_activity(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let png = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")
            .unwrap();
        let path = std::env::temp_dir().join(format!(
            "native-code-bot-image-card-{}.png",
            native_code_core::bot::new_id()
        ));
        std::fs::write(&path, png).unwrap();
        let output = image_output(&path);
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut view = TranscriptView::new();
                    view.bot_mode("blob", 0x888888, "Bot");
                    view.patch(
                        0,
                        vec![
                            row("user", "Draw a desk"),
                            row(
                                "tool",
                                &serde_json::to_string(&image_call(ToolState::Completed, &output))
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
        assert!(visual.debug_bounds("image-card-1-ok").is_some());
        assert!(visual.debug_bounds("image-open-1-0").is_some());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn output_parser_handles_plain_and_prefixed_json() {
        let output = serde_json::to_string(&ImageToolOutput {
            images: vec![GeneratedImage {
                id: "img-1".into(),
                path: "/tmp/img-1.png".into(),
                url: "file:///tmp/img-1.png".into(),
                mime: "image/png".into(),
                width: 2,
                height: 2,
                provider: "openai".into(),
                model: "gpt-image-1".into(),
                size: "1024x1024".into(),
            }],
            count: 1,
            partial: false,
        })
        .unwrap();
        assert_eq!(output_json(&output).unwrap().count, 1);
        assert_eq!(
            output_json(&format!("some CLI noise\n{output}\n"))
                .unwrap()
                .count,
            1
        );
        assert!(output_json("not json").is_none());
        assert!(error_text("{\"error\":{\"message\":\"bad key\"}}").contains("bad key"));
    }

    #[test]
    fn photo_box_keeps_aspect_ratio_inside_the_card() {
        assert_eq!(photo_box(Some((1024, 1024)), 420., 360.), (360., 360.));
        assert_eq!(photo_box(Some((1536, 1024)), 420., 360.), (420., 280.));
        assert_eq!(photo_box(Some((1024, 1536)), 420., 360.), (240., 360.));
        let (w, h) = photo_box(None, 420., 360.);
        assert!(w <= 320. && h <= 220.);
    }
}
