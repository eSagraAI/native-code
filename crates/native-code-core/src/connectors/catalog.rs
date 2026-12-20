//! Curated catalog of the apps Native Code exposes to agents. The Composio
//! slugs follow the public Composio toolkit catalog
//! (https://docs.composio.dev/toolkits); apps with a direct backend also know
//! which local MCP server can serve them without Composio.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectSupport {
    None,
    GitHub,
    GoogleWorkspace,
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
];

pub fn category_label(id: &str) -> &'static str {
    CATEGORIES
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, label)| *label)
        .unwrap_or("Other")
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
}
