//! Preview and source rendering for artifact content, reusing the native
//! Markdown/code/Mermaid transcript view and the QuickJS visual view.
use crate::theme::*;
use crate::transcript::TranscriptView;
use gpui::{
    AnyElement, Context, Entity, ImageFormat, ImageSource, IntoElement, ObjectFit, Render, Window,
    div, prelude::*, px,
};
use native_code_core::artifacts::ArtifactKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BodyMode {
    Preview,
    Source,
}

/// Decodes an image artifact's data URI off the UI thread and draws the
/// resulting GPU sprite. GPUI's URL loader does not understand `data:` URIs.
pub(crate) struct ArtifactImage {
    source: Option<ImageSource>,
    failed: bool,
    compact: bool,
}

impl ArtifactImage {
    fn new(data: String, compact: bool, cx: &mut Context<Self>) -> Self {
        let mime = data
            .strip_prefix("data:image/")
            .and_then(|rest| rest.split(';').next())
            .unwrap_or("png");
        let mime = if mime == "jpg" { "jpeg" } else { mime };
        let format = ImageFormat::from_mime_type(mime).unwrap_or(ImageFormat::Png);
        let renderer = cx.svg_renderer();
        let work = cx.background_executor().spawn(async move {
            let bytes = native_code_core::composer::decode_image_data(&data).ok()?;
            gpui::Image::from_bytes(format, bytes)
                .to_image_data(renderer)
                .ok()
        });
        cx.spawn(async move |this, cx| {
            let image = work.await;
            let _ = this.update(cx, |this, cx| {
                this.failed = image.is_none();
                this.source = image.map(ImageSource::Render);
                cx.notify();
            });
        })
        .detach();
        Self {
            source: None,
            failed: false,
            compact,
        }
    }
}

impl Render for ArtifactImage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .justify_center()
            .py_2()
            .when_some(self.source.clone(), |d, source| {
                d.child(
                    crate::image_memory::image(source)
                        .max_w_full()
                        .max_h(px(if self.compact { 180. } else { 520. }))
                        .object_fit(ObjectFit::Contain),
                )
            })
            .when(self.source.is_none() && !self.failed, |d| {
                d.child(
                    div()
                        .py_2()
                        .text_size(px(12.))
                        .text_color(content(0.45))
                        .child("Loading image…"),
                )
            })
            .when(self.failed, |d| {
                d.child(
                    div()
                        .py_2()
                        .text_size(px(12.))
                        .text_color(content(0.55))
                        .child("Image could not be decoded."),
                )
            })
    }
}

pub(crate) struct ArtifactBody {
    kind: ArtifactKind,
    mode: BodyMode,
    document: Option<Entity<TranscriptView>>,
    visual: Option<Entity<crate::visuals::VisualView>>,
    image: Option<Entity<ArtifactImage>>,
}

fn fence_for(body: &str) -> String {
    let mut longest = 0usize;
    let mut run = 0usize;
    for ch in body.chars() {
        if ch == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    "`".repeat((longest + 1).max(3))
}

fn fenced(language: &str, body: &str) -> String {
    let fence = fence_for(body);
    let code = body.strip_suffix('\n').unwrap_or(body);
    format!("{fence}{language}\n{code}\n{fence}")
}

fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max).collect();
    format!("{cut}\n…")
}

fn first_lines(text: &str, max: usize) -> String {
    let mut lines = text.lines();
    let selected: Vec<&str> = lines.by_ref().take(max).collect();
    if lines.next().is_some() {
        format!("{}\n…", selected.join("\n"))
    } else {
        selected.join("\n")
    }
}

fn image_summary(body: &str) -> String {
    let mime = body
        .strip_prefix("data:image/")
        .and_then(|rest| rest.split(';').next())
        .unwrap_or("image");
    let head: String = body.chars().take(240).collect();
    format!(
        "data URI · {mime} · {} bytes\n{head}{}",
        body.len(),
        if body.chars().count() > 240 {
            "…"
        } else {
            ""
        }
    )
}

impl ArtifactBody {
    pub(crate) fn new(
        id: &str,
        kind: ArtifactKind,
        language: &str,
        body: &str,
        mode: BodyMode,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            kind,
            mode,
            document: None,
            visual: None,
            image: None,
        };
        this.build(id, language, body, compact, cx);
        this
    }

    /// Replace the rendered content in place when a new version arrives.
    pub(crate) fn update(
        &mut self,
        id: &str,
        language: &str,
        body: &str,
        compact: bool,
        cx: &mut Context<Self>,
    ) {
        self.document = None;
        self.visual = None;
        self.image = None;
        self.build(id, language, body, compact, cx);
    }

    fn build(
        &mut self,
        id: &str,
        language: &str,
        body: &str,
        compact: bool,
        cx: &mut Context<Self>,
    ) {
        match (self.mode, self.kind) {
            (BodyMode::Preview, ArtifactKind::Visual) => {
                let document = native_code_core::visual::VisualDocument {
                    id: format!("artifact-{}", sanitize_id(id)),
                    title: "Artifact visual".into(),
                    source: body.to_owned(),
                    removed: false,
                };
                let visual = cx.new(|cx| {
                    let mut view = crate::visuals::VisualView::new(document, cx);
                    view.set_inline(Some(String::new()), cx);
                    view
                });
                self.visual = Some(visual);
            }
            (BodyMode::Preview, ArtifactKind::Image) => {
                let data = body.trim().to_owned();
                self.image = Some(cx.new(|cx| ArtifactImage::new(data, compact, cx)));
            }
            _ => {
                let language = language.trim();
                let code_language = if language.is_empty() {
                    "text"
                } else {
                    language
                };
                let markdown = match (self.mode, self.kind) {
                    (BodyMode::Preview, ArtifactKind::Document) => Some(if compact {
                        clip_chars(body, 6000)
                    } else {
                        body.to_owned()
                    }),
                    (BodyMode::Preview, ArtifactKind::Code) => Some(fenced(
                        code_language,
                        &if compact {
                            first_lines(body, 36)
                        } else {
                            body.to_owned()
                        },
                    )),
                    (BodyMode::Preview, ArtifactKind::Mermaid) => Some(fenced(
                        "mermaid",
                        &if compact {
                            clip_chars(body, 24 * 1024)
                        } else {
                            body.to_owned()
                        },
                    )),
                    (BodyMode::Source, ArtifactKind::Document) => Some(fenced("markdown", body)),
                    (BodyMode::Source, ArtifactKind::Code) => Some(fenced(code_language, body)),
                    (BodyMode::Source, ArtifactKind::Mermaid) => Some(fenced("text", body)),
                    (BodyMode::Source, ArtifactKind::Visual) => Some(fenced("javascript", body)),
                    (BodyMode::Source, ArtifactKind::Image) => {
                        Some(fenced("text", &image_summary(body)))
                    }
                    _ => None,
                };
                self.document =
                    markdown.map(|text| cx.new(|cx| TranscriptView::document_embedded(text, cx)));
            }
        }
    }
}

fn sanitize_id(id: &str) -> String {
    id.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '-'
            }
        })
        .take(64)
        .collect()
}

impl Render for ArtifactBody {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let child: AnyElement = if let Some(document) = &self.document {
            div()
                .size_full()
                .min_w_0()
                .flex()
                .flex_col()
                .child(document.clone())
                .into_any_element()
        } else if let Some(visual) = &self.visual {
            div()
                .w_full()
                .min_w_0()
                .child(visual.clone())
                .into_any_element()
        } else if let Some(image) = &self.image {
            div()
                .w_full()
                .min_w_0()
                .child(image.clone())
                .into_any_element()
        } else {
            div()
                .w_full()
                .min_w_0()
                .py_3()
                .text_size(px(12.))
                .text_color(content(0.45))
                .child("No preview available")
                .into_any_element()
        };
        div()
            .w_full()
            .min_w_0()
            .relative()
            .when(self.document.is_some(), |d| d.size_full().flex().flex_col())
            .child(child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Entity, TestAppContext, VisualTestContext, Window};

    struct Host(Entity<ArtifactBody>);
    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().p(px(16.)).child(self.0.clone())
        }
    }

    fn on_window(
        cx: &mut TestAppContext,
        kind: ArtifactKind,
        language: &str,
        body: &str,
        mode: BodyMode,
    ) -> (Entity<ArtifactBody>, gpui::WindowHandle<Host>) {
        let body = body.to_owned();
        let language = language.to_owned();
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                let view = cx.new(|cx| {
                    ArtifactBody::new("preview", kind, &language, &body, mode, false, cx)
                });
                cx.new(|_| Host(view))
            })
            .unwrap()
        });
        let entity = window.read_with(cx, |host, _| host.0.clone()).unwrap();
        (entity, window)
    }

    #[gpui::test]
    fn mermaid_preview_renders_a_real_diagram_and_source_does_not(cx: &mut TestAppContext) {
        let source = "graph LR; A-->B";
        let (preview, window) = on_window(cx, ArtifactKind::Mermaid, "", source, BodyMode::Preview);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        for _ in 0..3 {
            visual.run_until_parked();
            visual
                .executor()
                .advance_clock(std::time::Duration::from_millis(200));
        }
        visual.run_until_parked();
        let image = visual
            .debug_bounds("mermaid-image")
            .expect("diagram preview renders");
        assert!(image.size.width > px(0.) && image.size.height > px(0.));
        assert!(preview.read_with(cx, |body, _| body.document.is_some()));

        let (source_view, window) =
            on_window(cx, ArtifactKind::Mermaid, "", source, BodyMode::Source);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(200));
        visual.run_until_parked();
        assert!(visual.debug_bounds("mermaid-image").is_none());
        assert!(source_view.read_with(cx, |body, _| body.document.is_some()));
    }

    #[gpui::test]
    fn native_visual_preview_runs_its_interpreter(cx: &mut TestAppContext) {
        let source = "return () => visual.column([visual.text('Artifact visual'), visual.button('Add', () => {})]);";
        let (body, window) = on_window(cx, ArtifactKind::Visual, "", source, BodyMode::Preview);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(visual.debug_bounds("visual-content").is_some());
        assert!(body.read_with(cx, |body, _| body.visual.is_some()));
        assert!(visual.debug_bounds("visual-button-root/1").is_some());
    }

    #[gpui::test]
    fn document_code_and_image_kinds_choose_native_renderers(cx: &mut TestAppContext) {
        let (document, window) = on_window(
            cx,
            ArtifactKind::Document,
            "",
            "# Heading\n\nSome **bold** text.",
            BodyMode::Preview,
        );
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(document.read_with(cx, |body, _| body.document.is_some()
            && body.visual.is_none()));
        assert!(visual.debug_bounds("native-session-visual").is_none());

        let (code, window) = on_window(
            cx,
            ArtifactKind::Code,
            "rust",
            "fn main() { println!(\"hi\"); }",
            BodyMode::Source,
        );
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(code.read_with(cx, |body, _| body.document.is_some()
            && body.image.is_none()));

        let (image, window) = on_window(
            cx,
            ArtifactKind::Image,
            "",
            "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAFgwJ/lK3nWQAAAABJRU5ErkJggg==",
            BodyMode::Preview,
        );
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(image.read_with(cx, |body, _| body.image.is_some()
            && body.document.is_none()));
    }
}
