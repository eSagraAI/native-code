//! DOM observation and page helpers executed through `Runtime.evaluate`.
//!
//! The snapshot is intentionally small and deterministic: one line per visible
//! viewport control or heading, with refs kept stable across snapshots by a
//! page-side `WeakMap`. Actions resolve those refs through `window.__ncRefs`.
use super::util::one_line;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SNAPSHOT_DEFAULT_MAX: usize = 80;
pub const SNAPSHOT_HARD_MAX: usize = 200;

/// Page-side snapshot builder. Receives `(full, maxElements)`.
pub const SNAPSHOT_JS: &str = r#"function(full, max) {
  const refs = window.__ncRefs || (window.__ncRefs = Object.create(null));
  for (const key of Object.keys(refs)) delete refs[key];
  const ids = window.__ncRefIds || (window.__ncRefIds = new WeakMap());
  let nextRef = window.__ncRefNext || 1;
  const clean = (text, maxLen) => String(text == null ? '' : text).replace(/\s+/g, ' ').trim().slice(0, maxLen || 80);
  const visible = (el) => {
    if (!(el instanceof Element)) return false;
    if (el.getAttribute('aria-hidden') === 'true') return false;
    const style = getComputedStyle(el);
    if (style.display === 'none' || style.visibility === 'hidden' || style.visibility === 'collapse') return false;
    if (parseFloat(style.opacity || '1') === 0) return false;
    const rect = el.getBoundingClientRect();
    return rect.width >= 1 && rect.height >= 1;
  };
  const inViewport = (el) => {
    const rect = el.getBoundingClientRect();
    return rect.bottom > 0 && rect.right > 0 && rect.top < window.innerHeight && rect.left < window.innerWidth;
  };
  const cleanText = (node) => clean(node ? (node.innerText || node.textContent || '') : '', 160);
  const labelOf = (el, role) => {
    const aria = el.getAttribute('aria-label');
    if (aria && clean(aria)) return clean(aria);
    const labelledBy = el.getAttribute('aria-labelledby');
    if (labelledBy) {
      const text = labelledBy.split(/\s+/).map(id => { const n = document.getElementById(id); return n ? (n.innerText || n.textContent || '') : ''; }).join(' ');
      if (clean(text)) return clean(text);
    }
    if (el.labels && el.labels.length) {
      const text = Array.from(el.labels).map(l => l.innerText || l.textContent || '').join(' ');
      if (clean(text)) return clean(text);
    }
    if (el.getAttribute('placeholder')) return clean(el.getAttribute('placeholder'), 60);
    const tag = el.tagName.toLowerCase();
    if (tag === 'input') {
      const type = (el.type || 'text').toLowerCase();
      if (['submit', 'button', 'reset'].includes(type) && clean(el.value)) return clean(el.value, 60);
      if (type === 'image' && clean(el.alt)) return clean(el.alt, 60);
      if (type === 'file') return clean(el.getAttribute('title') || el.getAttribute('name') || 'Choose file', 60);
      return '';
    }
    if (tag === 'textarea' || tag === 'select' || tag === 'option') return '';
    const text = cleanText(el);
    if (text) return text;
    const img = el.querySelector && el.querySelector('img[alt]');
    if (img && clean(img.getAttribute('alt'))) return clean(img.getAttribute('alt'), 60);
    const title = el.getAttribute('title');
    if (title && clean(title)) return clean(title, 60);
    return clean(el.getAttribute('name') || el.id || '', 60);
  };
  const roleOf = (el) => {
    const explicit = (el.getAttribute('role') || '').trim().split(/\s+/)[0].toLowerCase();
    if (explicit) return explicit;
    const tag = el.tagName.toLowerCase();
    if (tag === 'a') return el.hasAttribute('href') ? 'link' : 'button';
    if (tag === 'button' || tag === 'summary') return 'button';
    if (tag === 'textarea') return 'textbox';
    if (tag === 'select') return 'combobox';
    if (tag === 'option') return 'option';
    if (tag === 'input') {
      const type = (el.type || 'text').toLowerCase();
      switch (type) {
        case 'file': return 'file-input';
        case 'checkbox': return 'checkbox';
        case 'radio': return 'radio';
        case 'submit': case 'button': case 'reset': case 'image': return 'button';
        case 'search': return 'searchbox';
        case 'range': return 'slider';
        case 'number': return 'spinbutton';
        default: return 'textbox';
      }
    }
    if (el.isContentEditable) return 'textbox';
    return 'generic';
  };
  const interactiveRoles = new Set(['button','link','textbox','searchbox','checkbox','radio','combobox','listbox','option','menuitem','menuitemcheckbox','menuitemradio','tab','switch','slider','spinbutton','treeitem','file-input']);
  const selector = 'h1,h2,h3,[role="heading"],a[href],button,input:not([type="hidden"]),select,textarea,summary,[contenteditable=""],[contenteditable="true"],[role],[onclick],[tabindex]:not([tabindex="-1"])';
  const all = document.querySelectorAll(selector);
  const seen = new Set();
  const candidates = [];
  for (const el of all) {
    if (seen.has(el)) continue;
    seen.add(el);
    const tag = el.tagName.toLowerCase();
    const role = roleOf(el);
    const heading = /^h[1-3]$/.test(tag) || role === 'heading';
    if (heading) { candidates.push({el, heading: true, role}); continue; }
    if (tag === 'input' && (el.type || '').toLowerCase() === 'hidden') continue;
    if (tag === 'a' && !el.hasAttribute('href') && !el.hasAttribute('role') && !el.hasAttribute('onclick')) continue;
    const focusable = el.tabIndex >= 0;
    if (!interactiveRoles.has(role) && !el.isContentEditable && !el.hasAttribute('onclick') && !(focusable && el.hasAttribute('tabindex'))) continue;
    candidates.push({el, heading: false, role});
  }
  const items = [];
  let total = 0;
  let viewportCount = 0;
  let headings = 0;
  for (const candidate of candidates) {
    const el = candidate.el;
    if (!visible(el)) continue;
    if (!inViewport(el)) {
      if (!full) continue;
    } else {
      viewportCount++;
    }
    if (candidate.heading) {
      const text = cleanText(el);
      if (!text || headings >= 24) continue;
      headings++;
      const level = parseInt(el.getAttribute('aria-level') || (el.tagName.match(/^H([1-3])$/i) || [0, 0])[1] || '2', 10) || 2;
      items.push({kind: 'heading', role: 'heading', name: text.slice(0, 100), level, tag: el.tagName.toLowerCase()});
      continue;
    }
    total++;
    if (items.length >= max) continue;
    let ref = ids.get(el);
    if (!ref) { ref = 'e' + nextRef; nextRef++; ids.set(el, ref); }
    refs[ref] = el;
    const role = candidate.role;
    const tag = el.tagName.toLowerCase();
    const item = {kind: 'element', ref, role, tag, name: labelOf(el, role)};
    const disabled = !!el.disabled || el.getAttribute('aria-disabled') === 'true';
    if (disabled) item.disabled = true;
    if (role === 'checkbox' || role === 'radio' || role === 'switch') {
      item.checked = !!(el.checked || el.getAttribute('aria-checked') === 'true');
    }
    if (role === 'link' && el.href) item.href = String(el.href).slice(0, 180);
    if (role === 'textbox' || role === 'searchbox' || role === 'spinbutton' || role === 'combobox' || role === 'slider') {
      const type = (el.type || '').toLowerCase();
      if (type !== 'password') {
        let value = '';
        if (tag === 'select') {
          value = Array.from(el.selectedOptions || []).map(o => o.textContent || o.value).join(', ');
        } else if (el.isContentEditable) {
          value = el.innerText || '';
        } else if (el.value != null) {
          value = el.value;
        }
        value = clean(value, 70);
        if (value) item.value = value;
      } else {
        item.secret = true;
      }
    }
    if (role === 'file-input') {
      item.fileCount = el.files ? el.files.length : 0;
    }
    items.push(item);
  }
  window.__ncRefNext = nextRef;
  window.__ncRefs = refs;
  const dialogNote = document.querySelector('dialog[open]') ? cleanText(document.querySelector('dialog[open]')).slice(0, 120) : '';
  return {
    url: location.href,
    title: document.title,
    scrollX: Math.round(window.scrollX || 0),
    scrollY: Math.round(window.scrollY || 0),
    scrollHeight: Math.max(document.documentElement.scrollHeight || 0, document.body ? document.body.scrollHeight : 0),
    viewportWidth: window.innerWidth,
    viewportHeight: window.innerHeight,
    items,
    total,
    viewportCount,
    truncated: total > items.filter(i => i.kind === 'element').length,
    full: !!full,
    openDialogText: dialogNote
  };
}"#;

/// Shared info builder for refs, annotation targets and the inspector.
pub const ELEMENT_INFO_JS: &str = r#"function(el, scroll) {
  if (!el || !el.isConnected) return {error: 'stale'};
  if (scroll) {
    try { el.scrollIntoView({block: 'center', inline: 'center', behavior: 'instant'}); } catch (_) { el.scrollIntoView(); }
  }
  const rect = el.getBoundingClientRect();
  const clean = (text, maxLen) => String(text == null ? '' : text).replace(/\s+/g, ' ').trim().slice(0, maxLen || 200);
  const tag = el.tagName.toLowerCase();
  const type = (el.getAttribute('type') || '').toLowerCase();
  const selectorParts = [];
  let node = el;
  for (let depth = 0; node && node.nodeType === 1 && depth < 4; depth++) {
    let part = node.tagName.toLowerCase();
    if (node.id) { part += '#' + node.id.replace(/[^A-Za-z0-9_-]/g, '\\$&'); selectorParts.unshift(part); break; }
    const name = node.getAttribute('name');
    if (name) part += '[name="' + name.replace(/"/g, '\\"') + '"]';
    const parent = node.parentElement;
    if (parent) {
      const same = Array.from(parent.children).filter(c => c.tagName === node.tagName);
      if (same.length > 1) part += ':nth-of-type(' + (same.indexOf(node) + 1) + ')';
    }
    selectorParts.unshift(part);
    node = parent;
  }
  const attrs = [];
  for (const attr of Array.from(el.attributes || []).slice(0, 24)) {
    let value = attr.value;
    if (attr.name === 'value' && type === 'password') value = '[redacted]';
    attrs.push({name: attr.name, value: clean(value, 120)});
  }
  const isPassword = type === 'password';
  const value = isPassword ? null : (el.isContentEditable ? clean(el.innerText, 200) : (el.value != null ? clean(el.value, 200) : null));
  return {
    tag,
    role: (el.getAttribute('role') || '').toLowerCase() || null,
    type: type || null,
    id: el.id || null,
    name: clean(el.getAttribute('name') || el.getAttribute('aria-label') || el.getAttribute('placeholder') || '', 120) || null,
    text: clean(el.innerText || el.textContent || el.getAttribute('alt') || '', 300),
    value: (value === '' ? null : value),
    rect: {x: Math.round(rect.left * 10) / 10, y: Math.round(rect.top * 10) / 10, width: Math.round(rect.width * 10) / 10, height: Math.round(rect.height * 10) / 10},
    center: {x: Math.round((rect.left + rect.width / 2) * 10) / 10, y: Math.round((rect.top + rect.height / 2) * 10) / 10},
    selector: selectorParts.join(' > '),
    attributes: attrs,
    outerHTML: clean(el.outerHTML, 900),
    editable: !!(el.isContentEditable || tag === 'textarea' || (tag === 'input' && !['button','submit','reset','checkbox','radio','file','image','range','color'].includes(type))),
    disabled: !!el.disabled || el.getAttribute('aria-disabled') === 'true',
    href: el.href ? String(el.href) : null
  };
}"#;

pub fn snapshot_expression(full: bool, max: usize) -> String {
    let max = max.clamp(10, SNAPSHOT_HARD_MAX);
    format!("({SNAPSHOT_JS})({full}, {max})")
}

pub fn resolve_expression(reference: &str, scroll: bool) -> Result<String, String> {
    if !super::util::valid_ref(reference) {
        return Err(format!("Invalid ref {reference:?}; expected e1, e2, ..."));
    }
    let literal = serde_json::to_string(reference).map_err(|e| e.to_string())?;
    Ok(format!(
        "(() => {{ const el = (window.__ncRefs || {{}})[{literal}]; if (!el || !el.isConnected) return {{error:'stale'}}; return ({ELEMENT_INFO_JS})(el, {scroll}); }})()"
    ))
}

pub fn element_at_point_expression(x: f64, y: f64) -> String {
    format!(
        "(() => {{ const el = document.elementFromPoint({x}, {y}); if (!el) return {{error:'empty'}}; return ({ELEMENT_INFO_JS})(el, false); }})()"
    )
}

pub fn focus_ref_expression(reference: &str, clear: bool) -> Result<String, String> {
    if !super::util::valid_ref(reference) {
        return Err(format!("Invalid ref {reference:?}; expected e1, e2, ..."));
    }
    let literal = serde_json::to_string(reference).map_err(|e| e.to_string())?;
    Ok(format!(
        r#"(() => {{
  const el = (window.__ncRefs || {{}})[{literal}];
  if (!el || !el.isConnected) return {{error:'stale'}};
  el.scrollIntoView({{block:'center', inline:'center', behavior:'instant'}});
  const tag = el.tagName.toLowerCase();
  const type = (el.getAttribute('type') || '').toLowerCase();
  const editable = el.isContentEditable || tag === 'textarea' || (tag === 'input' && !['button','submit','reset','checkbox','radio','file','image','range','color'].includes(type));
  if (!editable) return {{error:'not-editable', tag, type, role: el.getAttribute('role') || ''}};
  el.focus({{preventScroll:true}});
  if (el.isContentEditable) {{
    const range = document.createRange();
    range.selectNodeContents(el);
    const sel = window.getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
    if (!{clear}) {{
      range.collapse(false);
      sel.removeAllRanges();
      sel.addRange(range);
    }}
  }} else if (typeof el.setSelectionRange === 'function') {{
    if ({clear}) el.select();
    else {{ try {{ el.setSelectionRange(el.value.length, el.value.length); }} catch (_) {{}} }}
  }} else if ({clear}) {{
    el.value = '';
  }}
  return {{ok:true, editable:true}};
}})()"#
    ))
}

pub fn find_expression(query: &str, forward: bool, match_case: bool) -> String {
    let q = serde_json::to_string(query).unwrap_or_else(|_| "\"\"".into());
    format!(
        "(() => {{ if (!{q}) return false; return window.find({q}, {match_case}, {backwards}, true, false, false); }})()",
        backwards = !forward
    )
}

pub fn text_extract_expression(
    reference: Option<&str>,
    max_chars: usize,
) -> Result<String, String> {
    let max_chars = max_chars.clamp(200, 40_000);
    let root = match reference {
        Some(reference) => {
            if !super::util::valid_ref(reference) {
                return Err(format!("Invalid ref {reference:?}; expected e1, e2, ..."));
            }
            let literal = serde_json::to_string(reference).unwrap();
            format!(
                "(() => {{ const el = (window.__ncRefs || {{}})[{literal}]; if (!el || !el.isConnected) return null; return el.innerText || el.textContent || ''; }})()"
            )
        }
        None => "(() => { const main = document.querySelector('main, article, [role=\"main\"]'); const el = main || document.body; return el ? (el.innerText || el.textContent || '') : ''; })()".to_owned(),
    };
    Ok(format!(
        "(() => {{ const raw = {root}; const text = String(raw == null ? '' : raw); const capped = text.length > {max_chars} ? text.slice(0, {max_chars}) + '\\n…[truncated]' : text; return {{text: capped, truncated: text.length > {max_chars}, length: text.length}}; }})()"
    ))
}

pub fn links_extract_expression() -> &'static str {
    r#"(() => {
  const out = [];
  const seen = new Set();
  for (const a of document.querySelectorAll('a[href]')) {
    const style = getComputedStyle(a);
    if (style.display === 'none' || style.visibility === 'hidden') continue;
    const rect = a.getBoundingClientRect();
    if (rect.width < 1 || rect.height < 1) continue;
    const href = String(a.href);
    if (!href || seen.has(href)) continue;
    seen.add(href);
    const text = String(a.innerText || a.getAttribute('aria-label') || a.getAttribute('title') || '').replace(/\s+/g, ' ').trim().slice(0, 120);
    out.push({text, href: href.slice(0, 300)});
    if (out.length >= 150) break;
  }
  return out;
})()"#
}

pub fn forms_extract_expression() -> &'static str {
    r#"(() => {
  const clean = (text, maxLen) => String(text == null ? '' : text).replace(/\s+/g, ' ').trim().slice(0, maxLen || 80);
  const refs = window.__ncRefs || {};
  const refFor = (el) => { for (const key of Object.keys(refs)) if (refs[key] === el) return key; return null; };
  const fields = [];
  for (const el of document.querySelectorAll('input, select, textarea, [contenteditable=""], [contenteditable="true"]')) {
    const tag = el.tagName.toLowerCase();
    const type = (el.getAttribute('type') || '').toLowerCase();
    if (tag === 'input' && type === 'hidden') continue;
    const style = getComputedStyle(el);
    if (style.display === 'none' || style.visibility === 'hidden') continue;
    let label = el.getAttribute('aria-label') || el.getAttribute('placeholder') || el.getAttribute('name') || el.id || '';
    if (!label && el.labels && el.labels.length) label = Array.from(el.labels).map(l => l.innerText || l.textContent || '').join(' ');
    const field = {
      ref: refFor(el),
      tag,
      type: type || null,
      name: label ? clean(label, 80) : null,
      required: !!el.required || el.getAttribute('aria-required') === 'true',
      disabled: !!el.disabled,
    };
    if (type === 'password') field.secret = true;
    else if (tag === 'select') field.value = clean(Array.from(el.selectedOptions || []).map(o => o.textContent || o.value).join(', '), 100) || null;
    else if (el.isContentEditable) field.value = clean(el.innerText, 100) || null;
    else if (type === 'checkbox' || type === 'radio') field.checked = !!el.checked;
    else if (el.value != null) field.value = clean(el.value, 100) || null;
    if (field.ref || field.name) fields.push(field);
    if (fields.length >= 120) break;
  }
  return fields;
})()"#
}

pub fn html_extract_expression(
    reference: Option<&str>,
    max_chars: usize,
) -> Result<String, String> {
    let max_chars = max_chars.clamp(200, 60_000);
    let root = match reference {
        Some(reference) => {
            if !super::util::valid_ref(reference) {
                return Err(format!("Invalid ref {reference:?}; expected e1, e2, ..."));
            }
            let literal = serde_json::to_string(reference).unwrap();
            format!(
                "(() => {{ const el = (window.__ncRefs || {{}})[{literal}]; return el && el.isConnected ? el.outerHTML : null; }})()"
            )
        }
        None => "document.documentElement ? document.documentElement.outerHTML : ''".to_owned(),
    };
    Ok(format!(
        "(() => {{ const raw = {root}; const text = String(raw == null ? '' : raw); return {{html: text.slice(0, {max_chars}), truncated: text.length > {max_chars}, length: text.length}}; }})()"
    ))
}

/// Expression that returns the `<input type=file>` under a viewport point, or
/// null. Evaluate with `returnByValue: false` to receive its `objectId`.
pub fn file_input_at_point_expression(x: f64, y: f64) -> String {
    format!(
        "(() => {{ const el = document.elementFromPoint({x}, {y}); return el && el.closest ? el.closest('input[type=file]') : null; }})()"
    )
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct RawItem {
    pub kind: String,
    #[serde(default)]
    pub reference: Option<String>,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub href: Option<String>,
    #[serde(default)]
    pub checked: Option<bool>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub secret: bool,
    #[serde(default)]
    pub level: Option<u8>,
    #[serde(default, rename = "fileCount")]
    pub file_count: Option<usize>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct RawSnapshot {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, rename = "scrollX")]
    pub scroll_x: i64,
    #[serde(default, rename = "scrollY")]
    pub scroll_y: i64,
    #[serde(default, rename = "scrollHeight")]
    pub scroll_height: i64,
    #[serde(default, rename = "viewportWidth")]
    pub viewport_width: i64,
    #[serde(default, rename = "viewportHeight")]
    pub viewport_height: i64,
    #[serde(default)]
    pub items: Vec<RawItem>,
    #[serde(default)]
    pub total: usize,
    #[serde(default, rename = "viewportCount")]
    pub viewport_count: usize,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub full: bool,
}

pub fn parse_snapshot(value: &Value) -> Result<RawSnapshot, String> {
    // The page returns camelCase keys, while RawItem's Rust field is `ref`.
    let mut normalized = value.clone();
    if let Some(items) = normalized.get_mut("items").and_then(Value::as_array_mut) {
        for item in items {
            if let Some(object) = item.as_object_mut() {
                if let Some(reference) = object.remove("ref") {
                    object.insert("reference".into(), reference);
                }
            }
        }
    }
    serde_json::from_value(normalized).map_err(|e| format!("Invalid snapshot payload: {e}"))
}

/// Renders the compact, deterministic text representation models consume.
pub fn format_snapshot(raw: &RawSnapshot, dialog: Option<&str>) -> String {
    let mut out = String::new();
    out.push_str(&format!("URL: {}\n", raw.url));
    out.push_str(&format!(
        "Title: {}\n",
        if raw.title.is_empty() {
            "(untitled)"
        } else {
            &raw.title
        }
    ));
    out.push_str(&format!(
        "Viewport: {}x{} | Scroll: {}/{} px\n",
        raw.viewport_width,
        raw.viewport_height,
        raw.scroll_y.max(0),
        raw.scroll_height.max(0)
    ));
    if let Some(dialog) = dialog {
        out.push_str(&format!("Dialog: {dialog} (waiting; use browser_dialog)\n"));
    }
    let shown = raw
        .items
        .iter()
        .filter(|item| item.kind == "element")
        .count();
    let scope = if raw.full { "full page" } else { "viewport" };
    out.push_str(&format!(
        "Elements: {shown}/{} interactive ({scope})\n",
        raw.total.max(shown)
    ));
    let mut count = 0usize;
    for item in &raw.items {
        count += 1;
        if item.kind == "heading" {
            let level = item.level.unwrap_or(2).clamp(1, 6);
            out.push_str(&format!(
                "heading[h{level}] \"{}\"\n",
                one_line(&item.name, 110)
            ));
            continue;
        }
        let reference = item.reference.as_deref().unwrap_or("e?");
        let role = if item.role.is_empty() {
            "element"
        } else {
            &item.role
        };
        let name = if item.name.is_empty() {
            String::new()
        } else {
            format!(" \"{}\"", one_line(&item.name, 90).replace('"', "\\\""))
        };
        let mut extras = Vec::new();
        if item.secret {
            extras.push("value=<hidden>".to_owned());
        } else if let Some(value) = &item.value {
            extras.push(format!(
                "value=\"{}\"",
                one_line(value, 70).replace('"', "\\\"")
            ));
        }
        if let Some(checked) = item.checked {
            extras.push(if checked {
                "checked".into()
            } else {
                "unchecked".into()
            });
        }
        if let Some(count) = item.file_count {
            extras.push(format!("{count} files"));
        }
        if item.disabled {
            extras.push("disabled".into());
        }
        if let Some(href) = &item.href {
            extras.push(format!("-> {}", one_line(href, 150)));
        }
        out.push_str(&format!("{reference} {role}{name}"));
        if !extras.is_empty() {
            out.push_str(" [");
            out.push_str(&extras.join(", "));
            out.push(']');
        }
        out.push('\n');
    }
    if count == 0 {
        out.push_str("(no interactive elements or headings in this scope; use browser_extract for text or full=true)\n");
    }
    if raw.truncated {
        if raw.full {
            out.push_str(&format!(
                "(showing the first {} interactive elements; use browser_extract or scroll for more)\n",
                shown
            ));
        } else {
            out.push_str(&format!(
                "({} interactive elements in the viewport; scroll or call browser_snapshot with full=true for the whole page)\n",
                raw.viewport_count.max(shown)
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        json!({
            "url": "https://example.com/login",
            "title": "Sign in",
            "scrollX": 0, "scrollY": 120, "scrollHeight": 1600,
            "viewportWidth": 900, "viewportHeight": 620,
            "total": 4, "viewportCount": 3, "truncated": true, "full": false,
            "items": [
                {"kind":"heading","role":"heading","name":"Welcome back","level":1,"tag":"h1"},
                {"kind":"element","ref":"e1","role":"textbox","tag":"input","name":"Email","value":"ada@example.com"},
                {"kind":"element","ref":"e2","role":"textbox","tag":"input","name":"Password","secret":true},
                {"kind":"element","ref":"e4","role":"button","tag":"button","name":"Sign in","disabled":true}
            ]
        })
    }

    #[test]
    fn parses_page_payload_and_formats_compact_deterministic_lines() {
        let raw = parse_snapshot(&fixture()).unwrap();
        let text = format_snapshot(&raw, None);
        assert_eq!(
            text,
            "URL: https://example.com/login\n\
Title: Sign in\n\
Viewport: 900x620 | Scroll: 120/1600 px\n\
Elements: 3/4 interactive (viewport)\n\
heading[h1] \"Welcome back\"\n\
e1 textbox \"Email\" [value=\"ada@example.com\"]\n\
e2 textbox \"Password\" [value=<hidden>]\n\
e4 button \"Sign in\" [disabled]\n\
(3 interactive elements in the viewport; scroll or call browser_snapshot with full=true for the whole page)\n"
        );
        let with_dialog = format_snapshot(&raw, Some("alert \"Saved\""));
        assert!(with_dialog.contains("Dialog: alert \"Saved\" (waiting; use browser_dialog)"));
    }

    #[test]
    fn full_snapshot_formatting_uses_whole_page_scope() {
        let mut raw = parse_snapshot(&fixture()).unwrap();
        raw.full = true;
        raw.truncated = false;
        assert!(format_snapshot(&raw, None).contains("Elements: 3/4 interactive (full page)"));
        raw.items.clear();
        raw.truncated = false;
        assert!(format_snapshot(&raw, None).contains("no interactive elements"));
    }

    #[test]
    fn expressions_validate_refs_and_embed_safe_literals() {
        assert!(resolve_expression("e12", true).unwrap().contains("\"e12\""));
        assert!(resolve_expression("e1;alert(1)", true).is_err());
        assert!(focus_ref_expression("e3", true)
            .unwrap()
            .contains("el.select()"));
        assert!(text_extract_expression(Some("nope"), 1000).is_err());
        assert!(html_extract_expression(Some("e2"), 1000)
            .unwrap()
            .contains("\"e2\""));
        assert!(find_expression("a\"b", true, false).contains("\"a\\\"b\""));
        assert!(snapshot_expression(true, 9999).ends_with("(true, 200)"));
        assert!(file_input_at_point_expression(10.0, 20.0).contains("closest('input[type=file]')"));
    }
}
