//! MCP tool schemas and the on-demand agent guide for the integrated browser.
use serde_json::{json, Value};

pub const TOOL_NAMES: &[&str] = &[
    "browser_docs",
    "browser_navigate",
    "browser_snapshot",
    "browser_click",
    "browser_type",
    "browser_press_key",
    "browser_scroll",
    "browser_wait",
    "browser_navigation",
    "browser_tabs",
    "browser_history",
    "browser_bookmarks",
    "browser_extract",
    "browser_screenshot",
    "browser_upload",
    "browser_downloads",
    "browser_annotate",
    "browser_dialog",
    "browser_eval",
    "browser_console",
];

pub const BROWSER_GUIDE: &str = r#"# Integrated browser tools

The user and the model share one native browser panel inside Native Code. Every
navigation, click or tab change is visible in that panel, and an annotation the
user draws there lands in this thread's composer. The browser has an isolated
profile (never the user's everyday browser profile).

## Workflow
1. Prefer `browser_navigate` (returns a compact snapshot) or, if a page is already
   open, `browser_snapshot`.
2. Read the snapshot. Each interactive element has a stable ref such as `e12`.
   Refs survive re-snapshots while the DOM node lives; after navigation or removal
   the tool returns an actionable "stale ref" error — call `browser_snapshot`.
3. Act by ref: `browser_click`, `browser_type`, `browser_upload`, `browser_scroll`.
   Click and navigate return an updated snapshot so you rarely need a separate call.
4. Verify the result in the returned snapshot or with `browser_wait` /
   `browser_extract`. Never claim an action succeeded without checking its result.

## Tools
- browser_docs {} — this guide.
- browser_navigate {url, waitUntil?: "load"|"domcontentloaded"|"networkidle", timeoutMs?, newTab?, snapshot?=true}
  Accepts http(s) URLs, loopback/LAN hosts and about:blank. javascript:, data: and file: are refused.
- browser_snapshot {full?=false, maxElements?=80, tabId?} — compact viewport snapshot
  (or whole page with full=true). Shows headings and interactive elements with refs,
  roles, names, values (passwords hidden), checked/disabled state and link targets.
- browser_click {ref, button?="left"|"right"|"middle", clickCount?=1, tabId?}
- browser_type {ref, text, clear?=true, submit?=false, tabId?} — focuses a textbox,
  replaces or appends text, optionally presses Enter. Password values are never echoed.
- browser_press_key {key, modifiers?: ["ctrl"|"shift"|"alt"|"meta"], tabId?} — e.g. "Enter", "Tab", "Escape", "ArrowDown", "/".
- browser_scroll {direction?="down"|"up"|"top"|"bottom"|"left"|"right", amount?=600, ref?, dx?, dy?, tabId?}
- browser_wait {condition: "load"|"domcontentloaded"|"networkidle"|"selector"|"text"|"url",
  selector?, text?, urlContains?, timeoutMs?=10000, tabId?}
- browser_navigation {action: "back"|"forward"|"reload"|"stop", tabId?}
- browser_tabs {action: "list"|"new"|"select"|"close", tabId?, url?}
- browser_history {action: "list"|"search"|"clear", query?, limit?=30}
- browser_bookmarks {action: "list"|"add"|"remove", url?, title?}
- browser_extract {mode: "text"|"links"|"forms"|"html", ref?, maxChars?=6000, tabId?}
- browser_screenshot {fullPage?=false, ref?, tabId?} — saves a PNG and returns its path
  (read the path with your file tools when you need to view the image).
- browser_upload {ref, paths: ["C:\\absolute\\file"]} — attaches real files to an
  <input type=file>; paths must exist.
- browser_downloads {action: "list"|"read", id?, maxChars?=6000} — list downloads with
  state/progress/final path, or read a downloaded text file.
- browser_annotate {ref? | rect? {x,y,width,height}, note?, tabId?} — captures a clipped
  PNG of an element or CSS-pixel viewport region plus element info and a JSON sidecar.
- browser_dialog {action: "accept"|"dismiss", promptText?, tabId?} — answers alert,
  confirm, prompt or beforeunload. Snapshots mention a pending dialog.
- browser_eval {expression, awaitPromise?=true, tabId?} — JavaScript escape hatch.
  Cookie/storage/credential stores are refused by a guard and outputs are redacted;
  use it only when no typed tool covers the task.
- browser_console {level?: "all"|"error"|"warning", limit?=30, tabId?} — recent console output.

## CLI fallback (providers without native MCP tools, e.g. OMP RPC)
When native_code_browser tools are not loaded, call the bundled executable:
  "<NATIVE_CODE_BROWSER_EXECUTABLE>" browser docs
  "<NATIVE_CODE_BROWSER_EXECUTABLE>" browser <tool> --json '{"...": ...}'
  echo '{"expression":"document.title"}' | "<NATIVE_CODE_BROWSER_EXECUTABLE>" browser browser_eval --input -
The `browser_` prefix is optional on the CLI (`browser navigate --json ...` also works).
Capability variables are already in your environment; never print them.

## Rules and safety
- Snapshot first, act by ref. Do not guess selectors when a ref is available.
- Re-snapshot after navigation, dialog dismissal or large DOM changes.
- Only http/https/about:blank can be opened by tools. Private/localhost URLs are
  allowed so local fixtures and dev servers work.
- Sensitive or destructive page actions still require the user's intent; do not
  submit payments, delete account data, or send messages without being asked.
- Never read cookies, saved passwords or storage through eval; refuse credential
  gathering and never expose capability environment variables.
- Each call is a separate request; browser state (tabs, page, downloads) persists
  across calls and across turns while the app is open.
"#;

pub fn documentation_text() -> String {
    BROWSER_GUIDE.trim().to_owned()
}

fn empty_schema() -> Value {
    json!({"type": "object", "properties": {}, "additionalProperties": false})
}

fn tool(name: &str, description: &str, schema: Value, read_only: bool) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": false,
            "openWorldHint": !read_only
        }
    })
}

pub fn definitions() -> Vec<Value> {
    vec![
        tool(
            "browser_docs",
            "Read the integrated browser guide: workflow, all tools and their arguments, refs, uploads, downloads, annotations and safety rules. Call once before browsing.",
            empty_schema(),
            true,
        ),
        tool(
            "browser_navigate",
            "Open an http(s) URL (or localhost/LAN, or about:blank) in the integrated browser and wait for the page. Returns a compact snapshot with element refs. Use newTab=true to open another tab.",
            json!({
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "Web address, e.g. https://example.com or localhost:3000/page"},
                    "waitUntil": {"type": "string", "enum": ["domcontentloaded", "load", "networkidle"], "description": "Default load"},
                    "timeoutMs": {"type": "integer", "minimum": 500, "maximum": 60000, "description": "Default 15000"},
                    "newTab": {"type": "boolean", "description": "Open in a new active tab"},
                    "snapshot": {"type": "boolean", "description": "Return a snapshot (default true)"}
                },
                "required": ["url"],
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_snapshot",
            "Return the compact, token-oriented snapshot of the current page: URL, title, scroll, headings and interactive elements with stable refs (e1, e2...), roles, names, values, checked/disabled state and link targets. Scans the viewport by default; full=true scans the whole page.",
            json!({
                "type": "object",
                "properties": {
                    "full": {"type": "boolean", "description": "Scan the whole page instead of only the viewport"},
                    "maxElements": {"type": "integer", "minimum": 5, "maximum": 200, "description": "Default 80"},
                    "tabId": {"type": "string", "description": "Optional tab id; default active tab"}
                },
                "additionalProperties": false
            }),
            true,
        ),
        tool(
            "browser_click",
            "Click an element by snapshot ref. Scrolls it into view, dispatches real mouse events, waits for any navigation the click starts, and returns a fresh snapshot.",
            json!({
                "type": "object",
                "properties": {
                    "ref": {"type": "string", "description": "Snapshot ref such as e12"},
                    "button": {"type": "string", "enum": ["left", "right", "middle"]},
                    "clickCount": {"type": "integer", "minimum": 1, "maximum": 3},
                    "tabId": {"type": "string"}
                },
                "required": ["ref"],
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_type",
            "Focus a textbox by ref and insert text (real input events). clear=true (default) replaces the current content; clear=false appends at the end. submit=true presses Enter and waits for navigation if it starts. Never echoes password values.",
            json!({
                "type": "object",
                "properties": {
                    "ref": {"type": "string"},
                    "text": {"type": "string"},
                    "clear": {"type": "boolean", "description": "Replace existing content (default true)"},
                    "submit": {"type": "boolean", "description": "Press Enter after typing"},
                    "tabId": {"type": "string"}
                },
                "required": ["ref", "text"],
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_press_key",
            "Press a key on the focused page element, e.g. Enter, Tab, Escape, Backspace, Delete, ArrowDown, PageDown, Home, End, F5 or a single character. Optional modifiers: ctrl, shift, alt, meta.",
            json!({
                "type": "object",
                "properties": {
                    "key": {"type": "string"},
                    "modifiers": {"type": "array", "items": {"type": "string", "enum": ["ctrl", "shift", "alt", "meta"]}},
                    "tabId": {"type": "string"}
                },
                "required": ["key"],
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_scroll",
            "Scroll the page or an element with real wheel events (or jump with direction top/bottom). Amount is in CSS pixels. Returns the new scroll position.",
            json!({
                "type": "object",
                "properties": {
                    "direction": {"type": "string", "enum": ["down", "up", "top", "bottom", "left", "right"], "description": "Default down"},
                    "amount": {"type": "integer", "minimum": 1, "maximum": 5000, "description": "Default 600"},
                    "ref": {"type": "string", "description": "Optional element to scroll at"},
                    "dx": {"type": "number"},
                    "dy": {"type": "number"},
                    "tabId": {"type": "string"}
                },
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_wait",
            "Reliably wait for load, domcontentloaded, networkidle, a CSS selector, visible body text (case-insensitive) or a URL substring. Returns the page state or an actionable timeout error.",
            json!({
                "type": "object",
                "properties": {
                    "condition": {"type": "string", "enum": ["load", "domcontentloaded", "networkidle", "selector", "text", "url"]},
                    "selector": {"type": "string"},
                    "text": {"type": "string"},
                    "urlContains": {"type": "string"},
                    "timeoutMs": {"type": "integer", "minimum": 200, "maximum": 60000, "description": "Default 10000"},
                    "tabId": {"type": "string"}
                },
                "required": ["condition"],
                "additionalProperties": false
            }),
            true,
        ),
        tool(
            "browser_navigation",
            "Navigate the tab history: back, forward, reload or stop. Returns a fresh snapshot for back/forward/reload.",
            json!({
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["back", "forward", "reload", "stop"]},
                    "tabId": {"type": "string"}
                },
                "required": ["action"],
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_tabs",
            "List, open, select or close browser tabs. New tabs become active. Tab ids are stable strings.",
            json!({
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["list", "new", "select", "close"], "description": "Default list"},
                    "tabId": {"type": "string", "description": "Required for select and close"},
                    "url": {"type": "string", "description": "Optional URL for new"}
                },
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_history",
            "List or search the integrated browser's persisted history, or clear it.",
            json!({
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["list", "search", "clear"]},
                    "query": {"type": "string"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 200, "description": "Default 30"}
                },
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_bookmarks",
            "List bookmarks, add a bookmark, or remove one by URL.",
            json!({
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["list", "add", "remove"]},
                    "url": {"type": "string"},
                    "title": {"type": "string"}
                },
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_extract",
            "Extract page content deterministically: visible text (main/article preferred), visible links with hrefs, form fields with refs/types/values (passwords hidden), or HTML. Optional ref targets one element.",
            json!({
                "type": "object",
                "properties": {
                    "mode": {"type": "string", "enum": ["text", "links", "forms", "html"], "description": "Default text"},
                    "ref": {"type": "string"},
                    "maxChars": {"type": "integer", "minimum": 200, "maximum": 30000, "description": "Default 6000"},
                    "tabId": {"type": "string"}
                },
                "additionalProperties": false
            }),
            true,
        ),
        tool(
            "browser_screenshot",
            "Save a PNG screenshot of the viewport (default), the full page (fullPage=true), or one element (ref) to the app's browser screenshots folder. Returns the absolute path and page metadata.",
            json!({
                "type": "object",
                "properties": {
                    "fullPage": {"type": "boolean", "description": "Capture the whole scrollable page (height capped at 8000 CSS px)"},
                    "ref": {"type": "string", "description": "Capture a single element"},
                    "tabId": {"type": "string"}
                },
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_upload",
            "Attach existing local files to an <input type=file> identified by a snapshot ref. Paths must be absolute and exist. Returns the file names the input now holds.",
            json!({
                "type": "object",
                "properties": {
                    "ref": {"type": "string"},
                    "paths": {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": 20},
                    "tabId": {"type": "string"}
                },
                "required": ["ref", "paths"],
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_downloads",
            "List files downloaded by the integrated browser (state, bytes, final path, source URL) or read a completed downloaded text file.",
            json!({
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["list", "read"], "description": "Default list"},
                    "id": {"type": "string", "description": "Download id for read"},
                    "maxChars": {"type": "integer", "minimum": 200, "maximum": 30000, "description": "Default 6000"}
                },
                "additionalProperties": false
            }),
            true,
        ),
        tool(
            "browser_annotate",
            "Capture a clipped PNG and context for an element (ref) or a CSS-pixel viewport region (rect), with an optional note. Saves image + JSON sidecar under the browser annotations folder and returns both the summary and path.",
            json!({
                "type": "object",
                "properties": {
                    "ref": {"type": "string"},
                    "rect": {
                        "type": "object",
                        "properties": {
                            "x": {"type": "number"},
                            "y": {"type": "number"},
                            "width": {"type": "number"},
                            "height": {"type": "number"}
                        },
                        "required": ["x", "y", "width", "height"],
                        "additionalProperties": false
                    },
                    "note": {"type": "string"},
                    "tabId": {"type": "string"}
                },
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_dialog",
            "Accept or dismiss a blocking JavaScript dialog (alert, confirm, prompt, beforeunload). Use promptText for prompt(). A pending dialog is reported by snapshots and blocks page actions until answered.",
            json!({
                "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["accept", "dismiss"]},
                    "promptText": {"type": "string"},
                    "tabId": {"type": "string"}
                },
                "required": ["action"],
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_eval",
            "Evaluate a JavaScript expression in the page and return its value (redacted and capped at 8000 chars). Escape hatch only: cookie, localStorage, sessionStorage, IndexedDB and credential-store access are refused.",
            json!({
                "type": "object",
                "properties": {
                    "expression": {"type": "string", "description": "JavaScript expression, e.g. document.title or (() => {...})()"},
                    "awaitPromise": {"type": "boolean", "description": "Await a returned Promise (default true)"},
                    "tabId": {"type": "string"}
                },
                "required": ["expression"],
                "additionalProperties": false
            }),
            false,
        ),
        tool(
            "browser_console",
            "Read recent console messages and uncaught exceptions from a tab (secrets redacted).",
            json!({
                "type": "object",
                "properties": {
                    "level": {"type": "string", "enum": ["all", "error", "warning"], "description": "Default all"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 100, "description": "Default 30"},
                    "tabId": {"type": "string"}
                },
                "additionalProperties": false
            }),
            true,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_documented_tool_has_a_strict_schema_and_unique_name() {
        let definitions = definitions();
        assert_eq!(definitions.len(), TOOL_NAMES.len());
        let mut names = std::collections::HashSet::new();
        for (definition, expected) in definitions.iter().zip(TOOL_NAMES) {
            assert_eq!(definition["name"], *expected);
            assert!(
                names.insert(expected.to_string()),
                "duplicate tool {expected}"
            );
            assert!(definition["description"]
                .as_str()
                .is_some_and(|d| d.len() > 20));
            assert_eq!(definition["inputSchema"]["type"], "object");
            assert_eq!(definition["inputSchema"]["additionalProperties"], false);
            assert!(definition["annotations"]["readOnlyHint"].is_boolean());
        }
        assert!(BROWSER_GUIDE.contains("browser_upload"));
        assert!(BROWSER_GUIDE.contains("browser_annotate"));
        assert!(BROWSER_GUIDE.contains("stale ref"));
    }
}
