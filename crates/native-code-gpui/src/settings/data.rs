//! Settings discovery runs on a worker; rendering never probes CLIs or Git.
use native_code_core::{
    git,
    provider::{self, Kind},
    runtimes::{self as cli_runtimes, UpdateCache},
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
#[derive(Clone, Debug)]
pub(super) struct Skill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub scope: String,
    pub provider: String,
}
#[derive(Default)]
pub(super) struct Discovery {
    pub binaries: Vec<(Kind, Option<PathBuf>)>,
    pub runtimes: HashMap<Kind, provider::ProviderRuntimeStatus>,
    pub updates: UpdateCache,
    pub skills: Vec<Skill>,
    pub worktrees: ResultTrees,
}
#[derive(Clone, Debug)]
pub(super) struct Tree {
    pub tree: git::Worktree,
    pub locked: bool,
    pub dirty: Option<bool>,
    pub unpushed: usize,
}
#[derive(Default)]
pub(super) struct ResultTrees {
    pub trees: Vec<Tree>,
    pub branches: Vec<git::Branch>,
    pub default_root: PathBuf,
    pub main: String,
    pub error: Option<String>,
}
pub(super) fn discover(
    cwd: &str,
    library_root: Option<std::path::PathBuf>,
    data_dir: Option<&Path>,
) -> Discovery {
    let runtimes: HashMap<Kind, provider::ProviderRuntimeStatus> = Kind::ALL
        .into_iter()
        .map(|kind| (kind, provider::runtime_status(kind)))
        .collect();
    let binaries = Kind::ALL
        .into_iter()
        .map(|kind| {
            (
                kind,
                runtimes
                    .get(&kind)
                    .and_then(|status| status.resolved.path.clone()),
            )
        })
        .collect();
    let updates = data_dir
        .and_then(cli_runtimes::read_update_cache)
        .unwrap_or_default();
    let mut data = Discovery {
        binaries,
        runtimes,
        updates,
        ..Default::default()
    };
    let discovered = match library_root.as_deref() {
        Some(root) => {
            native_code_core::skills::list_skills_with_library(cwd.into(), None, Some(root))
        }
        None => native_code_core::skills::list_skills(cwd.into(), None),
    };
    data.skills = discovered
        .unwrap_or_default()
        .into_iter()
        .map(|s| {
            let path = PathBuf::from(s.path);

            Skill {
                name: s.name,
                description: s.description,
                path,
                scope: s.scope,
                provider: s.source,
            }
        })
        .collect();
    if !cwd.is_empty() {
        match git::snapshot(Path::new(cwd)) {
            Ok(s) => {
                if let Some(main) = s.worktrees.first() {
                    data.worktrees.main = main.path.clone();
                    data.worktrees.default_root =
                        native_code_core::worktree_management::default_root(Path::new(&main.path));
                }
                data.worktrees.branches = s.branches;
                data.worktrees.trees = s
                    .worktrees
                    .into_iter()
                    .filter(|t| !t.main)
                    .map(|tree| {
                        let status =
                            native_code_core::worktree_management::status(Path::new(cwd), &tree);
                        Tree {
                            tree,
                            locked: status.0,
                            dirty: status.1,
                            unpushed: status.2,
                        }
                    })
                    .collect();
            }
            Err(e) => data.worktrees.error = Some(e),
        }
    }
    data
}
