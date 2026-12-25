//! Settings worktree guards; removal keeps the branch and commits.
use std::path::{Path, PathBuf};
pub fn default_root(main: &Path) -> PathBuf {
    main.with_file_name(format!(
        "{}-worktrees",
        main.file_name().unwrap_or_default().to_string_lossy()
    ))
}
pub fn status(cwd: &Path, tree: &crate::git::Worktree) -> (bool, Option<bool>, usize) {
    let locked = crate::git::git(cwd, &["worktree", "list", "--porcelain", "-z"])
        .ok()
        .is_some_and(|s| {
            s.split("\0\0").any(|block| {
                block.starts_with(&format!("worktree {}\0", tree.path))
                    && block
                        .split('\0')
                        .any(|v| v == "locked" || v.starts_with("locked "))
            })
        });
    let dirty = crate::git::git(
        Path::new(&tree.path),
        &["status", "--porcelain", "--untracked-files=normal"],
    )
    .ok()
    .map(|s| !s.is_empty());
    let unpushed = crate::git::git(
        Path::new(&tree.path),
        &["rev-list", "--count", "HEAD", "--not", "--remotes"],
    )
    .ok()
    .and_then(|s| s.trim().parse().ok())
    .unwrap_or(0);
    (locked, dirty, unpushed)
}
pub fn check(cwd: &Path, path: &Path) -> Result<crate::git::Worktree, String> {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let key = crate::files::path_key(&canonical.to_string_lossy());
    let tree = crate::git::snapshot(cwd)?
        .worktrees
        .into_iter()
        .find(|t| {
            let canonical = Path::new(&t.path)
                .canonicalize()
                .unwrap_or_else(|_| PathBuf::from(&t.path));
            crate::files::path_key(&canonical.to_string_lossy()) == key
        })
        .ok_or("This path is not a registered worktree of this repository")?;
    if tree.main {
        return Err("The main working copy cannot be deleted".into());
    }
    if tree.branch.is_none() {
        return Err("Create a branch for this detached worktree before deleting it.".into());
    }
    if status(cwd, &tree).0 {
        return Err("This worktree is locked. Unlock it in Git before deleting it.".into());
    }
    Ok(tree)
}
pub fn remove(cwd: &Path, path: &Path) -> Result<(), String> {
    let tree = check(cwd, path)?;
    crate::provider::discard_worktree(Path::new(&tree.path));
    crate::git::git(cwd, &["worktree", "remove", "--force", "--", &tree.path]).map(|_| ())
}
/// Removes a registered linked worktree and detaches its sessions from the
/// store. `Store::detach_worktree` closes the sessions' open `session-plan`
/// To-dos so finishing the work in the merged worktree leaves no stale steps.
pub fn remove_and_detach(
    store: &crate::store::Store,
    cwd: &Path,
    path: &Path,
) -> Result<Vec<(crate::store::Session, crate::agent::Settings)>, String> {
    let snapshot = crate::git::snapshot(cwd)?;
    let main = snapshot
        .worktrees
        .first()
        .ok_or("No main working copy found")?;
    remove(Path::new(&main.path), path)?;
    store.detach_worktree(&path.to_string_lossy(), &main.path)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| crate::git::git(dir.path(), args).unwrap();
        git(&["init", "-b", "main"]);
        git(&["config", "user.email", "fixture@example.invalid"]);
        git(&["config", "user.name", "Fixture"]);
        std::fs::write(dir.path().join("file"), "before").unwrap();
        git(&["add", "file"]);
        git(&["commit", "-m", "Initial"]);
        dir
    }
    #[test]
    fn removal_guards_and_branch_retention() {
        let dir = repo();
        assert!(check(dir.path(), dir.path()).unwrap_err().contains("main"));
        let tree = crate::git::create_named_worktree(dir.path(), "settings-parity").unwrap();
        let path = Path::new(&tree.path);
        std::fs::write(path.join("untracked"), "discard in disposable test").unwrap();
        assert_eq!(status(dir.path(), &tree).1, Some(true));
        crate::git::git(dir.path(), &["worktree", "lock", "--", &tree.path]).unwrap();
        assert!(check(dir.path(), path).unwrap_err().contains("locked"));
        crate::git::git(dir.path(), &["worktree", "unlock", "--", &tree.path]).unwrap();
        remove(dir.path(), path).unwrap();
        assert!(!path.exists());
        assert!(crate::git::git(
            dir.path(),
            &["show-ref", "--verify", "refs/heads/settings-parity"]
        )
        .is_ok());
        let _ = std::fs::remove_dir(default_root(dir.path()));
    }
    #[test]
    fn detached_commits_cannot_be_orphaned() {
        let dir = repo();
        let path = dir.path().join("detached");
        crate::git::git(
            dir.path(),
            &[
                "worktree",
                "add",
                "--detach",
                path.to_str().unwrap(),
                "HEAD",
            ],
        )
        .unwrap();
        assert!(remove(dir.path(), &path).unwrap_err().contains("detached"));
        crate::git::git(
            dir.path(),
            &["worktree", "remove", "--force", path.to_str().unwrap()],
        )
        .unwrap();
    }

    #[test]
    fn removing_a_worktree_completes_open_plans_of_its_sessions_only() {
        for shared in [false, true] {
            let outer = tempfile::tempdir().unwrap();
            let root = outer.path().join("repo");
            std::fs::create_dir_all(&root).unwrap();
            let git = |args: &[&str]| crate::git::git(&root, args).unwrap();
            git(&["init", "-b", "main"]);
            git(&["config", "user.email", "fixture@example.invalid"]);
            git(&["config", "user.name", "Fixture"]);
            std::fs::write(root.join("file"), "before").unwrap();
            git(&["add", "file"]);
            git(&["commit", "-m", "Initial"]);
            let root_s = root.to_string_lossy().replace('\\', "/");
            let tree = crate::git::create_named_worktree(&root, "plan-feature").unwrap();
            let tree_path = tree.path.clone();
            let live_tree = crate::git::create_named_worktree(&root, "live-feature").unwrap();
            let db = outer
                .path()
                .join(if shared { "desktop.db" } else { "native.db" });
            let store = if shared {
                crate::store::Store::open_desktop(&db).unwrap()
            } else {
                crate::store::Store::open(&db).unwrap()
            };
            let session = store.create("codex", &root_s).unwrap();
            store
                .save_agent_settings(
                    session.id,
                    &crate::agent::Settings {
                        worktree_cwd: Some(tree_path.clone()),
                        ..Default::default()
                    },
                )
                .unwrap();
            let plan = crate::session_plan::apply_update(
                &store,
                session.id,
                Some("codex"),
                Some(&tree_path),
                &serde_json::json!({
                    "title": "Feature",
                    "steps": [
                        {"title": "Build", "status": "in_progress"},
                        {"title": "Verify", "status": "pending"}
                    ]
                }),
            )
            .unwrap()
            .unwrap();
            assert_eq!(plan.steps.len(), 2);
            assert!(store
                .list_todos()
                .unwrap()
                .iter()
                .all(|todo| todo.project.as_deref() == Some(root_s.as_str())));
            let manual = store
                .create_todo(&crate::todos::TodoCreate {
                    title: "Manual follow-up".into(),
                    status: crate::todos::TodoStatus::Todo,
                    project: Some(root_s.clone()),
                    session_id: Some(session.id),
                    ..Default::default()
                })
                .unwrap();

            // A live worktree's thread keeps its open plan.
            let live_session = store.create("codex", &root_s).unwrap();
            store
                .save_agent_settings(
                    live_session.id,
                    &crate::agent::Settings {
                        worktree_cwd: Some(live_tree.path.clone()),
                        ..Default::default()
                    },
                )
                .unwrap();
            crate::session_plan::apply_update(
                &store,
                live_session.id,
                Some("codex"),
                Some(&live_tree.path),
                &serde_json::json!({
                    "title": "Live",
                    "steps": [{"title": "Still running", "status": "in_progress"}]
                }),
            )
            .unwrap();

            let detached = remove_and_detach(&store, &root, Path::new(&tree_path)).unwrap();
            assert_eq!(detached.len(), 1);
            assert_eq!(detached[0].0.id, session.id);
            assert!(!Path::new(&tree_path).exists());
            assert!(Path::new(&live_tree.path).exists());

            let loaded = crate::session_plan::load(&store, session.id)
                .unwrap()
                .unwrap();
            assert_eq!(loaded.progress(), (2, 2));
            assert!(loaded
                .steps
                .iter()
                .all(|step| step.status == crate::todos::TodoStatus::Done));
            for step in &plan.steps {
                let todo = store.get_todo(&step.id).unwrap().unwrap();
                assert_eq!(todo.status, crate::todos::TodoStatus::Done);
                assert!(todo.completed_at.is_some());
            }
            let manual = store.get_todo(&manual.id).unwrap().unwrap();
            assert_eq!(manual.status, crate::todos::TodoStatus::Todo);
            assert!(manual.completed_at.is_none());
            let live = crate::session_plan::load(&store, live_session.id)
                .unwrap()
                .unwrap();
            assert_eq!(live.steps[0].status, crate::todos::TodoStatus::InProgress);
        }
    }
}
