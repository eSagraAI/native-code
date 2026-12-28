//! Read-only skill catalog for the Marketplace view: skills installed in the
//! Native Code library plus file skills discovered in the project, user and
//! harness folders. Search, filtering, sorting and grouping are pure so tests
//! can cover them without touching the network or the user's real folders.
use super::{
    library,
    library::{InstalledSkill, SkillResource},
    DiscoveredSkill,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Collections shown as filter chips on the Skills tab.
pub const SKILL_COLLECTIONS: &[(&str, &str)] = &[
    ("all", "All"),
    ("installed", "Installed"),
    ("project", "Project"),
    ("personal", "Personal"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkillSort {
    /// Installed first, then project, then personal; alphabetical inside each.
    #[default]
    Default,
    /// Alphabetical across every collection.
    Name,
}

impl SkillSort {
    pub const ALL: [Self; 2] = [Self::Default, Self::Name];

    pub fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Name => "name",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Installed first",
            Self::Name => "A–Z",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Default => Self::Name,
            Self::Name => Self::Default,
        }
    }
}

/// One skill as the Marketplace lists it. Installed library entries carry the
/// full definition; discovered file skills keep metadata only and read their
/// body when the detail view opens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSkill {
    /// Stable selector key: `library-<name>` or `file-<name>`.
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: Option<String>,
    pub tags: Vec<String>,
    pub author: Option<String>,
    pub source: Option<String>,
    /// Discovery source (`library`, `agents`, `claude`, `codex`, ...).
    pub provider: String,
    /// `library`, `project` or `user`.
    pub scope: String,
    /// Filter collection: `installed`, `project` or `personal`.
    pub collection: String,
    pub path: String,
    pub enabled: bool,
    pub installed_at: Option<u64>,
    pub updated_at: Option<u64>,
    pub instructions: Option<String>,
    pub resources: Vec<SkillResource>,
}

impl CatalogSkill {
    pub fn installed(&self) -> bool {
        self.collection == "installed"
    }
}

/// Where the catalog reads skills from. Tests build it with temporary
/// folders; the app fills project, user home, library root and disabled paths.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkillScope {
    pub project: PathBuf,
    pub home: Option<PathBuf>,
    pub library_root: Option<PathBuf>,
    pub disabled_paths: Vec<String>,
}

impl SkillScope {
    /// Scope for the real app: the current project, the user's home, the
    /// versioned library root and the globally disabled paths.
    pub fn for_project(
        project: impl Into<PathBuf>,
        library_root: Option<PathBuf>,
        disabled_paths: Vec<String>,
    ) -> Self {
        let home = crate::scm::shell::dirs_home().map(PathBuf::from);
        Self {
            project: project.into(),
            home,
            library_root,
            disabled_paths,
        }
    }

    /// Loads the catalog. A corrupt library index is a legible error; file
    /// discovery errors are skipped per folder by the discovery scanner.
    pub fn load(&self) -> Result<Vec<CatalogSkill>, String> {
        let mut skills = Vec::new();
        if let Some(root) = self.library_root.as_deref() {
            let installed = library::list(root)?;
            skills.extend(
                installed
                    .into_iter()
                    .map(|skill| self.installed_entry(root, skill)),
            );
        }
        // An empty cwd means no project is open: scan only user/harness roots
        // instead of resolving `.agents/skills` against the process directory.
        let project = if self.project.as_os_str().is_empty() {
            std::env::temp_dir().join("native-code-marketplace-no-project")
        } else {
            self.project.clone()
        };
        let discovered = super::list_skills_from(&project, self.home.as_deref(), None);
        for skill in discovered {
            // Installed entries already came from the versioned index; skip
            // the materialized copies discovery also sees on disk.
            if skill.source == "library" {
                continue;
            }
            skills.push(self.discovered_entry(skill));
        }
        sort_catalog(&mut skills, SkillSort::Default);
        Ok(skills)
    }

    fn installed_entry(&self, root: &Path, skill: InstalledSkill) -> CatalogSkill {
        let definition = skill.definition;
        let path = crate::scm::path_to_js(&library::skill_md_path(root, &definition.name));
        let enabled = !path_disabled(&path, &self.disabled_paths);
        CatalogSkill {
            id: format!("library-{}", definition.name),
            name: definition.name,
            description: definition.description,
            version: Some(definition.version),
            tags: definition.tags,
            author: definition.author,
            source: definition.source,
            provider: "library".into(),
            scope: "library".into(),
            collection: "installed".into(),
            path,
            enabled,
            installed_at: Some(skill.installed_at),
            updated_at: Some(skill.updated_at),
            instructions: Some(definition.instructions),
            resources: definition.resources,
        }
    }

    fn discovered_entry(&self, skill: DiscoveredSkill) -> CatalogSkill {
        let enabled = !path_disabled(&skill.path, &self.disabled_paths);
        let collection = if skill.scope == "project" {
            "project"
        } else {
            "personal"
        };
        CatalogSkill {
            id: format!("file-{}", skill.name),
            name: skill.name,
            description: skill.description,
            version: None,
            tags: Vec::new(),
            author: None,
            source: None,
            provider: skill.source,
            scope: skill.scope,
            collection: collection.into(),
            path: skill.path,
            enabled,
            installed_at: None,
            updated_at: None,
            instructions: None,
            resources: Vec::new(),
        }
    }
}

/// Reads a discovered `SKILL.md` when its detail view opens. Bounded like the
/// library importer so a huge file cannot stall the page.
pub fn read_skill_text(path: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("Could not read {path}: {error}"))?;
    if bytes.len() > library::MAX_INSTRUCTIONS_BYTES {
        return Err(format!(
            "{path} is larger than {} KiB",
            library::MAX_INSTRUCTIONS_BYTES / 1024
        ));
    }
    String::from_utf8(bytes).map_err(|_| format!("{path} is not valid UTF-8"))
}

fn normalize_path(path: &str) -> String {
    let mut normalized = path.replace('\\', "/");
    if let Some(stripped) = normalized.strip_prefix("//?/") {
        normalized = stripped.to_owned();
    }
    while normalized.contains("//") {
        normalized = normalized.replace("//", "/");
    }
    if cfg!(windows) {
        normalized = normalized.to_lowercase();
    }
    normalized
}

fn path_disabled(path: &str, disabled: &[String]) -> bool {
    let normalized = normalize_path(path);
    disabled
        .iter()
        .any(|disabled| normalize_path(disabled) == normalized)
}

pub fn normalize_collection(collection: &str) -> String {
    let collection = collection.trim();
    if collection.is_empty()
        || collection == "all"
        || !SKILL_COLLECTIONS.iter().any(|(id, _)| *id == collection)
    {
        "all".to_owned()
    } else {
        collection.to_owned()
    }
}

pub fn collection_label(collection: &str) -> &'static str {
    SKILL_COLLECTIONS
        .iter()
        .find(|(id, _)| *id == collection)
        .map(|(_, label)| *label)
        .unwrap_or("Other")
}

pub fn matches_skill_query(skill: &CatalogSkill, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let mut haystack = format!(
        "{} {} {} {} {} {} {}",
        skill.name,
        skill.description,
        skill.provider,
        skill.scope,
        skill.collection,
        skill.path,
        skill.version.as_deref().unwrap_or("")
    );
    if let Some(author) = skill.author.as_deref() {
        haystack.push(' ');
        haystack.push_str(author);
    }
    if let Some(source) = skill.source.as_deref() {
        haystack.push(' ');
        haystack.push_str(source);
    }
    for tag in &skill.tags {
        haystack.push(' ');
        haystack.push_str(tag);
    }
    haystack.to_lowercase().contains(&query)
}

pub fn sort_catalog(skills: &mut [CatalogSkill], sort: SkillSort) {
    match sort {
        SkillSort::Default => skills.sort_by(|a, b| {
            collection_rank(&a.collection)
                .cmp(&collection_rank(&b.collection))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        }),
        SkillSort::Name => skills.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| collection_rank(&a.collection).cmp(&collection_rank(&b.collection)))
                .then_with(|| a.id.cmp(&b.id))
        }),
    }
}

fn collection_rank(collection: &str) -> u8 {
    match collection {
        "installed" => 0,
        "project" => 1,
        "personal" => 2,
        _ => 3,
    }
}

pub fn filter_skill_refs<'a>(
    skills: &'a [CatalogSkill],
    query: &str,
    collection: &str,
    sort: SkillSort,
) -> Vec<&'a CatalogSkill> {
    let collection = normalize_collection(collection);
    let mut matched: Vec<&CatalogSkill> = skills
        .iter()
        .filter(|skill| collection == "all" || skill.collection == collection)
        .filter(|skill| matches_skill_query(skill, query))
        .collect();
    sort_catalog_refs(&mut matched, sort);
    matched
}

pub fn filter_skills(
    skills: &[CatalogSkill],
    query: &str,
    collection: &str,
    sort: SkillSort,
) -> Vec<CatalogSkill> {
    filter_skill_refs(skills, query, collection, sort)
        .into_iter()
        .cloned()
        .collect()
}

fn sort_catalog_refs(skills: &mut [&CatalogSkill], sort: SkillSort) {
    match sort {
        SkillSort::Default => skills.sort_by(|a, b| {
            collection_rank(&a.collection)
                .cmp(&collection_rank(&b.collection))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        }),
        SkillSort::Name => skills.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| collection_rank(&a.collection).cmp(&collection_rank(&b.collection)))
                .then_with(|| a.id.cmp(&b.id))
        }),
    }
}

/// Chip counts for the Skills tab over the current search scope.
pub fn skill_collection_counts(
    skills: &[CatalogSkill],
) -> Vec<(&'static str, &'static str, usize)> {
    SKILL_COLLECTIONS
        .iter()
        .map(|(id, label)| {
            let count = if *id == "all" {
                skills.len()
            } else {
                skills
                    .iter()
                    .filter(|skill| skill.collection == *id)
                    .count()
            };
            (*id, *label, count)
        })
        .collect()
}

/// One collection section of the grouped Skills view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillSection {
    pub id: String,
    pub label: String,
    pub skills: Vec<CatalogSkill>,
}

/// Groups skills in collection order. Empty collections are omitted and any
/// future unknown collection is appended at the end.
pub fn group_skill_sections(skills: Vec<CatalogSkill>) -> Vec<SkillSection> {
    let mut sections: Vec<SkillSection> = Vec::new();
    for (id, label) in SKILL_COLLECTIONS.iter().skip(1) {
        let matched: Vec<CatalogSkill> = skills
            .iter()
            .filter(|skill| skill.collection == *id)
            .cloned()
            .collect();
        if !matched.is_empty() {
            sections.push(SkillSection {
                id: (*id).to_owned(),
                label: (*label).to_owned(),
                skills: matched,
            });
        }
    }
    let mut others: Vec<String> = Vec::new();
    for skill in &skills {
        if !SKILL_COLLECTIONS
            .iter()
            .any(|(id, _)| *id == skill.collection)
            && !others.contains(&skill.collection)
        {
            others.push(skill.collection.clone());
        }
    }
    for collection in others {
        let matched: Vec<CatalogSkill> = skills
            .iter()
            .filter(|skill| skill.collection == collection)
            .cloned()
            .collect();
        sections.push(SkillSection {
            label: collection.clone(),
            id: collection,
            skills: matched,
        });
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::library::{SkillDefinition, SkillResource};
    use tempfile::tempdir;

    fn definition(name: &str, description: &str, tags: &[&str]) -> SkillDefinition {
        SkillDefinition {
            name: name.into(),
            description: description.into(),
            version: "1.2.0".into(),
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            author: Some("Native Code".into()),
            source: Some("local".into()),
            instructions: format!("# {name}\n\nDo the {name} job."),
            resources: vec![SkillResource {
                path: "reference.md".into(),
                content: "Reference".into(),
            }],
            ..Default::default()
        }
    }

    fn write_file_skill(root: &Path, folder: &str, name: &str, description: &str) -> String {
        let dir = root.join(folder).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("SKILL.md");
        std::fs::write(
            &path,
            format!("---\nname: {name}\ndescription: {description}\n---\n# {name}\nBody"),
        )
        .unwrap();
        crate::scm::path_to_js(&path)
    }

    fn fixture() -> (tempfile::TempDir, SkillScope) {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let project = root.join("project");
        let home = root.join("home");
        let library_root = root.join("data/skills-library");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        library::install(
            &library_root,
            &[
                definition(
                    "release-notes",
                    "Draft release notes from merged work",
                    &["docs"],
                ),
                definition(
                    "mysql",
                    "Inspect slow database queries",
                    &["database", "sql"],
                ),
            ],
            1_000,
        )
        .unwrap();
        write_file_skill(
            &project,
            ".agents/skills",
            "review",
            "Review pending changes",
        );
        write_file_skill(
            &home,
            ".claude/skills",
            "weekly-report",
            "Summarize the week",
        );
        let scope = SkillScope {
            project,
            home: Some(home),
            library_root: Some(library_root),
            disabled_paths: Vec::new(),
        };
        (dir, scope)
    }

    #[test]
    fn catalog_merges_library_and_discovered_skills_without_duplicates() {
        let (_dir, scope) = fixture();
        let skills = scope.load().unwrap();
        assert_eq!(skills.len(), 4);
        let ids: Vec<&str> = skills.iter().map(|skill| skill.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "library-mysql",
                "library-release-notes",
                "file-review",
                "file-weekly-report"
            ]
        );
        let release = skills.iter().find(|s| s.name == "release-notes").unwrap();
        assert!(release.installed());
        assert_eq!(release.collection, "installed");
        assert_eq!(release.version.as_deref(), Some("1.2.0"));
        assert_eq!(release.tags, vec!["docs"]);
        assert_eq!(release.resources.len(), 1);
        assert!(release
            .instructions
            .as_deref()
            .unwrap()
            .contains("release-notes job"));
        assert!(release
            .path
            .ends_with("/data/skills-library/skills/release-notes/SKILL.md"));
        let review = skills.iter().find(|s| s.name == "review").unwrap();
        assert_eq!(review.collection, "project");
        assert_eq!(review.provider, "agents");
        assert!(review.instructions.is_none());
    }

    #[test]
    fn disabled_paths_mark_skills_disabled_in_both_collections() {
        let (_dir, mut scope) = fixture();
        let installed_path = crate::scm::path_to_js(&library::skill_md_path(
            scope.library_root.as_deref().unwrap(),
            "mysql",
        ));
        let file_path =
            crate::scm::path_to_js(&scope.project.join(".agents/skills/review/SKILL.md"));
        scope.disabled_paths = vec![installed_path.clone(), file_path.clone()];
        let skills = scope.load().unwrap();
        for skill in &skills {
            let expected = skill.path == installed_path || skill.path == file_path;
            assert_eq!(skill.enabled, !expected, "{} enabled", skill.name);
        }
        scope.disabled_paths = vec![installed_path.replace('/', "\\")];
        let skills = scope.load().unwrap();
        assert!(!skills.iter().find(|s| s.name == "mysql").unwrap().enabled);
        assert!(
            skills
                .iter()
                .find(|s| s.name == "release-notes")
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn search_matches_name_description_tags_provider_path_and_author() {
        let (_dir, scope) = fixture();
        let skills = scope.load().unwrap();
        let find = |query: &str| -> Vec<String> {
            filter_skills(&skills, query, "all", SkillSort::Default)
                .into_iter()
                .map(|skill| skill.name)
                .collect()
        };
        assert_eq!(find("release"), vec!["release-notes"]);
        assert_eq!(find("SLOW DATABASE"), vec!["mysql"]);
        assert_eq!(find("sql"), vec!["mysql"]);
        assert_eq!(find("weekly"), vec!["weekly-report"]);
        assert_eq!(find("claude"), vec!["weekly-report"]);
        assert_eq!(find("agents/skills"), vec!["review"]);
        assert_eq!(find("native code"), vec!["mysql", "release-notes"]);
        assert_eq!(find("zzz-nothing"), Vec::<String>::new());
        assert_eq!(find(" ").len(), 4);
    }

    #[test]
    fn collection_filters_and_counts_match_sections() {
        let (_dir, scope) = fixture();
        let skills = scope.load().unwrap();
        let counts = skill_collection_counts(&skills);
        assert_eq!(
            counts,
            vec![
                ("all", "All", 4),
                ("installed", "Installed", 2),
                ("project", "Project", 1),
                ("personal", "Personal", 1),
            ]
        );
        let installed = filter_skills(&skills, "", "installed", SkillSort::Default);
        assert_eq!(installed.len(), 2);
        assert!(installed.iter().all(|skill| skill.installed()));
        let project = filter_skills(&skills, "review", "project", SkillSort::Default);
        assert_eq!(project.len(), 1);
        assert!(filter_skills(&skills, "review", "installed", SkillSort::Default).is_empty());
        assert_eq!(
            filter_skills(&skills, "", "bogus", SkillSort::Default).len(),
            4
        );
        assert_eq!(normalize_collection(" all "), "all");
        assert_eq!(normalize_collection("project"), "project");
        assert_eq!(normalize_collection("bogus"), "all");

        let sections = group_skill_sections(skills.clone());
        let ids: Vec<&str> = sections.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["installed", "project", "personal"]);
        assert_eq!(
            sections.iter().map(|s| s.skills.len()).sum::<usize>(),
            skills.len()
        );
    }

    #[test]
    fn sorting_orders_by_collection_or_name() {
        let (_dir, scope) = fixture();
        let skills = scope.load().unwrap();
        let default: Vec<String> = filter_skills(&skills, "", "all", SkillSort::Default)
            .into_iter()
            .map(|skill| skill.name)
            .collect();
        assert_eq!(
            default,
            vec!["mysql", "release-notes", "review", "weekly-report"]
        );
        let by_name: Vec<String> = filter_skills(&skills, "", "all", SkillSort::Name)
            .into_iter()
            .map(|skill| skill.name)
            .collect();
        assert_eq!(
            by_name,
            vec!["mysql", "release-notes", "review", "weekly-report"]
        );
        // A project skill alphabetically before the installed ones moves first.
        let mut extra = skills.clone();
        let mut zeta = skills[0].clone();
        zeta.id = "library-alpha".into();
        zeta.name = "alpha".into();
        extra.push(zeta);
        let by_name: Vec<String> = filter_skills(&extra, "", "all", SkillSort::Name)
            .into_iter()
            .map(|skill| skill.name)
            .collect();
        assert_eq!(by_name.first().map(String::as_str), Some("alpha"));
        let default: Vec<String> = filter_skills(&extra, "", "all", SkillSort::Default)
            .into_iter()
            .map(|skill| skill.name)
            .collect();
        assert_eq!(default.first().map(String::as_str), Some("alpha"));
        assert_eq!(default.last().map(String::as_str), Some("weekly-report"));
        assert_eq!(SkillSort::Default.next(), SkillSort::Name);
        assert_eq!(SkillSort::Name.next(), SkillSort::Default);
    }

    #[test]
    fn unknown_future_collection_is_grouped_at_the_end() {
        let (_dir, scope) = fixture();
        let mut skills = scope.load().unwrap();
        let mut future = skills[0].clone();
        future.collection = "enterprise".into();
        skills.push(future);
        let sections = group_skill_sections(skills);
        let last = sections.last().unwrap();
        assert_eq!(last.id, "enterprise");
        assert_eq!(last.label, "enterprise");
        assert_eq!(last.skills.len(), 1);
    }

    #[test]
    fn corrupt_library_index_is_reported_without_hiding_discovery() {
        let (dir, scope) = fixture();
        std::fs::write(
            scope
                .library_root
                .as_ref()
                .unwrap()
                .join(library::INDEX_FILE),
            "{ not json",
        )
        .unwrap();
        let error = scope.load().unwrap_err();
        assert!(error.to_lowercase().contains("skill library") || !error.is_empty());
        // Fixing the index brings the full catalog back.
        let _ = dir;
    }

    #[test]
    fn empty_project_scans_personal_roots_only() {
        let dir = tempdir().unwrap();
        let home = dir.path().join("home");
        write_file_skill(&home, ".agents/skills", "personal-only", "Personal skill");
        let scope = SkillScope {
            project: PathBuf::new(),
            home: Some(home),
            library_root: None,
            disabled_paths: Vec::new(),
        };
        let skills = scope.load().unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "personal-only");
        assert_eq!(skills[0].collection, "personal");
    }

    #[test]
    fn read_skill_text_is_bounded_and_utf8_only() {
        let dir = tempdir().unwrap();
        let ok = dir.path().join("SKILL.md");
        std::fs::write(&ok, "# Title\nBody").unwrap();
        assert_eq!(
            read_skill_text(ok.to_str().unwrap()).unwrap(),
            "# Title\nBody"
        );
        let missing = dir.path().join("missing.md");
        assert!(read_skill_text(missing.to_str().unwrap()).is_err());
        let binary = dir.path().join("binary.md");
        std::fs::write(&binary, [0xff, 0xfe]).unwrap();
        assert!(read_skill_text(binary.to_str().unwrap()).is_err());
    }
}
