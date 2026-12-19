//! Shared vocabulary for the email feature: accounts, folders, messages,
//! rules, compose inputs and the render model the GPUI reading pane draws.
//! No type in this module ever carries a secret; credentials live only in
//! the vault and in zeroizing buffers inside the client modules.
use serde::{Deserialize, Serialize};

/// IMAP/SMTP flag bitmask stored per message.
pub const FLAG_SEEN: u32 = 1;
pub const FLAG_ANSWERED: u32 = 2;
pub const FLAG_FLAGGED: u32 = 4;
pub const FLAG_DELETED: u32 = 8;
pub const FLAG_DRAFT: u32 = 16;

/// Transport security for one server endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TlsMode {
    /// Implicit TLS from the first byte (993 / 465).
    Tls,
    /// Plain connection upgraded with STARTTLS (143 / 587).
    StartTls,
    /// No encryption. Only for local test servers.
    None,
}

impl TlsMode {
    pub fn id(self) -> &'static str {
        match self {
            Self::Tls => "tls",
            Self::StartTls => "starttls",
            Self::None => "none",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Tls => "TLS",
            Self::StartTls => "STARTTLS",
            Self::None => "Sin cifrado",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "tls" => Some(Self::Tls),
            "starttls" => Some(Self::StartTls),
            "none" => Some(Self::None),
            _ => None,
        }
    }
}

/// One server endpoint (IMAP or SMTP).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub tls: TlsMode,
}

impl ServerConfig {
    pub fn new(host: &str, port: u16, tls: TlsMode) -> Self {
        Self {
            host: host.trim().to_owned(),
            port,
            tls,
        }
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 0,
            tls: TlsMode::Tls,
        }
    }
}

/// A configured account. The password is NOT here: it lives in the vault
/// under `vault_entry_id`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailAccount {
    pub id: String,
    pub name: String,
    pub address: String,
    pub username: String,
    pub imap: ServerConfig,
    pub smtp: ServerConfig,
    pub vault_entry_id: String,
    pub created_ms: i64,
    pub updated_ms: i64,
}

/// What the account form sends. `password` is `None` on edit to keep the
/// stored secret. Debug redacts it.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub address: String,
    pub username: String,
    #[serde(default)]
    pub password: Option<String>,
    pub imap: ServerConfig,
    pub smtp: ServerConfig,
}

impl std::fmt::Debug for AccountInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountInput")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("address", &self.address)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "••••"))
            .field("imap", &self.imap)
            .field("smtp", &self.smtp)
            .finish()
    }
}

/// Well-known folder roles, detected from the IMAP name and special-use flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpecialFolder {
    Inbox,
    Sent,
    Drafts,
    Archive,
    Trash,
    Spam,
    Custom,
}

impl SpecialFolder {
    pub fn id(self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Sent => "sent",
            Self::Drafts => "drafts",
            Self::Archive => "archive",
            Self::Trash => "trash",
            Self::Spam => "spam",
            Self::Custom => "custom",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "inbox" => Self::Inbox,
            "sent" => Self::Sent,
            "drafts" => Self::Drafts,
            "archive" => Self::Archive,
            "trash" => Self::Trash,
            "spam" => Self::Spam,
            _ => Self::Custom,
        }
    }
}

/// A folder as the sidebar shows it, with local counters.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderView {
    pub id: i64,
    pub account_id: String,
    pub name: String,
    pub path: String,
    pub special: SpecialFolder,
    pub unread: i64,
    pub total: i64,
    pub subscribed: bool,
}

/// One row of the message list.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageSummary {
    pub id: i64,
    pub account_id: String,
    pub folder_id: i64,
    pub folder_name: String,
    pub uid: u32,
    pub thread_id: String,
    pub subject: String,
    pub from_name: String,
    pub from_addr: String,
    pub to_addrs: Vec<String>,
    pub date_ms: i64,
    pub preview: String,
    pub flags: u32,
    pub has_attachments: bool,
    pub size: i64,
    pub labels: Vec<String>,
}

impl MessageSummary {
    pub fn is_unread(&self) -> bool {
        self.flags & FLAG_SEEN == 0
    }

    pub fn is_flagged(&self) -> bool {
        self.flags & FLAG_FLAGGED != 0
    }

    pub fn is_draft(&self) -> bool {
        self.flags & FLAG_DRAFT != 0
    }
}

/// An attachment metadata row; the bytes live on disk once downloaded.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentView {
    pub id: i64,
    pub message_id: i64,
    pub filename: String,
    pub content_type: String,
    pub size: i64,
    pub cid: Option<String>,
    pub downloaded: bool,
}

/// A message with its body, for the reading pane and `email_read`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageDetail {
    pub summary: MessageSummary,
    pub cc_addrs: Vec<String>,
    pub message_id: String,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    /// Plain-text fallback, always available once the body was fetched.
    pub body_text: Option<String>,
    /// Sanitized HTML (allowlist only). `None` while the body is pending.
    pub body_html: Option<String>,
    /// The render model the GPUI pane draws, built from the sanitized HTML.
    pub body_doc: Option<RenderDoc>,
    /// True when the body must still be downloaded from the server.
    pub body_pending: bool,
    pub has_remote_images: bool,
    pub attachments: Vec<AttachmentView>,
}

/// A name/address pair as shown in headers and compose fields.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mailbox {
    pub name: String,
    pub address: String,
}

impl Mailbox {
    pub fn format(&self) -> String {
        if self.name.trim().is_empty() {
            self.address.clone()
        } else {
            format!("{} <{}>", self.name, self.address)
        }
    }
}

/// The actions a rule can take when it matches.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleActions {
    #[serde(default)]
    pub mark_read: bool,
    #[serde(default)]
    pub star: bool,
    #[serde(default)]
    pub archive: bool,
    #[serde(default)]
    pub trash: bool,
    #[serde(default)]
    pub move_to: Option<String>,
    #[serde(default)]
    pub add_label: Option<String>,
}

impl RuleActions {
    pub fn is_empty(&self) -> bool {
        !self.mark_read
            && !self.star
            && !self.archive
            && !self.trash
            && self.move_to.is_none()
            && self.add_label.is_none()
    }
}

/// A user-managed filter rule. Empty match fields match everything.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    /// `None` applies the rule to every account.
    pub account_id: Option<String>,
    pub name: String,
    pub enabled: bool,
    pub match_from: String,
    pub match_subject: String,
    pub match_folder: String,
    pub actions: RuleActions,
    pub created_ms: i64,
}

/// What the rules form sends.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub match_from: String,
    #[serde(default)]
    pub match_subject: String,
    #[serde(default)]
    pub match_folder: String,
    #[serde(default)]
    pub actions: RuleActions,
}

fn default_true() -> bool {
    true
}

/// One attachment the compose form picked from disk.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeAttachment {
    pub path: String,
    pub filename: String,
}

/// What the compose form sends. `body` is plain text; `body_html` is an
/// optional sanitized HTML alternative generated from markdown in the UI.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeInput {
    pub account_id: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub cc: String,
    #[serde(default)]
    pub bcc: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub body_html: Option<String>,
    /// Message-ID this compose answers; set for reply/forward.
    #[serde(default)]
    pub in_reply_to_message_id: Option<String>,
    #[serde(default)]
    pub references: Vec<String>,
    /// Set when saving over an existing local draft.
    #[serde(default)]
    pub draft_id: Option<i64>,
    #[serde(default)]
    pub attachments: Vec<ComposeAttachment>,
}

/// Result of the connection test the account form runs.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestReport {
    pub imap_ok: bool,
    pub imap_error: Option<String>,
    pub smtp_ok: bool,
    pub smtp_error: Option<String>,
}

impl TestReport {
    pub fn ok(&self) -> bool {
        self.imap_ok && self.smtp_ok
    }
}

/// What one sync run achieved.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub account_id: String,
    pub folders: usize,
    pub new_messages: usize,
    pub updated_flags: usize,
    pub error: Option<String>,
    pub finished_ms: i64,
}

/// Per-account runtime status for the UI.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountStatus {
    pub account: EmailAccount,
    pub unread_total: i64,
    pub last_sync_ms: Option<i64>,
    pub last_error: Option<String>,
    pub syncing: bool,
}

/// Filters for the message list and `email_list` / `email_search`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageQuery {
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub folder_id: Option<i64>,
    #[serde(default)]
    pub folder_special: Option<SpecialFolder>,
    #[serde(default)]
    pub unread_only: bool,
    #[serde(default)]
    pub flagged_only: bool,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: usize,
    #[serde(default)]
    pub offset: usize,
}

fn default_limit() -> usize {
    50
}

/// The render model the reading pane draws. Built from sanitized HTML only,
/// so it can never carry scripts, iframes or remote loads by itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderDoc {
    pub blocks: Vec<RenderBlock>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum RenderBlock {
    Paragraph {
        inlines: Vec<RenderInline>,
    },
    Heading {
        level: u8,
        inlines: Vec<RenderInline>,
    },
    List {
        ordered: bool,
        items: Vec<Vec<RenderInline>>,
    },
    Quote {
        inlines: Vec<RenderInline>,
    },
    Code {
        text: String,
    },
    Hr,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum RenderInline {
    Text {
        text: String,
    },
    Bold {
        inlines: Vec<RenderInline>,
    },
    Italic {
        inlines: Vec<RenderInline>,
    },
    Underline {
        inlines: Vec<RenderInline>,
    },
    Strike {
        inlines: Vec<RenderInline>,
    },
    Code {
        text: String,
    },
    Link {
        href: String,
        inlines: Vec<RenderInline>,
    },
    /// A remote image. The pane shows a placeholder until the user asks to
    /// show images for this message; then `local_path` points at the cached
    /// download.
    Image {
        url: String,
        alt: String,
        cid: Option<String>,
        local_path: Option<String>,
    },
    Break,
}

impl RenderInline {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    /// The plain-text content, for previews and fallbacks.
    pub fn plain(&self) -> String {
        match self {
            Self::Text { text } | Self::Code { text } => text.clone(),
            Self::Bold { inlines }
            | Self::Italic { inlines }
            | Self::Underline { inlines }
            | Self::Strike { inlines }
            | Self::Link { inlines, .. } => inlines.iter().map(Self::plain).collect(),
            Self::Image { alt, .. } => alt.clone(),
            Self::Break => "\n".into(),
        }
    }
}

impl RenderBlock {
    pub fn plain(&self) -> String {
        match self {
            Self::Paragraph { inlines }
            | Self::Heading { inlines, .. }
            | Self::Quote { inlines } => inlines.iter().map(RenderInline::plain).collect(),
            Self::List { items, .. } => items
                .iter()
                .map(|item| item.iter().map(RenderInline::plain).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n"),
            Self::Code { text } => text.clone(),
            Self::Hr => String::new(),
        }
    }
}

impl RenderDoc {
    pub fn plain(&self) -> String {
        self.blocks
            .iter()
            .map(RenderBlock::plain)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn remote_images(&self) -> Vec<String> {
        fn walk(inlines: &[RenderInline], out: &mut Vec<String>) {
            for inline in inlines {
                match inline {
                    RenderInline::Image { url, .. } => out.push(url.clone()),
                    RenderInline::Bold { inlines }
                    | RenderInline::Italic { inlines }
                    | RenderInline::Underline { inlines }
                    | RenderInline::Strike { inlines }
                    | RenderInline::Link { inlines, .. } => walk(inlines, out),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        for block in &self.blocks {
            match block {
                RenderBlock::Paragraph { inlines }
                | RenderBlock::Heading { inlines, .. }
                | RenderBlock::Quote { inlines } => walk(inlines, &mut out),
                RenderBlock::List { items, .. } => {
                    for item in items {
                        walk(item, &mut out);
                    }
                }
                _ => {}
            }
        }
        out.sort();
        out.dedup();
        out
    }
}
