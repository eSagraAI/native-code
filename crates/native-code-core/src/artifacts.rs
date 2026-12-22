//! Native artifacts published from threads: typed, versioned and stored
//! locally. Unlike a note or a one-off chat visual, an artifact is a durable
//! deliverable with stable identity and revision history that the chat card
//! and the Artifacts viewer both read.
use serde::{Deserialize, Serialize};

/// Transcript row role holding an [`ArtifactCardRef`] JSON descriptor.
pub const ROLE: &str = "artifact";
pub const MAX_TITLE: usize = 200;
pub const MAX_SUMMARY: usize = 2000;
pub const MAX_BODY: usize = 256 * 1024;
pub const MAX_LANGUAGE: usize = 40;
pub const MAX_ID: usize = 96;
/// Decoded image budget for `image` artifacts stored as data URIs.
pub const MAX_IMAGE_BYTES: usize = 2 * 1024 * 1024;
/// Kept revisions per artifact; older ones are pruned as new ones arrive.
pub const MAX_VERSIONS: u64 = 100;
/// Summary length carried in transcript descriptors so a row stays small.
pub const CARD_SUMMARY_CHARS: usize = 280;

/// Guidance loaded on demand by agents (`artifact docs`, `artifact_docs`).
pub const DOCUMENTATION: &str = r#"Native artifacts
Publish rich, durable deliverables from this thread with artifact_publish (new
artifact or new version when reusing an id) and artifact_update (explicitly
update an existing id). Each publication appears as a native card in the chat
and in the Artifacts viewer, with version history.

Kinds:
- document: Markdown report, guide, spec or plan.
- code: source snippet; set language when useful (for example rust, typescript, python).
- mermaid: Mermaid diagram source (flowchart, sequence, state, class, ER).
- visual: interactive native visual JavaScript using the visual SDK. Read
  visual_docs first; body is the same function body visual_show accepts.
- image: data URI (data:image/png|jpeg|webp|gif;base64,...).

Fields: kind, title, body (alias source), summary?, language?, id?, streaming?.
Use artifacts for substantial deliverables the user will revisit; keep normal
answers in prose. Do not publish HTML or a web page: use visual for interactive
content and mermaid for diagrams.

Stable ids: reuse an id to update the same artifact (only this thread's own
artifacts can be updated). Without id a new artifact is created. Each finalized
content change adds a version (v2, v3...). For long content or live progress,
publish with streaming:true, send further calls with streaming:true, then finish
with streaming:false (unfinished streams finalize when the turn ends). Streaming
updates revise the current version in place; the next finalized change creates
a new version. Copying the returned id is enough to continue later.

CLI fallback:
  native-code artifact docs
  native-code artifact publish --input FILE --kind KIND --title TITLE [--summary TEXT] [--language LANG] [--id ID] [--streaming]
  native-code artifact update --id ID --input FILE [--title TITLE] [--body FILE] ...
FILE may be the raw body or a JSON object with the same fields; use - for stdin.
Keep titles short and concrete, and give a one-line summary for the library.
"#;

/// Compact system-prompt hint. Detailed guidance stays behind artifact docs.
pub const USAGE: &str = "### Native artifacts\n\nUse native artifacts by default for substantial deliverables the user will revisit or open in Artifacts (report, guide, spec, plan, code file, Mermaid diagram, interactive GenUI visual or image), instead of a passing prose dump. Chat cards and the Artifacts viewer render the same content (including interactive visuals) with version history; streaming:true supports live updates. Read `artifact docs` or call `artifact_docs` for kinds and fields.";

/// Prompt used by the composer's `/artifact` command to make publication
/// explicit even when the ordinary trigger would leave the answer in prose.
pub fn requested_prompt(request: &str) -> String {
    let request = if request.trim().is_empty() {
        "Turn the current topic into a useful native artifact."
    } else {
        request
    };
    format!(
        "Create and publish at least one native artifact in this conversation during this turn. The user invoked the artifact command, so an artifact is required even if you would normally answer in prose.\n\n\
         Read the artifact guide (`artifact_docs`, or `native-code artifact docs` from NATIVE_CODE_VISUAL_EXECUTABLE if the MCP tools are unavailable), choose the fitting kind (document, code, mermaid, visual or image), and call `artifact_publish` before finishing. Reuse an `id` with `artifact_update` to revise an existing artifact; use `streaming:true` for live updates and `streaming:false` on the final call. Never publish HTML or start a server: use a native visual or Mermaid diagram instead.\n\n\
         After publishing, add concise supporting prose; do not restate the artifact's content. If publication fails, explain the failure; do not claim an artifact was published. Never print capability environment variables.\n\n\
         User request:\n{request}"
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArtifactKind {
    Document,
    Code,
    Mermaid,
    Visual,
    Image,
}

impl ArtifactKind {
    pub const ALL: [Self; 5] = [
        Self::Document,
        Self::Code,
        Self::Mermaid,
        Self::Visual,
        Self::Image,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Document => "document",
            Self::Code => "code",
            Self::Mermaid => "mermaid",
            Self::Visual => "visual",
            Self::Image => "image",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Document => "Document",
            Self::Code => "Code",
            Self::Mermaid => "Diagram",
            Self::Visual => "Visual",
            Self::Image => "Image",
        }
    }

    /// Accept the canonical name plus a few obvious aliases so agents do not
    /// fail on "markdown" or "diagram". HTML is deliberately not accepted.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "document" | "markdown" | "md" | "doc" => Some(Self::Document),
            "code" | "snippet" => Some(Self::Code),
            "mermaid" | "diagram" => Some(Self::Mermaid),
            "visual" | "interactive" => Some(Self::Visual),
            "image" | "img" | "picture" => Some(Self::Image),
            _ => None,
        }
    }

    pub fn extension(self, language: &str) -> String {
        match self {
            Self::Document => "md".into(),
            Self::Code => code_extension(language),
            Self::Mermaid => "mmd".into(),
            Self::Visual => "js".into(),
            Self::Image => "png".into(),
        }
    }
}

fn code_extension(language: &str) -> String {
    match language.trim().to_ascii_lowercase().as_str() {
        "rust" | "rs" => "rs",
        "typescript" | "ts" => "ts",
        "tsx" => "tsx",
        "javascript" | "js" => "js",
        "jsx" => "jsx",
        "python" | "py" => "py",
        "json" => "json",
        "html" => "html",
        "css" => "css",
        "scss" => "scss",
        "sql" => "sql",
        "bash" | "sh" | "shell" => "sh",
        "powershell" | "ps1" => "ps1",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "xml" => "xml",
        "markdown" | "md" => "md",
        "go" => "go",
        "java" => "java",
        "kotlin" | "kt" => "kt",
        "swift" => "swift",
        "c" => "c",
        "cpp" | "c++" => "cpp",
        "csharp" | "c#" => "cs",
        "ruby" | "rb" => "rb",
        "php" => "php",
        "dart" => "dart",
        "graphql" => "graphql",
        "diff" => "diff",
        _ => "txt",
    }
    .into()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactVersionSummary {
    pub version: u64,
    pub title: String,
    pub summary: String,
    pub language: String,
    pub bytes: usize,
    pub created_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactVersion {
    pub artifact_id: String,
    pub version: u64,
    pub title: String,
    pub summary: String,
    pub language: String,
    pub body: String,
    pub created_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    pub id: String,
    pub kind: ArtifactKind,
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub language: String,
    pub body: String,
    pub session_id: i64,
    pub project: String,
    #[serde(default)]
    pub author: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub version: u64,
    #[serde(default)]
    pub streaming: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactSummary {
    pub id: String,
    pub kind: ArtifactKind,
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub language: String,
    pub session_id: i64,
    pub project: String,
    #[serde(default)]
    pub author: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub version: u64,
    #[serde(default)]
    pub streaming: bool,
}

impl Artifact {
    pub fn summary(&self) -> ArtifactSummary {
        ArtifactSummary {
            id: self.id.clone(),
            kind: self.kind,
            title: self.title.clone(),
            summary: self.summary.clone(),
            language: self.language.clone(),
            session_id: self.session_id,
            project: self.project.clone(),
            author: self.author.clone(),
            created_at: self.created_at,
            updated_at: self.updated_at,
            version: self.version,
            streaming: self.streaming,
        }
    }
}

/// Small descriptor persisted in transcript rows. The card loads the artifact
/// from the local store by id; the descriptor keeps titles and versions
/// readable even if the artifact row later becomes unavailable.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactCardRef {
    pub id: String,
    pub version: u64,
    pub kind: ArtifactKind,
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub streaming: bool,
    #[serde(default)]
    pub updated_at: u64,
}

impl ArtifactCardRef {
    pub fn of(artifact: &Artifact) -> Self {
        let summary: String = artifact.summary.chars().take(CARD_SUMMARY_CHARS).collect();
        Self {
            id: artifact.id.clone(),
            version: artifact.version,
            kind: artifact.kind,
            title: artifact.title.clone(),
            summary,
            language: artifact.language.clone(),
            streaming: artifact.streaming,
            updated_at: artifact.updated_at,
        }
    }

    pub fn same_snapshot(&self, other: &Self) -> bool {
        self.id == other.id
            && self.version == other.version
            && self.updated_at == other.updated_at
            && self.streaming == other.streaming
            && self.title == other.title
            && self.summary == other.summary
            && self.kind == other.kind
    }
}

/// Publication/update input accepted by the session bridge, CLI and store.
/// Fields left `None` on an update keep their current value.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ArtifactDraft {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<ArtifactKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default)]
    pub streaming: bool,
}

impl ArtifactDraft {
    pub fn has_update(&self) -> bool {
        self.kind.is_some()
            || self.title.is_some()
            || self.summary.is_some()
            || self.language.is_some()
            || self.body.is_some()
            || self.streaming
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ArtifactFilter {
    pub session_id: Option<i64>,
    pub project: Option<String>,
    pub kind: Option<ArtifactKind>,
    pub query: Option<String>,
    pub limit: usize,
    pub offset: usize,
}

impl ArtifactFilter {
    pub fn bounded_limit(&self) -> usize {
        if self.limit == 0 {
            200
        } else {
            self.limit.min(500)
        }
    }
}

pub fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > MAX_ID
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(format!(
            "Artifact id must be 1–{MAX_ID} ASCII letters, numbers, underscores or hyphens"
        ));
    }
    Ok(())
}

/// Deterministic id for a publication without an explicit id. The bridge
/// already deduplicates retries by request id; seeding keeps ids stable even
/// if a retry reaches the store separately.
pub fn generated_id(seed: Option<&str>) -> String {
    use sha2::{Digest, Sha256};
    let digest = match seed {
        Some(seed) => {
            let bytes = Sha256::digest(seed.as_bytes());
            bytes[..6].iter().map(|b| format!("{b:02x}")).collect()
        }
        None => format!("{:012x}", rand::random::<u64>() & 0xffff_ffff_ffff),
    };
    format!("art-{digest}")
}

pub fn normalize_title(title: &str) -> Result<String, String> {
    let title = title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_TITLE)
        .collect::<String>();
    if title.is_empty() {
        return Err(format!("Provide title (1–{MAX_TITLE} characters)"));
    }
    Ok(title)
}

pub fn normalize_summary(summary: &str) -> Result<String, String> {
    let summary: String = summary.trim().chars().take(MAX_SUMMARY).collect();
    Ok(summary)
}

pub fn normalize_language(language: &str) -> Result<String, String> {
    let language: String = language.trim().chars().take(MAX_LANGUAGE).collect();
    if !language.is_empty()
        && !language
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'#' | b'.' | b'_' | b'-'))
    {
        return Err("language must be a short identifier such as rust or typescript".into());
    }
    Ok(language)
}

pub fn normalize_body(body: &str) -> String {
    body.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn validate_body(kind: ArtifactKind, body: &str) -> Result<(), String> {
    if body.trim().is_empty() {
        return Err("Provide non-empty body content".into());
    }
    match kind {
        ArtifactKind::Document | ArtifactKind::Code | ArtifactKind::Mermaid => {
            if body.len() > MAX_BODY {
                return Err(format!("Artifact body exceeds {} KiB", MAX_BODY / 1024));
            }
        }
        ArtifactKind::Visual => {
            if body.len() > crate::visual::MAX_SOURCE_BYTES {
                return Err("Visual source exceeds 64 KiB".into());
            }
            crate::visual::check(body).map(|_| ())?;
        }
        ArtifactKind::Image => validate_image(body)?,
    }
    Ok(())
}

fn validate_image(body: &str) -> Result<(), String> {
    use base64::Engine;
    let body = body.trim();
    if body.len() > MAX_IMAGE_BYTES + 128 {
        return Err("Image artifact exceeds 2 MiB".into());
    }
    let Some(rest) = body.strip_prefix("data:image/") else {
        return Err("Image artifact body must be a data URI (data:image/png;base64,...)".into());
    };
    let Some((mime, data)) = rest.split_once(";base64,") else {
        return Err("Image artifact must use base64 encoding".into());
    };
    if !matches!(mime, "png" | "jpeg" | "jpg" | "webp" | "gif") {
        return Err("Image artifact supports png, jpeg, webp or gif data URIs".into());
    }
    let compact: String = data.chars().filter(|c| !c.is_whitespace()).collect();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(compact.as_bytes())
        .map_err(|_| "Image artifact base64 data is invalid")?;
    if decoded.is_empty() {
        return Err("Image artifact image is empty".into());
    }
    if decoded.len() > MAX_IMAGE_BYTES {
        return Err("Image artifact exceeds 2 MiB".into());
    }
    Ok(())
}

/// One-line preview derived from the body when the publisher gave no summary.
pub fn excerpt(kind: ArtifactKind, body: &str) -> String {
    let take = |text: String| -> String {
        let text = text.trim();
        if text.chars().count() > 160 {
            format!("{}…", text.chars().take(159).collect::<String>())
        } else {
            text.to_owned()
        }
    };
    match kind {
        ArtifactKind::Image => {
            let mime = body
                .strip_prefix("data:image/")
                .and_then(|rest| rest.split(';').next())
                .unwrap_or("image");
            format!("Image · {}", mime.to_uppercase())
        }
        ArtifactKind::Document => {
            let mut parts = Vec::new();
            let mut fence = false;
            for line in body.lines() {
                let line = line.trim();
                if line.starts_with("```") {
                    fence = !fence;
                    continue;
                }
                if fence || line.is_empty() || line == "---" || line.starts_with('#') {
                    continue;
                }
                let text = line
                    .trim_start_matches(['-', '*', '+', '>', ' '])
                    .replace(['*', '_', '`'], "");
                if text.is_empty() {
                    continue;
                }
                parts.push(text);
                if parts.join(" ").chars().count() >= 140 {
                    break;
                }
            }
            take(parts.join(" "))
        }
        ArtifactKind::Code | ArtifactKind::Mermaid | ArtifactKind::Visual => take(
            body.lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("")
                .to_owned(),
        ),
    }
}

/// Safe filename for exporting an artifact.
pub fn export_filename(artifact: &Artifact) -> String {
    export_filename_for(
        &artifact.title,
        artifact.kind,
        &artifact.language,
        &artifact.id,
    )
}

pub fn export_filename_for(title: &str, kind: ArtifactKind, language: &str, id: &str) -> String {
    let words: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else if c.is_whitespace() || matches!(c, '-' | '_') {
                '-'
            } else {
                '\0'
            }
        })
        .filter(|c| *c != '\0')
        .collect();
    let words = words
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let base = if words.is_empty() {
        id.to_owned()
    } else {
        words.chars().take(48).collect::<String>()
    };
    let extension = kind.extension(language);
    format!("{base}.{extension}")
}

/// Whether a project path matches the artifact's stored project.
pub fn same_project(a: &str, b: &str) -> bool {
    crate::files::path_key(a) == crate::files::path_key(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_parse_aliases_and_reject_html() {
        assert_eq!(
            ArtifactKind::parse("Markdown"),
            Some(ArtifactKind::Document)
        );
        assert_eq!(ArtifactKind::parse("diagram"), Some(ArtifactKind::Mermaid));
        assert_eq!(ArtifactKind::parse("html"), None);
        assert_eq!(ArtifactKind::parse("application/json"), None);
        for kind in ArtifactKind::ALL {
            assert_eq!(ArtifactKind::parse(kind.id()), Some(kind));
        }
    }

    #[test]
    fn validation_bounds_ids_titles_and_bodies() {
        assert!(validate_id("report-1_ok").is_ok());
        assert!(validate_id("bad id").is_err());
        assert!(validate_id(&"a".repeat(MAX_ID + 1)).is_err());
        assert_eq!(
            normalize_title("  Release   readiness  ").unwrap(),
            "Release readiness"
        );
        assert!(normalize_title("   ").is_err());
        assert!(validate_body(ArtifactKind::Document, "").is_err());
        assert!(validate_body(ArtifactKind::Visual, "while (true) {}").is_err());
        assert!(validate_body(ArtifactKind::Visual, "return () => visual.text('ok');").is_ok());
        assert!(validate_body(ArtifactKind::Image, "https://example.com/a.png").is_err());
        assert!(validate_body(ArtifactKind::Image, "data:image/png;base64,iVBORw0KGgo=").is_ok());
        assert!(validate_body(ArtifactKind::Image, "data:image/svg+xml;base64,PHN2Zz4=").is_err());
        assert!(validate_body(ArtifactKind::Image, "data:image/png;base64,%%%").is_err());
    }

    #[test]
    fn excerpts_and_filenames_are_stable_and_safe() {
        let body = "# Plan\n\nShip **native** artifacts in *this* release.\n\n- More later";
        assert_eq!(
            excerpt(ArtifactKind::Document, body),
            "Ship native artifacts in this release. More later"
        );
        assert_eq!(
            excerpt(ArtifactKind::Image, "data:image/png;base64,iVBORw0KGgo="),
            "Image · PNG"
        );
        let artifact = Artifact {
            id: "art-1".into(),
            kind: ArtifactKind::Code,
            title: "Rate limiter / token bucket".into(),
            summary: String::new(),
            language: "Rust".into(),
            body: "fn main() {}".into(),
            session_id: 1,
            project: "/repo".into(),
            author: "claude".into(),
            created_at: 0,
            updated_at: 0,
            version: 1,
            streaming: false,
        };
        assert_eq!(export_filename(&artifact), "rate-limiter-token-bucket.rs");
    }

    #[test]
    fn card_reference_truncates_large_summaries() {
        let artifact = Artifact {
            id: "a".into(),
            kind: ArtifactKind::Document,
            title: "Title".into(),
            summary: "x".repeat(MAX_SUMMARY),
            language: String::new(),
            body: "body".into(),
            session_id: 9,
            project: "/repo".into(),
            author: "codex".into(),
            created_at: 1,
            updated_at: 2,
            version: 3,
            streaming: true,
        };
        let card = ArtifactCardRef::of(&artifact);
        assert_eq!(card.summary.chars().count(), CARD_SUMMARY_CHARS);
        assert_eq!(card.version, 3);
        assert!(card.streaming);
        assert!(card.same_snapshot(&card));
    }

    #[test]
    fn generated_ids_are_seeded_stable_and_valid() {
        let first = generated_id(Some("request-1"));
        assert_eq!(first, generated_id(Some("request-1")));
        assert_ne!(first, generated_id(Some("request-2")));
        assert!(validate_id(&first).is_ok());
    }
}

#[cfg(test)]
mod prompt_tests {
    use super::*;

    #[test]
    fn requested_prompt_requires_a_native_artifact_without_html_or_servers() {
        for request in ["", "Summarize the rollout"] {
            let prompt = requested_prompt(request);
            assert!(prompt.contains("at least one native artifact"));
            assert!(prompt.contains("artifact_publish"));
            assert!(prompt.contains("Never publish HTML"));
            assert!(prompt.ends_with(if request.is_empty() {
                "Turn the current topic into a useful native artifact."
            } else {
                request
            }));
        }
        assert!(DOCUMENTATION.contains("streaming:true"));
        assert!(DOCUMENTATION.contains("HTML"));
        assert!(USAGE.contains("artifact_docs"));
    }
}
