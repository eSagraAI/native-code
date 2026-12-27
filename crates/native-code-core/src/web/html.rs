//! HTML → clean Markdown extraction for the built-in page reader.
//!
//! Parsing uses html5ever (the same browser-grade parser as the email pane),
//! then walks the DOM with a readability bias: `<main>`/`<article>` is
//! preferred over the full body when it carries enough text, and scripts,
//! styles, navigation, forms and embeds are dropped entirely. Links and image
//! sources are resolved against the final URL and limited to http(s), so no
//! raw HTML or unsafe scheme survives into tool output.
use html5ever::tendril::TendrilSink;
use html5ever::{parse_document, ParseOpts};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use std::sync::Arc;
use url::Url;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtractedPage {
    pub title: String,
    pub description: String,
    pub site_name: String,
    pub author: String,
    pub published: String,
    pub markdown: String,
    /// Visible characters of the clean markdown (without markup), useful to
    /// flag thin pages that likely need JavaScript or a login.
    pub word_count: usize,
}

/// Tags whose whole subtree never reaches the reader.
const DROP_TAGS: &[&str] = &[
    "script", "style", "noscript", "iframe", "frame", "frameset", "svg", "math", "canvas", "video",
    "audio", "source", "track", "object", "embed", "applet", "form", "input", "button", "select",
    "option", "optgroup", "textarea", "datalist", "template", "dialog", "menu", "menuitem", "link",
    "meta", "base", "title", "head", // Page chrome. Kept out of the readable body.
    "nav", "footer", "aside", "header",
];

/// Block-level tags that separate paragraphs.
const BLOCK_TAGS: &[&str] = &[
    "p",
    "div",
    "section",
    "article",
    "main",
    "figure",
    "figcaption",
    "details",
    "summary",
    "address",
    "center",
    "dl",
    "dt",
    "dd",
    "fieldset",
    "legend",
    "hgroup",
    "search",
];

fn tag_of(node: &Handle) -> Option<&str> {
    match &node.data {
        NodeData::Element { name, .. } => Some(name.local.as_ref()),
        _ => None,
    }
}

fn attr(node: &Handle, wanted: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else {
        return None;
    };
    attrs.borrow().iter().find_map(|attr| {
        let local: &str = attr.name.local.as_ref();
        if local.eq_ignore_ascii_case(wanted) {
            Some(attr.value.to_string())
        } else {
            None
        }
    })
}

fn own_text(node: &Handle) -> String {
    let mut out = String::new();
    fn walk(node: &Handle, out: &mut String) {
        for child in node.children.borrow().iter() {
            match &child.data {
                NodeData::Text { contents } => out.push_str(&contents.borrow()),
                NodeData::Element { name, .. } => {
                    let tag = name.local.as_ref();
                    if DROP_TAGS.contains(&tag) && !matches!(tag, "header" | "footer" | "aside") {
                        continue;
                    }
                    walk(child, out);
                }
                _ => {}
            }
        }
    }
    walk(node, &mut out);
    out
}

/// Finds elements with the given tag, depth-first.
fn find_tag(node: &Handle, tag: &str, out: &mut Vec<Handle>) {
    for child in node.children.borrow().iter() {
        if tag_of(child) == Some(tag) {
            out.push(child.clone());
        }
        find_tag(child, tag, out);
    }
}

fn find_meta(node: &Handle, doc: &mut DocMeta) {
    if doc.title.is_empty() {
        if let Some(title) = find_first_title(node) {
            doc.title = collapse_inline(&title);
        }
    }
    let mut stack: Vec<Handle> = node.children.borrow().iter().cloned().collect();
    while let Some(current) = stack.pop() {
        if let NodeData::Element { name, .. } = &current.data {
            let tag: &str = name.local.as_ref();
            match tag {
                "title" if doc.title.is_empty() => {
                    doc.title = collapse_inline(&own_text(&current));
                }
                "meta" => {
                    let key = attr(&current, "name")
                        .or_else(|| attr(&current, "property"))
                        .or_else(|| attr(&current, "itemprop"))
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let content = attr(&current, "content").unwrap_or_default();
                    let content = collapse_inline(&content);
                    if content.is_empty() {
                        continue;
                    }
                    match key.as_str() {
                        "description" | "og:description" | "twitter:description"
                            if doc.description.is_empty() =>
                        {
                            doc.description = content;
                        }
                        "og:site_name" | "application-name" if doc.site_name.is_empty() => {
                            doc.site_name = content;
                        }
                        "author" | "article:author" | "twitter:creator"
                            if doc.author.is_empty() =>
                        {
                            doc.author = content;
                        }
                        "article:published_time"
                        | "og:published_time"
                        | "datepublished"
                        | "date"
                        | "pubdate"
                            if doc.published.is_empty() =>
                        {
                            doc.published = content;
                        }
                        _ => {}
                    }
                }
                "html" if doc.lang.is_empty() => {
                    doc.lang = attr(&current, "lang").unwrap_or_default();
                }
                _ => {}
            }
        }
        for child in current.children.borrow().iter() {
            stack.push(child.clone());
        }
    }
}

fn find_first_title(node: &Handle) -> Option<String> {
    let mut stack: Vec<Handle> = node.children.borrow().iter().cloned().collect();
    while let Some(current) = stack.pop() {
        if tag_of(&current) == Some("title") {
            let text = own_text(&current);
            if !text.trim().is_empty() {
                return Some(text);
            }
        }
        for child in current.children.borrow().iter() {
            stack.push(child.clone());
        }
    }
    None
}

#[derive(Default)]
struct DocMeta {
    title: String,
    description: String,
    site_name: String,
    author: String,
    published: String,
    lang: String,
}

struct Converter<'a> {
    base: Option<&'a Url>,
    in_pre: bool,
    in_link: bool,
}

impl<'a> Converter<'a> {
    fn resolve(&self, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
            return None;
        }
        if trimmed.starts_with('#') {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("javascript:")
            || lower.starts_with("data:")
            || lower.starts_with("blob:")
            || lower.starts_with("file:")
            || lower.starts_with("vbscript:")
        {
            return None;
        }
        let parsed = match self.base {
            Some(base) => base.join(trimmed).ok()?,
            None => Url::parse(trimmed).ok()?,
        };
        if !matches!(parsed.scheme(), "http" | "https") {
            return None;
        }
        Some(parsed.to_string())
    }

    fn children(&mut self, node: &Handle) -> String {
        let mut out = String::new();
        let children: Vec<Handle> = node.children.borrow().iter().cloned().collect();
        for child in children {
            out.push_str(&self.node(&child));
        }
        out
    }

    fn node(&mut self, node: &Handle) -> String {
        match &node.data {
            NodeData::Text { contents } => {
                let raw = contents.borrow().to_string();
                if self.in_pre {
                    raw.replace('\u{a0}', " ")
                } else {
                    collapse_inline(&raw)
                }
            }
            NodeData::Element { name, .. } => {
                let local: &str = name.local.as_ref();
                let tag = local.to_ascii_lowercase();
                if DROP_TAGS.contains(&tag.as_str()) {
                    return String::new();
                }
                match tag.as_str() {
                    "br" => "\n".into(),
                    "hr" => "\n\n---\n\n".into(),
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        let level = (tag.as_bytes()[1] - b'0') as usize;
                        let inner = collapse_inline(&self.children(node));
                        if inner.is_empty() {
                            String::new()
                        } else {
                            format!("\n\n{} {}\n\n", "#".repeat(level), inner)
                        }
                    }
                    "ul" | "ol" => format!("\n{}\n", self.list(node, 0, tag == "ol")),
                    "li" => {
                        let inner = collapse_block_inline(&self.children(node));
                        format!("\n- {inner}\n")
                    }
                    "blockquote" => {
                        let inner = self.children(node);
                        let quoted = inner
                            .lines()
                            .map(|line| {
                                if line.trim().is_empty() {
                                    ">".to_owned()
                                } else {
                                    format!("> {}", line.trim_end())
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        format!("\n\n{}\n\n", quoted.trim_matches('\n'))
                    }
                    "pre" => {
                        let previous = self.in_pre;
                        self.in_pre = true;
                        let text = own_text(node);
                        self.in_pre = previous;
                        let text = text.trim_matches('\n');
                        if text.trim().is_empty() {
                            return String::new();
                        }
                        let mut fence = "```".to_string();
                        while text.contains(&fence) {
                            fence.push('`');
                        }
                        let language = attr(node, "class")
                            .and_then(|class| {
                                class
                                    .split_whitespace()
                                    .find_map(|part| part.strip_prefix("language-"))
                                    .map(str::to_owned)
                            })
                            .or_else(|| {
                                node.children
                                    .borrow()
                                    .iter()
                                    .find(|child| tag_of(child) == Some("code"))
                                    .and_then(|code| attr(code, "class"))
                                    .and_then(|class| {
                                        class
                                            .split_whitespace()
                                            .find_map(|part| part.strip_prefix("language-"))
                                            .map(str::to_owned)
                                    })
                            })
                            .unwrap_or_default();
                        let language: String = language
                            .chars()
                            .filter(|ch| {
                                ch.is_ascii_alphanumeric() || matches!(ch, '+' | '#' | '_' | '-')
                            })
                            .take(24)
                            .collect();
                        format!("\n\n{fence}{language}\n{text}\n{fence}\n\n")
                    }
                    "code" => {
                        let text = own_text(node);
                        if text.is_empty() {
                            return String::new();
                        }
                        let mut ticks = 1usize;
                        let mut run = 0usize;
                        for ch in text.chars() {
                            if ch == '`' {
                                run += 1;
                                ticks = ticks.max(run + 1);
                            } else {
                                run = 0;
                            }
                        }
                        let delimiter = "`".repeat(ticks);
                        let pad = text.starts_with('`') || text.ends_with('`');
                        if pad {
                            format!("{delimiter} {text} {delimiter}")
                        } else {
                            format!("{delimiter}{text}{delimiter}")
                        }
                    }
                    "strong" | "b" => {
                        let inner = self.children(node);
                        wrap_inline(&inner, "**")
                    }
                    "em" | "i" => {
                        let inner = self.children(node);
                        wrap_inline(&inner, "*")
                    }
                    "del" | "s" | "strike" => {
                        let inner = self.children(node);
                        wrap_inline(&inner, "~~")
                    }
                    "a" => {
                        let inner = collapse_inline(&self.children(node));
                        let href = attr(node, "href").and_then(|href| self.resolve(&href));
                        match (href, self.in_link) {
                            (Some(url), false) if !inner.is_empty() => {
                                if inner == url {
                                    format!("<{url}>")
                                } else {
                                    format!("[{}]({url})", escape_link_text(&inner))
                                }
                            }
                            (Some(url), false) => format!("<{url}>"),
                            _ => inner,
                        }
                    }
                    "img" => {
                        let alt = attr(node, "alt").unwrap_or_default();
                        let alt = collapse_inline(&alt);
                        match attr(node, "src").and_then(|src| self.resolve(&src)) {
                            Some(url) if !alt.is_empty() => format!("![{alt}]({url})"),
                            Some(_) => String::new(),
                            None if !alt.is_empty() => alt,
                            None => String::new(),
                        }
                    }
                    "table" => format!("\n\n{}\n\n", self.table(node)),
                    "tr" => {
                        let inner = self.children(node);
                        format!("\n{inner}\n")
                    }
                    "td" | "th" => {
                        let inner = collapse_inline(&self.children(node));
                        format!(" {inner} ")
                    }
                    "dt" => {
                        let inner = collapse_inline(&self.children(node));
                        format!("\n**{inner}**\n")
                    }
                    "dd" => format!("\n{}\n", collapse_inline(&self.children(node))),
                    "sup" | "sub" => self.children(node),
                    _ if BLOCK_TAGS.contains(&tag.as_str()) => {
                        let inner = self.children(node);
                        format!("\n\n{inner}\n\n")
                    }
                    _ => self.children(node),
                }
            }
            _ => String::new(),
        }
    }

    fn list(&mut self, node: &Handle, depth: usize, ordered: bool) -> String {
        let depth = depth.min(6);
        let indent = "  ".repeat(depth);
        let mut out = String::new();
        let mut number = 0usize;
        for child in node.children.borrow().iter() {
            match tag_of(child) {
                Some("li") => {
                    number += 1;
                    let marker = if ordered {
                        format!("{number}.")
                    } else {
                        "-".to_owned()
                    };
                    let mut inline = String::new();
                    let mut nested = Vec::new();
                    for part in child.children.borrow().iter() {
                        match tag_of(part) {
                            Some("ul") | Some("ol") => nested.push(part.clone()),
                            _ => inline.push_str(&self.node(part)),
                        }
                    }
                    let inline = collapse_block_inline(&inline);
                    if !inline.is_empty() {
                        out.push_str(&format!("{indent}{marker} {inline}\n"));
                    }
                    for sub in nested {
                        let ordered_sub = tag_of(&sub) == Some("ol");
                        out.push_str(&self.list(&sub, depth + 1, ordered_sub));
                    }
                }
                Some("ul") | Some("ol") => {
                    let ordered_sub = tag_of(child) == Some("ol");
                    out.push_str(&self.list(child, depth + 1, ordered_sub));
                }
                _ => {
                    let text = collapse_inline(&self.node(child));
                    if !text.is_empty() {
                        out.push_str(&format!("{indent}{text}\n"));
                    }
                }
            }
        }
        out.trim_end_matches('\n').to_owned()
    }

    fn table(&mut self, node: &Handle) -> String {
        let mut rows: Vec<Vec<String>> = Vec::new();
        collect_rows(
            node,
            &mut rows,
            &mut |cell_node, converter| collapse_inline(&converter.children(cell_node)),
            self,
        );
        rows.retain(|row| row.iter().any(|cell| !cell.is_empty()));
        if rows.is_empty() {
            return String::new();
        }
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0).min(12);
        if columns == 0 {
            return String::new();
        }
        let mut out = String::new();
        for (index, row) in rows.iter().enumerate() {
            let mut cells: Vec<String> = row
                .iter()
                .take(columns)
                .map(|cell| cell.replace('|', "\\|"))
                .collect();
            while cells.len() < columns {
                cells.push(String::new());
            }
            out.push_str(&format!("| {} |\n", cells.join(" | ")));
            if index == 0 {
                out.push_str(&format!(
                    "| {} |\n",
                    std::iter::repeat_n("---", columns)
                        .collect::<Vec<_>>()
                        .join(" | ")
                ));
            }
        }
        out.trim_end_matches('\n').to_owned()
    }
}

fn collect_rows(
    node: &Handle,
    rows: &mut Vec<Vec<String>>,
    render: &mut dyn FnMut(&Handle, &mut Converter<'_>) -> String,
    converter: &mut Converter<'_>,
) {
    for child in node.children.borrow().iter() {
        match tag_of(child) {
            Some("tr") => {
                let mut cells = Vec::new();
                for cell in child.children.borrow().iter() {
                    if matches!(tag_of(cell), Some("td") | Some("th")) {
                        cells.push(render(cell, converter));
                    }
                }
                rows.push(cells);
            }
            Some("thead") | Some("tbody") | Some("tfoot") => {
                collect_rows(child, rows, render, converter);
            }
            _ => {}
        }
    }
}

fn wrap_inline(inner: &str, marker: &str) -> String {
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let leading = inner.len() - inner.trim_start().len();
    let trailing = inner.len() - inner.trim_end().len();
    let leading_space = &inner[..leading];
    let trailing_space = &inner[inner.len() - trailing..];
    format!("{leading_space}{marker}{trimmed}{marker}{trailing_space}")
}

fn escape_link_text(text: &str) -> String {
    text.replace(']', "\\]")
}

/// Collapses every run of Unicode whitespace into a single space and trims.
pub fn collapse_inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() || ch == '\u{a0}' || ch == '\u{200b}' || ch == '\u{feff}' {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
    }
    out
}

/// Collapses inline whitespace while keeping intentional line breaks.
fn collapse_block_inline(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = collapse_inline(line);
        if !line.is_empty() || lines.last().is_some_and(|prev| !prev.is_empty()) {
            lines.push(line);
        }
    }
    lines.join("\n").trim().to_owned()
}

fn node_text(node: &Handle) -> String {
    fn walk(node: &Handle, out: &mut String) {
        for child in node.children.borrow().iter() {
            match &child.data {
                NodeData::Text { contents } => out.push_str(&contents.borrow()),
                NodeData::Element { name, .. } => {
                    let tag = name.local.as_ref();
                    if DROP_TAGS.contains(&tag) {
                        continue;
                    }
                    if tag == "br" {
                        out.push(' ');
                    } else {
                        walk(child, out);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = String::new();
    walk(node, &mut out);
    out
}

/// Extracts the readable part of an HTML document. Never fails: malformed
/// markup is repaired by html5ever and an unparseable page degrades to
/// collapsed plain text.
pub fn extract(html: &str, base_url: Option<&Url>) -> ExtractedPage {
    let dom = parse_document(RcDom::default(), ParseOpts::default()).one(html);
    let mut meta = DocMeta::default();
    find_meta(&dom.document, &mut meta);

    let mut bodies = Vec::new();
    find_tag(&dom.document, "body", &mut bodies);
    let body = bodies.into_iter().next();

    let mut mains = Vec::new();
    find_tag(&dom.document, "main", &mut mains);
    let mut articles = Vec::new();
    find_tag(&dom.document, "article", &mut articles);
    // Prefer the article/main with the most text; fall back to <body>.
    let mut candidates: Vec<&Handle> = Vec::new();
    candidates.extend(mains.iter());
    candidates.extend(articles.iter());
    let best = candidates
        .into_iter()
        .filter(|node| {
            // Ignore small teaser <article> cards on list pages.
            raw_text_len(node) > 180
        })
        .max_by_key(|node| raw_text_len(node));

    let mut markdown = String::new();
    if let Some(node) = best.or(body.as_ref()) {
        let mut converter = Converter {
            base: base_url,
            in_pre: false,
            in_link: false,
        };
        markdown = cleanup_markdown(&converter.children(node));
    }
    if markdown.is_empty() {
        // Last resort: the entire document as plain text.
        markdown = cleanup_markdown(&collapse_inline(&node_text(&dom.document)));
    }
    if meta.title.is_empty() {
        // Fall back to the first heading in the markdown.
        meta.title = markdown
            .lines()
            .find_map(|line| line.strip_prefix("# ").map(|title| title.trim().to_owned()))
            .unwrap_or_default();
    }
    let word_count = markdown
        .split_whitespace()
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .count();
    ExtractedPage {
        title: meta.title,
        description: meta.description,
        site_name: meta.site_name,
        author: meta.author,
        published: meta.published,
        markdown,
        word_count,
    }
}

fn raw_text_len(node: &Handle) -> usize {
    node_text(node)
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .count()
}

/// Strips all markup from an HTML fragment (snippets, titles) into collapsed
/// plain text.
pub fn strip_html(fragment: &str) -> String {
    if !fragment.contains('<') && !fragment.contains('&') {
        return collapse_inline(fragment);
    }
    let dom = parse_document(RcDom::default(), ParseOpts::default()).one(fragment);
    collapse_inline(&node_text(&dom.document))
}

/// Normalizes blank lines and trailing spaces without touching fenced code.
pub fn cleanup_markdown(text: &str) -> String {
    let mut out = String::new();
    let mut in_fence: Option<String> = None;
    let mut blank_run = 0usize;
    for line in text.replace("\r\n", "\n").replace('\r', "\n").lines() {
        let trimmed_end = line.trim_end();
        let trimmed = trimmed_end.trim_start();
        if let Some(fence) = &in_fence {
            out.push_str(trimmed_end);
            out.push('\n');
            if trimmed.starts_with(fence.as_str())
                && trimmed
                    .chars()
                    .all(|ch| ch == fence.chars().next().unwrap_or('`'))
            {
                in_fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            let fence: String = trimmed.chars().take_while(|ch| *ch == '`').collect();
            if fence.len() >= 3 {
                out.push_str(trimmed_end);
                out.push('\n');
                in_fence = Some(fence);
                blank_run = 0;
                continue;
            }
        }
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !out.is_empty() {
                out.push('\n');
            }
            continue;
        }
        blank_run = 0;
        out.push_str(trimmed_end);
        out.push('\n');
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    out.trim().to_owned()
}

/// Plain-text rendering of a Markdown string, for snippets and previews.
#[cfg(test)]
pub fn markdown_to_text(markdown: &str) -> String {
    let mut out = String::new();
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            continue;
        }
        let cleaned = trimmed.trim_start_matches('#').trim();
        let cleaned = cleaned.trim_start_matches("> ").trim();
        let cleaned = cleaned
            .strip_prefix("- ")
            .or_else(|| {
                let digits = cleaned.chars().take_while(char::is_ascii_digit).count();
                if digits > 0 && cleaned[digits..].starts_with(". ") {
                    Some(&cleaned[digits + 2..])
                } else {
                    None
                }
            })
            .unwrap_or(cleaned);
        if !cleaned.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(cleaned);
        }
    }
    out
}

/// Truncates by Unicode scalar values at line boundaries when possible.
/// Returns `(text, truncated)`.
#[cfg(test)]
pub fn truncate(text: &str, offset: usize, max_chars: usize) -> (String, bool) {
    let max_chars = max_chars.max(1);
    if offset >= max_chars {
        return (String::new(), true);
    }
    let total = text.chars().count();
    let start = offset;
    let end = start.saturating_add(max_chars).min(total);
    let slice: String = text.chars().skip(start).take(end - start).collect();
    let truncated = end < total || start > 0;
    if !truncated {
        return (text.to_owned(), false);
    }
    // Cut at the last newline when that keeps most of the window.
    if let Some(position) = slice.rfind('\n') {
        let cut_chars = slice[..position].chars().count();
        if cut_chars > max_chars / 2 {
            return (slice[..position].trim_end().to_owned(), true);
        }
    }
    (slice.trim_end().to_owned(), true)
}

/// Type alias kept local so the DOM handles above stay readable.
#[allow(dead_code)]
type Node = Arc<NodeData>;
