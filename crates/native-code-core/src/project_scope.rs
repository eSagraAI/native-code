//! Resolves project ownership across a project and its Git worktrees.
//!
//! A Bot assigned to a project may manage To-dos stored with one of that
//! project's worktree paths. Live worktrees come from Git's registry; deleted
//! worktrees still resolve through the `<project>-worktrees` folder convention
//! or through the session that owned the worktree (plan To-dos keep
//! `session_id`).

use crate::files::{is_equal_or_inside, path_key};
use crate::store::Store;
use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Debug)]
struct SessionLink {
    project: String,
    /// Worktree path keys linked to this session by its checkout or settings.
    worktrees: Vec<String>,
}

/// Assigned projects plus every worktree path that belongs to them.
pub struct ProjectScope<'a> {
    store: &'a Store,
    /// `path_key(assigned project)` -> assigned project path.
    projects: HashMap<String, String>,
    /// `path_key(worktree container)` -> assigned project path.
    containers: Vec<(String, String)>,
    /// `path_key(registered worktree)` -> assigned project path.
    worktrees: HashMap<String, String>,
    sessions: OnceCell<HashMap<i64, SessionLink>>,
}

impl<'a> ProjectScope<'a> {
    pub fn new(store: &'a Store, projects: &[String]) -> Self {
        let mut scope = Self {
            store,
            projects: HashMap::new(),
            containers: Vec::new(),
            worktrees: HashMap::new(),
            sessions: OnceCell::new(),
        };
        for project in projects {
            let project = project.trim();
            if project.is_empty() || project == "~" {
                continue;
            }
            let key = path_key(project);
            if scope.projects.contains_key(&key) {
                continue;
            }
            scope.projects.insert(key.clone(), project.to_owned());
            if let Some(container) = worktree_container(project) {
                scope
                    .containers
                    .push((path_key(&container), project.to_owned()));
            }
            if !crate::files::remote::is_remote(Path::new(project)) {
                if let Ok(trees) = crate::git::worktrees(Path::new(project)) {
                    for tree in trees {
                        if tree.main {
                            continue;
                        }
                        let tree_key = path_key(&tree.path);
                        if tree_key != key {
                            scope
                                .worktrees
                                .entry(tree_key)
                                .or_insert_with(|| project.to_owned());
                        }
                    }
                }
            }
        }
        scope
    }

    /// Whether `path` is an assigned project, a registered worktree of one,
    /// follows the project's worktree folder convention, or is linked to an
    /// assigned project by one of its sessions.
    pub fn allows_path(&self, path: &str) -> bool {
        let path = path.trim();
        !path.is_empty() && path != "~" && self.owner_of_path(path).is_some()
    }

    /// Whether a To-do with `project` and optional `session_id` is in scope.
    /// Unassigned To-dos remain shared.
    pub fn allows(&self, project: Option<&str>, session_id: Option<i64>) -> bool {
        let Some(project) = project
            .map(str::trim)
            .filter(|project| !project.is_empty() && *project != "~")
        else {
            return true;
        };
        if self.allows_path(project) {
            return true;
        }
        let Some(session_id) = session_id else {
            return false;
        };
        let key = path_key(project);
        self.session_link(session_id).is_some_and(|link| {
            link.worktrees
                .iter()
                .any(|root| path_is_within_key(&key, root))
        })
    }

    /// Filter match for `todos.list {project}`. A root project filter includes
    /// its worktrees; a worktree filter keeps exact path matching.
    pub fn matches_filter(
        &self,
        project: Option<&str>,
        session_id: Option<i64>,
        filter: &str,
    ) -> bool {
        let Some(project) = project
            .map(str::trim)
            .filter(|project| !project.is_empty() && *project != "~")
        else {
            return false;
        };
        let project_key = path_key(project);
        let filter_key = path_key(filter);
        if project_key == filter_key {
            return true;
        }
        if !self.projects.contains_key(&filter_key) {
            return false;
        }
        if let Some(owner) = self.owner_of_path(project) {
            if path_key(&owner) == filter_key {
                return true;
            }
        }
        let Some(session_id) = session_id else {
            return false;
        };
        self.session_link(session_id).is_some_and(|link| {
            path_key(&link.project) == filter_key
                && link
                    .worktrees
                    .iter()
                    .any(|root| path_is_within_key(&project_key, root))
        })
    }

    fn base_owner_of_path(&self, path: &str) -> Option<String> {
        let key = path_key(path);
        if let Some(project) = self.projects.get(&key) {
            return Some(project.clone());
        }
        if let Some(project) = self.worktrees.get(&key) {
            return Some(project.clone());
        }
        for (tree, project) in &self.worktrees {
            if key.starts_with(&format!("{tree}/")) {
                return Some(project.clone());
            }
        }
        for (container, project) in &self.containers {
            if key.starts_with(&format!("{container}/")) {
                return Some(project.clone());
            }
        }
        None
    }

    fn owner_of_path(&self, path: &str) -> Option<String> {
        if let Some(project) = self.base_owner_of_path(path) {
            return Some(project);
        }
        let key = path_key(path);
        self.sessions
            .get_or_init(|| self.load_session_links())
            .values()
            .find(|link| {
                link.worktrees
                    .iter()
                    .any(|root| path_is_within_key(&key, root))
            })
            .map(|link| link.project.clone())
    }

    fn session_link(&self, session_id: i64) -> Option<&SessionLink> {
        self.sessions
            .get_or_init(|| self.load_session_links())
            .get(&session_id)
    }

    fn load_session_links(&self) -> HashMap<i64, SessionLink> {
        let mut links = HashMap::new();
        let Ok(sessions) = self.store.sessions() else {
            return links;
        };
        let worktrees = self.store.session_worktrees().unwrap_or_default();
        for session in sessions {
            let Some(owner) = self.base_owner_of_path(&session.cwd) else {
                continue;
            };
            let owner_key = path_key(&owner);
            let mut keys = Vec::new();
            let cwd_key = path_key(&session.cwd);
            if cwd_key != owner_key {
                keys.push(cwd_key);
            }
            if let Some(Some(worktree)) = worktrees.get(&session.id) {
                let key = path_key(worktree);
                if key != owner_key && !keys.contains(&key) {
                    keys.push(key);
                }
            }
            if !keys.is_empty() {
                links.insert(
                    session.id,
                    SessionLink {
                        project: owner,
                        worktrees: keys,
                    },
                );
            }
        }
        links
    }
}

fn path_is_within_key(key: &str, root_key: &str) -> bool {
    key == root_key || key.starts_with(&format!("{root_key}/"))
}

/// `<parent>/<name>-worktrees` for a project path.
pub fn worktree_container(project: &str) -> Option<String> {
    let trimmed = project.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    let name = crate::files::leaf_name(trimmed);
    if name.is_empty() {
        return None;
    }
    let parent = crate::files::parent_path(trimmed);
    Some(crate::files::join_path(
        &parent,
        &format!("{name}-worktrees"),
    ))
}

/// Project root inferred from `<project>-worktrees/<worktree>` without touching disk.
fn project_from_worktree_path(path: &str) -> Option<String> {
    let mut current = path.trim().trim_end_matches(['/', '\\']).to_owned();
    loop {
        let parent = crate::files::parent_path(&current);
        if path_key(&parent) == path_key(&current) {
            return None;
        }
        let name = crate::files::leaf_name(&parent);
        if let Some(base) = name
            .strip_suffix("-worktrees")
            .filter(|base| !base.is_empty())
        {
            let parent_parent = crate::files::parent_path(&parent);
            let root = crate::files::join_path(&parent_parent, base);
            if path_key(&root) != path_key(path) {
                return Some(root);
            }
        }
        current = parent;
    }
}

fn same_path(left: &str, right: &str) -> bool {
    if path_key(left) == path_key(right) {
        return true;
    }
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => {
            path_key(&left.to_string_lossy().replace('\\', "/"))
                == path_key(&right.to_string_lossy().replace('\\', "/"))
        }
        _ => false,
    }
}

fn inside(path: &str, root: &str) -> bool {
    if is_equal_or_inside(path, root) {
        return true;
    }
    match (std::fs::canonicalize(path), std::fs::canonicalize(root)) {
        (Ok(path), Ok(root)) => {
            let path = path.to_string_lossy().replace('\\', "/");
            let root = root.to_string_lossy().replace('\\', "/");
            is_equal_or_inside(&path, &root)
        }
        _ => false,
    }
}

/// Root project path when `cwd` is a worktree of a project, or `None` when it
/// is already a project root or cannot be identified.
pub fn root_project(store: &Store, session_id: Option<i64>, cwd: &str) -> Option<String> {
    let cwd = cwd.trim();
    if cwd.is_empty() || cwd == "~" {
        return None;
    }
    let cwd_key = path_key(cwd);
    if let Some(session_id) = session_id {
        if let Some(session) = store.mono_session(session_id).ok().flatten() {
            if let Some(settings) = store.agent_settings(session_id).ok().flatten() {
                if let Some(worktree) = settings.worktree_cwd.as_deref() {
                    if path_is_within_key(&cwd_key, &path_key(worktree)) {
                        let root = session.cwd.trim();
                        let root_key = path_key(root);
                        if !root.is_empty()
                            && root != "~"
                            && root_key != cwd_key
                            && root_key != path_key(worktree)
                        {
                            return Some(root.to_owned());
                        }
                    }
                }
            }
        }
    }
    if let Ok(trees) = crate::git::worktrees(Path::new(cwd)) {
        if let Some(main) = trees.iter().find(|tree| tree.main) {
            if !same_path(&main.path, cwd)
                && trees.iter().any(|tree| {
                    !tree.main && (same_path(&tree.path, cwd) || inside(cwd, &tree.path))
                })
            {
                return Some(main.path.clone());
            }
        }
    }
    let root = project_from_worktree_path(cwd)?;
    if path_key(&root) != cwd_key
        && (Path::new(&root).join(".git").exists() || Path::new(&root).is_dir())
    {
        Some(root)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Settings;
    use crate::todos::TodoCreate;

    fn init_repo(path: &Path) {
        std::fs::create_dir_all(path).unwrap();
        let git = |args: &[&str]| crate::git::git(path, args).unwrap();
        git(&["init", "-b", "main"]);
        git(&["config", "user.email", "fixture@example.invalid"]);
        git(&["config", "user.name", "Fixture"]);
        std::fs::write(path.join("file"), "before").unwrap();
        git(&["add", "file"]);
        git(&["commit", "-m", "Initial"]);
    }

    fn slash(path: &Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }

    #[test]
    fn scope_resolves_assigned_projects_registered_and_deleted_worktrees() {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("repo");
        init_repo(&root);
        let live = crate::git::create_named_worktree(&root, "feature").unwrap();
        let custom = outer.path().join("custom-worktree");
        crate::git::git(
            &root,
            &[
                "worktree",
                "add",
                "-b",
                "custom",
                slash(&custom).as_str(),
                "HEAD",
            ],
        )
        .unwrap();
        let root_s = slash(&root);
        let live_s = live.path.clone();
        let custom_s = slash(&custom);
        let store = Store::open(Path::new(":memory:")).unwrap();
        let projects = vec![root_s.clone()];

        let scope = ProjectScope::new(&store, &projects);
        assert!(scope.allows_path(&root_s));
        assert!(scope.allows_path(&live_s));
        assert!(scope.allows_path(&custom_s));
        assert!(scope.allows(Some(&live_s), None));
        assert!(!scope.allows_path("/other/repo"));
        assert!(!scope.allows_path("/other/repo-worktrees/feature"));
        assert!(!scope.allows_path("/unrelated/feature"));
        assert!(!scope.allows_path(&format!("{root_s}-worktrees-evil/feature")));

        // A deleted worktree is no longer registered in Git, but its folder
        // still follows the project's worktree convention.
        crate::worktree_management::remove(&root, Path::new(&live.path)).unwrap();
        assert!(crate::git::worktrees(&root)
            .unwrap()
            .iter()
            .all(|tree| path_key(&tree.path) != path_key(&live_s)));
        let scope = ProjectScope::new(&store, &projects);
        assert!(scope.allows_path(&live_s));
        assert!(scope.matches_filter(Some(&live_s), None, &root_s));
        assert!(!scope.matches_filter(Some(&live_s), None, "/other/repo"));

        // A custom worktree outside the convention only resolves through the
        // session that owned it, so the plan To-do's session_id matters.
        crate::git::git(&root, &["worktree", "remove", "--force", "--", &custom_s]).unwrap();
        let scope = ProjectScope::new(&store, &projects);
        assert!(!scope.allows_path(&custom_s));
        let session = store.create("codex", &root_s).unwrap();
        store
            .save_agent_settings(
                session.id,
                &Settings {
                    worktree_cwd: Some(custom_s.clone()),
                    ..Default::default()
                },
            )
            .unwrap();
        let todo = store
            .create_todo(&TodoCreate {
                title: "Plan step".into(),
                project: Some(custom_s.clone()),
                session_id: Some(session.id),
                ..Default::default()
            })
            .unwrap();
        let scope = ProjectScope::new(&store, &projects);
        assert!(scope.allows(todo.project.as_deref(), todo.session_id));
        assert!(scope.allows_path(&custom_s));
        assert!(scope.matches_filter(todo.project.as_deref(), todo.session_id, &root_s));
        assert!(!scope.matches_filter(Some(&live_s), None, &custom_s));
    }

    #[test]
    fn root_project_resolves_session_git_registry_and_convention_without_guessing() {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("repo");
        init_repo(&root);
        let root_s = slash(&root);
        let live = crate::git::create_named_worktree(&root, "feature").unwrap();
        let store = Store::open(Path::new(":memory:")).unwrap();

        // A plain project root has no parent to resolve.
        assert_eq!(root_project(&store, None, &root_s), None);

        // A live registered worktree resolves through Git.
        let main = crate::git::snapshot(&root).unwrap().worktrees[0]
            .path
            .clone();
        let resolved = root_project(&store, None, &live.path).unwrap();
        assert_eq!(path_key(&resolved), path_key(&main));

        // Session settings keep resolving the deleted worktree after removal.
        let custom = slash(&outer.path().join("deleted-custom"));
        let session = store.create("codex", &root_s).unwrap();
        store
            .save_agent_settings(
                session.id,
                &Settings {
                    worktree_cwd: Some(custom.clone()),
                    ..Default::default()
                },
            )
            .unwrap();
        let resolved = root_project(&store, Some(session.id), &custom).unwrap();
        assert_eq!(path_key(&resolved), path_key(&root_s));

        // Removing the registered worktree leaves the convention as fallback.
        crate::worktree_management::remove(&root, Path::new(&live.path)).unwrap();
        let resolved = root_project(&store, None, &live.path).unwrap();
        assert_eq!(path_key(&resolved), path_key(&root_s));

        // Unknown paths are never guessed into a project root.
        assert_eq!(root_project(&store, None, "/unrelated/feature"), None);
    }
}
