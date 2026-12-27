//! Built-in automation templates. The catalog is local data shipped with the
//! app; search, filtering and grouping are pure so both the Automations gallery
//! and the Marketplace Templates tab share the same semantics.
use serde::{Deserialize, Serialize};

/// Categories used by the gallery and Marketplace filters.
pub const TEMPLATE_CATEGORIES: &[(&str, &str)] = &[
    ("all", "All"),
    ("popular", "Popular"),
    ("review", "Code Review"),
    ("security", "Security"),
    ("incidents", "Incidents & Triage"),
    ("research", "Data & Research"),
    ("environment", "Environment"),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationTemplate {
    pub id: String,
    pub category: String,
    #[serde(default)]
    pub popular: bool,
    pub icon: String,
    pub name: String,
    pub description: String,
    pub prompt: String,
    pub trigger: serde_json::Value,
    pub trigger_label: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TemplateSort {
    /// Catalog order with popular templates first when no category is active.
    #[default]
    Featured,
    /// Alphabetical by name.
    Name,
}

impl TemplateSort {
    pub const ALL: [Self; 2] = [Self::Featured, Self::Name];

    pub fn id(self) -> &'static str {
        match self {
            Self::Featured => "featured",
            Self::Name => "name",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Featured => "Featured",
            Self::Name => "A–Z",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Featured => Self::Name,
            Self::Name => Self::Featured,
        }
    }
}

/// Parses the bundled catalog. The JSON ships inside the binary, so an empty
/// list only means the fixture itself is broken (covered by unit tests).
pub fn templates() -> Vec<AutomationTemplate> {
    serde_json::from_str(include_str!("templates.json")).unwrap_or_default()
}

pub fn category_label(id: &str) -> &'static str {
    TEMPLATE_CATEGORIES
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, label)| *label)
        .unwrap_or("Other")
}

pub fn normalize_category(category: &str) -> String {
    let category = category.trim();
    if category.is_empty()
        || category == "all"
        || !TEMPLATE_CATEGORIES.iter().any(|(id, _)| *id == category)
    {
        "all".to_owned()
    } else {
        category.to_owned()
    }
}

pub fn matches_template_query(template: &AutomationTemplate, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let category = category_label(&template.category);
    [
        template.id.as_str(),
        template.name.as_str(),
        template.description.as_str(),
        template.prompt.as_str(),
        template.trigger_label.as_str(),
        template.category.as_str(),
        category,
    ]
    .iter()
    .any(|value| value.to_lowercase().contains(&query))
}

pub fn sort_templates(templates: &mut [AutomationTemplate], sort: TemplateSort) {
    match sort {
        TemplateSort::Featured => templates.sort_by_key(|template| !template.popular),
        TemplateSort::Name => templates.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        }),
    }
}

/// Applies the category, search query and sort. Category "popular" keeps the
/// popular subset; "all" keeps every template.
pub fn filter_templates(
    templates: &[AutomationTemplate],
    query: &str,
    category: &str,
    sort: TemplateSort,
) -> Vec<AutomationTemplate> {
    let category = normalize_category(category);
    let mut matched: Vec<AutomationTemplate> = templates
        .iter()
        .filter(|template| match category.as_str() {
            "all" => true,
            "popular" => template.popular,
            other => template.category == other,
        })
        .filter(|template| matches_template_query(template, query))
        .cloned()
        .collect();
    sort_templates(&mut matched, sort);
    matched
}

pub fn category_counts(
    templates: &[AutomationTemplate],
) -> Vec<(&'static str, &'static str, usize)> {
    TEMPLATE_CATEGORIES
        .iter()
        .map(|(id, label)| {
            let count = match *id {
                "all" => templates.len(),
                "popular" => templates.iter().filter(|template| template.popular).count(),
                other => templates
                    .iter()
                    .filter(|template| template.category == other)
                    .count(),
            };
            (*id, *label, count)
        })
        .collect()
}

/// One category section of the grouped Templates view.
#[derive(Clone, Debug, PartialEq)]
pub struct TemplateSection {
    pub id: String,
    pub label: String,
    pub templates: Vec<AutomationTemplate>,
}

/// Groups templates by their category in catalog order, omitting empty
/// categories and appending unknown future categories at the end.
pub fn group_template_sections(templates: Vec<AutomationTemplate>) -> Vec<TemplateSection> {
    let mut sections = Vec::new();
    for (id, label) in TEMPLATE_CATEGORIES.iter().skip(2) {
        let matched: Vec<AutomationTemplate> = templates
            .iter()
            .filter(|template| template.category == *id)
            .cloned()
            .collect();
        if !matched.is_empty() {
            sections.push(TemplateSection {
                id: (*id).to_owned(),
                label: (*label).to_owned(),
                templates: matched,
            });
        }
    }
    let mut others: Vec<String> = Vec::new();
    for template in &templates {
        if !TEMPLATE_CATEGORIES
            .iter()
            .any(|(id, _)| *id == template.category)
            && !others.contains(&template.category)
        {
            others.push(template.category.clone());
        }
    }
    for category in others {
        let matched: Vec<AutomationTemplate> = templates
            .iter()
            .filter(|template| template.category == category)
            .cloned()
            .collect();
        sections.push(TemplateSection {
            label: category.clone(),
            id: category,
            templates: matched,
        });
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_catalog_is_well_formed_and_categorized() {
        let templates = templates();
        assert_eq!(templates.len(), 14);
        assert_eq!(
            templates.iter().filter(|template| template.popular).count(),
            4
        );
        let mut ids: Vec<&str> = templates
            .iter()
            .map(|template| template.id.as_str())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), templates.len());
        for template in &templates {
            assert!(!template.name.trim().is_empty());
            assert!(!template.description.trim().is_empty());
            assert!(!template.prompt.trim().is_empty());
            assert!(!template.trigger_label.trim().is_empty());
            assert!(
                TEMPLATE_CATEGORIES
                    .iter()
                    .any(|(id, _)| *id == template.category),
                "{} has unknown category {}",
                template.id,
                template.category
            );
            assert!(
                template
                    .trigger
                    .get("kind")
                    .and_then(|v| v.as_str())
                    .is_some(),
                "{} trigger has no kind",
                template.id
            );
        }
        let counts = category_counts(&templates);
        assert_eq!(counts[0], ("all", "All", 14));
        assert_eq!(counts[1], ("popular", "Popular", 4));
        assert_eq!(counts[2], ("review", "Code Review", 4));
        let sum: usize = counts.iter().skip(2).map(|(_, _, count)| *count).sum();
        assert_eq!(sum, 14);
    }

    #[test]
    fn filters_combine_category_query_and_sort() {
        let templates = templates();
        let review = filter_templates(&templates, "", "review", TemplateSort::Featured);
        assert_eq!(review.len(), 4);
        assert!(review.iter().all(|template| template.category == "review"));
        let popular = filter_templates(&templates, "", "popular", TemplateSort::Featured);
        assert_eq!(popular.len(), 4);
        assert!(popular.iter().all(|template| template.popular));
        let security = filter_templates(&templates, "SECURITY", "all", TemplateSort::Featured);
        assert!(security
            .iter()
            .any(|template| template.id == "scan-vulnerabilities"));
        let by_prompt = filter_templates(&templates, "pull request", "all", TemplateSort::Featured);
        assert!(by_prompt.len() >= 2);
        let none = filter_templates(&templates, "zzz-no-template", "all", TemplateSort::Featured);
        assert!(none.is_empty());
        assert_eq!(
            filter_templates(&templates, "", "bogus", TemplateSort::Featured).len(),
            templates.len()
        );
        let by_name = filter_templates(&templates, "", "all", TemplateSort::Name);
        let names: Vec<String> = by_name.iter().map(|t| t.name.to_lowercase()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        let featured = filter_templates(&templates, "", "all", TemplateSort::Featured);
        assert!(featured[..4].iter().all(|template| template.popular));
        assert_eq!(TemplateSort::Featured.next(), TemplateSort::Name);
        assert_eq!(TemplateSort::Name.next(), TemplateSort::Featured);
    }

    #[test]
    fn sections_follow_catalog_order_and_keep_every_template() {
        let templates = templates();
        let sections = group_template_sections(templates.clone());
        let ids: Vec<&str> = sections.iter().map(|section| section.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["review", "security", "incidents", "research", "environment"]
        );
        assert_eq!(
            sections.iter().map(|s| s.templates.len()).sum::<usize>(),
            templates.len()
        );
        assert_eq!(category_label("review"), "Code Review");
        assert_eq!(category_label("unknown"), "Other");
        assert_eq!(normalize_category(" all "), "all");
        assert_eq!(normalize_category("bogus"), "all");
        assert_eq!(normalize_category("security"), "security");
    }

    #[test]
    fn unknown_future_category_is_grouped_at_the_end() {
        let mut templates = templates();
        let mut future = templates[0].clone();
        future.id = "future-template".into();
        future.category = "compliance".into();
        templates.push(future);
        let sections = group_template_sections(templates);
        let last = sections.last().unwrap();
        assert_eq!(last.id, "compliance");
        assert_eq!(last.label, "compliance");
        assert_eq!(last.templates.len(), 1);
    }
}
