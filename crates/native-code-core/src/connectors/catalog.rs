//! Curated catalog of the apps Native Code exposes to agents. The Composio
//! slugs follow the public Composio toolkit catalog
//! (https://docs.composio.dev/toolkits); apps with a direct backend also know
//! which local MCP server can serve them without Composio.
//!
//! The full remote Composio catalog is normalized into [`RemoteApp`] entries
//! and cached by the service. Curated apps stay first; remote toolkits fill
//! the rest of the searchable catalog without duplicating curated slugs.
use serde::{Deserialize, Serialize};

const MAX_REMOTE_DESCRIPTION_CHARS: usize = 320;
const MAX_NAME_CHARS: usize = 80;

const REMOTE_ACCENTS: &[u32] = &[
    0x7fa8e8, 0x9aa4b2, 0xd9776b, 0xb08bd8, 0x8fbf8f, 0xd6b36a, 0xd8a0a0, 0x7fb6d8, 0x9b8fe0,
    0xd9a27a, 0x8c93d8,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectSupport {
    None,
    GitHub,
    GoogleWorkspace,
    Cloudflare,
}

#[derive(Clone, Copy, Debug)]
pub struct AppDef {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    pub composio_slug: &'static str,
    pub direct: DirectSupport,
    pub monogram: &'static str,
    pub accent: u32,
}

/// One remote Composio toolkit normalized for storage in the catalog cache
/// and for the combined UI/agent snapshot. No field holds a credential.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteApp {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "other_category")]
    pub category: String,
    #[serde(default)]
    pub logo_url: Option<String>,
    #[serde(default)]
    pub tools_count: u32,
}

fn other_category() -> String {
    "other".to_owned()
}

impl RemoteApp {
    pub fn category_label(&self) -> &'static str {
        category_label(&self.category)
    }
}

pub const CATEGORIES: &[(&str, &str)] = &[
    ("all", "All"),
    ("developer", "Developer"),
    ("google", "Google Workspace"),
    ("communication", "Communication"),
    ("productivity", "Productivity"),
    ("project", "Project Management"),
    ("design", "Design"),
    ("storage", "Storage"),
    ("crm", "CRM"),
    ("support", "Support"),
    ("finance", "Finance"),
    ("other", "Other"),
];

pub fn category_label(id: &str) -> &'static str {
    CATEGORIES
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, label)| *label)
        .unwrap_or("Other")
}

/// Maps Composio's granular toolkit categories to the app's catalog buckets.
/// The API sends many raw category ids; the first one that maps to a known
/// bucket wins and everything unknown lands in `other`.
const REMOTE_CATEGORY_MAP: &[(&str, &str)] = &[
    ("developer-tools", "developer"),
    ("databases", "developer"),
    ("model-context-protocol", "developer"),
    ("app-builder", "developer"),
    ("website-&-app-building", "developer"),
    ("website-builders", "developer"),
    ("security-&-identity-tools", "developer"),
    ("it-operations", "developer"),
    ("server-monitoring", "developer"),
    ("communication", "communication"),
    ("email", "communication"),
    ("team-chat", "communication"),
    ("phone-&-sms", "communication"),
    ("video-conferencing", "communication"),
    ("drip-emails", "communication"),
    ("email-newsletters", "communication"),
    ("transactional-email", "communication"),
    ("notifications", "communication"),
    ("call-tracking", "communication"),
    ("productivity", "productivity"),
    ("calendar", "productivity"),
    ("documents", "productivity"),
    ("notes", "productivity"),
    ("task-management", "productivity"),
    ("scheduling-&-booking", "productivity"),
    ("spreadsheets", "productivity"),
    ("team-collaboration", "productivity"),
    ("forms-&-surveys", "productivity"),
    ("time-tracking-software", "productivity"),
    ("bookmark-managers", "productivity"),
    ("transcription", "productivity"),
    ("analytics", "productivity"),
    ("business-intelligence", "productivity"),
    ("dashboards", "productivity"),
    ("web-search-&-research", "productivity"),
    ("online-courses", "productivity"),
    ("education", "productivity"),
    ("project-management", "project"),
    ("product-management", "project"),
    ("hr-talent-&-recruitment", "project"),
    ("human-resources", "project"),
    ("images-&-design", "design"),
    ("media-generation", "design"),
    ("video-&-audio", "design"),
    ("audio-&-speech", "design"),
    ("video-generation", "design"),
    ("file-management-&-storage", "storage"),
    ("content-&-files", "storage"),
    ("documents-&-ocr", "storage"),
    ("crm", "crm"),
    ("sales-&-crm", "crm"),
    ("contact-management", "crm"),
    ("marketing-automation", "crm"),
    ("marketing", "crm"),
    ("company-data", "crm"),
    ("people-&-contact-data", "crm"),
    ("social-media-marketing", "crm"),
    ("social-media-accounts", "crm"),
    ("seo-&-ai-visibility", "crm"),
    ("ads-&-conversion", "crm"),
    ("customer-support", "support"),
    ("support", "support"),
    ("reviews", "support"),
    ("customer-appreciation", "support"),
    ("accounting", "finance"),
    ("payment-processing", "finance"),
    ("commerce", "finance"),
    ("ecommerce", "finance"),
    ("taxes", "finance"),
    ("fundraising", "finance"),
    ("market-data", "finance"),
    ("proposal-&-invoice-management", "finance"),
];

pub fn normalize_remote_category(categories: &[String]) -> &'static str {
    for category in categories {
        let key = category.trim().to_ascii_lowercase().replace(' ', "-");
        if let Some((_, mapped)) = REMOTE_CATEGORY_MAP.iter().find(|(raw, _)| *raw == key) {
            return mapped;
        }
    }
    "other"
}

/// Normalizes one raw Composio toolkit into a cache-safe [`RemoteApp`].
/// Invalid slugs or empty names are skipped instead of poisoning the cache.
#[allow(clippy::too_many_arguments)]
pub fn normalize_remote_toolkit(
    slug: &str,
    name: &str,
    description: &str,
    categories: &[String],
    logo_url: Option<&str>,
    tools_count: u32,
) -> Option<RemoteApp> {
    let slug = slug.trim();
    if !is_valid_remote_slug(slug) {
        return None;
    }
    let name = name.trim();
    let name = if name.is_empty() {
        slug.replace('_', " ")
    } else {
        truncate_chars(name, MAX_NAME_CHARS)
    };
    let description = truncate_chars(description.trim(), MAX_REMOTE_DESCRIPTION_CHARS);
    let logo_url = logo_url
        .map(str::trim)
        .filter(|url| {
            url.starts_with("https://")
                && url.len() <= 2048
                && !url
                    .chars()
                    .any(|c| c.is_control() || c.is_whitespace() || c == '"' || c == '\'')
        })
        .map(str::to_owned);
    Some(RemoteApp {
        slug: slug.to_owned(),
        name,
        description,
        category: normalize_remote_category(categories).to_owned(),
        logo_url,
        tools_count,
    })
}

pub fn is_valid_remote_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 80
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Deterministic two-letter monogram for remote apps without a brand asset.
pub fn monogram_for_remote(name: &str, slug: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect();
    let mut bot = String::new();
    if words.len() >= 2 {
        for word in words.iter().take(2) {
            if let Some(first) = word.chars().next() {
                bot.extend(first.to_uppercase());
            }
        }
    } else {
        let source = words
            .first()
            .cloned()
            .filter(|word| !word.is_empty())
            .unwrap_or_else(|| slug.replace('_', " "));
        for ch in source.chars().filter(|c| c.is_alphanumeric()).take(2) {
            bot.extend(ch.to_uppercase());
        }
    }
    if bot.is_empty() {
        "?".to_owned()
    } else {
        bot
    }
}

/// Stable accent color derived from the slug so remote cards stay calm and
/// reproducible across sessions.
pub fn accent_for_remote(slug: &str) -> u32 {
    let hash = slug.bytes().fold(2_166_136_261u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
    });
    REMOTE_ACCENTS[(hash as usize) % REMOTE_ACCENTS.len()]
}

fn truncate_chars(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out.trim().to_owned()
}

pub const CATALOG: &[AppDef] = &[
    AppDef {
        id: "github",
        name: "GitHub",
        category: "developer",
        description: "Repositories, issues, pull requests, Actions and code search.",
        composio_slug: "github",
        direct: DirectSupport::GitHub,
        monogram: "GH",
        accent: 0x9aa4b2,
    },
    AppDef {
        id: "gmail",
        name: "Gmail",
        category: "google",
        description: "Read, search, label and draft mail in Gmail.",
        composio_slug: "gmail",
        direct: DirectSupport::GoogleWorkspace,
        monogram: "GM",
        accent: 0xd9776b,
    },
    AppDef {
        id: "googlecalendar",
        name: "Google Calendar",
        category: "google",
        description: "Events, calendars, free/busy and scheduling.",
        composio_slug: "googlecalendar",
        direct: DirectSupport::GoogleWorkspace,
        monogram: "GC",
        accent: 0x7fa8e8,
    },
    AppDef {
        id: "googledrive",
        name: "Google Drive",
        category: "google",
        description: "Files, folders, sharing and uploads in Drive.",
        composio_slug: "googledrive",
        direct: DirectSupport::GoogleWorkspace,
        monogram: "GD",
        accent: 0xd6b36a,
    },
    AppDef {
        id: "googledocs",
        name: "Google Docs",
        category: "google",
        description: "Read and edit Google Docs documents.",
        composio_slug: "googledocs",
        direct: DirectSupport::GoogleWorkspace,
        monogram: "DC",
        accent: 0x7fa8e8,
    },
    AppDef {
        id: "googlesheets",
        name: "Google Sheets",
        category: "google",
        description: "Read and update spreadsheets and ranges.",
        composio_slug: "googlesheets",
        direct: DirectSupport::GoogleWorkspace,
        monogram: "GS",
        accent: 0x8fbf8f,
    },
    AppDef {
        id: "slack",
        name: "Slack",
        category: "communication",
        description: "Channels, messages, threads and canvases.",
        composio_slug: "slack",
        direct: DirectSupport::None,
        monogram: "SL",
        accent: 0xb08bd8,
    },
    AppDef {
        id: "microsoft_365",
        name: "Microsoft 365",
        category: "productivity",
        description: "Outlook mail and calendar, Teams and OneDrive.",
        composio_slug: "microsoft_365",
        direct: DirectSupport::None,
        monogram: "MS",
        accent: 0x7fa8e8,
    },
    AppDef {
        id: "discord",
        name: "Discord",
        category: "communication",
        description: "Servers, channels and messages.",
        composio_slug: "discord",
        direct: DirectSupport::None,
        monogram: "DI",
        accent: 0x8c93d8,
    },
    AppDef {
        id: "notion",
        name: "Notion",
        category: "productivity",
        description: "Pages, databases and search across the workspace.",
        composio_slug: "notion",
        direct: DirectSupport::None,
        monogram: "NO",
        accent: 0xb8b8b8,
    },
    AppDef {
        id: "linear",
        name: "Linear",
        category: "project",
        description: "Issues, projects, cycles and comments.",
        composio_slug: "linear",
        direct: DirectSupport::None,
        monogram: "LI",
        accent: 0x9b8fe0,
    },
    AppDef {
        id: "jira",
        name: "Jira",
        category: "project",
        description: "Issues, boards, sprints and JQL search.",
        composio_slug: "jira",
        direct: DirectSupport::None,
        monogram: "JI",
        accent: 0x7fa8e8,
    },
    AppDef {
        id: "trello",
        name: "Trello",
        category: "project",
        description: "Boards, lists, cards and checklists.",
        composio_slug: "trello",
        direct: DirectSupport::None,
        monogram: "TR",
        accent: 0x7fb6d8,
    },
    AppDef {
        id: "asana",
        name: "Asana",
        category: "project",
        description: "Tasks, projects, teams and portfolios.",
        composio_slug: "asana",
        direct: DirectSupport::None,
        monogram: "AS",
        accent: 0xd8a0a0,
    },
    AppDef {
        id: "clickup",
        name: "ClickUp",
        category: "project",
        description: "Tasks, lists, spaces and docs.",
        composio_slug: "clickup",
        direct: DirectSupport::None,
        monogram: "CU",
        accent: 0xb08bd8,
    },
    AppDef {
        id: "figma",
        name: "Figma",
        category: "design",
        description: "Files, comments, components and design context.",
        composio_slug: "figma",
        direct: DirectSupport::None,
        monogram: "FI",
        accent: 0xd8a0a0,
    },
    AppDef {
        id: "dropbox",
        name: "Dropbox",
        category: "storage",
        description: "Files, folders, sharing and search.",
        composio_slug: "dropbox",
        direct: DirectSupport::None,
        monogram: "DB",
        accent: 0x7fa8e8,
    },
    AppDef {
        id: "box",
        name: "Box",
        category: "storage",
        description: "Files, folders, collaborations and search.",
        composio_slug: "box",
        direct: DirectSupport::None,
        monogram: "BX",
        accent: 0x7fa8e8,
    },
    AppDef {
        id: "stripe",
        name: "Stripe",
        category: "finance",
        description: "Customers, payments, invoices and subscriptions.",
        composio_slug: "stripe",
        direct: DirectSupport::None,
        monogram: "ST",
        accent: 0xb08bd8,
    },
    AppDef {
        id: "paypal",
        name: "PayPal",
        category: "finance",
        description: "Payments, invoices and transactions.",
        composio_slug: "paypal",
        direct: DirectSupport::None,
        monogram: "PP",
        accent: 0x7fa8e8,
    },
    AppDef {
        id: "quickbooks",
        name: "QuickBooks",
        category: "finance",
        description: "Customers, invoices and accounting records.",
        composio_slug: "quickbooks",
        direct: DirectSupport::None,
        monogram: "QB",
        accent: 0x8fbf8f,
    },
    AppDef {
        id: "hubspot",
        name: "HubSpot",
        category: "crm",
        description: "Contacts, companies, deals and tickets.",
        composio_slug: "hubspot",
        direct: DirectSupport::None,
        monogram: "HS",
        accent: 0xd9a27a,
    },
    AppDef {
        id: "salesforce",
        name: "Salesforce",
        category: "crm",
        description: "Accounts, leads, opportunities and records.",
        composio_slug: "salesforce",
        direct: DirectSupport::None,
        monogram: "SF",
        accent: 0x7fb6d8,
    },
    AppDef {
        id: "zendesk",
        name: "Zendesk",
        category: "support",
        description: "Tickets, users, macros and help center.",
        composio_slug: "zendesk",
        direct: DirectSupport::None,
        monogram: "ZE",
        accent: 0x8fbf8f,
    },
    AppDef {
        id: "intercom",
        name: "Intercom",
        category: "support",
        description: "Conversations, contacts and articles.",
        composio_slug: "intercom",
        direct: DirectSupport::None,
        monogram: "IN",
        accent: 0x7fa8e8,
    },
    AppDef {
        id: "zoom",
        name: "Zoom",
        category: "communication",
        description: "Meetings, recordings and participants.",
        composio_slug: "zoom",
        direct: DirectSupport::None,
        monogram: "ZM",
        accent: 0x7fa8e8,
    },
    AppDef {
        id: "confluence",
        name: "Confluence",
        category: "productivity",
        description: "Spaces, pages, comments and search.",
        composio_slug: "confluence",
        direct: DirectSupport::None,
        monogram: "CF",
        accent: 0x7fa8e8,
    },
    AppDef {
        id: "bitbucket",
        name: "Bitbucket",
        category: "developer",
        description: "Repositories, pull requests and pipelines.",
        composio_slug: "bitbucket",
        direct: DirectSupport::None,
        monogram: "BB",
        accent: 0x7fa8e8,
    },
    AppDef {
        id: "vercel",
        name: "Vercel",
        category: "developer",
        description: "Projects, deployments and domains.",
        composio_slug: "vercel",
        direct: DirectSupport::None,
        monogram: "VE",
        accent: 0xb8b8b8,
    },
    AppDef {
        id: "sentry",
        name: "Sentry",
        category: "developer",
        description: "Issues, events and releases.",
        composio_slug: "sentry",
        direct: DirectSupport::None,
        monogram: "SE",
        accent: 0xb08bd8,
    },
    AppDef {
        id: "supabase",
        name: "Supabase",
        category: "developer",
        description: "Projects, tables, SQL and edge functions.",
        composio_slug: "supabase",
        direct: DirectSupport::None,
        monogram: "SB",
        accent: 0x8fbf8f,
    },
    AppDef {
        id: "todoist",
        name: "Todoist",
        category: "productivity",
        description: "Tasks, projects, labels and comments.",
        composio_slug: "todoist",
        direct: DirectSupport::None,
        monogram: "TD",
        accent: 0xd9776b,
    },
    AppDef {
        id: "airtable",
        name: "Airtable",
        category: "productivity",
        description: "Bases, tables, records and views.",
        composio_slug: "airtable",
        direct: DirectSupport::None,
        monogram: "AT",
        accent: 0xd6b36a,
    },
    AppDef {
        id: "calendly",
        name: "Calendly",
        category: "productivity",
        description: "Event types, scheduled events and invitees.",
        composio_slug: "calendly",
        direct: DirectSupport::None,
        monogram: "CA",
        accent: 0x7fb6d8,
    },
    AppDef {
        id: "cloudflare",
        name: "Cloudflare",
        category: "developer",
        description: "DNS, Workers, R2, D1, Pages, WAF and account resources.",
        composio_slug: "cloudflare",
        direct: DirectSupport::Cloudflare,
        monogram: "CF",
        accent: 0xf38020,
    },
];

pub fn find(id: &str) -> Option<&'static AppDef> {
    CATALOG.iter().find(|app| app.id == id)
}

pub fn find_by_composio_slug(slug: &str) -> Option<&'static AppDef> {
    let slug = slug.to_ascii_lowercase();
    CATALOG
        .iter()
        .find(|app| app.composio_slug.eq_ignore_ascii_case(&slug))
}

/// Maps a Google Workspace app to the service name workspace-mcp expects in
/// its `--tools` flag.
pub fn workspace_service(app_id: &str) -> Option<&'static str> {
    match app_id {
        "gmail" => Some("gmail"),
        "googlecalendar" => Some("calendar"),
        "googledrive" => Some("drive"),
        "googledocs" => Some("docs"),
        "googlesheets" => Some("sheets"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_ids_slugs_and_categories_are_unique_and_valid() {
        let mut ids = HashSet::new();
        let mut slugs = HashSet::new();
        for app in CATALOG {
            assert!(ids.insert(app.id), "duplicate id {}", app.id);
            assert!(
                slugs.insert(app.composio_slug),
                "duplicate slug {}",
                app.composio_slug
            );
            assert!(
                CATEGORIES
                    .iter()
                    .any(|(id, _)| *id == app.category && *id != "all"),
                "unknown category {}",
                app.category
            );
            assert!(app
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'));
            assert!(app
                .composio_slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'));
            assert!(!app.monogram.is_empty() && app.monogram.len() <= 3);
        }
        assert_eq!(find("github").unwrap().direct, DirectSupport::GitHub);
        assert_eq!(
            find("cloudflare").unwrap().direct,
            DirectSupport::Cloudflare
        );
        assert_eq!(find("cloudflare").unwrap().composio_slug, "cloudflare");
        assert!(workspace_service("cloudflare").is_none());
        for app in [
            "gmail",
            "googlecalendar",
            "googledrive",
            "googledocs",
            "googlesheets",
        ] {
            assert_eq!(find(app).unwrap().direct, DirectSupport::GoogleWorkspace);
            assert!(workspace_service(app).is_some());
        }
        assert_eq!(find_by_composio_slug("GITHUB").unwrap().id, "github");
        assert!(find("nope").is_none());
        assert!(CATALOG.len() >= 20);
    }

    #[test]
    fn remote_toolkits_normalize_category_logo_and_identity() {
        let app = normalize_remote_toolkit(
            "twilio",
            "Twilio",
            "Send SMS and voice messages from Twilio.",
            &["phone-&-sms".into(), "communication".into()],
            Some("https://logos.composio.dev/api/twilio"),
            42,
        )
        .unwrap();
        assert_eq!(app.slug, "twilio");
        assert_eq!(app.category, "communication");
        assert_eq!(app.category_label(), "Communication");
        assert_eq!(
            app.logo_url.as_deref(),
            Some("https://logos.composio.dev/api/twilio")
        );
        assert_eq!(app.tools_count, 42);
        // Unknown categories fall back to Other; insecure logos are dropped.
        let other = normalize_remote_toolkit(
            "ai_helper",
            "AI Helper",
            "desc",
            &["artificial-intelligence".into()],
            Some("javascript:alert(1)"),
            0,
        )
        .unwrap();
        assert_eq!(other.category, "other");
        assert_eq!(other.category_label(), "Other");
        assert!(other.logo_url.is_none());
        // Invalid slugs are rejected; blank names fall back to the slug.
        assert!(normalize_remote_toolkit("Bad-Slug", "x", "", &[], None, 0).is_none());
        let unnamed = normalize_remote_toolkit("some_app", "  ", "", &[], None, 0).unwrap();
        assert_eq!(unnamed.name, "some app");
        assert_eq!(unnamed.description, "");
    }

    #[test]
    fn remote_monograms_and_accents_are_deterministic() {
        assert_eq!(
            monogram_for_remote("Google BigQuery", "google_bigquery"),
            "GB"
        );
        assert_eq!(monogram_for_remote("Twilio", "twilio"), "TW");
        assert_eq!(monogram_for_remote("x", "x"), "X");
        assert_eq!(accent_for_remote("twilio"), accent_for_remote("twilio"));
        assert!(REMOTE_ACCENTS.contains(&accent_for_remote("twilio")));
        assert!(REMOTE_CATEGORY_MAP
            .iter()
            .all(|(_, mapped)| CATEGORIES.iter().any(|(id, _)| *id == *mapped)));
    }
}
