//! Files, search and source control for the projects registered here. Every
//! path is checked against them first; the work itself is the same code the
//! desktop runs on its own folders.
use crate::{
    command,
    engine::{Engine, canonical},
};
use base64::Engine as _;
use native_code_core::{
    files, git, scm,
    search::project::{SearchOptions, search_project},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::UNIX_EPOCH,
};

const MAX_READ: u64 = 10 * 1024 * 1024;
const MAX_WRITE: usize = 1024 * 1024;
const MAX_FOLDERS: usize = 500;

fn wire<T: Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

/// The folder a new session works in: the project's own or one of its
/// working copies.
pub fn working_copy(project: &str, requested: Option<&str>) -> Result<String, String> {
    let Some(requested) = requested else {
        return Ok(project.into());
    };
    let wanted = canonical(Path::new(requested))?;
    if wanted == Path::new(project) {
        return Ok(project.into());
    }
    let known = git::worktrees(Path::new(project))?
        .into_iter()
        .any(|tree| !tree.missing && canonical(Path::new(&tree.path)).is_ok_and(|p| p == wanted));
    known
        .then(|| wanted.to_string_lossy().into_owned())
        .ok_or_else(|| "Choose an available worktree of this project".into())
}

pub fn browse(params: &Value) -> Result<Value, String> {
    let path = match params["path"]
        .as_str()
        .filter(|path| !path.trim().is_empty())
    {
        Some(path) => PathBuf::from(path),
        None => crate::home::user_home()?,
    };
    if !path.is_absolute() {
        return Err("Choose an absolute directory path on the host".into());
    }
    let path = canonical(&path)?;
    let mut entries: Vec<(String, PathBuf)> = std::fs::read_dir(&path)
        .map_err(|error| format!("Cannot open {}: {error}", path.display()))?
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| {
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
            )
        })
        .filter(|(name, _)| !name.starts_with('.'))
        .collect();
    entries.sort_by(|a, b| files::compare_natural_names(&a.0, &b.0));
    entries.truncate(MAX_FOLDERS);
    Ok(json!({
        "path": path,
        "parent": path.parent(),
        "entries": entries
            .into_iter()
            .map(|(name, path)| json!({"name":name,"path":path}))
            .collect::<Vec<_>>(),
    }))
}

/// Projects and their working copies: all a paired desktop may reach.
fn roots(engine: &Engine) -> Result<Vec<PathBuf>, String> {
    let store = engine.store();
    let mut roots: HashSet<PathBuf> = store
        .projects()?
        .into_iter()
        .map(|project| PathBuf::from(project.cwd))
        .collect();
    roots.extend(
        store
            .sessions(None)?
            .into_iter()
            .map(|session| PathBuf::from(session.session.cwd)),
    );
    drop(store);
    Ok(roots.into_iter().collect())
}

/// Resolves links in the part of the path that exists, so neither `..` nor a
/// symlink leads outside.
fn resolved(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err("Path is outside this machine's projects".into());
    }
    let mut existing = path;
    let mut rest = Vec::new();
    while std::fs::symlink_metadata(existing).is_err() {
        rest.push(existing.file_name().ok_or("Invalid path")?);
        existing = existing.parent().ok_or("Invalid path")?;
    }
    let mut resolved = canonical(existing)?;
    resolved.extend(rest.into_iter().rev());
    Ok(resolved)
}

struct Access<'a> {
    engine: &'a Engine,
    roots: Vec<PathBuf>,
}

impl Access<'_> {
    fn allowed(&mut self, path: &Path) -> Result<bool, String> {
        if self.roots.iter().any(|root| path.starts_with(root)) {
            return Ok(true);
        }
        // Working copies usually sit beside the project rather than in it.
        let mut copies = Vec::new();
        for project in self.engine.store().projects()? {
            copies.push(project.cwd);
        }
        for project in copies {
            for tree in git::worktrees(Path::new(&project)).unwrap_or_default() {
                if let Ok(tree) = canonical(Path::new(&tree.path)) {
                    self.roots.push(tree);
                }
            }
        }
        Ok(self.roots.iter().any(|root| path.starts_with(root)))
    }

    fn path(&mut self, value: &Value) -> Result<PathBuf, String> {
        let path = resolved(Path::new(command::text(value, "path", 4096)?))?;
        if !self.allowed(&path)? {
            return Err("Path is outside this machine's projects".into());
        }
        Ok(path)
    }

    /// A path whose contents or name may change. Git's own files are off
    /// limits: a hook written there would run outside every permission.
    fn writable(&mut self, value: &Value) -> Result<PathBuf, String> {
        let path = self.path(value)?;
        if path.components().any(|part| {
            part.as_os_str()
                .to_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(".git"))
        }) {
            return Err("Git's internal files cannot be changed from here".into());
        }
        if self.roots.contains(&path) {
            return Err("The project folder itself cannot be changed from here".into());
        }
        Ok(path)
    }

    fn folder(&mut self, value: &Value) -> Result<PathBuf, String> {
        let path = self.path(value)?;
        if path
            .components()
            .any(|part| part.as_os_str().eq_ignore_ascii_case(".git"))
        {
            return Err("Git's internal files cannot be changed from here".into());
        }
        Ok(path)
    }
}

fn relative(cwd: &Path, value: &Value) -> Result<String, String> {
    let text = command::text(value, "path", 4096)?;
    let path = resolved(&cwd.join(text))?;
    if !path.starts_with(canonical(cwd)?) || Path::new(text).is_absolute() {
        return Err("Path is outside the workspace".into());
    }
    Ok(text.into())
}

fn read(path: &Path) -> Result<Value, String> {
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err("Choose a file".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_READ + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_READ {
        return Err("File is too large to preview (maximum 10 MB).".into());
    }
    Ok(base64::engine::general_purpose::STANDARD
        .encode(bytes)
        .into())
}

fn write(path: &Path, content: &str) -> Result<(), String> {
    if content.len() > MAX_WRITE {
        return Err("Text exceeds the editor size limit.".into());
    }
    let parent = path.parent().ok_or("Invalid path")?;
    let name = path.file_name().ok_or("Invalid path")?.to_string_lossy();
    let temporary = parent.join(format!(".{name}.native-code-{}.tmp", uuid::Uuid::new_v4()));
    let result = std::fs::write(&temporary, content)
        .and_then(|()| match std::fs::metadata(path) {
            Ok(meta) => std::fs::set_permissions(&temporary, meta.permissions()),
            Err(_) => Ok(()),
        })
        .and_then(|()| std::fs::rename(&temporary, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.map_err(|error| error.to_string())
}

fn stat(access: &mut Access, paths: &Value) -> Result<Value, String> {
    let paths = paths
        .as_array()
        .filter(|paths| paths.len() <= 64)
        .ok_or("Invalid paths")?;
    paths
        .iter()
        .map(|value| {
            let path = access.path(value)?;
            let modified = std::fs::metadata(path)
                .ok()
                .and_then(|meta| meta.modified().ok())
                .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                .map(|at| at.as_millis() as u64);
            Ok(json!({"path":value,"mtimeMs":modified}))
        })
        .collect()
}

/// `workspace.run`: one file, search or Git command inside a project.
pub fn run(engine: &Engine, params: &Value) -> Result<Value, String> {
    let name = params["command"].as_str().unwrap_or_default();
    let args = &params["args"];
    let mut access = Access {
        engine,
        roots: roots(engine)?,
    };
    match name {
        "list_dir" => return wire(files::list_dir(&access.path(&args["path"])?)?),
        "read_binary_file" => return read(&access.path(&args["path"])?),
        "stat_files" => return stat(&mut access, &args["paths"]),
        "write_text_file" => {
            let content = args["content"].as_str().ok_or("Invalid content")?;
            return wire(write(&access.writable(&args["path"])?, content)?);
        }
        "create_path" => {
            let parent = access.folder(&args["parent"])?;
            let name = command::text(&args["name"], "name", 1024)?;
            access.writable(&json!(parent.join(name)))?;
            return wire(files::create_path(&parent, name, args["isDir"] == true)?);
        }
        "rename_path" => {
            let path = access.writable(&args["path"])?;
            let name = command::text(&args["name"], "name", 1024)?;
            access.writable(&json!(path.with_file_name(name)))?;
            return wire(files::rename_path(&path, name)?);
        }
        "delete_path" => return wire(files::delete_path(&access.writable(&args["path"])?)?),
        "copy_path" => {
            let from = access.folder(&args["from"])?;
            return wire(files::copy_path(
                &from,
                &access.folder(&args["destParent"])?,
            )?);
        }
        "move_path" => {
            let from = access.writable(&args["from"])?;
            return wire(files::move_path(
                &from,
                &access.folder(&args["destParent"])?,
            )?);
        }
        "search_project" => {
            let options: SearchOptions = serde_json::from_value(args["options"].clone())
                .map_err(|_| "Invalid search options")?;
            let root = access.path(&args["options"]["cwd"])?;
            return wire(search_project(&root, &options, &AtomicBool::new(false))?);
        }
        _ => {}
    }
    if name != "list_project_files" && !name.starts_with("git_") {
        return Err("Unsupported workspace command".into());
    }
    let cwd = access.path(&args["cwd"])?;
    let cwd = cwd.as_path();
    let file = || relative(cwd, &args["relative"]);
    let text = |key: &str, max| command::text(&args[key], key, max);
    let revision = || {
        text("sha", 128).and_then(|sha| {
            sha.bytes()
                .all(|b| b.is_ascii_hexdigit())
                .then_some(sha)
                .ok_or_else(|| "Invalid commit".into())
        })
    };
    match name {
        "list_project_files" => wire(files::list_project_files(&cwd.to_string_lossy())?),
        "git_diff_stats" => wire(scm::diff_stats(cwd)?),
        "git_diff_index" => wire(scm::diff_index(cwd)?),
        "git_diff_files" => wire(scm::diff_files(cwd)?),
        "git_file_diff" => wire(scm::file_diff(cwd, &file()?, args["staged"] == true)?),
        "git_history" => wire(scm::history(
            cwd,
            args["limit"].as_u64().map(|limit| limit.min(500) as u32),
        )?),
        "git_commit_files" => wire(scm::commit_files(cwd, revision()?)?),
        "git_commit_file_diff" => wire(scm::commit_file_diff(cwd, revision()?, &file()?)?),
        "git_stage_file" => wire(scm::stage_file(cwd, &file()?)?),
        "git_unstage_file" => wire(scm::unstage_file(cwd, &file()?)?),
        "git_discard_file" => wire(scm::discard_file(cwd, &file()?)?),
        "git_stage_all" => wire(scm::stage_all(cwd)?),
        "git_unstage_all" => wire(scm::unstage_all(cwd)?),
        "git_discard_all" => wire(scm::discard_all(cwd)?),
        "git_stage_contents" => {
            let contents = args["contents"]
                .as_str()
                .filter(|text| text.len() <= MAX_WRITE)
                .ok_or("Invalid contents")?;
            wire(scm::stage_contents(cwd, &file()?, contents.as_bytes())?)
        }
        "git_commit" => wire(scm::commit(
            cwd,
            args["message"].as_str().unwrap_or_default(),
            args["amend"] == true,
        )?),
        "git_head_message" => wire(scm::head_message(cwd)?),
        "git_push" => wire(scm::push(cwd)?),
        "git_pull" => wire(scm::pull(cwd)?),
        "git_sync" => wire(scm::sync(cwd)?),
        "git_staged_context" => wire(scm::staged_context(cwd)?),
        "git_range_context" => wire(scm::range_context(cwd)?),
        "git_pr_status" => wire(scm::pr_status(cwd)?),
        "git_pr_create" => wire(scm::pr_create(
            cwd,
            text("title", 500)?,
            args["body"].as_str().unwrap_or_default(),
            text("base", 500)?,
            text("head", 500)?,
        )?),
        _ => Err("Unsupported workspace command".into()),
    }
}

/// The working copy a Git request names, checked against its project.
fn checkout_of(engine: &Engine, params: &Value) -> Result<(String, PathBuf), String> {
    let project = engine
        .store()
        .project(params["projectId"].as_str().unwrap_or_default())?;
    let cwd = working_copy(&project.cwd, params["cwd"].as_str())?;
    Ok((project.id, cwd.into()))
}

fn clean(cwd: &Path) -> Result<(), String> {
    let changes = scm::diff_index(cwd)?;
    if changes.files.is_empty() {
        Ok(())
    } else {
        Err("Commit or stash changes on the host before switching branches".into())
    }
}

fn tree(tree: &git::Worktree) -> Value {
    json!({
        "path": tree.path,
        "branch": tree.branch,
        "head": tree.head,
        "isMain": tree.main,
        "missing": tree.missing,
    })
}

pub fn worktrees(engine: &Engine, params: &Value) -> Result<Value, String> {
    let (_, cwd) = checkout_of(engine, params)?;
    let trees = git::worktrees(&cwd)?;
    let main = trees.first().map_or(cwd, |tree| PathBuf::from(&tree.path));
    Ok(json!({
        "worktrees": trees.iter().map(tree).collect::<Vec<_>>(),
        "defaultRoot": native_code_core::worktree_management::default_root(&main),
    }))
}

pub fn create_worktree(engine: &Engine, params: &Value) -> Result<Value, String> {
    let (_, cwd) = checkout_of(engine, params)?;
    let base = params["base"]
        .as_str()
        .filter(|base| !base.starts_with('-'));
    let created = git::create_project_worktree(
        &cwd,
        command::text(&params["branch"], "branch", 255)?,
        base,
        params["existing"] == true,
    )?;
    Ok(tree(&created))
}

pub fn branches(engine: &Engine, params: &Value) -> Result<Value, String> {
    let (_, cwd) = checkout_of(engine, params)?;
    let state = git::snapshot(&cwd)?;
    let (remote, local): (Vec<_>, Vec<_>) = state
        .branches
        .into_iter()
        .partition(|branch| branch.remote.is_some());
    Ok(json!({
        "current": state.current,
        "branches": local.into_iter().map(|branch| branch.name).collect::<Vec<_>>(),
        "remotes": remote
            .into_iter()
            .map(|branch| json!({"remote":branch.remote,"name":branch.name}))
            .collect::<Vec<_>>(),
    }))
}

pub fn switch_branch(engine: &Engine, params: &Value) -> Result<Value, String> {
    let (project, cwd) = checkout_of(engine, params)?;
    let branch = git::Branch {
        name: command::text(&params["branch"], "branch", 255)?.into(),
        remote: params["remote"].as_str().map(str::to_owned),
    };
    engine.with_idle_project(&project, || {
        clean(&cwd)?;
        git::checkout(&cwd, &branch)
    })?;
    branches(engine, params)
}

pub fn create_branch(engine: &Engine, params: &Value) -> Result<Value, String> {
    let (project, cwd) = checkout_of(engine, params)?;
    let name = command::text(&params["branch"], "branch", 255)?;
    engine.with_idle_project(&project, || git::create_branch(&cwd, name))?;
    branches(engine, params)
}
