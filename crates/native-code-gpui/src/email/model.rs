//! Shared vocabulary for the Email view: the sidebar selection (smart
//! entries and real folders), the message queries they map to, and the date
//! and avatar helpers the three panes draw with.
use chrono::Datelike;
use native_code_core::email::{FolderView, MessageQuery, RenderBlock, RenderInline, SpecialFolder};
use std::path::PathBuf;

/// The Email view's three panes: a calm sidebar, a scannable list and the
/// reading surface. Fixed widths keep the geometry stable across refreshes.
pub(crate) const SIDEBAR_WIDTH: f32 = 232.;
pub(crate) const LIST_WIDTH: f32 = 348.;
/// The shared height of the sidebar and message-list header bars.
pub(crate) const PANE_HEADER: f32 = 52.;

/// The smart entries above the account's own folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SmartFolder {
    Inbox,
    Unread,
    Flagged,
    Drafts,
    Sent,
    Archive,
    Trash,
}

impl SmartFolder {
    pub(crate) const ALL: [SmartFolder; 7] = [
        SmartFolder::Inbox,
        SmartFolder::Unread,
        SmartFolder::Flagged,
        SmartFolder::Drafts,
        SmartFolder::Sent,
        SmartFolder::Archive,
        SmartFolder::Trash,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Inbox => "Inbox",
            Self::Unread => "Unread",
            Self::Flagged => "Starred",
            Self::Drafts => "Drafts",
            Self::Sent => "Sent",
            Self::Archive => "Archive",
            Self::Trash => "Trash",
        }
    }

    pub(crate) fn icon(self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Unread => "circle-dot",
            Self::Flagged => "star",
            Self::Drafts => "file",
            Self::Sent => "send",
            Self::Archive => "archive",
            Self::Trash => "trash",
        }
    }

    /// The special folder this entry lists, when it maps to one.
    pub(crate) fn special(self) -> Option<SpecialFolder> {
        match self {
            Self::Inbox => Some(SpecialFolder::Inbox),
            Self::Drafts => Some(SpecialFolder::Drafts),
            Self::Sent => Some(SpecialFolder::Sent),
            Self::Archive => Some(SpecialFolder::Archive),
            Self::Trash => Some(SpecialFolder::Trash),
            Self::Unread | Self::Flagged => None,
        }
    }
}

/// What the sidebar has selected: a smart entry, one real folder, or the
/// rules list (which replaces the message list and reading pane).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Selection {
    Smart(SmartFolder),
    Folder(i64),
    Rules,
}

impl Selection {
    pub(crate) fn label(self, folders: &[FolderView]) -> String {
        match self {
            Self::Smart(smart) => smart.label().to_owned(),
            Self::Folder(id) => folders
                .iter()
                .find(|folder| folder.id == id)
                .map(|folder| folder.name.clone())
                .unwrap_or_else(|| "Folder".into()),
            Self::Rules => "Rules".into(),
        }
    }

    /// The message query this selection lists, scoped to one account.
    /// `None` for the rules entry, which lists no messages.
    pub(crate) fn query(self, account_id: &str) -> Option<MessageQuery> {
        let mut query = MessageQuery {
            account_id: Some(account_id.to_owned()),
            limit: 200,
            ..Default::default()
        };
        match self {
            Self::Smart(SmartFolder::Unread) => query.unread_only = true,
            Self::Smart(SmartFolder::Flagged) => query.flagged_only = true,
            Self::Smart(smart) => query.folder_special = smart.special(),
            Self::Folder(id) => query.folder_id = Some(id),
            Self::Rules => return None,
        }
        Some(query)
    }
}

/// The date a message row shows: the time today, the day this year, the
/// full date before that.
pub(crate) fn list_date(ms: i64) -> String {
    let Some(date) = chrono::DateTime::from_timestamp_millis(ms) else {
        return String::new();
    };
    let now = chrono::Utc::now();
    if date.date_naive() == now.date_naive() {
        date.format("%H:%M").to_string()
    } else if date.year() == now.year() {
        date.format("%b %-d").to_string()
    } else {
        date.format("%Y-%m-%d").to_string()
    }
}

/// The full header date of an open message.
pub(crate) fn full_date(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|date| date.format("%a, %e %b %Y %H:%M").to_string())
        .unwrap_or_default()
}

/// The compact unread counter shown on the navigation badges: counts above
/// 99 clamp to "99+" so the pill never grows past its reserved slot.
pub(crate) fn unread_badge_label(count: i64) -> String {
    if count > 99 {
        "99+".to_owned()
    } else {
        count.max(0).to_string()
    }
}

/// A byte count as a short human label ("12 KB").
pub(crate) fn size_label(bytes: i64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
    }
}

/// Patches `local_path` on every image inline whose URL was downloaded,
/// walking one render block. Used to update the open message in place after
/// `fetch_remote_images` without re-reading it from SQLite.
pub(crate) fn patch_image_paths_block(block: &mut RenderBlock, mapping: &[(String, PathBuf)]) {
    fn fix(inlines: &mut [RenderInline], mapping: &[(String, PathBuf)]) {
        for inline in inlines.iter_mut() {
            match inline {
                RenderInline::Image {
                    url, local_path, ..
                } => {
                    if let Some((_, path)) = mapping.iter().find(|(found, _)| found == url) {
                        *local_path = Some(path.to_string_lossy().into_owned());
                    }
                }
                RenderInline::Bold { inlines }
                | RenderInline::Italic { inlines }
                | RenderInline::Underline { inlines }
                | RenderInline::Strike { inlines }
                | RenderInline::Link { inlines, .. } => fix(inlines, mapping),
                _ => {}
            }
        }
    }
    match block {
        RenderBlock::Paragraph { inlines }
        | RenderBlock::Heading { inlines, .. }
        | RenderBlock::Quote { inlines } => fix(inlines, mapping),
        RenderBlock::List { items, .. } => {
            for item in items.iter_mut() {
                fix(item, mapping);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unread_badge_clamps_to_ninety_nine_plus() {
        assert_eq!(unread_badge_label(0), "0");
        assert_eq!(unread_badge_label(7), "7");
        assert_eq!(unread_badge_label(99), "99");
        assert_eq!(unread_badge_label(100), "99+");
        assert_eq!(unread_badge_label(-4), "0");
    }

    #[test]
    fn smart_folder_queries_scope_the_account() {
        let inbox = Selection::Smart(SmartFolder::Inbox)
            .query("acc_1")
            .expect("inbox query");
        assert_eq!(inbox.account_id.as_deref(), Some("acc_1"));
        assert_eq!(inbox.folder_special, Some(SpecialFolder::Inbox));
        let unread = Selection::Smart(SmartFolder::Unread)
            .query("acc_1")
            .expect("unread query");
        assert!(unread.unread_only);
        let rules = Selection::Rules;
        assert!(rules.query("acc_1").is_none());
    }
}
