//! The rules engine. Rules match on sender, subject and folder (all
//! case-insensitive; empty fields match everything) and plan actions that
//! the sync engine executes: local flag/label changes immediately, folder
//! moves on the server with the open session.
use super::types::{Rule, RuleActions, SpecialFolder, FLAG_FLAGGED, FLAG_SEEN};

/// True when every non-empty match field matches. Matching is
/// case-insensitive substring for sender/subject and case-insensitive
/// equality for the folder (path or display name).
pub fn rule_matches(
    rule: &Rule,
    from_addr: &str,
    from_name: &str,
    subject: &str,
    folder_path: &str,
    folder_name: &str,
) -> bool {
    if !rule.enabled {
        return false;
    }
    let from_match = rule.match_from.trim();
    if !from_match.is_empty() {
        let needle = from_match.to_ascii_lowercase();
        let haystack = format!("{from_addr} {from_name}").to_ascii_lowercase();
        if !haystack.contains(&needle) {
            return false;
        }
    }
    let subject_match = rule.match_subject.trim();
    if !subject_match.is_empty()
        && !subject
            .to_ascii_lowercase()
            .contains(&subject_match.to_ascii_lowercase())
    {
        return false;
    }
    let folder_match = rule.match_folder.trim();
    if !folder_match.is_empty() {
        let wanted = folder_match.to_ascii_lowercase();
        if folder_path.to_ascii_lowercase() != wanted && folder_name.to_ascii_lowercase() != wanted
        {
            return false;
        }
    }
    true
}

/// The concrete actions a matched rule performs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlannedActions {
    /// Flags to add locally (and on the server during sync).
    pub flags_add: u32,
    /// Labels to attach locally.
    pub labels: Vec<String>,
    /// Move to a special folder (archive/trash).
    pub move_to_special: Option<SpecialFolder>,
    /// Move to an explicit folder path; wins over `move_to_special`.
    pub move_to_path: Option<String>,
}

impl PlannedActions {
    pub fn is_noop(&self) -> bool {
        self.flags_add == 0
            && self.labels.is_empty()
            && self.move_to_special.is_none()
            && self.move_to_path.is_none()
    }
}

/// Translates rule actions into a plan. An explicit `move_to` wins over
/// archive/trash; trash wins over archive.
pub fn plan(actions: &RuleActions) -> PlannedActions {
    let mut planned = PlannedActions::default();
    if actions.mark_read {
        planned.flags_add |= FLAG_SEEN;
    }
    if actions.star {
        planned.flags_add |= FLAG_FLAGGED;
    }
    if let Some(label) = actions
        .add_label
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        planned.labels.push(label.to_owned());
    }
    if actions.trash {
        planned.move_to_special = Some(SpecialFolder::Trash);
    } else if actions.archive {
        planned.move_to_special = Some(SpecialFolder::Archive);
    }
    if let Some(path) = actions
        .move_to
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        planned.move_to_path = Some(path.to_owned());
        planned.move_to_special = None;
    }
    planned
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(from: &str, subject: &str, folder: &str) -> Rule {
        Rule {
            id: "r1".into(),
            account_id: None,
            name: "test".into(),
            enabled: true,
            match_from: from.into(),
            match_subject: subject.into(),
            match_folder: folder.into(),
            actions: RuleActions::default(),
            created_ms: 0,
        }
    }

    #[test]
    fn empty_fields_match_everything() {
        let rule = rule("", "", "");
        assert!(rule_matches(&rule, "a@x.com", "A", "Hi", "INBOX", "INBOX"));
    }

    #[test]
    fn matches_sender_and_subject_case_insensitively() {
        let rule = rule("news@", "Digest", "");
        assert!(rule_matches(
            &rule,
            "News@Example.com",
            "News",
            "Weekly digest #4",
            "INBOX",
            "INBOX"
        ));
        assert!(!rule_matches(
            &rule,
            "bob@example.com",
            "Bob",
            "Weekly digest",
            "INBOX",
            "INBOX"
        ));
        assert!(!rule_matches(
            &rule,
            "news@example.com",
            "News",
            "Other",
            "INBOX",
            "INBOX"
        ));
    }

    #[test]
    fn matches_folder_by_path_or_name() {
        let rule = rule("", "", "Projects/2024");
        assert!(rule_matches(
            &rule,
            "a@x.com",
            "",
            "s",
            "Projects/2024",
            "2024"
        ));
        assert!(rule_matches(
            &rule,
            "a@x.com",
            "",
            "s",
            "Other",
            "Projects/2024"
        ));
        assert!(!rule_matches(&rule, "a@x.com", "", "s", "INBOX", "INBOX"));
    }

    #[test]
    fn disabled_rules_never_match() {
        let mut rule = rule("", "", "");
        rule.enabled = false;
        assert!(!rule_matches(&rule, "a@x.com", "", "s", "INBOX", "INBOX"));
    }

    #[test]
    fn plans_actions_with_precedence() {
        let planned = plan(&RuleActions {
            mark_read: true,
            star: true,
            add_label: Some("news".into()),
            archive: true,
            ..Default::default()
        });
        assert_eq!(planned.flags_add, FLAG_SEEN | FLAG_FLAGGED);
        assert_eq!(planned.labels, vec!["news".to_owned()]);
        assert_eq!(planned.move_to_special, Some(SpecialFolder::Archive));

        // Explicit move wins over archive; trash wins over archive.
        let planned = plan(&RuleActions {
            archive: true,
            trash: true,
            move_to: Some("Projects".into()),
            ..Default::default()
        });
        assert_eq!(planned.move_to_path.as_deref(), Some("Projects"));
        assert_eq!(planned.move_to_special, None);

        let planned = plan(&RuleActions {
            archive: true,
            trash: true,
            ..Default::default()
        });
        assert_eq!(planned.move_to_special, Some(SpecialFolder::Trash));

        assert!(plan(&RuleActions::default()).is_noop());
    }
}
