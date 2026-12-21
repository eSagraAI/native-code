use super::*;
use habits::{Habit, Schedule};
use std::sync::atomic::{AtomicBool, Ordering};

#[test]
fn identity_projects_order_and_hidden_sessions_survive_restart() {
    let temp = tempfile::tempdir().unwrap();
    let db = Store::open(&temp.path().join("native.sqlite")).unwrap();
    let mut roster = Roster::default();
    let a = roster
        .create(vec!["/one/app".into(), "/two/app".into()])
        .id
        .clone();
    let other = roster.create(vec!["/else".into()]).id.clone();
    let b = roster.create(vec!["/one/app".into()]).id.clone();
    let empty = roster.create(Vec::new()).id.clone();
    let root = temp.path().join("monos");
    assert!(roster.get(&a).unwrap().project(&root, Some("app")).is_err());
    assert!(roster
        .get(&a)
        .unwrap()
        .project(&root, Some("/outside"))
        .is_err());
    assert!(roster.get(&a).unwrap().project(&root, None).is_err());
    assert_eq!(
        roster.get(&b).unwrap().project(&root, None).unwrap(),
        "/one/app"
    );
    // A Bot without projects works in its own persistent workspace.
    let bare = roster.get(&empty).unwrap();
    assert!(bare.projects.is_empty());
    let own_workspace = bare.workspace(&root);
    assert_eq!(own_workspace, root.join(&empty).join("workspace"));
    assert_eq!(
        bare.project(&root, None).unwrap(),
        own_workspace.to_string_lossy()
    );
    let workspace_path = own_workspace.to_string_lossy().into_owned();
    assert!(bare.works_on(&root, &workspace_path));
    assert!(!bare.works_on(&root, "/elsewhere"));
    assert_eq!(
        bare.session_project(&root, &workspace_path),
        Some(workspace_path.clone())
    );
    assert_eq!(
        bare.project(&root, Some(&workspace_path)).unwrap(),
        workspace_path
    );
    // A Bot with projects still accepts its own workspace.
    assert!(roster.get(&b).unwrap().works_on(
        &root,
        &roster.get(&b).unwrap().workspace(&root).to_string_lossy()
    ));
    // The core workspace path lives under the Bot's own data folder.
    assert_eq!(workspace(&root, "m1"), root.join("m1").join("workspace"));
    roster.reorder(&[b.clone(), a.clone()]);
    roster.hidden_sessions.push(17);
    roster.save(&db).unwrap();
    let saved = Roster::load(&db).unwrap();
    assert_eq!(
        saved.monos.iter().map(|m| &m.id).collect::<Vec<_>>(),
        vec![&b, &other, &a, &empty]
    );
    assert_eq!(saved.hidden_sessions, vec![17]);
    assert_ne!(saved.monos[0].mascot, saved.monos[1].mascot);
}
#[test]
fn memory_supersedes_uniquely_redacts_and_archives_before_prompt_budget() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let id = "memory-test";
    let secret = ["sk", "1234567890abcdefghijklmnop"].join("-");
    let entry = memory::entry(&format!("Use Rust. token={secret}"), "2026-10-19", None).unwrap();
    assert!(!entry.contains(&secret));
    let first = memory::add("# User notes\n", &entry);
    assert_eq!(memory::add(&first, &entry), first);
    let new = memory::entry("Use GPUI", "2026-10-19", None).unwrap();
    let replaced = memory::replace(&first, "Use Rust", Some(&new), "2026-10-19").unwrap();
    assert!(replaced.contains("~~"));
    assert!(memory::replace(&replaced, "not present", None, "2026-10-19").is_err());
    let mut many = "# User notes\nDo not drop this user-written line.\n".to_string();
    for n in 0..205 {
        many.push_str(&memory::entry(&format!("fact number {n}"), "2026-10-18", None).unwrap());
        many.push('\n');
    }
    memory::edit(root, id, None, |_| Ok(many.clone())).unwrap();
    let file = memory::read(root, id, None).unwrap().text.unwrap();
    assert!(file.lines().count() <= 200);
    assert!(file.contains("Do not drop"));
    assert!(file.contains("fact number 204"));
    assert!(files::read(root, id, None, "memory/archive.md")
        .unwrap()
        .text
        .unwrap()
        .contains("fact number 0"));
    assert_eq!(
        memory::search(root, id, "fact number 204", None)
            .unwrap()
            .len(),
        1
    );
    assert!(memory::topic("../secret").is_err());
}
#[test]
fn habit_updates_retry_conflicts_without_losing_other_edits() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let id = "habit-test";
    let now = 1_792_411_200_000;
    let a = Habit::new(
        "A".into(),
        "Report changes".into(),
        Schedule::default(),
        now,
    )
    .unwrap();
    let b = Habit::new("B".into(), "Check builds".into(), Schedule::default(), now).unwrap();
    let inject = AtomicBool::new(true);
    habits::update(root, id, |all| {
        if inject.swap(false, Ordering::SeqCst) {
            habits::update(root, id, |other| {
                other.push(b.clone());
                Ok(())
            })?;
        }
        all.push(a.clone());
        Ok(())
    })
    .unwrap();
    let all = habits::load(root, id).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].id, b.id);
    assert_eq!(all[1].id, a.id);
    let mut h = a;
    h.enabled = false;
    h.next_run_at = now;
    assert!(!h.due(now));
    h.run_requested = true;
    assert!(h.due(now));
    h.running_since = Some(now);
    assert!(!h.due(now));
    assert!(habits::report("`NOTHING_TO_REPORT`").is_none());
    assert!(habits::report("The build failed.\nNOTHING_TO_REPORT")
        .unwrap()
        .contains("build failed"));
}
#[test]
fn schedules_are_strictly_future_and_reject_invalid_fields() {
    let now = 1_792_411_200_000;
    for kind in ["hourly", "daily", "weekdays", "weekly"] {
        let s = Schedule {
            schedule_kind: kind.into(),
            ..Default::default()
        };
        let next = s.next(now).unwrap();
        assert!(next > now);
        assert!(next - now <= 8 * 86400000);
        assert!(s.next(next).unwrap() > next);
    }
    assert!(Schedule {
        time: "25:00".into(),
        ..Default::default()
    }
    .validate()
    .is_err());
    assert!(Schedule {
        minute: 60,
        ..Default::default()
    }
    .validate()
    .is_err());
    let s: Schedule = serde_json::from_str(r#"{"kind":"hourly","minute":15}"#).unwrap();
    assert_eq!(s.minute, 15);
}
#[test]
fn delivery_receipt_is_saved_with_the_user_message() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("native.sqlite");
    let mut db = Store::open(&path).unwrap();
    let session = db.create("codex", "/project").unwrap();
    let row = Row {
        role: "user".into(),
        text: "hello".into(),
        first: true,
        sent_at: None,
    };
    db.write_rows_with_message(session.id, 0, std::slice::from_ref(&row), Some("message-1"))
        .unwrap();
    drop(db);
    let db = Store::open(&path).unwrap();
    assert_eq!(db.load(session.id).unwrap().rows, vec![row]);
    assert_eq!(
        db.setting(&format!("mono-delivered:{}:message-1", session.id))
            .unwrap()
            .as_deref(),
        Some("1")
    );
}

#[test]
fn context_shows_how_to_delegate_without_running_help() {
    let mono = Mono {
        projects: vec!["/repo".into()],
        ..Default::default()
    };
    let files = files::AgentFiles {
        id: mono.id.clone(),
        dir: String::new(),
        soul: Some(DEFAULT_SOUL.into()),
        soul_hash: String::new(),
        memory: String::new(),
        memory_hash: String::new(),
        memory_path: String::new(),
        topics: Vec::new(),
    };
    let executable =
        std::path::Path::new("/Applications/Native Code.app/Contents/MacOS/native-code");
    let start = r#"'/Applications/Native Code.app/Contents/MacOS/native-code' app sessions.start --json '{"project":"<assigned path>","title":"<short title>","prompt":"<complete instructions>","notifyOnComplete":true}'"#;
    let root = std::path::Path::new("/data/monos");
    let rules = instructions(&mono, root, executable);
    assert!(rules.contains(start));
    assert!(rules.contains("## Be quick"));
    assert!(rules.contains("- /repo"));
    assert!(rules.contains("diary.add"));
    assert!(rules.contains("cards.list"));
    assert!(rules.contains("monos.*"));
    // Without system instructions, the rules ride along in the message.
    let inline = context(&mono, root, &files, executable, false);
    assert!(inline.contains(&rules));
    assert!(inline.contains("<soul>"));
    // With them, the message carries only what changes between turns.
    let system = context(&mono, root, &files, executable, true);
    assert!(!system.contains(start));
    assert!(system.contains("<soul>") && system.contains("<memory>"));
    // A Bot without projects is told about its own workspace.
    let bare = Mono {
        id: "bare".into(),
        ..Default::default()
    };
    let bare_rules = instructions(&bare, root, executable);
    assert!(bare_rules.contains("own workspace"));
    assert!(bare_rules.contains(&*bare.workspace(root).to_string_lossy()));
    assert!(system_instructions_supported(crate::provider::Kind::Claude));
    assert!(system_instructions_supported(crate::provider::Kind::Codex));
    assert!(!system_instructions_supported(crate::provider::Kind::Devin));
}

#[test]
fn a_resumed_codex_thread_gets_rules_it_has_not_seen_in_the_message() {
    use crate::provider::Kind;
    // A fresh thread takes them as developer instructions.
    assert!(rules_in_system(Kind::Codex, false, None, "new"));
    // Codex keeps a thread's first instructions, so a moved app CLI or
    // rules from before they lived there must come with the message.
    assert!(!rules_in_system(Kind::Codex, true, None, "new"));
    assert!(!rules_in_system(Kind::Codex, true, Some("old"), "new"));
    assert!(rules_in_system(Kind::Codex, true, Some("new"), "new"));
    // Claude's system prompt is sent with every process.
    assert!(rules_in_system(Kind::Claude, true, None, "new"));
    assert!(!rules_in_system(Kind::Devin, false, None, "new"));
}

#[test]
fn subsessions_fill_only_a_start_that_names_no_model() {
    let set = Subsessions {
        harness: Some("claude".into()),
        model: Some("opus".into()),
        effort: Some("high".into()),
    };
    let mut bare = serde_json::json!({"prompt": "x"});
    set.fill(&mut bare);
    assert_eq!(
        bare,
        serde_json::json!({"prompt": "x", "harness": "claude", "model": "opus", "effort": "high"})
    );
    for chosen in ["harness", "model", "modelSettings", "effort"] {
        let mut named = serde_json::json!({"prompt": "x", chosen: "codex"});
        let before = named.clone();
        set.fill(&mut named);
        assert_eq!(named, before, "{chosen} is the agent's own choice");
    }
    let effort_only = Subsessions {
        effort: Some("low".into()),
        ..Default::default()
    };
    let mut input = serde_json::json!({"prompt": "x"});
    effort_only.fill(&mut input);
    assert_eq!(input, serde_json::json!({"prompt": "x", "effort": "low"}));
}

#[test]
fn subsessions_normalize_away_when_everything_is_inherited() {
    assert_eq!(Subsessions::default().normalized(), None);
    let blank = Subsessions {
        harness: Some(" ".into()),
        ..Default::default()
    };
    assert_eq!(blank.normalized(), None);
    // A model without its provider can't be named.
    let orphan = Subsessions {
        model: Some("opus".into()),
        ..Default::default()
    };
    assert_eq!(orphan.normalized(), None);
}

#[test]
fn a_bots_role_is_trimmed_capped_and_survives_restart() {
    let temp = tempfile::tempdir().unwrap();
    let db = Store::open(&temp.path().join("native.sqlite")).unwrap();
    let mut roster = Roster::default();
    let id = roster.create(Vec::new()).id.clone();
    {
        let mono = roster.get_mut(&id).unwrap();
        mono.role = format!("  {}  ", "x".repeat(MAX_ROLE_CHARS * 2));
        mono.normalize();
        assert_eq!(mono.role.chars().count(), MAX_ROLE_CHARS);
        assert!(!mono.role.starts_with(' '));
    }
    roster.save(&db).unwrap();
    let loaded = Roster::load(&db).unwrap();
    assert_eq!(
        loaded.get(&id).unwrap().role.chars().count(),
        MAX_ROLE_CHARS
    );
    // An empty role is not serialized, and a roster saved before roles
    // existed still loads.
    let value = serde_json::to_value(Mono::default()).unwrap();
    assert!(value.get("role").is_none());
    let legacy: Mono = serde_json::from_value(serde_json::json!({
        "id": "m1",
        "name": "Atlas",
        "mascot": "ghost",
        "color": 0xe25a9e
    }))
    .unwrap();
    assert_eq!(legacy.role, "");
}

#[test]
fn diary_travels_in_context_and_archive_and_limits_survive_restart() {
    let temp = tempfile::tempdir().unwrap();
    let db = Store::open(&temp.path().join("native.sqlite")).unwrap();
    let mut roster = Roster::default();
    let id = roster.create(vec!["/repo".into()]).id.clone();
    {
        let mono = roster.get_mut(&id).unwrap();
        mono.name = "Atlas".into();
        mono.max_active_sessions = 3;
        mono.archived = true;
    }
    roster.save(&db).unwrap();
    let loaded = Roster::load(&db).unwrap();
    let mono = loaded.get(&id).unwrap();
    assert!(mono.archived);
    assert_eq!(mono.max_active_sessions, 3);
    // Older rosters without the fields take the defaults.
    db.save_setting(
        "mono-roster",
        &format!(r#"{{"monos":[{{"id":"{id}","projects":["/repo"]}}]}}"#),
    )
    .unwrap();
    let legacy = Roster::load(&db).unwrap();
    assert!(!legacy.get(&id).unwrap().archived);
    assert_eq!(
        legacy.get(&id).unwrap().max_active_sessions,
        DEFAULT_MAX_ACTIVE_SESSIONS
    );

    let root = temp.path().join("monos");
    let mono = legacy.get(&id).unwrap();
    let loaded_files = load_files(&root, mono).unwrap();
    assert!(loaded_files.soul.is_some());
    diary::append(&root, &id, "Reviewed the release PR and queued a fix").unwrap();
    let files = load_files(&root, mono).unwrap();
    let rendered = context(
        mono,
        &root,
        &files,
        std::path::Path::new("/bin/native-code"),
        true,
    );
    assert!(rendered.contains("<diary>"));
    assert!(rendered.contains("Reviewed the release PR and queued a fix"));
    // No diary file keeps the context compact.
    let other = Mono {
        id: "no-diary".into(),
        projects: vec!["/repo".into()],
        ..Default::default()
    };
    let other_files = files::AgentFiles {
        id: other.id.clone(),
        dir: temp.path().to_string_lossy().into_owned(),
        soul: None,
        soul_hash: String::new(),
        memory: String::new(),
        memory_hash: String::new(),
        memory_path: String::new(),
        topics: Vec::new(),
    };
    let plain = context(
        &other,
        &root,
        &other_files,
        std::path::Path::new("/bin/native-code"),
        true,
    );
    assert!(!plain.contains("<diary>"));
}

#[test]
fn pinned_bots_and_ordered_categories_survive_restart_without_breaking_legacy_rosters() {
    let temp = tempfile::tempdir().unwrap();
    let db = Store::open(&temp.path().join("native.sqlite")).unwrap();
    let mut roster = Roster::default();
    let first = roster.create(Vec::new()).id.clone();
    let second = roster.create(Vec::new()).id.clone();
    let personal = roster.create_category(" Personal ").unwrap();
    let projects = roster.create_category("Projects").unwrap();
    assert_eq!(personal.name, "Personal");
    assert!(
        roster.create_category("personal").is_err(),
        "names are unique ignoring case"
    );
    assert!(roster.create_category("   ").is_err());
    assert!(roster
        .create_category(&"x".repeat(MAX_CATEGORY_NAME_CHARS + 1))
        .is_err());
    roster.assign_category(&first, Some("Personal")).unwrap();
    roster.assign_category(&second, Some(&projects.id)).unwrap();
    roster.get_mut(&first).unwrap().pinned = true;
    roster.set_category_collapsed(&personal.id, true);
    assert_eq!(
        roster.get(&first).unwrap().category.as_deref(),
        Some(personal.id.as_str())
    );
    assert!(roster.assign_category(&first, Some("Missing")).is_err());

    // Reordering accepts names or ids; omitted categories keep their order at the end.
    roster.reorder_categories(&["projects".into()]).unwrap();
    assert_eq!(
        roster
            .categories
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["Projects", "Personal"]
    );
    // Renaming follows the stable id, so membership is unchanged.
    let renamed = roster.rename_category("Personal", "Home").unwrap();
    assert_eq!(renamed.id, personal.id);
    assert_eq!(
        roster.category_name(roster.get(&first).unwrap().category.as_deref()),
        Some("Home")
    );
    assert!(roster.rename_category("Home", "projects").is_err());
    roster.save(&db).unwrap();

    let mut loaded = Roster::load(&db).unwrap();
    assert_eq!(
        loaded
            .categories
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["Projects", "Home"]
    );
    assert!(loaded.category(&personal.id).unwrap().collapsed);
    assert!(loaded.get(&first).unwrap().pinned);
    assert_eq!(
        loaded.get(&first).unwrap().category.as_deref(),
        Some(personal.id.as_str())
    );
    assert_eq!(
        loaded.get(&second).unwrap().category.as_deref(),
        Some(projects.id.as_str())
    );

    // Deleting a category never deletes its Bots; they fall back to Uncategorized.
    let (_, moved) = loaded.delete_category(&personal.id).unwrap();
    assert_eq!(moved, 1);
    assert!(loaded.get(&first).is_some());
    assert!(loaded.get_mut(&first).unwrap().category.is_none());
    loaded.move_category(&projects.id, 1).unwrap();
    assert_eq!(loaded.categories.len(), 1);

    // Legacy rosters (no pinned/category/categories fields) load cleanly and
    // unknown category references are cleared on normalize.
    db.save_setting(
        "mono-roster",
        &format!(r#"{{"monos":[{{"id":"{first}","category":"gone"}}]}}"#),
    )
    .unwrap();
    let legacy = Roster::load(&db).unwrap();
    let mono = legacy.get(&first).unwrap();
    assert!(!mono.pinned);
    assert!(mono.category.is_none());
    assert!(legacy.categories.is_empty());
}

#[test]
fn oversized_memory_context_keeps_the_newest_lines() {
    let mut text = String::new();
    for n in 0..(memory::MAX_LINES + 20) {
        text.push_str(&format!("- 2026-12-17 · fact {n}\n"));
    }
    let fitted = memory::within_budget(&text);
    assert!(fitted.lines().count() <= memory::MAX_LINES);
    assert!(fitted.contains(&format!("fact {}", memory::MAX_LINES + 19)));
    assert!(!fitted.contains("fact 0\n"));
    // Small memories are returned unchanged.
    assert_eq!(
        memory::within_budget("- 2026-12-17 · one\n"),
        "- 2026-12-17 · one\n"
    );
}
