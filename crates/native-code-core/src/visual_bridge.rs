//! Ephemeral, session-scoped publication of native visuals. No user MCP settings
//! are changed. Stable provider capabilities can publish only during a live turn.
use crate::artifacts::{self, ArtifactDraft};
use crate::visual::{self, VisualDocument};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

const MAX_WIRE_BYTES: usize = 1_048_576;
const MAX_SOURCE_BYTES: usize = visual::MAX_SOURCE_BYTES;
const ENV_ENDPOINT: &str = "NATIVE_CODE_VISUAL_ENDPOINT";
const ENV_TOKEN: &str = "NATIVE_CODE_VISUAL_TOKEN";
const ENV_SESSION: &str = "NATIVE_CODE_VISUAL_SESSION";
const ENV_EXECUTABLE: &str = "NATIVE_CODE_VISUAL_EXECUTABLE";

/// Loaded through visual_docs or the CLI only when authoring a visual. Keep the
/// SDK out of ordinary prompts, server instructions and tool descriptions; only
/// the short USAGE trigger is part of the system prompt.
const DOCUMENTATION: &str = r#"Native session visuals
Use visual_check to validate a visual, then visual_show to publish it into this
conversation. They accept {source}; visual_show also accepts {title?,id?}.
The source is a JavaScript function body with a `visual` SDK. Always return a render function. Use closure state for interactions. Example:
const state = visual.state({count: 0});
return () => visual.column([
  visual.text('Counter', {size: 'title'}),
  visual.stat('Count', String(state.count)),
  visual.button('Add', () => { state.count += 1; })
], {gap: 12});

Answers that tell a story: publish one small visual per idea (a single chart,
a stat row, a gauge) rather than one dashboard holding everything. Each
visual_show returns an embed line such as ![Deploys per week](visual:deploys).
Write your final reply as prose and put each embed line on its own line
directly after the sentence it supports, so text and visuals alternate. The
title becomes the caption; do not restate what the visual already shows.
Visuals you never place appear above your reply. Choose short, readable ids.

Native components:
visual.column(children,{gap?}), row(children,{gap?}), grid(children,{columns?,gap?})
visual.card(children,{gap?}) groups a chart or stats on a raised panel.
visual.section(title,children,{gap?}) titled group; collapsible(label,children,{open?,gap?})
is a disclosure the user opens in the view.
visual.text(text,{size?,color?})
visual.markdown(text) renders a bounded Markdown subset (headings, emphasis,
inline code, lists, quotes); keep it short.
visual.stat(label,value,{detail?,delta?,trend?,better?,color?}): delta is a signed
change such as '+12.4%'; trend is an array of numbers drawn as a sparkline;
better:'lower' colors a falling delta as good (latency, errors, cost).
visual.sparkline(values,{label?,color?}) is a bare trend line.
visual.table(columns,rows,{sortable?,filterable?}): sortable headers and a
filter field are drawn by the app; sorting never leaves the view.
visual.chart('bar'|'stacked-bar'|'line'|'area',[{label,values,color?}],{labels?,height?})
A single-series bar chart labels its latest bar; give each series its own color.
visual.scatter([{label,points:[[x,y],...],color?}],{height?}) for correlated data.
visual.gauge(label,value,{min?,max?,unit?,color?}) for a reading against a range.
visual.donut([{label,value,color?}],{label?,value?}) for parts of a whole;
label and value are written in the middle (default: the total).
visual.heatmap(rows,{rows?,columns?,color?}): rows is an array of equal-length
number arrays, such as weekdays by weeks; labels are optional.
visual.progress(label,value,{max?,detail?,color?})
visual.timeline([{title,detail?,time?,color?}]) for chronological events.
visual.flow([{id,label,color?}],[{from,to,label?}],{height?}) for boxed
diagrams; the app lays the nodes out in layers.
visual.image('data:image/png;base64,...',{alt?,width?,height?}) for small
embedded pictures; remote URLs are rejected.
visual.mockup('app'|'browser'|'mobile'|'terminal',children,{title?,gap?}) frames
children as an app window, browser, phone or terminal; visual.terminal(lines,{title?})
is the quick form for terminal output.
visual.diff(before,after) renders a line diff of two texts.
visual.button(label,onClick,{disabled?}), toggle(label,value,onChange)
visual.checkbox(label,value,onChange), radio(label,options,selectedIndex,onChange)
visual.slider(label,value,min,max,onChange,{step?}), tabs(labels,selected,onChange)
visual.input(label,value,onChange,{placeholder?}), select(label,options,selectedIndex,onChange)
Input handlers receive a string (up to 4096 bytes); select handlers receive an index.
Select and input labels are not shown: make options and placeholders self-explanatory.
visual.send(label,text,onClick?) asks the user to confirm sending text to this
conversation as a follow-up message; the app shows a confirmation first and
never sends without it. Use it for forms and "apply these settings" actions.
visual.canvas(shapes,{width?,height?})
Canvas shapes: visual.rect(x,y,w,h,{color?}), circle(x,y,r,{color?}),
line(x1,y1,x2,y2,{color?,width?}), polyline([[x,y],...],{color?,width?}),
label(x,y,text,{color?}): x is the left edge of the text and y is its baseline.
visual.scene(objects,{width?,height?,camera?})
Scene objects: visual.object({kind:'box'|'sphere'|'cylinder'|'cone'|'plane'},
{position:[x,y,z],rotation:[x,y,z],scale:[x,y,z],color:'accent'}).
Custom geometry: {kind:'mesh',vertices:[[x,y,z],...],indices:[[a,b,c],...]}
or {kind:'line',points:[[x,y,z],...],width:1}. Rotations are radians.
Camera: {eye:[5,4,6],target:[0,0,0],fov:45}. Use controls and state to change
geometry or camera; every handler rerenders. State is local to this visual.

Style is inherited from the app. Use semantic colors only: ink, muted, faint,
accent, positive, negative, warning, series1 through series6. Text sizes are
caption, small, body, subtitle, title, hero. Choose clear labels and restrained
headings, use row/column/grid layouts, and allow the host width to determine
layout. Use gaps around 8–16 and chart/canvas/scene heights around 220–360.
Do not draw custom buttons, simulate a whole webpage, add a page background, or
hardcode font families or CSS. Native controls and the app theme own those styles.
Include units, chart legends, readable labels, and useful empty states. Keep
supporting prose in the conversation.
The sandbox has no DOM, network, files, timers, imports, or external libraries.
No HTML, SVG markup, or shader code. Source is limited to 64 KiB; keep
scripts compact. Check validates execution, the initial component tree, and representative controls;
it returns a compact summary (node and handler counts, component kinds), not the
tree, and does not capture a screenshot. Fix errors before publishing. Set a concise
title for the published visual. Never expose capability environment variables.

Updating and removing: visual_show with an id replaces what the chat shows for
that id (the newest publication wins), and visual_update requires the id.
visual_remove with an id stops every publication of it from rendering. Reuse
requestId only to retry an uncertain call, never for a new publication.
User choices inside a visual (control state) are remembered per conversation
and restored when the transcript reloads.

Default explanation layer: prefer a concise native visual whenever you explain
architecture, a comparison/trade-off, steps/process, data/trends/breakdown,
a plan, a decision, task status, a diagram, table, timeline or an interactive
choice/calculator/form. Put the embed line next to the supporting prose; do
not answer rich explanations with text alone. Use interactive controls
(button, radio, select, tabs, slider, input, checkbox and visual.send) so
choices and forms return a confirmed answer to the conversation. Keep each
visual focused, use semantic colors/type sizes, and never use HTML or a webview.
"#;

/// The system-prompt rule for when to reach for a visual or artifact. GenUI is
/// the default explanation layer, not an opt-in for charts only; the SDK
/// reference stays behind visual_docs so ordinary prompts stay compact.
const USAGE: &str = "### Native visuals (default explanation layer)\n\nBy default, explain with native GenUI visuals whenever an answer involves architecture, comparisons/trade-offs, steps or processes, data/trends/breakdowns, plans, decisions, task status, diagrams, tables, timelines, or interactive calculators/forms/widgets. Publish a concise visual alongside supporting prose instead of answering only in text; only trivial chat or single-fact replies should stay prose. Read `visual_docs` once, then validate with `visual_check` and publish with `visual_show` (reuse `id` with `visual_update` for live state). A visual can include buttons, selects, inputs, sliders, checkboxes and `visual.send` forms whose confirmed choices come back to you as the user's next message. Never start a server, open a browser, write an HTML file or use a webview; everything is native and safe. If the user asks for a chart, diagram or visualizer, always use these tools.";

/// Usage guidance for a provider that received the visual MCP server. Claude
/// Code may defer MCP tools behind ToolSearch, so it is told how to load them.
pub fn instructions(environment: &HashMap<String, String>, deferred: bool) -> Option<String> {
    configured(environment).then(|| {
        if deferred {
            format!("{USAGE}\n\n{}\n\nThe native_code_visual tools (including artifact_docs, artifact_publish and artifact_update) may be deferred: load them with ToolSearch before you call them.", artifacts::USAGE)
        } else {
            format!("{USAGE}\n\n{}", artifacts::USAGE)
        }
    })
}

/// The explicit composer command requires a publication even when the ordinary
/// automatic trigger would leave the answer in prose. Keep the SDK on demand.
pub fn requested_prompt(request: &str) -> String {
    let request = if request.trim().is_empty() {
        "Visualize the current topic using the conversation so far."
    } else {
        request
    };
    format!(
        "Create and publish at least one native inline visual in this conversation during this turn. The user invoked the visualization command, so a visual is required even if you would normally answer only in prose.\n\n\
         Read `visual_docs`, build the visual, run `visual_check`, fix any errors, and call `visual_show` before finishing. The native_code_visual MCP tools may be deferred; load them with ToolSearch if needed. If these tools are unavailable, use the executable in NATIVE_CODE_VISUAL_EXECUTABLE: run `\"$NATIVE_CODE_VISUAL_EXECUTABLE\" visual docs`, write the JavaScript source to a file, then run `\"$NATIVE_CODE_VISUAL_EXECUTABLE\" visual check --input FILE` and `\"$NATIVE_CODE_VISUAL_EXECUTABLE\" visual show --input FILE --title TITLE`.\n\n\
         Use the native visual SDK, never a server, browser or HTML file. Include the embed line returned by visual_show in your reply, alongside concise supporting prose. If publication fails, explain the failure; do not claim a visual was shown. Never print capability environment variables.\n\n\
         User request:\n{request}"
    )
}

/// Claude permission rule that pre-approves every visual tool. Publishing
/// only affects this conversation, so read-only and plan turns may use it.
pub const CLAUDE_ALLOWED_TOOLS: &str = "mcp__native_code_visual";

#[derive(Serialize, Deserialize)]
struct Wire {
    session: i64,
    token: String,
    request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    document: Option<VisualDocument>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    artifact: Option<ArtifactDraft>,
}

pub struct Publication {
    /// One of `document` or `artifact` is set by the bridge.
    pub document: Option<VisualDocument>,
    pub artifact: Option<ArtifactDraft>,
    pub reply: mpsc::Sender<Result<Value, String>>,
    generation: u64,
}

struct ActiveTurn {
    generation: u64,
    send: mpsc::SyncSender<Publication>,
    publications: usize,
}

struct SessionCapability {
    token: String,
    generation: u64,
    active: Option<ActiveTurn>,
    receipts: HashMap<String, (String, Option<Value>)>,
}

struct Hub {
    endpoint: String,
    sessions: Mutex<HashMap<i64, SessionCapability>>,
}

/// One process-owned listener serves stable session capabilities. Only the
/// currently attached turn receiver can accept a publication.
fn hub() -> Result<Arc<Hub>, String> {
    static HUB: OnceLock<Mutex<Option<Arc<Hub>>>> = OnceLock::new();
    let mut slot = HUB
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| "Visual bridge unavailable")?;
    if let Some(hub) = &*slot {
        return Ok(hub.clone());
    }
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let endpoint = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .to_string();
    let hub = Arc::new(Hub {
        endpoint,
        sessions: Mutex::new(HashMap::new()),
    });
    let owner = hub.clone();
    let connections = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                break;
            };
            if connections.fetch_add(1, Ordering::Relaxed) >= 16 {
                connections.fetch_sub(1, Ordering::Relaxed);
                continue;
            }
            let owner = owner.clone();
            let connections = connections.clone();
            std::thread::spawn(move || {
                let _ = serve(stream, &owner);
                connections.fetch_sub(1, Ordering::Relaxed);
            });
        }
    });
    *slot = Some(hub.clone());
    Ok(hub)
}

pub struct Server {
    hub: Arc<Hub>,
    token: String,
    session: i64,
    generation: u64,
    publications: mpsc::Receiver<Publication>,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Ok(mut sessions) = self.hub.sessions.lock() {
            if let Some(session) = sessions.get_mut(&self.session) {
                if session.generation == self.generation {
                    session.active = None;
                }
            }
        }
    }
}

impl Server {
    pub fn start(session: i64) -> Result<Self, String> {
        let hub = hub()?;
        let (send, publications) = mpsc::sync_channel(16);
        let (token, generation) = {
            let mut sessions = hub
                .sessions
                .lock()
                .map_err(|_| "Visual session unavailable")?;
            let capability = sessions
                .entry(session)
                .or_insert_with(|| SessionCapability {
                    token: format!(
                        "{:032x}{:032x}",
                        rand::random::<u128>(),
                        rand::random::<u128>()
                    ),
                    generation: 0,
                    active: None,
                    receipts: HashMap::new(),
                });
            if capability.active.is_some() {
                return Err("A visual session turn is already active".into());
            }
            capability.generation = capability.generation.wrapping_add(1);
            capability.active = Some(ActiveTurn {
                generation: capability.generation,
                send,
                publications: 0,
            });
            (capability.token.clone(), capability.generation)
        };
        Ok(Self {
            hub,
            token,
            session,
            generation,
            publications,
        })
    }

    pub fn environment(&self, executable: &std::path::Path) -> HashMap<String, String> {
        HashMap::from([
            (ENV_ENDPOINT.into(), self.hub.endpoint.clone()),
            (ENV_TOKEN.into(), self.token.clone()),
            (ENV_SESSION.into(), self.session.to_string()),
            (
                ENV_EXECUTABLE.into(),
                executable.to_string_lossy().into_owned(),
            ),
        ])
    }

    pub fn drain(&self) -> Vec<Publication> {
        self.publications
            .try_iter()
            .filter_map(|publication| {
                if publication.generation == self.generation
                    && active_generation(&self.hub, self.session) == Some(self.generation)
                {
                    Some(publication)
                } else {
                    let _ = publication
                        .reply
                        .send(Err("The session turn has ended".into()));
                    None
                }
            })
            .collect()
    }
}

fn valid_document(document: &VisualDocument) -> Result<(), String> {
    if document.id.is_empty()
        || document.id.len() > 96
        || !document
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Err(
            "Visual id must be 1–96 ASCII letters, numbers, underscores, or hyphens".into(),
        );
    }
    // A tombstone only carries its id; it removes earlier publications.
    if document.removed {
        return Ok(());
    }
    if document.source.len() > MAX_SOURCE_BYTES {
        return Err("Visual source exceeds 64 KiB".into());
    }
    if document.title.chars().count() > 160 {
        return Err("Visual title exceeds 160 characters".into());
    }
    document.validate()?;
    visual::check(&document.source)?;
    Ok(())
}

/// Validate an artifact publication before it reaches a live turn. Kind-specific
/// body checks run against the store's final record; this catches shape errors
/// while the agent is still waiting on the request.
fn valid_artifact(draft: &ArtifactDraft) -> Result<(), String> {
    if let Some(id) = draft.id.as_deref() {
        artifacts::validate_id(id)?;
    }
    if let Some(title) = draft.title.as_deref() {
        artifacts::normalize_title(title)?;
    }
    if let Some(summary) = draft.summary.as_deref() {
        artifacts::normalize_summary(summary)?;
    }
    if let Some(language) = draft.language.as_deref() {
        artifacts::normalize_language(language)?;
    }
    let creating = draft.id.is_none();
    if creating {
        let kind = draft
            .kind
            .ok_or("Provide kind: document, code, mermaid, visual or image")?;
        draft
            .title
            .as_deref()
            .ok_or("Provide a title for a new artifact")?;
        let body = draft
            .body
            .as_deref()
            .ok_or("Provide body content for a new artifact")?;
        let body = artifacts::normalize_body(body);
        artifacts::validate_body(kind, &body)?;
    } else {
        if !draft.has_update() {
            return Err("Supply title, summary, body or streaming to update an artifact".into());
        }
        if let Some(body) = draft.body.as_deref() {
            let body = artifacts::normalize_body(body);
            let kind = draft
                .kind
                .unwrap_or(crate::artifacts::ArtifactKind::Document);
            if draft.kind.is_some() {
                artifacts::validate_body(kind, &body)?;
            } else if body.trim().is_empty() {
                return Err("Provide non-empty body content".into());
            } else if body.len() > artifacts::MAX_BODY {
                return Err(format!(
                    "Artifact body exceeds {} KiB",
                    artifacts::MAX_BODY / 1024
                ));
            }
        }
    }
    if draft.kind.is_none() && creating {
        return Err("Provide kind: document, code, mermaid, visual or image".into());
    }
    Ok(())
}

fn active_generation(hub: &Hub, session: i64) -> Option<u64> {
    hub.sessions
        .lock()
        .ok()?
        .get(&session)?
        .active
        .as_ref()
        .map(|active| active.generation)
}

fn serve(mut stream: TcpStream, hub: &Hub) -> Result<(), String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new((&stream).take((MAX_WIRE_BYTES + 1) as u64))
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.len() > MAX_WIRE_BYTES || !line.ends_with('\n') {
        return Err("Invalid publication request".into());
    }
    let wire: Wire = serde_json::from_str(&line).map_err(|_| "Invalid publication request")?;
    // Authenticate and capture the active generation before executing source.
    let generation = {
        let sessions = hub
            .sessions
            .lock()
            .map_err(|_| "Session capability unavailable")?;
        let capability = sessions
            .get(&wire.session)
            .ok_or("Invalid session capability")?;
        let secret = &capability.token;
        let equal = wire.token.len() == secret.len()
            && wire
                .token
                .bytes()
                .zip(secret.bytes())
                .fold(0u8, |diff, (a, b)| diff | a ^ b)
                == 0;
        if !equal {
            return Err("Invalid session capability".into());
        }
        capability.active.as_ref().map(|active| active.generation)
    };
    let response = (|| -> Result<Value, String> {
        if wire.request_id.is_empty() || wire.request_id.len() > 128 {
            return Err("Invalid request id".into());
        }
        let signature = Sha256::digest(
            serde_json::to_vec(&(&wire.document, &wire.artifact)).map_err(|e| e.to_string())?,
        )
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
        {
            let sessions = hub
                .sessions
                .lock()
                .map_err(|_| "Session capability unavailable")?;
            let capability = sessions
                .get(&wire.session)
                .ok_or("Invalid session capability")?;
            if let Some((previous, result)) = capability.receipts.get(&wire.request_id) {
                if previous != &signature {
                    return Err("Request id already used for another publication".into());
                }
                return result.clone().ok_or_else(|| {
                    "Publication is still in progress; retry the same request id".into()
                });
            }
        }
        let generation = generation.ok_or("Publication requires an active session turn")?;
        match (&wire.document, &wire.artifact) {
            (Some(document), None) => valid_document(document)?,
            (None, Some(artifact)) => valid_artifact(artifact)?,
            _ => return Err("Invalid publication payload".into()),
        }
        let (reply, result) = mpsc::channel();
        let session_id = wire.session;
        let request_id = wire.request_id.clone();
        let (document, artifact) = (wire.document, wire.artifact);
        {
            let mut sessions = hub
                .sessions
                .lock()
                .map_err(|_| "Session capability unavailable")?;
            let capability = sessions
                .get_mut(&session_id)
                .ok_or("Invalid session capability")?;
            let active = capability
                .active
                .as_mut()
                .filter(|active| active.generation == generation)
                .ok_or("The session turn has ended")?;
            // A concurrent retry may have reserved this request during validation.
            if capability.receipts.contains_key(&request_id) {
                return Err("Publication is in progress; retry the same request id".into());
            }
            if active.publications >= 64 {
                return Err("This turn has reached its publication limit".into());
            }
            // Bound remembered receipts across a long-lived session. Pending
            // requests are never evicted; older settled receipt ids may expire.
            if capability.receipts.len() >= 512 {
                let expired = capability
                    .receipts
                    .iter()
                    .find(|(_, (_, receipt))| receipt.is_some())
                    .map(|(key, _)| key.clone());
                if let Some(expired) = expired {
                    capability.receipts.remove(&expired);
                } else {
                    return Err("Publication receipt capacity reached".into());
                }
            }
            active
                .send
                .try_send(Publication {
                    document,
                    artifact,
                    reply,
                    generation,
                })
                .map_err(|_| "Publication queue unavailable")?;
            active.publications += 1;
            capability
                .receipts
                .insert(request_id.clone(), (signature, None));
        }
        let started = Instant::now();
        let result = loop {
            if active_generation(hub, session_id) != Some(generation) {
                break Err("The session turn has ended".into());
            }
            match result.recv_timeout(Duration::from_millis(25)) {
                Ok(result) => {
                    if active_generation(hub, session_id) != Some(generation) {
                        break Err("The session turn has ended".into());
                    }
                    break result;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break Err("Publication was not saved".into());
                }
                Err(mpsc::RecvTimeoutError::Timeout)
                    if started.elapsed() < Duration::from_secs(30) => {}
                Err(_) => break Err("Publication timed out".into()),
            }
        };
        let value = match result {
            Ok(value) => json!({"ok":true,"result":value,"requestId":request_id}),
            Err(error) => json!({"ok":false,"error":error,"requestId":request_id}),
        };
        if let Ok(mut sessions) = hub.sessions.lock() {
            if let Some(capability) = sessions.get_mut(&session_id) {
                if let Some((_, receipt)) = capability.receipts.get_mut(&request_id) {
                    *receipt = Some(value.clone());
                }
            }
        }
        Ok(value)
    })()
    .unwrap_or_else(|error| json!({"ok":false,"error":error,"requestId":wire.request_id}));
    writeln!(stream, "{response}").map_err(|e| e.to_string())
}

/// Local validation never requires an active session capability. The reply is
/// a compact summary of the tree, never the whole spec.
pub fn check(source: &str) -> Result<Value, String> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err("Visual source exceeds 64 KiB".into());
    }
    let tree = visual::check(source)?;
    Ok(json!({"ok":true,"summary":visual::summarize(&tree)}))
}

fn publication_capability(
    environment: &HashMap<String, String>,
) -> Result<(SocketAddr, i64, String), String> {
    let get = |key: &str| {
        environment
            .get(key)
            .ok_or("Publication requires a running Native Code session")
    };
    let endpoint: SocketAddr = get(ENV_ENDPOINT)?
        .parse()
        .map_err(|_| "Invalid publication endpoint")?;
    if !endpoint.ip().is_loopback() {
        return Err("Publication endpoint must be loopback".into());
    }
    let session = get(ENV_SESSION)?
        .parse()
        .map_err(|_| "Invalid publication session")?;
    Ok((endpoint, session, get(ENV_TOKEN)?.clone()))
}

fn exchange(endpoint: SocketAddr, wire: &Wire) -> Result<Value, String> {
    let mut stream =
        TcpStream::connect_timeout(&endpoint, Duration::from_secs(3)).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(35)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    writeln!(
        stream,
        "{}",
        serde_json::to_string(wire).map_err(|e| e.to_string())?
    )
    .map_err(|e| e.to_string())?;
    let mut response = String::new();
    BufReader::new(stream.take(MAX_WIRE_BYTES as u64))
        .read_line(&mut response)
        .map_err(|e| e.to_string())?;
    let response: Value = serde_json::from_str(&response)
        .map_err(|_| "Session closed without a publication response")?;
    if response["ok"] != true {
        return Err(response["error"]
            .as_str()
            .unwrap_or("Publication failed")
            .into());
    }
    Ok(response)
}

fn document_from_input(
    input: &Value,
    require_id: bool,
) -> Result<(VisualDocument, String), String> {
    if !input.is_object() {
        return Err("Visual input must be an object".into());
    }
    for field in ["title", "id", "requestId"] {
        if input.get(field).is_some_and(|value| !value.is_string()) {
            return Err(format!("{field} must be a string"));
        }
    }
    let request_id = request_id_from(input)?;
    let source = input["source"]
        .as_str()
        .ok_or("source must be a JavaScript string")?;
    let id = match input["id"].as_str() {
        Some(id) => id.to_owned(),
        None if require_id => return Err("Provide the id of the visual to update".into()),
        None => {
            let document_id = Sha256::digest(request_id.as_bytes())
                .iter()
                .take(16)
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            format!("visual-{document_id}")
        }
    };
    Ok((
        VisualDocument {
            id,
            title: input["title"].as_str().unwrap_or("Visual").to_owned(),
            source: source.to_owned(),
            removed: false,
        },
        request_id,
    ))
}

fn publish_document(
    document: VisualDocument,
    request_id: String,
    environment: &HashMap<String, String>,
    with_embed: bool,
) -> Result<Value, String> {
    valid_document(&document)?;
    let (endpoint, session, token) = publication_capability(environment)?;
    let wire = Wire {
        session,
        token,
        request_id,
        document: Some(document.clone()),
        artifact: None,
    };
    let mut response = exchange(endpoint, &wire)?;
    if with_embed && !document.removed {
        response["embed"] = json!(embed(&document));
        response["placement"] = json!(
            "Put the embed line on its own line in your final reply, where this visual belongs. Do not describe or restate the visual around it."
        );
    }
    Ok(response)
}

fn publish_with_environment(
    input: Value,
    environment: &HashMap<String, String>,
) -> Result<Value, String> {
    let (document, request_id) = document_from_input(&input, false)?;
    publish_document(document, request_id, environment, true)
}

/// Update the visual with this id in place; the newest publication wins.
fn update_with_environment(
    input: Value,
    environment: &HashMap<String, String>,
) -> Result<Value, String> {
    let (document, request_id) = document_from_input(&input, true)?;
    publish_document(document, request_id, environment, true)
}

/// Remove every publication of this id with a tombstone.
fn remove_with_environment(
    input: Value,
    environment: &HashMap<String, String>,
) -> Result<Value, String> {
    if !input.is_object() {
        return Err("Visual input must be an object".into());
    }
    if input.get("id").is_some_and(|value| !value.is_string()) {
        return Err("id must be a string".into());
    }
    let request_id = request_id_from(&input)?;
    let id = input["id"]
        .as_str()
        .ok_or("Provide the id of the visual to remove")?
        .to_owned();
    let document = VisualDocument {
        id,
        title: String::new(),
        source: String::new(),
        removed: true,
    };
    publish_document(document, request_id, environment, false)
}

fn request_id_from(input: &Value) -> Result<String, String> {
    let request_id = match input.get("requestId") {
        Some(Value::String(id)) => id.clone(),
        Some(_) => return Err("requestId must be a string".into()),
        None => format!("{:032x}", rand::random::<u128>()),
    };
    if request_id.is_empty() || request_id.len() > 128 {
        return Err("Request id must contain 1–128 bytes".into());
    }
    Ok(request_id)
}

fn draft_from_input(input: &Value, require_id: bool) -> Result<ArtifactDraft, String> {
    if !input.is_object() {
        return Err("Artifact input must be an object".into());
    }
    let optional_string = |key: &str| -> Result<Option<String>, String> {
        match input.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(value)) => Ok(Some(value.clone())),
            Some(_) => Err(format!("{key} must be a string")),
        }
    };
    let kind = match input.get("kind") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(ArtifactKindOrErr::parse(value)?),
        Some(_) => return Err("kind must be a string".into()),
    };
    let body = optional_string("body")?;
    let source = optional_string("source")?;
    if body.is_some() && source.is_some() && body != source {
        return Err("Provide body or source, not both with different values".into());
    }
    let streaming = match input.get("streaming") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err("streaming must be true or false".into()),
    };
    let draft = ArtifactDraft {
        id: optional_string("id")?,
        kind,
        title: optional_string("title")?,
        summary: optional_string("summary")?,
        language: optional_string("language")?,
        body: body.or(source),
        streaming,
    };
    if require_id && draft.id.is_none() {
        return Err("Provide id of the artifact to update".into());
    }
    Ok(draft)
}

/// Parse a kind with the artifact error text.
struct ArtifactKindOrErr;
impl ArtifactKindOrErr {
    fn parse(value: &str) -> Result<artifacts::ArtifactKind, String> {
        artifacts::ArtifactKind::parse(value).ok_or_else(|| {
            "kind must be document, code, mermaid, visual or image (HTML is not supported; use visual or mermaid)".into()
        })
    }
}

fn publish_artifact_input(
    input: Value,
    environment: &HashMap<String, String>,
    update: bool,
) -> Result<Value, String> {
    let request_id = request_id_from(&input)?;
    let mut draft = draft_from_input(&input, update)?;
    valid_artifact(&draft)?;
    if draft.id.is_none() {
        draft.id = Some(artifacts::generated_id(Some(&request_id)));
    }
    let (endpoint, session, token) = publication_capability(environment)?;
    let wire = Wire {
        session,
        token,
        request_id,
        document: None,
        artifact: Some(draft),
    };
    exchange(endpoint, &wire)
}

/// The Markdown line that places a published visual in an answer's prose.
fn embed(document: &VisualDocument) -> String {
    let caption: String = document
        .title
        .chars()
        .map(|c| {
            if matches!(c, '[' | ']' | '\n' | '\r') {
                ' '
            } else {
                c
            }
        })
        .collect();
    format!("![{}](visual:{})", caption.trim(), document.id)
}

fn current_environment() -> HashMap<String, String> {
    [ENV_ENDPOINT, ENV_TOKEN, ENV_SESSION, ENV_EXECUTABLE]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok().map(|value| (key.to_owned(), value)))
        .collect()
}

pub fn client(args: &[String]) -> Result<Value, String> {
    let Some(action) = args
        .first()
        .filter(|a| !matches!(a.as_str(), "help" | "--help" | "-h"))
    else {
        return Ok(
            json!({"help":format!("Usage: native-code visual docs\n       native-code visual check|show --input FILE [--title TITLE] [--id ID]\n       native-code visual update --id ID --input FILE [--title TITLE]\n       native-code visual remove --id ID [--request-id ID]\nFILE is JavaScript source, or JSON with source/title/id/requestId. Use - for stdin.\n{DOCUMENTATION}")}),
        );
    };
    if action == "docs" {
        if args.len() != 1 {
            return Err("Usage: native-code visual docs".into());
        }
        return Ok(documentation());
    }
    if !matches!(action.as_str(), "check" | "show" | "update" | "remove") {
        return Err(
            "Expected visual docs, visual check, visual show, visual update or visual remove"
                .into(),
        );
    }
    let mut input = None;
    let mut title = None;
    let mut id = None;
    let mut request_id = None;
    let mut args = args[1..].iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--input" => {
                let path = args.next().ok_or("--input needs a path")?;
                let reader: Box<dyn Read> = if path == "-" {
                    Box::new(std::io::stdin())
                } else {
                    Box::new(std::fs::File::open(path).map_err(|e| e.to_string())?)
                };
                let mut text = String::new();
                reader
                    .take((MAX_WIRE_BYTES + 1) as u64)
                    .read_to_string(&mut text)
                    .map_err(|e| e.to_string())?;
                if text.len() > MAX_WIRE_BYTES {
                    return Err("Visual input exceeds 1 MiB".into());
                }
                input = Some(
                    serde_json::from_str::<Value>(&text)
                        .ok()
                        .filter(Value::is_object)
                        .unwrap_or_else(|| json!({"source":text})),
                );
            }
            "--json" => {
                input = Some(
                    serde_json::from_str(args.next().ok_or("--json needs JSON")?)
                        .map_err(|e| e.to_string())?,
                )
            }
            "--title" => title = Some(args.next().ok_or("--title needs a value")?.clone()),
            "--id" => id = Some(args.next().ok_or("--id needs a value")?.clone()),
            "--request-id" => {
                request_id = Some(args.next().ok_or("--request-id needs a value")?.clone())
            }
            _ => return Err(format!("Unknown visual argument: {arg}")),
        }
    }
    let mut input = match input {
        Some(input) => input,
        None if action == "remove" => json!({}),
        None => return Err("Pass --input FILE or --json JSON".into()),
    };
    if !input.is_object() {
        return Err("Visual input must be an object".into());
    }
    if let Some(title) = title {
        input["title"] = title.into();
    }
    if let Some(id) = id {
        input["id"] = id.into();
    }
    if let Some(request_id) = request_id {
        input["requestId"] = request_id.into();
    }
    match action.as_str() {
        "check" => check(
            input["source"]
                .as_str()
                .ok_or("source must be a JavaScript string")?,
        ),
        "show" => publish_with_environment(input, &current_environment()),
        "update" => update_with_environment(input, &current_environment()),
        _ => remove_with_environment(input, &current_environment()),
    }
}

fn read_bounded(path: &str, max: usize, label: &str) -> Result<String, String> {
    let reader: Box<dyn Read> = if path == "-" {
        Box::new(std::io::stdin())
    } else {
        Box::new(std::fs::File::open(path).map_err(|e| e.to_string())?)
    };
    let mut text = String::new();
    reader
        .take((max + 1) as u64)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() > max {
        return Err(format!("{label} exceeds {} KiB", max / 1024));
    }
    Ok(text)
}

/// `--input` is usually a raw document, but a JSON descriptor with artifact
/// fields is accepted too. Plain JSON code without those fields stays a body.
fn artifact_input_file(text: &str) -> Value {
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(text) {
        let descriptor = map.get("body").is_some_and(Value::is_string)
            || map.get("source").is_some_and(Value::is_string)
            || (map.get("kind").is_some() && map.get("title").is_some());
        if descriptor {
            return Value::Object(map);
        }
    }
    json!({"body": text})
}

fn artifact_documentation() -> Value {
    json!({
        "documentation": artifacts::DOCUMENTATION,
        "cli": {
            "docs": "native-code artifact docs",
            "publish": "native-code artifact publish --input FILE --kind KIND --title TITLE [--summary TEXT] [--language LANG] [--id ID] [--streaming]",
            "update": "native-code artifact update --id ID --input FILE [--title TITLE] [--summary TEXT] [--body TEXT] [--language LANG] [--streaming]"
        }
    })
}

/// CLI fallback for artifact publication and updates from a live session.
pub fn artifact_client(args: &[String]) -> Result<Value, String> {
    let Some(action) = args
        .first()
        .filter(|a| !matches!(a.as_str(), "help" | "--help" | "-h"))
    else {
        return Ok(json!({
            "help": format!(
                "Usage: native-code artifact docs\n       native-code artifact publish|update --input FILE [--kind KIND] [--title TITLE] [--summary TEXT] [--language LANG] [--id ID] [--streaming] [--request-id ID]\nFILE is the raw body or a JSON object with artifact fields. Use - for stdin.\n{}",
                artifacts::DOCUMENTATION
            )
        }));
    };
    if action == "docs" {
        if args.len() != 1 {
            return Err("Usage: native-code artifact docs".into());
        }
        return Ok(artifact_documentation());
    }
    if !matches!(action.as_str(), "publish" | "update") {
        return Err("Expected artifact docs, artifact publish or artifact update".into());
    }
    let update = action == "update";
    let mut input: Option<Value> = None;
    let mut kind = None;
    let mut title = None;
    let mut summary = None;
    let mut language = None;
    let mut id = None;
    let mut body = None;
    let mut streaming: Option<bool> = None;
    let mut request_id = None;
    let mut args = args[1..].iter().peekable();
    while let Some(arg) = args.next() {
        let value = |args: &mut std::iter::Peekable<std::slice::Iter<'_, String>>,
                     flag: &str|
         -> Result<String, String> {
            args.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match arg.as_str() {
            "--input" => {
                let path = value(&mut args, "--input")?;
                let text = read_bounded(&path, MAX_WIRE_BYTES, "Artifact input")?;
                input = Some(artifact_input_file(&text));
            }
            "--json" => {
                let raw = value(&mut args, "--json")?;
                let parsed: Value =
                    serde_json::from_str(&raw).map_err(|e| format!("Invalid JSON: {e}"))?;
                if !parsed.is_object() {
                    return Err("Artifact input must be a JSON object".into());
                }
                input = Some(parsed);
            }
            "--kind" => kind = Some(value(&mut args, "--kind")?),
            "--title" => title = Some(value(&mut args, "--title")?),
            "--summary" => summary = Some(value(&mut args, "--summary")?),
            "--language" => language = Some(value(&mut args, "--language")?),
            "--id" => id = Some(value(&mut args, "--id")?),
            "--body" => body = Some(value(&mut args, "--body")?),
            "--request-id" => request_id = Some(value(&mut args, "--request-id")?),
            "--streaming" => {
                streaming = Some(match args.peek().map(|s| s.as_str()) {
                    Some("true") => {
                        args.next();
                        true
                    }
                    Some("false") => {
                        args.next();
                        false
                    }
                    _ => true,
                });
            }
            _ => return Err(format!("Unknown artifact argument: {arg}")),
        }
    }
    let mut input = input.unwrap_or_else(|| json!({}));
    if !input.is_object() {
        return Err("Artifact input must be an object".into());
    }
    if let Some(kind) = kind {
        input["kind"] = kind.into();
    }
    if let Some(title) = title {
        input["title"] = title.into();
    }
    if let Some(summary) = summary {
        input["summary"] = summary.into();
    }
    if let Some(language) = language {
        input["language"] = language.into();
    }
    if let Some(id) = id {
        input["id"] = id.into();
    }
    if let Some(body) = body {
        input["body"] = body.into();
    }
    if let Some(streaming) = streaming {
        input["streaming"] = streaming.into();
    }
    if let Some(request_id) = request_id {
        input["requestId"] = request_id.into();
    }
    publish_artifact_input(input, &current_environment(), update)
}

fn documentation() -> Value {
    json!({
        "documentation": DOCUMENTATION,
        "cli": {
            "check": "native-code visual check --input FILE",
            "show": "native-code visual show --input FILE --title TITLE",
            "update": "native-code visual update --id ID --input FILE [--title TITLE]",
            "remove": "native-code visual remove --id ID"
        }
    })
}

pub fn configured(environment: &HashMap<String, String>) -> bool {
    [ENV_ENDPOINT, ENV_TOKEN, ENV_SESSION, ENV_EXECUTABLE]
        .iter()
        .all(|key| environment.contains_key(*key))
}

/// Provider-specific adapters use this ephemeral stdio server definition.
pub fn mcp_server(environment: &HashMap<String, String>) -> Option<Value> {
    configured(environment).then(|| {
        json!({
            "type":"stdio", "command":environment[ENV_EXECUTABLE], "args":["visual-mcp"]
        })
    })
}

pub fn acp_servers(environment: &HashMap<String, String>) -> Value {
    let Some(mut server) = mcp_server(environment) else {
        return json!([]);
    };
    // ACP's stdio server shape omits the transport discriminator.
    server.as_object_mut().unwrap().remove("type");
    server["name"] = "native_code_visual".into();
    server["env"] = [ENV_ENDPOINT, ENV_TOKEN, ENV_SESSION, ENV_EXECUTABLE]
        .into_iter()
        .map(|key| json!({"name":key,"value":environment[key]}))
        .collect::<Vec<_>>()
        .into();
    json!([server])
}

pub fn configure_codex(command: &mut std::process::Command, environment: &HashMap<String, String>) {
    if !configured(environment) {
        return;
    }
    for (key, value) in [
        ("command", json!(environment[ENV_EXECUTABLE])),
        ("args", json!(["visual-mcp"])),
        (
            "env_vars",
            json!([ENV_ENDPOINT, ENV_TOKEN, ENV_SESSION, ENV_EXECUTABLE]),
        ),
    ] {
        // JSON's strings and arrays are valid TOML literals for these values.
        command.args([
            "-c",
            &format!("mcp_servers.native_code_visual.{key}={value}"),
        ]);
    }
}

pub fn tool_definitions() -> Vec<Value> {
    let properties = json!({"source":{"type":"string","description":"JavaScript function body using the native visual SDK"}});
    let mut show_properties = properties.clone();
    show_properties["title"] = json!({"type":"string","maxLength":160});
    show_properties["id"] = json!({"type":"string","maxLength":96,"description":"Optional document identifier. A new request appends a new visual; reuse requestId to retry a publication. Reusing an id replaces what the chat shows for it."});
    show_properties["requestId"] = json!({"type":"string","maxLength":128,"description":"Reuse when retrying an uncertain publication"});
    let mut update_properties = show_properties.clone();
    update_properties["id"] = json!({"type":"string","maxLength":96,"description":"The id of the visual to update; the newest publication wins in the chat"});
    let remove_properties = json!({
        "id": {"type":"string","maxLength":96,"description":"The id of the visual to remove from the chat"},
        "requestId": {"type":"string","maxLength":128,"description":"Reuse when retrying an uncertain removal"}
    });
    let artifact_publish = json!({
        "kind": {"type":"string","enum":["document","code","mermaid","visual","image"]},
        "title": {"type":"string","maxLength":200},
        "body": {"type":"string","description":"Markdown, source, Mermaid diagram, visual JavaScript or image data URI"},
        "summary": {"type":"string","maxLength":2000},
        "language": {"type":"string","maxLength":40},
        "id": {"type":"string","maxLength":96,"description":"Reuse to update this thread's artifact; omit for a new one"},
        "streaming": {"type":"boolean","description":"true updates the current version in place; false finalizes it"},
        "requestId": {"type":"string","maxLength":128,"description":"Reuse when retrying an uncertain publication"}
    });
    let mut artifact_update = json!({
        "id": {"type":"string","maxLength":96},
        "title": {"type":"string","maxLength":200},
        "summary": {"type":"string","maxLength":2000},
        "body": {"type":"string"},
        "language": {"type":"string","maxLength":40},
        "streaming": {"type":"boolean"},
        "requestId": {"type":"string","maxLength":128}
    });
    artifact_update.as_object_mut().unwrap().remove("kind");
    vec![
        json!({"name":"visual_docs","description":"Read the native visual SDK reference, examples and styling rules before building an inline chart, diagram or visualizer. Does not publish.","inputSchema":{"type":"object","properties":{},"additionalProperties":false},"annotations":{"readOnlyHint":true,"openWorldHint":false}}),
        json!({"name":"visual_check","description":"Validate a native visual program and representative controls without publishing. Returns its component tree. Read visual_docs for the SDK reference.","inputSchema":{"type":"object","properties":properties,"required":["source"],"additionalProperties":false},"annotations":{"readOnlyHint":true,"openWorldHint":false}}),
        json!({"name":"visual_show","description":"Publish a native visual inline in this conversation. Preferred by default for explanations involving architecture, comparisons, steps, data, plans, decisions, task status, diagrams, tables, timelines and interactive widgets/forms — not only charts. Returns an embed line: put it on its own line in your final reply where the visual belongs, between the sentences it supports. Read visual_docs first; validate with visual_check.","inputSchema":{"type":"object","properties":show_properties,"required":["source"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":false,"openWorldHint":false}}),
        json!({"name":"visual_update","description":"Update the visual with this id in this conversation: the newest publication replaces what the chat shows for that id, so a chart or mockup can evolve during the turn. Requires the id visual_show returned. Read visual_docs first; validate with visual_check.","inputSchema":{"type":"object","properties":update_properties,"required":["source","id"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":false,"openWorldHint":false}}),
        json!({"name":"visual_remove","description":"Remove the visual with this id from this conversation. Use it when a visual is no longer wanted; earlier publications of the id stop rendering.","inputSchema":{"type":"object","properties":remove_properties,"required":["id"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":true,"openWorldHint":false}}),
        json!({"name":"artifact_docs","description":"Read the native artifacts guide: kinds (document, code, mermaid, visual, image), fields, versions and streaming. Does not publish.","inputSchema":{"type":"object","properties":{},"additionalProperties":false},"annotations":{"readOnlyHint":true,"openWorldHint":false}}),
        json!({"name":"artifact_publish","description":"Publish a durable native artifact into this conversation: a card appears in the chat and in the Artifacts viewer with version history. Use for reports, guides, code files, Mermaid diagrams, interactive visuals and images the user will revisit. Read artifact_docs for fields.","inputSchema":{"type":"object","properties":artifact_publish,"required":["kind","title","body"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":false,"openWorldHint":false}}),
        json!({"name":"artifact_update","description":"Update one of this thread's artifacts by id: send any changed title, summary, language or body. streaming:true updates the current version in place; streaming:false finalizes it, and a later change creates a new version. Read artifact_docs first.","inputSchema":{"type":"object","properties":artifact_update,"required":["id"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":false,"openWorldHint":false}}),
    ]
}

fn mcp_response(request: Value, environment: &HashMap<String, String>) -> Option<Value> {
    let id = request.get("id")?.clone();
    let result = match request["method"].as_str().unwrap_or("") {
        "initialize" => Ok(
            json!({"protocolVersion":request["params"]["protocolVersion"].as_str().unwrap_or("2024-11-05"),"capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"native_code_visual","version":env!("CARGO_PKG_VERSION")},"instructions":format!("{USAGE}\n\n{}", artifacts::USAGE)}),
        ),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools":tool_definitions()})),
        "tools/call" => {
            let input = request["params"]["arguments"].clone();
            let result = match request["params"]["name"].as_str().unwrap_or("") {
                "visual_docs" => Ok(documentation()),
                "visual_check" => input["source"]
                    .as_str()
                    .ok_or("source must be a JavaScript string".into())
                    .and_then(check),
                "visual_show" => publish_with_environment(input, environment),
                "visual_update" => update_with_environment(input, environment),
                "visual_remove" => remove_with_environment(input, environment),
                "artifact_docs" => Ok(artifact_documentation()),
                "artifact_publish" => publish_artifact_input(input, environment, false),
                "artifact_update" => publish_artifact_input(input, environment, true),
                _ => Err("Unknown native visual tool".into()),
            };
            Ok(match result {
                Ok(value) => {
                    json!({"content":[{"type":"text","text":value.to_string()}],"isError":false})
                }
                Err(error) => json!({"content":[{"type":"text","text":error}],"isError":true}),
            })
        }
        _ => Err(json!({"code":-32601,"message":"Method not found"})),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
        Err(error) => json!({"jsonrpc":"2.0","id":id,"error":error}),
    })
}

/// Runs before GUI initialization. stdout contains MCP JSON-RPC frames only.
pub fn mcp_stdio() -> Result<(), String> {
    let environment = current_environment();
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    loop {
        let mut line = String::new();
        (&mut input)
            .take((MAX_WIRE_BYTES + 1) as u64)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if line.is_empty() {
            return Ok(());
        }
        if line.len() > MAX_WIRE_BYTES || !line.ends_with('\n') {
            return Err("Oversized or incomplete MCP frame".into());
        }
        let response = match serde_json::from_str(&line) {
            Ok(request) => mcp_response(request, &environment),
            Err(_) => Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}),
            ),
        };
        if let Some(response) = response {
            writeln!(output, "{response}")
                .and_then(|_| output.flush())
                .map_err(|e| e.to_string())?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> Value {
        json!({"source":"return () => visual.text('Hello');","title":"Hello","requestId":"test-request","id":"hello"})
    }

    #[test]
    fn visualize_prompt_uses_native_tools_without_invoking_a_same_named_skill() {
        let root = tempfile::tempdir().unwrap();
        let skill = root.path().join(".agents/skills/visualize");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: visualize\n---\nUse a different visualization system.",
        )
        .unwrap();
        let cwd = root.path().to_str().unwrap();
        for request in ["", "Compare the two approaches"] {
            let prompt = requested_prompt(request);
            assert!(prompt.contains("a visual is required"));
            assert!(prompt.contains("visual_docs"));
            assert!(prompt.contains("visual_check"));
            assert!(prompt.contains("visual_show"));
            assert!(prompt.contains("NATIVE_CODE_VISUAL_EXECUTABLE"));
            assert!(prompt.ends_with(if request.is_empty() {
                "Visualize the current topic using the conversation so far."
            } else {
                request
            }));
            for kind in [
                crate::provider::Kind::Codex,
                crate::provider::Kind::Omp,
                crate::provider::Kind::Devin,
            ] {
                assert_eq!(
                    crate::provider::prepare_prompt(kind, &prompt, cwd, &[]).unwrap(),
                    prompt,
                    "The local command must not expand a same-named skill or reach a provider as a raw slash command"
                );
            }
        }
    }

    #[test]
    fn scoped_publication_acknowledges_after_save_and_deduplicates() {
        let server = Server::start(42).unwrap();
        let environment = server.environment(std::path::Path::new("/test/native-code"));
        let child_environment = environment.clone();
        let worker =
            std::thread::spawn(move || publish_with_environment(input(), &child_environment));
        let publication = server
            .publications
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
        assert_eq!(publication.document.as_ref().unwrap().title, "Hello");
        assert!(!worker.is_finished());
        publication.reply.send(Ok(json!({"id":"hello"}))).unwrap();
        assert_eq!(worker.join().unwrap().unwrap()["result"]["id"], "hello");
        assert!(publish_with_environment(input(), &environment).is_ok());
        assert!(server.drain().is_empty());
        let mut changed = input();
        changed["source"] = "return () => visual.text('Changed');".into();
        assert!(publish_with_environment(changed, &environment)
            .unwrap_err()
            .contains("already used"));
    }

    #[test]
    fn wrong_session_and_expired_capabilities_cannot_publish() {
        let server = Server::start(7).unwrap();
        let mut environment = server.environment(std::path::Path::new("/test/app"));
        environment.insert(ENV_SESSION.into(), "8".into());
        assert!(publish_with_environment(input(), &environment).is_err());
        assert!(server.drain().is_empty());
        environment.insert(ENV_SESSION.into(), "7".into());
        drop(server);
        std::thread::sleep(Duration::from_millis(30));
        assert!(publish_with_environment(input(), &environment).is_err());
    }

    #[test]
    fn publication_reports_persistence_failure() {
        let server = Server::start(3).unwrap();
        let environment = server.environment(std::path::Path::new("/test/app"));
        let worker = std::thread::spawn(move || publish_with_environment(input(), &environment));
        let publication = server
            .publications
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
        publication.reply.send(Err("Saving failed".into())).unwrap();
        assert!(worker
            .join()
            .unwrap()
            .unwrap_err()
            .contains("Saving failed"));
    }

    #[test]
    fn local_validation_and_mcp_notifications_need_no_capability() {
        assert!(check("return () => visual.text('Local');").is_ok());
        assert!(check("while (true) {}").is_err());
        assert!(check(&" ".repeat(MAX_SOURCE_BYTES + 1)).is_err());
        let environment = HashMap::new();
        assert!(
            mcp_response(json!({"method":"notifications/initialized"}), &environment).is_none()
        );
        let response = mcp_response(json!({"id":2,"method":"tools/call","params":{"name":"visual_show","arguments":input()}}), &environment).unwrap();
        assert_eq!(response["result"]["isError"], true);
        assert_eq!(tool_definitions().len(), 8);
        assert_eq!(acp_servers(&environment), json!([]));
    }

    #[test]
    fn visual_reference_is_loaded_on_demand_without_global_instructions() {
        let environment = HashMap::new();
        let initialization = mcp_response(
            json!({"id":1,"method":"initialize","params":{}}),
            &environment,
        )
        .unwrap();
        let instructions = initialization["result"]["instructions"]
            .as_str()
            .expect("initialize advertises the concise GenUI default");
        assert!(instructions.contains("default explanation layer"));
        assert!(instructions.contains("visual_show"));
        assert!(!instructions.contains("visual.column"));
        let catalog = mcp_response(json!({"id":2,"method":"tools/list"}), &environment).unwrap();
        let metadata = catalog["result"].to_string();
        assert!(
            metadata.len() < 6_000,
            "Discovery must stay small: {} bytes",
            metadata.len()
        );
        assert!(!metadata.contains("visual.column"));
        assert!(!metadata.contains("hardcode font"));
        assert!(metadata.contains("artifact_publish"));
        assert!(metadata.contains("artifact_update"));
        let response = mcp_response(
            json!({"id":3,"method":"tools/call","params":{"name":"visual_docs","arguments":{}}}),
            &environment,
        )
        .unwrap();
        assert_eq!(response["result"]["isError"], false);
        let reference: Value =
            serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert!(reference["documentation"]
            .as_str()
            .unwrap()
            .contains("visual.scene"));
        assert!(reference["documentation"]
            .as_str()
            .unwrap()
            .contains("Style is inherited from the app"));
        assert_eq!(reference, client(&["docs".into()]).unwrap());
        assert!(client(&["docs".into(), "--input".into(), "unused".into()]).is_err());
        let response = mcp_response(
            json!({"id":4,"method":"tools/call","params":{"name":"artifact_docs","arguments":{}}}),
            &environment,
        )
        .unwrap();
        assert_eq!(response["result"]["isError"], false);
        let reference: Value =
            serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(reference, artifact_documentation());
        assert_eq!(reference, artifact_client(&["docs".into()]).unwrap());
        assert!(artifact_client(&["docs".into(), "--json".into(), "{}".into()]).is_err());
    }

    #[test]
    fn scoped_artifact_publication_acknowledges_after_save_and_deduplicates() {
        let server = Server::start(43).unwrap();
        let environment = server.environment(std::path::Path::new("/test/native-code"));
        let child_environment = environment.clone();
        let request = json!({
            "kind": "document",
            "title": "Release report",
            "body": "# Release\n\nAll checks pass.",
            "requestId": "artifact-request"
        });
        let worker =
            std::thread::spawn(move || publish_artifact_input(request, &child_environment, false));
        let publication = server
            .publications
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
        assert!(publication.document.is_none());
        let draft = publication.artifact.clone().unwrap();
        assert_eq!(draft.kind, Some(artifacts::ArtifactKind::Document));
        assert_eq!(draft.title.as_deref(), Some("Release report"));
        assert_eq!(
            draft.id.as_deref(),
            Some(artifacts::generated_id(Some("artifact-request")).as_str())
        );
        assert!(!worker.is_finished());
        publication
            .reply
            .send(Ok(json!({"id":"saved","version":1,"saved":true})))
            .unwrap();
        let result = worker.join().unwrap().unwrap();
        assert_eq!(result["result"]["version"], 1);
        // A retry with the same request id returns the receipt and enqueues nothing.
        let retry = publish_artifact_input(
            json!({
                "kind": "document",
                "title": "Release report",
                "body": "# Release\n\nAll checks pass.",
                "requestId": "artifact-request"
            }),
            &environment,
            false,
        )
        .unwrap();
        assert_eq!(retry["result"]["version"], 1);
        assert!(server.drain().is_empty());
        let changed = publish_artifact_input(
            json!({
                "kind": "document",
                "title": "Other",
                "body": "changed",
                "requestId": "artifact-request"
            }),
            &environment,
            false,
        )
        .unwrap_err();
        assert!(changed.contains("already used"));
    }

    #[test]
    fn artifact_input_validation_rejects_html_bad_kinds_and_missing_update_ids() {
        let environment = HashMap::new();
        let error = publish_artifact_input(
            json!({"kind": "html", "title": "Page", "body": "<h1>x</h1>"}),
            &environment,
            false,
        )
        .unwrap_err();
        assert!(error.contains("HTML"));
        let error =
            publish_artifact_input(json!({"title": "No kind"}), &environment, false).unwrap_err();
        assert!(error.contains("kind"));
        let error = publish_artifact_input(
            json!({"kind": "visual", "title": "Bad", "body": "while (true) {}"}),
            &environment,
            false,
        )
        .unwrap_err();
        assert!(!error.is_empty());
        let error =
            publish_artifact_input(json!({"title": "Missing id"}), &environment, true).unwrap_err();
        assert!(error.contains("id"));
        // A valid update needs the live session capability only after validation.
        let error = publish_artifact_input(
            json!({"id": "report", "title": "Renamed"}),
            &environment,
            true,
        )
        .unwrap_err();
        assert!(error.contains("running Native Code session"));
        // Invalid CLI input fails locally before any capability or network use.
        assert!(artifact_client(&[
            "publish".into(),
            "--json".into(),
            r#"{"title":"x","body":"no kind"}"#.into(),
        ])
        .unwrap_err()
        .contains("kind"));
        assert!(artifact_client(&["publish".into(), "--kind".into(), "bogus".into()]).is_err());
    }

    #[test]
    fn artifact_input_files_keep_raw_json_code_as_a_body() {
        assert_eq!(
            artifact_input_file("{\"not\": \"an artifact descriptor\"}"),
            json!({"body": "{\"not\": \"an artifact descriptor\"}"})
        );
        let descriptor = artifact_input_file(
            "{\"kind\":\"code\",\"title\":\"Config\",\"body\":\"{\\\"a\\\":1}\"}",
        );
        assert_eq!(descriptor["kind"], "code");
        assert_eq!(descriptor["body"], "{\"a\":1}");
        assert_eq!(
            artifact_input_file("# Title\n\nBody"),
            json!({"body": "# Title\n\nBody"})
        );
    }

    #[test]
    fn stable_session_configuration_rejects_old_in_flight_requests() {
        let server = Server::start(83).unwrap();
        let environment = server.environment(std::path::Path::new("/test/app"));
        let child_environment = environment.clone();
        let worker =
            std::thread::spawn(move || publish_with_environment(input(), &child_environment));
        let old = server
            .publications
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
        drop(server);
        let next = Server::start(83).unwrap();
        assert_eq!(
            environment,
            next.environment(std::path::Path::new("/test/app"))
        );
        let _ = old.reply.send(Ok(json!({"id":"old"})));
        assert!(worker.join().unwrap().unwrap_err().contains("ended"));
        assert!(next.drain().is_empty());
    }

    #[test]
    fn provider_configuration_forwards_capability_without_token_in_arguments() {
        let server = Server::start(84).unwrap();
        let environment = server.environment(std::path::Path::new("/test/app"));
        let mut command = std::process::Command::new("provider");
        configure_codex(&mut command, &environment);
        let arguments = command
            .get_args()
            .map(|arg| arg.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(arguments.contains("visual-mcp"));
        assert!(arguments.contains(ENV_TOKEN));
        assert!(!arguments.contains(&environment[ENV_TOKEN]));
        let acp = acp_servers(&environment);
        assert_eq!(acp[0]["name"], "native_code_visual");
        assert_eq!(acp[0]["env"].as_array().unwrap().len(), 4);
        assert_eq!(mcp_server(&environment).unwrap()["command"], "/test/app");
    }

    #[test]
    fn check_returns_a_compact_summary_instead_of_the_tree() {
        let result =
            check("return () => visual.column([visual.text('a'), visual.button('Go', () => {})]);")
                .unwrap();
        assert_eq!(result["ok"], true);
        assert_eq!(result["summary"]["nodes"], 3);
        assert_eq!(result["summary"]["handlers"], 1);
        assert!(result["summary"]["kinds"]["button"].is_number());
        assert!(result.get("tree").is_none());
        assert!(result.to_string().len() < 512);
    }

    #[test]
    fn update_and_remove_require_ids_and_publish_through_the_capability() {
        let environment = HashMap::new();
        // Missing ids fail locally, before any capability or network use.
        assert!(update_with_environment(
            json!({"source": "return () => visual.text('x');"}),
            &environment
        )
        .unwrap_err()
        .contains("id"));
        assert!(remove_with_environment(json!({}), &environment)
            .unwrap_err()
            .contains("id"));
        assert!(remove_with_environment(json!({"id": 4}), &environment)
            .unwrap_err()
            .contains("string"));

        let server = Server::start(85).unwrap();
        let environment = server.environment(std::path::Path::new("/test/app"));
        let child = environment.clone();
        let worker = std::thread::spawn(move || {
            update_with_environment(
                json!({
                    "id": "chart-1",
                    "title": "Updated",
                    "source": "return () => visual.text('new');",
                    "requestId": "update-1"
                }),
                &child,
            )
        });
        let publication = server
            .publications
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
        let document = publication.document.clone().unwrap();
        assert_eq!(document.id, "chart-1");
        assert!(!document.removed);
        publication
            .reply
            .send(Ok(json!({"id":"chart-1","updated":true})))
            .unwrap();
        let result = worker.join().unwrap().unwrap();
        assert_eq!(result["result"]["updated"], true);
        assert!(result["embed"].as_str().unwrap().contains("visual:chart-1"));

        let child = environment.clone();
        let worker = std::thread::spawn(move || {
            remove_with_environment(json!({"id": "chart-1", "requestId": "remove-1"}), &child)
        });
        let publication = server
            .publications
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
        let document = publication.document.clone().unwrap();
        assert_eq!(document.id, "chart-1");
        assert!(document.removed);
        assert!(document.source.is_empty());
        publication
            .reply
            .send(Ok(json!({"id":"chart-1","removed":true})))
            .unwrap();
        let result = worker.join().unwrap().unwrap();
        assert_eq!(result["result"]["removed"], true);
        // A removal carries no embed line.
        assert!(result.get("embed").is_none());
        // Retrying the same request id returns the receipt, not a new tombstone.
        let retry = remove_with_environment(
            json!({"id": "chart-1", "requestId": "remove-1"}),
            &environment,
        )
        .unwrap();
        assert_eq!(retry["result"]["removed"], true);
        assert!(server.drain().is_empty());
    }

    #[test]
    fn cli_supports_update_and_remove() {
        // The CLI reads the process environment; clear any live capability so
        // the test never publishes into a running session, then restore it.
        let keys = [ENV_ENDPOINT, ENV_TOKEN, ENV_SESSION, ENV_EXECUTABLE];
        let saved: Vec<_> = keys
            .iter()
            .map(|key| (key, std::env::var(key).ok()))
            .collect();
        for key in keys {
            std::env::remove_var(key);
        }
        let result = std::panic::catch_unwind(|| {
            // Validation happens locally; without a capability the error names the session.
            let error = client(&[
                "update".into(),
                "--id".into(),
                "chart-1".into(),
                "--json".into(),
                r#"{"source":"return () => visual.text('x');"}"#.into(),
            ])
            .unwrap_err();
            assert!(error.contains("running Native Code session"));
            let error = client(&["remove".into(), "--id".into(), "chart-1".into()]).unwrap_err();
            assert!(error.contains("running Native Code session"));
            let error = client(&[
                "update".into(),
                "--json".into(),
                r#"{"source":"return () => visual.text('x');"}"#.into(),
            ])
            .unwrap_err();
            assert!(error.contains("id"));
            assert!(client(&["remove".into(), "--bogus".into()]).is_err());
            assert!(client(&["bogus".into()]).is_err());
        });
        for (key, value) in saved {
            if let Some(value) = value {
                std::env::set_var(key, value);
            }
        }
        result.unwrap();
    }
}
