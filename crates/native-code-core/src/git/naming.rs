//! Descriptive names for worktrees created on a session's first send.
use super::{git, valid_branch, worktrees, Snapshot};
use crate::session_title::TextModel;
use crate::{
    agent::Settings,
    provider::{self, Kind, Request},
    scm::text::{limit_section, parse_json_object, string_field},
};
use std::{
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
};

/// Recover the original branch from the directory created by `create_worktree`.
/// A selected existing worktree must never be named by a different session.
/// Directories created with the legacy `mc-native-` prefix keep their
/// `mc/native-…` branch; new `nc-native-` directories map to `nc/native-…`.
pub fn temporary_branch(path: &Path, session: i64) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let (prefix, stamp) = ["mc", "nc"].into_iter().find_map(|prefix| {
        name.strip_prefix(&format!("{prefix}-native-{session}-"))
            .map(|stamp| (prefix, stamp))
    })?;
    if stamp.is_empty() || !stamp.bytes().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    Some(format!("{prefix}/native-{session}-{stamp}"))
}

fn prompt(message: &str) -> String {
    [
        "You generate concise git branch names.",
        "Return a JSON object with key: branch.",
        "Do not call tools. Reply with JSON only.",
        "Rules:",
        "- Branch should describe the requested work from the user message.",
        "- Keep it short and specific (2-6 words).",
        "- Use plain words only, no issue prefixes and no punctuation-heavy text.",
        "",
        "User message:",
        &limit_section(message, 8_000),
    ]
    .join("\n")
}

/// Tauri's parseBranchName and namedWorktreeBranch, with one `nc/` prefix.
pub fn parse(raw: &str) -> Option<String> {
    let record = parse_json_object(raw);
    let raw = record.as_ref().map_or(raw, |r| string_field(r, "branch"));
    if record.is_none() && raw.contains(['{', '}']) {
        return None;
    }
    let normalized = raw
        .trim()
        .to_ascii_lowercase()
        .replace(['\'', '"', '`'], "");
    let mut fragment = String::new();
    for ch in normalized.chars() {
        let ch = if ch.is_ascii_alphanumeric() || matches!(ch, '/' | '_' | '-') {
            ch
        } else {
            '-'
        };
        if matches!(ch, '/' | '-') && (fragment.is_empty() || fragment.ends_with(ch)) {
            continue;
        }
        fragment.push(ch);
    }
    let fragment = fragment.trim_matches(['/', '_', '-']);
    let fragment = &fragment[..fragment.len().min(64)];
    let fragment = fragment.trim_end_matches(['/', '_', '-']);
    let fragment = fragment
        .strip_prefix("mc/")
        .or_else(|| fragment.strip_prefix("nc/"))
        .or_else(|| fragment.strip_prefix("native-code/"))
        .unwrap_or(fragment)
        .trim_matches('/');
    (!fragment.is_empty()).then(|| format!("nc/{fragment}"))
}

/// Uses an isolated text request on the given provider account.
pub fn generate(
    text: TextModel,
    cwd: &Path,
    message: &str,
    cancel: Arc<AtomicBool>,
) -> Option<String> {
    let request = request(text, cwd, message, provider::resolve)?;
    let output = provider::run_text(request, cancel).ok()?;
    parse(&output)
}

fn request(
    text: TextModel,
    cwd: &Path,
    message: &str,
    resolve: impl FnOnce(Kind) -> Option<PathBuf>,
) -> Option<Request> {
    // Branch naming must never disclose a message to a provider or account
    // other than the one given. Unsupported/unavailable providers keep the
    // temporary name.
    if !crate::session_title::supports(text.kind) {
        return None;
    }
    Some(Request {
        kind: text.kind,
        binary: resolve(text.kind)?,
        cwd: cwd.into(),
        prompt: prompt(message),
        provider_id: None,
        model: text.model,
        settings: Settings {
            account: text.account,
            ..Default::default()
        },
    })
}

/// A late name may replace only the original temporary branch, never a manual
/// rename, another checkout, or an existing destination branch.
pub fn rename(cwd: &Path, path: &Path, expected: &str, branch: &str) -> Result<Snapshot, String> {
    valid_branch(cwd, branch)?;
    let path = std::fs::canonicalize(path).map_err(|error| error.to_string())?;
    let tree = worktrees(cwd)?
        .into_iter()
        .find(|tree| std::fs::canonicalize(&tree.path).ok().as_ref() == Some(&path))
        .ok_or("This path is not a registered worktree of this repository")?;
    // Both the current `nc/native-…` and the legacy `mc/native-…` temporary
    // branches may be replaced by a late name.
    let temporary = expected.starts_with("mc/native-") || expected.starts_with("nc/native-");
    if tree.main || !temporary || tree.branch.as_deref() != Some(expected) {
        return Err("The worktree no longer uses its temporary branch".into());
    }
    // Naming the source explicitly also protects a rename between the check
    // above and Git's ref transaction. `-m` never overwrites a destination.
    git(cwd, &["branch", "-m", expected, branch])?;
    super::snapshot(&path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::Profile;

    #[test]
    fn naming_only_resolves_the_selected_provider_and_keeps_its_account() {
        let cwd = Path::new("/project");
        let account = Profile::new("work", Path::new("/accounts"));
        assert!(request(
            TextModel::automatic(Kind::Hermes, account.clone()),
            cwd,
            "private message",
            |_| { panic!("an unsupported provider must not resolve a fallback") }
        )
        .is_none());
        assert!(request(
            TextModel::automatic(Kind::Codex, account.clone()),
            cwd,
            "private message",
            |kind| {
                assert_eq!(kind, Kind::Codex);
                None
            }
        )
        .is_none());
        let request = request(
            TextModel::automatic(Kind::Codex, account.clone()),
            cwd,
            "private message",
            |kind| {
                assert_eq!(kind, Kind::Codex);
                Some("selected-provider".into())
            },
        )
        .unwrap();
        assert_eq!(request.kind, Kind::Codex);
        assert_eq!(request.settings.account, account);
        assert_eq!(request.model.as_deref(), Some("gpt-5.6-luna"));
        assert_eq!(request.binary, Path::new("selected-provider"));
        assert!(request.prompt.contains("private message"));
    }

    #[test]
    fn generated_names_are_bounded_and_prefixed_once() {
        for (raw, expected) in [
            (
                "```json\n{\"branch\":\"Fix worktree names\"}\n```",
                Some("nc/fix-worktree-names"),
            ),
            ("`nc/already-named`", Some("nc/already-named")),
            // Legacy prefixes are normalized to the current `nc/` prefix.
            ("`mc/already-named`", Some("nc/already-named")),
            ("native-code/faster-worktrees", Some("nc/faster-worktrees")),
            (
                " /Feature///Better   names/ ",
                Some("nc/feature/better-names"),
            ),
            ("{broken json}", None),
            ("{\"branch\":null}", None),
            ("...", None),
            ("", None),
        ] {
            assert_eq!(parse(raw).as_deref(), expected, "{raw}");
        }
        assert_eq!(parse(&"a".repeat(100)).unwrap().len(), 67);
        assert!(prompt(&"🙂".repeat(8_000)).contains("[truncated]"));
        // New worktrees use the `nc-native-` directory prefix…
        assert_eq!(
            temporary_branch(Path::new("/repo/nc-native-42-123"), 42).as_deref(),
            Some("nc/native-42-123")
        );
        // …and legacy `mc-native-` worktrees keep their original branch.
        assert_eq!(
            temporary_branch(Path::new("/repo/mc-native-42-123"), 42).as_deref(),
            Some("mc/native-42-123")
        );
        assert!(temporary_branch(Path::new("/repo/nc-native-42-123"), 4).is_none());
        assert!(temporary_branch(Path::new("/repo/mc-native-42-123"), 4).is_none());
        assert!(temporary_branch(Path::new("/repo/feature"), 42).is_none());
    }

    #[test]
    fn naming_preserves_manual_branches_collisions_and_worktree_contents() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path().join("project");
        std::fs::create_dir(&cwd).unwrap();
        git(&cwd, &["init", "-b", "main"]).unwrap();
        git(
            &cwd,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--allow-empty",
                "-m",
                "Base",
            ],
        )
        .unwrap();
        let path = super::super::create_worktree(&cwd, "HEAD", 42).unwrap();
        let expected = temporary_branch(&path, 42).unwrap();
        std::fs::write(path.join("keep.txt"), "unsaved work").unwrap();
        git(&cwd, &["branch", "nc/existing"]).unwrap();
        // Legacy `mc/` branches still collide and must not be overwritten.
        git(&cwd, &["branch", "mc/legacy-existing"]).unwrap();
        assert!(rename(&cwd, &path, &expected, "nc/existing").is_err());
        assert!(rename(&cwd, &path, &expected, "mc/legacy-existing").is_err());
        assert_eq!(
            super::super::snapshot(&path).unwrap().current.as_deref(),
            Some(expected.as_str())
        );
        let named = rename(&cwd, &path, &expected, "nc/fix-worktree-names").unwrap();
        assert_eq!(named.current.as_deref(), Some("nc/fix-worktree-names"));
        assert_eq!(
            std::fs::read_to_string(path.join("keep.txt")).unwrap(),
            "unsaved work"
        );
        assert_eq!(
            super::super::snapshot(&cwd).unwrap().current.as_deref(),
            Some("main")
        );
        assert!(rename(&cwd, &path, &expected, "nc/late-result").is_err());

        let manual = super::super::create_worktree(&cwd, "HEAD", 43).unwrap();
        let expected = temporary_branch(&manual, 43).unwrap();
        git(&manual, &["branch", "-m", "nc/my-manual-name"]).unwrap();
        assert!(rename(&cwd, &manual, &expected, "nc/late-result").is_err());
        assert_eq!(
            super::super::snapshot(&manual).unwrap().current.as_deref(),
            Some("nc/my-manual-name")
        );
        assert!(rename(&cwd, &cwd, "main", "nc/rename-main").is_err());
        assert!(rename(&cwd, &manual, "nc/my-manual-name", "-invalid").is_err());

        // Worktrees created with the legacy `mc-native-` prefix keep their
        // `mc/native-…` temporary branch and can still be renamed.
        let legacy = super::super::create_worktree(&cwd, "HEAD", 44).unwrap();
        let legacy_temporary = temporary_branch(&legacy, 44).unwrap();
        git(
            &cwd,
            &[
                "branch",
                "-m",
                legacy_temporary.as_str(),
                "mc/native-44-123",
            ],
        )
        .unwrap();
        let renamed = rename(&cwd, &legacy, "mc/native-44-123", "nc/legacy-renamed").unwrap();
        assert_eq!(renamed.current.as_deref(), Some("nc/legacy-renamed"));
    }
}
