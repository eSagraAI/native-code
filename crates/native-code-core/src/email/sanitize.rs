//! HTML sanitization and the render model for the reading pane.
//!
//! The input is parsed with html5ever (a browser-grade parser, so malformed
//! markup cannot confuse the walk) and rebuilt from an allowlist: no
//! scripts, iframes, forms, styles or event handlers survive, links are
//! limited to http/https/mailto, and remote images never load by themselves —
//! they become [`RenderInline::Image`] placeholders the pane only resolves
//! when the user asks to show images for that message.
use super::types::{RenderBlock, RenderDoc, RenderInline};
use html5ever::tendril::TendrilSink;
use html5ever::{parse_document, ParseOpts};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

/// The result of sanitizing one HTML body.
#[derive(Clone, Debug, Default)]
pub struct SanitizedEmail {
    /// Allowlist-only HTML, safe to store or return to agents.
    pub html: String,
    /// The render model the GPUI pane draws.
    pub doc: RenderDoc,
    /// Plain-text fallback derived from the same tree.
    pub text: String,
    /// Remote (http/https) image URLs found in the body.
    pub remote_images: Vec<String>,
}

/// Tags whose whole subtree is dropped.
const DROP_TAGS: &[&str] = &[
    "script",
    "style",
    "iframe",
    "object",
    "embed",
    "applet",
    "form",
    "input",
    "button",
    "textarea",
    "select",
    "option",
    "optgroup",
    "datalist",
    "link",
    "meta",
    "base",
    "title",
    "head",
    "svg",
    "math",
    "video",
    "audio",
    "source",
    "track",
    "canvas",
    "template",
    "noscript",
    "frame",
    "frameset",
    "portal",
    "fencedframe",
];

/// Tags kept in the sanitized HTML output.
const KEEP_TAGS: &[&str] = &[
    "p",
    "br",
    "div",
    "span",
    "b",
    "strong",
    "i",
    "em",
    "u",
    "ins",
    "s",
    "strike",
    "del",
    "a",
    "ul",
    "ol",
    "li",
    "blockquote",
    "pre",
    "code",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "td",
    "th",
    "caption",
];

/// Tags that start a new block in the render model.
const BLOCK_TAGS: &[&str] = &[
    "p",
    "div",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "blockquote",
    "pre",
    "ul",
    "ol",
    "hr",
    "table",
    "tr",
    "caption",
    "section",
    "article",
    "header",
    "footer",
    "main",
    "aside",
    "figure",
    "figcaption",
    "details",
    "summary",
];

/// Sanitizes an HTML email body. Never fails: unparseable input degrades to
/// plain text.
pub fn sanitize_html(input: &str) -> SanitizedEmail {
    let dom = parse_document(RcDom::default(), ParseOpts::default()).one(input);
    let mut builder = Builder::default();
    builder.walk_children(&dom.document, false);
    builder.flush_paragraph();
    let text = builder.doc.plain();
    let mut remote_images = builder.remote_images;
    remote_images.sort();
    remote_images.dedup();
    SanitizedEmail {
        html: builder.html,
        doc: builder.doc,
        text,
        remote_images,
    }
}

/// True when the URL scheme is allowed for links.
pub fn safe_link_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|ch| ch.is_control()) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
}

/// True when the URL scheme is allowed for remote images.
fn safe_image_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|ch| ch.is_control()) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// True when a `data:` URI is a safe raster image (png/jpeg/gif/webp). SVG
/// and anything text-like stay blocked: they can carry script.
fn safe_data_image_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|ch| ch.is_control()) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    [
        "data:image/png",
        "data:image/jpeg",
        "data:image/gif",
        "data:image/webp",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

fn escape_text(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
}

fn escape_attr(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
}

#[derive(Default)]
struct Builder {
    html: String,
    doc: RenderDoc,
    remote_images: Vec<String>,
    inlines: Vec<RenderInline>,
}

impl Builder {
    /// Walks children in block context, flushing paragraphs at block edges.
    fn walk_children(&mut self, node: &Handle, pre: bool) {
        for child in node.children.borrow().iter() {
            self.walk_node(child, pre);
        }
    }

    fn walk_node(&mut self, node: &Handle, pre: bool) {
        match &node.data {
            NodeData::Text { contents } => {
                let text = contents.borrow().to_string();
                self.push_text(&text, pre);
            }
            NodeData::Element { name, attrs, .. } => {
                let tag = name.local.as_ref();
                if DROP_TAGS.contains(&tag) {
                    return;
                }
                let pre = pre || tag == "pre";
                match tag {
                    "br" => {
                        self.inlines.push(RenderInline::Break);
                        self.html.push_str("<br>");
                    }
                    "hr" => {
                        self.flush_paragraph();
                        self.doc.blocks.push(RenderBlock::Hr);
                        self.html.push_str("<hr>");
                    }
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        self.flush_paragraph();
                        let level = tag.as_bytes()[1] - b'0';
                        let mut inner = Builder::default();
                        inner.walk_children(node, pre);
                        let inlines = inner.take_inlines_as_paragraph();
                        self.remote_images.extend(inner.remote_images);
                        self.doc
                            .blocks
                            .push(RenderBlock::Heading { level, inlines });
                        self.html.push_str(&format!("<h{level}>"));
                        self.html.push_str(&inner.html);
                        self.html.push_str(&format!("</h{level}>"));
                    }
                    "ul" | "ol" => {
                        self.flush_paragraph();
                        let mut items = Vec::new();
                        let mut list_html = String::new();
                        list_html.push_str(if tag == "ul" { "<ul>" } else { "<ol>" });
                        for child in node.children.borrow().iter() {
                            if element_tag(child) == Some("li") {
                                let mut inner = Builder::default();
                                inner.walk_children(child, pre);
                                items.push(inner.take_inlines_as_paragraph());
                                self.remote_images.extend(inner.remote_images);
                                list_html.push_str("<li>");
                                list_html.push_str(&inner.html);
                                list_html.push_str("</li>");
                            } else {
                                self.walk_node(child, pre);
                            }
                        }
                        list_html.push_str(if tag == "ul" { "</ul>" } else { "</ol>" });
                        self.html.push_str(&list_html);
                        if !items.is_empty() {
                            self.doc.blocks.push(RenderBlock::List {
                                ordered: tag == "ol",
                                items,
                            });
                        }
                    }
                    "blockquote" => {
                        self.flush_paragraph();
                        let mut inner = Builder::default();
                        inner.walk_children(node, pre);
                        let inlines = inner.take_inlines_as_paragraph();
                        self.remote_images.extend(inner.remote_images);
                        if !inlines.is_empty() {
                            self.doc.blocks.push(RenderBlock::Quote { inlines });
                        }
                        self.html.push_str("<blockquote>");
                        self.html.push_str(&inner.html);
                        self.html.push_str("</blockquote>");
                    }
                    "pre" => {
                        self.flush_paragraph();
                        let text = collect_text(node);
                        self.doc
                            .blocks
                            .push(RenderBlock::Code { text: text.clone() });
                        self.html.push_str("<pre>");
                        escape_text(&text, &mut self.html);
                        self.html.push_str("</pre>");
                    }
                    "img" => {
                        self.push_image(attrs);
                    }
                    "table" | "thead" | "tbody" | "tfoot" | "caption" => {
                        // Flatten tables: rows become paragraphs, cells inline.
                        if tag == "table" {
                            self.flush_paragraph();
                        }
                        self.emit_keep(tag, attrs, node, pre);
                    }
                    "tr" => {
                        self.flush_paragraph();
                        self.emit_keep(tag, attrs, node, pre);
                        self.flush_paragraph();
                    }
                    "td" | "th" => {
                        self.emit_keep(tag, attrs, node, pre);
                        if !self.inlines.is_empty() {
                            self.inlines.push(RenderInline::text(" "));
                            self.html.push(' ');
                        }
                    }
                    _ if BLOCK_TAGS.contains(&tag) => {
                        self.flush_paragraph();
                        self.emit_keep(tag, attrs, node, pre);
                        self.flush_paragraph();
                    }
                    _ => {
                        // Inline or transparent container.
                        self.emit_inline(tag, attrs, node, pre);
                    }
                }
            }
            _ => {
                // Comments, doctypes, processing instructions: dropped.
            }
        }
    }

    /// Emits an inline element: keeps formatting tags as nested inlines and
    /// unwraps the rest.
    fn emit_inline(
        &mut self,
        tag: &str,
        attrs: &std::cell::RefCell<Vec<html5ever::Attribute>>,
        node: &Handle,
        pre: bool,
    ) {
        match tag {
            "b" | "strong" => self.wrap_inline(tag, attrs, node, pre, |inlines| {
                RenderInline::Bold { inlines }
            }),
            "i" | "em" => self.wrap_inline(tag, attrs, node, pre, |inlines| RenderInline::Italic {
                inlines,
            }),
            "u" | "ins" => self.wrap_inline(tag, attrs, node, pre, |inlines| {
                RenderInline::Underline { inlines }
            }),
            "s" | "strike" | "del" => self.wrap_inline(tag, attrs, node, pre, |inlines| {
                RenderInline::Strike { inlines }
            }),
            "code" | "tt" => {
                let text = collect_text(node);
                if !text.is_empty() {
                    self.inlines.push(RenderInline::Code { text: text.clone() });
                }
                if KEEP_TAGS.contains(&tag) {
                    self.html.push_str("<code>");
                    escape_text(&text, &mut self.html);
                    self.html.push_str("</code>");
                }
            }
            "a" => {
                let href = attr_value(attrs, "href").unwrap_or_default();
                let mut inner = Builder::default();
                inner.walk_children(node, pre);
                let inlines = inner.take_inlines_as_paragraph();
                self.remote_images.extend(inner.remote_images);
                if safe_link_url(&href) && !inlines.is_empty() {
                    self.inlines.push(RenderInline::Link {
                        href: href.clone(),
                        inlines,
                    });
                    self.html.push_str("<a href=\"");
                    escape_attr(&href, &mut self.html);
                    self.html.push_str("\">");
                    self.html.push_str(&inner.html);
                    self.html.push_str("</a>");
                } else {
                    // Unsafe or empty link: keep the text, drop the link.
                    self.inlines.extend(inlines);
                    self.html.push_str(&inner.html);
                }
            }
            _ => {
                // Transparent inline container (span, font, abbr...): keep the
                // children, drop the tag and its attributes.
                self.walk_children(node, pre);
            }
        }
    }

    fn wrap_inline(
        &mut self,
        tag: &str,
        attrs: &std::cell::RefCell<Vec<html5ever::Attribute>>,
        node: &Handle,
        pre: bool,
        wrap: impl Fn(Vec<RenderInline>) -> RenderInline,
    ) {
        let mut inner = Builder::default();
        inner.walk_children(node, pre);
        let inlines = inner.take_inlines_as_paragraph();
        self.remote_images.extend(inner.remote_images);
        if inlines.is_empty() {
            return;
        }
        self.inlines.push(wrap(inlines));
        if KEEP_TAGS.contains(&tag) {
            self.html.push('<');
            self.html.push_str(tag);
            self.html.push('>');
            self.html.push_str(&inner.html);
            self.html.push_str("</");
            self.html.push_str(tag);
            self.html.push('>');
        } else {
            self.html.push_str(&inner.html);
        }
        let _ = attrs;
    }

    /// Emits a kept block tag into the sanitized HTML and walks its children.
    fn emit_keep(
        &mut self,
        tag: &str,
        attrs: &std::cell::RefCell<Vec<html5ever::Attribute>>,
        node: &Handle,
        pre: bool,
    ) {
        if !KEEP_TAGS.contains(&tag) {
            self.walk_children(node, pre);
            return;
        }
        self.html.push('<');
        self.html.push_str(tag);
        // Only a tiny attribute allowlist survives.
        for attr in attrs.borrow().iter() {
            let name = attr.name.local.as_ref();
            let keep = match (tag, name) {
                ("a", "href") => safe_link_url(&attr.value),
                ("td", "colspan") | ("td", "rowspan") | ("th", "colspan") | ("th", "rowspan") => {
                    attr.value.trim().parse::<u32>().is_ok()
                }
                _ => false,
            };
            if keep {
                self.html.push(' ');
                self.html.push_str(name);
                self.html.push_str("=\"");
                escape_attr(&attr.value, &mut self.html);
                self.html.push('"');
            }
        }
        self.html.push('>');
        self.walk_children(node, pre);
        if tag != "br" && tag != "hr" {
            self.html.push_str("</");
            self.html.push_str(tag);
            self.html.push('>');
        }
    }

    fn push_image(&mut self, attrs: &std::cell::RefCell<Vec<html5ever::Attribute>>) {
        let src = attr_value(attrs, "src").unwrap_or_default();
        let alt = attr_value(attrs, "alt").unwrap_or_default();
        if let Some(cid) = src.trim().strip_prefix("cid:") {
            let cid = cid.trim().to_owned();
            if !cid.is_empty() {
                self.inlines.push(RenderInline::Image {
                    url: format!("cid:{cid}"),
                    alt,
                    cid: Some(cid),
                    local_path: None,
                });
            }
            return;
        }
        if safe_data_image_url(&src) {
            // Safe raster data URIs render inline without a network fetch;
            // the pane materializes them into the image cache on demand.
            self.inlines.push(RenderInline::Image {
                url: src,
                alt,
                cid: None,
                local_path: None,
            });
            return;
        }
        if safe_image_url(&src) {
            self.remote_images.push(src.clone());
            self.inlines.push(RenderInline::Image {
                url: src,
                alt,
                cid: None,
                local_path: None,
            });
        }
        // Remote images never reach the sanitized HTML: the pane resolves
        // them only on explicit user request.
    }

    fn push_text(&mut self, text: &str, pre: bool) {
        if text.is_empty() {
            return;
        }
        if pre {
            if !text.trim().is_empty() || !self.inlines.is_empty() {
                self.inlines.push(RenderInline::text(text));
                escape_text(text, &mut self.html);
            }
            return;
        }
        // Collapse whitespace runs like a browser does.
        let mut collapsed = String::with_capacity(text.len());
        let mut pending_space = false;
        for ch in text.chars() {
            if ch.is_whitespace() {
                pending_space = true;
            } else {
                if pending_space && !collapsed.is_empty() {
                    collapsed.push(' ');
                }
                pending_space = false;
                collapsed.push(ch);
            }
        }
        if collapsed.is_empty() {
            return;
        }
        self.inlines.push(RenderInline::text(&collapsed));
        escape_text(&collapsed, &mut self.html);
    }

    fn flush_paragraph(&mut self) {
        let inlines = std::mem::take(&mut self.inlines);
        let inlines: Vec<RenderInline> = inlines
            .into_iter()
            .filter(
                |inline| !matches!(inline, RenderInline::Text { text } if text.trim().is_empty()),
            )
            .collect();
        if inlines.is_empty() {
            return;
        }
        // Trim leading/trailing space-only text inlines.
        let mut inlines = inlines;
        trim_inline_edges(&mut inlines);
        if inlines.is_empty() {
            return;
        }
        self.doc.blocks.push(RenderBlock::Paragraph { inlines });
    }

    /// Collects the current inline buffer as one paragraph's inlines (used by
    /// headings, quotes, links and list items) and clears it. Blocks already
    /// flushed by nested block tags are folded back in with spaces, so
    /// `<blockquote><p>text</p></blockquote>` keeps its text.
    fn take_inlines_as_paragraph(&mut self) -> Vec<RenderInline> {
        let mut out: Vec<RenderInline> = Vec::new();
        for block in std::mem::take(&mut self.doc.blocks) {
            let inlines = match block {
                RenderBlock::Paragraph { inlines }
                | RenderBlock::Heading { inlines, .. }
                | RenderBlock::Quote { inlines } => inlines,
                RenderBlock::List { items, .. } => items.into_iter().flatten().collect(),
                RenderBlock::Code { text } => vec![RenderInline::Code { text }],
                RenderBlock::Hr => Vec::new(),
            };
            if !out.is_empty() && !inlines.is_empty() {
                out.push(RenderInline::text(" "));
            }
            out.extend(inlines);
        }
        if !out.is_empty() && !self.inlines.is_empty() {
            out.push(RenderInline::text(" "));
        }
        out.extend(std::mem::take(&mut self.inlines));
        trim_inline_edges(&mut out);
        out
    }
}

fn trim_inline_edges(inlines: &mut Vec<RenderInline>) {
    while let Some(RenderInline::Text { text }) = inlines.first() {
        if text.trim().is_empty() {
            inlines.remove(0);
        } else {
            break;
        }
    }
    while let Some(RenderInline::Text { text }) = inlines.last() {
        if text.trim().is_empty() {
            inlines.pop();
        } else {
            break;
        }
    }
}

fn element_tag(node: &Handle) -> Option<&str> {
    match &node.data {
        NodeData::Element { name, .. } => Some(name.local.as_ref()),
        _ => None,
    }
}

fn attr_value(attrs: &std::cell::RefCell<Vec<html5ever::Attribute>>, name: &str) -> Option<String> {
    attrs
        .borrow()
        .iter()
        .find(|attr| attr.name.local.to_string() == name)
        .map(|attr| attr.value.to_string())
}

/// All text under a node, verbatim (used for <pre> and <code>).
fn collect_text(node: &Handle) -> String {
    let mut out = String::new();
    fn walk(node: &Handle, out: &mut String) {
        match &node.data {
            NodeData::Text { contents } => out.push_str(&contents.borrow()),
            NodeData::Element { name, .. } if DROP_TAGS.contains(&name.local.as_ref()) => {}
            _ => {
                for child in node.children.borrow().iter() {
                    walk(child, out);
                }
            }
        }
    }
    for child in node.children.borrow().iter() {
        walk(child, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_dangerous_subtrees() {
        let result = sanitize_html(
            r#"<div>Hello<script>alert(1)</script><iframe src="https://evil.example"></iframe><object data="x"></object><form><input name="q"></form><style>body{background:url(https://evil.example)}</style>world</div>"#,
        );
        assert!(!result.html.contains("script"));
        assert!(!result.html.contains("iframe"));
        assert!(!result.html.contains("object"));
        assert!(!result.html.contains("form"));
        assert!(!result.html.contains("input"));
        assert!(!result.html.contains("style"));
        assert!(!result.html.contains("evil.example"));
        assert!(result.text.contains("Hello"));
        assert!(result.text.contains("world"));
    }

    #[test]
    fn strips_event_handlers_styles_and_dangerous_urls() {
        let result = sanitize_html(
            r#"<p onclick="steal()" style="background:url(https://evil.example)" class="x" id="y">Hi <a href="javascript:alert(1)">click</a> <a href="https://example.com" onclick="x()">safe</a></p>"#,
        );
        assert!(!result.html.contains("onclick"));
        assert!(!result.html.contains("style="));
        assert!(!result.html.contains("class="));
        assert!(!result.html.contains("javascript:"));
        assert!(result.html.contains("href=\"https://example.com\""));
        // The unsafe link keeps its text but loses the link.
        assert!(result.text.contains("click"));
        assert!(result.text.contains("safe"));
    }

    #[test]
    fn remote_images_are_placeholders_not_html() {
        let result = sanitize_html(
            r#"<p>Before <img src="https://tracker.example/pixel.gif" alt="pixel"> after <img src="cid:logo@x" alt="logo"></p>"#,
        );
        assert!(!result.html.contains("<img"));
        assert_eq!(
            result.remote_images,
            vec!["https://tracker.example/pixel.gif"]
        );
        let images: Vec<&RenderInline> = result
            .doc
            .blocks
            .iter()
            .flat_map(|block| match block {
                RenderBlock::Paragraph { inlines } => inlines.iter().collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .filter(|inline| matches!(inline, RenderInline::Image { .. }))
            .collect();
        assert_eq!(images.len(), 2);
        assert!(matches!(images[1], RenderInline::Image { cid: Some(cid), .. } if cid == "logo@x"));
    }

    #[test]
    fn unsafe_data_urls_are_blocked_safe_raster_allowed() {
        // SVG and text/html data URIs stay blocked (script carriers).
        let result = sanitize_html(
            r#"<img src="data:image/svg+xml;base64,PHN2Zz4="><a href="data:text/html;base64,PHNjcmlwdD4=">x</a>"#,
        );
        assert!(result.remote_images.is_empty());
        assert!(!result.html.contains("data:"));
        // Safe raster data URIs become render-model images (not remote).
        let result =
            sanitize_html(r#"<p><img src="data:image/png;base64,iVBORw0KGgo=" alt="pixel"></p>"#);
        assert!(result.remote_images.is_empty());
        let images: Vec<&RenderInline> = result
            .doc
            .blocks
            .iter()
            .flat_map(|block| match block {
                RenderBlock::Paragraph { inlines } => inlines.iter().collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .filter(|inline| matches!(inline, RenderInline::Image { .. }))
            .collect();
        assert_eq!(images.len(), 1);
        assert!(
            matches!(images[0], RenderInline::Image { url, .. } if url.starts_with("data:image/png"))
        );
    }

    #[test]
    fn builds_render_model() {
        let result = sanitize_html(
            "<h1>Title</h1><p>Hello <b>bold</b> and <i>italic</i></p><ul><li>one</li><li>two</li></ul><blockquote>quoted</blockquote><pre>code\n  indented</pre><hr>",
        );
        let kinds: Vec<&str> = result
            .doc
            .blocks
            .iter()
            .map(|block| match block {
                RenderBlock::Paragraph { .. } => "p",
                RenderBlock::Heading { .. } => "h",
                RenderBlock::List { .. } => "list",
                RenderBlock::Quote { .. } => "quote",
                RenderBlock::Code { .. } => "code",
                RenderBlock::Hr => "hr",
            })
            .collect();
        assert_eq!(kinds, vec!["h", "p", "list", "quote", "code", "hr"]);
        match &result.doc.blocks[0] {
            RenderBlock::Heading { level, inlines } => {
                assert_eq!(*level, 1);
                assert_eq!(inlines[0].plain(), "Title");
            }
            _ => panic!("heading expected"),
        }
        match &result.doc.blocks[2] {
            RenderBlock::List { ordered, items } => {
                assert!(!ordered);
                assert_eq!(items.len(), 2);
                assert_eq!(items[0][0].plain(), "one");
            }
            _ => panic!("list expected"),
        }
        assert!(result.text.contains("Title"));
        assert!(result.text.contains("quoted"));
    }

    #[test]
    fn escapes_text_in_output() {
        let result = sanitize_html("<p>1 &lt; 2 &amp; 3 &gt; 2</p>");
        assert!(result.html.contains("1 &lt; 2 &amp; 3 &gt; 2"));
        assert!(result.text.contains("1 < 2 & 3 > 2"));
    }

    #[test]
    fn malformed_html_degrades_gracefully() {
        let result = sanitize_html("<p>unclosed <b>bold <script>alert(1)");
        assert!(!result.html.contains("script"));
        assert!(result.text.contains("unclosed"));
    }

    #[test]
    fn plain_text_input_passes_through() {
        let result = sanitize_html("Just plain text\nwith two lines");
        assert!(result.text.contains("Just plain text"));
        assert!(!result.html.contains("<script"));
    }

    #[test]
    fn safe_link_url_checks_schemes() {
        assert!(safe_link_url("https://example.com"));
        assert!(safe_link_url("http://example.com"));
        assert!(safe_link_url("mailto:a@example.com"));
        assert!(!safe_link_url("javascript:alert(1)"));
        assert!(!safe_link_url("JaVaScRiPt:alert(1)"));
        assert!(!safe_link_url("data:text/html,x"));
        assert!(!safe_link_url("vbscript:x"));
        assert!(!safe_link_url("file:///etc/passwd"));
        assert!(!safe_link_url("  https://example.com\n.js"));
        assert!(!safe_link_url(""));
    }
}
