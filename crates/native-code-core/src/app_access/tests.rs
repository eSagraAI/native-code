use super::*;
use crate::{follow_up::State, notes::NoteUpsert};
use std::path::Path;

fn model() -> Model {
    Model {
        id: "test-model".into(),
        name: "Test model".into(),
        alias_target: None,
        efforts: vec!["low".into(), "high".into()],
        default_effort: Some("low".into()),
        fast: true,
        thinking: false,
        default: true,
        tiers: vec![("fast".into(), "Fast".into())],
        controls: vec![ModelControl {
            id: "custom".into(),
            name: "Custom".into(),
            current: "a".into(),
            choices: vec![("a".into(), "A".into()), ("b".into(), "B".into())],
        }],
    }
}

#[test]
fn operator_launch_applies_validated_overrides_without_transferring_app_access() {
    let mut inherited = Settings {
        model: Some("test-model".into()),
        effort: Some("low".into()),
        operator: true,
        operator_enabled: true,
        orchestrator: true,
        plan: true,
        worktree_cwd: Some("/existing".into()),
        ..Default::default()
    };
    inherited
        .environment
        .insert("NATIVE_CODE_APP_TOKEN".into(), "private".into());
    let input = json!({"prompt":"Review","model":"test-model","runtimeMode":"read-only","effort":"high","modelSettings":{"fast":"true","custom":"b","serviceTier":"fast"}});
    let settings = launch_settings(&input, "codex", inherited, Kind::Codex, &[model()]).unwrap();
    assert_eq!(settings.access, AccessMode::ReadOnly);
    assert_eq!(settings.effort.as_deref(), Some("high"));
    assert!(settings.fast);
    assert_eq!(settings.service_tier.as_deref(), Some("fast"));
    assert_eq!(settings.model_settings["custom"], "b");
    assert_eq!(settings.worktree_cwd.as_deref(), Some("/existing"));
    assert!(!settings.operator && !settings.orchestrator && !settings.plan);
    assert!(!settings.operator_enabled);
    assert!(settings.environment.is_empty());
    for bad in [
        json!({"model":"unknown"}),
        json!({"modelSettings":{"custom":"invalid"}}),
        json!({"effort":"unknown"}),
        json!({"modelSettings":{"custom":true}}),
    ] {
        assert!(
            launch_settings(&bad, "codex", Settings::default(), Kind::Codex, &[model()]).is_err(),
            "{bad}"
        );
    }
    let descriptor = model_description(Kind::Codex, &model());
    assert!(descriptor["settings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["id"] == "reasoningEffort"));
}

#[test]
fn custom_harness_launch_settings_validate_models_and_use_generic_controls() {
    let custom = model();
    let input = json!({
        "prompt":"Review",
        "model":"custom:ollama:test-model",
        "effort":"low",
        "modelSettings":{"fast":"true"}
    });
    let settings = launch_settings_for(
        &input,
        "custom:ollama",
        Settings::default(),
        "custom:ollama",
        std::slice::from_ref(&custom),
    )
    .unwrap();
    assert_eq!(settings.model.as_deref(), Some("test-model"));
    assert_eq!(settings.effort.as_deref(), Some("low"));
    assert!(settings.fast);
    assert!(settings.engine.is_none());
    let descriptor = model_description_for("custom:ollama", &custom);
    let controls = descriptor["settings"].as_array().unwrap();
    assert!(controls.iter().any(|control| control["id"] == "effort"));
    assert!(!controls
        .iter()
        .any(|control| control["id"] == "reasoningEffort"));
    assert!(launch_settings_for(
        &json!({"prompt":"x","model":"missing"}),
        "custom:ollama",
        Settings::default(),
        "custom:ollama",
        &[custom]
    )
    .is_err());
}

#[test]
fn operator_thread_access_survives_reopen_without_enabling_other_sessions() {
    let dir = tempfile::tempdir().unwrap();
    for shared in [false, true] {
        let path = dir
            .path()
            .join(if shared { "shared.db" } else { "native.db" });
        let open = || {
            if shared {
                Store::open_desktop(&path).unwrap()
            } else {
                Store::open(&path).unwrap()
            }
        };
        let store = open();
        let caller = store.create("codex", "/project").unwrap();
        let other = store.create("codex", "/project").unwrap();
        store
            .save_agent_settings(
                caller.id,
                &Settings {
                    operator_enabled: true,
                    ..Default::default()
                },
            )
            .unwrap();
        drop(store);
        let store = open();
        let restored = store.agent_settings(caller.id).unwrap().unwrap();
        assert!(restored.operator_enabled);
        assert!(!restored.operator);
        assert!(
            !store
                .agent_settings(other.id)
                .unwrap()
                .unwrap_or_default()
                .operator_enabled
        );
    }
}

#[test]
fn operator_rejects_unknown_fields_and_mono_only_capabilities() {
    for (action, input) in [
        ("sessions.start", json!({"prompt":"x","sidebarHidden":true})),
        ("sessions.start", json!({"prompt":"x","reveal":"false"})),
        (
            "sessions.start",
            json!({"prompt":"x","runtimeMode":"unsafe"}),
        ),
        ("sessions.start", json!({"prompt":"x","placement":"left"})),
        ("sessions.start", json!({"prompt":"x","besideSessionId":1})),
        (
            "sessions.send",
            json!({"sessionId":1,"prompt":"x","notifyOnComplete":true}),
        ),
        ("artifacts.write", json!({"body":"x"})),
    ] {
        assert!(
            validate_operator(action, &input).is_err(),
            "{action}: {input}"
        );
    }
    assert!(prompt(&json!({"prompt":"/operator do something"})).is_err());
    assert!(validate_operator("logs.path", &json!({})).is_ok());
    assert!(validate_operator("logs.path", &json!({"extra": true})).is_err());
    assert!(validate_operator("sessions.archive", &json!({"sessionId":"desktop-uuid"})).is_ok());
    assert!(validate_operator(
        "sessions.start",
        &json!({"prompt":"x","placement":"down","besideSessionId":"uuid","effort":"high"})
    )
    .is_ok());
}

#[test]
fn operator_backup_actions_require_absolute_paths_and_passphrases() {
    let path = std::env::temp_dir()
        .join("operator-backup-fixture.ncbak")
        .to_string_lossy()
        .into_owned();
    assert!(validate_operator("backup.inspect", &json!({"path": path})).is_ok());
    assert!(validate_operator(
        "backup.export",
        &json!({"path": path, "passphrase": "long-enough-passphrase"})
    )
    .is_ok());
    assert!(validate_operator(
        "backup.restore",
        &json!({"path": path, "passphrase": "long-enough-passphrase"})
    )
    .is_ok());
    for (action, input) in [
        ("backup.inspect", json!({})),
        ("backup.inspect", json!({"path": "relative.ncbak"})),
        (
            "backup.inspect",
            json!({"path": path, "passphrase": "long-enough"}),
        ),
        (
            "backup.export",
            json!({"path": path, "passphrase": "short"}),
        ),
        ("backup.export", json!({"path": path})),
        (
            "backup.restore",
            json!({"path": "relative.ncbak", "passphrase": "long-enough-passphrase"}),
        ),
    ] {
        assert!(
            validate_operator(action, &input).is_err(),
            "{action}: {input}"
        );
    }
}

#[test]
fn conversation_pages_keep_source_cursors_prose_boundaries_and_character_caps() {
    let blocks = vec![
        json!({"id":"u1","role":"user","text":"/operator First"}),
        json!({"id":"tool","role":"tool","text":"private tool output"}),
        json!({"id":"a1","role":"assistant","text":"Earlier answer"}),
        json!({"id":"a2","role":"assistant","text":"🙂".repeat(205)}),
        json!({"id":"private","role":"assistant","text":"hidden","internal":true}),
        json!({"id":"draft","role":"user","text":"unsent","draft":true}),
        json!({"id":"u2","role":"user","text":"Second"}),
        json!({"id":"a3","role":"assistant","text":"Second answer"}),
    ];
    let newest = conversation_page(&blocks, &json!({"limit":1,"maxChars":200})).unwrap();
    assert_eq!(newest["turns"][0]["turnId"], "u2");
    assert_eq!(newest["nextBefore"], "u2");
    let older = conversation_page(
        &blocks,
        &json!({"before":newest["nextBefore"],"limit":1,"maxChars":200}),
    )
    .unwrap();
    assert_eq!(older["turns"][0]["user"]["text"], "First");
    assert_eq!(older["turns"][0]["earlierAssistantMessages"], 1);
    assert_eq!(
        older["turns"][0]["assistant"]["text"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        200
    );
    assert_eq!(older["turns"][0]["assistant"]["truncated"], true);
    assert!(older["nextBefore"].is_null());
    assert!(conversation_page(&blocks, &json!({"before":"missing"})).is_err());
}

#[test]
fn conversation_pages_read_a_long_message_through_char_offsets() {
    let long = format!("{}{}", "a".repeat(6000), "🙂".repeat(500));
    let blocks = vec![
        json!({"id":"u1","role":"user","text":"Go"}),
        json!({"id":"a1","role":"assistant","text":long}),
    ];
    let first = conversation_page(&blocks, &json!({"limit":1,"maxChars":6000})).unwrap();
    let answer = &first["turns"][0]["assistant"];
    assert_eq!(answer["truncated"], true);
    assert_eq!(answer["nextCharOffset"], 6000);
    assert_eq!(answer["totalChars"], 6500);
    let rest = conversation_page(
        &blocks,
        &json!({"limit":1,"maxChars":6000,"charOffset":answer["nextCharOffset"]}),
    )
    .unwrap();
    let rest = &rest["turns"][0]["assistant"];
    assert_eq!(rest["text"], "🙂".repeat(500));
    assert_eq!(rest["truncated"], false);
    assert_eq!(rest["charOffset"], 6000);
    assert!(rest.get("nextCharOffset").is_none());
    let joined = format!(
        "{}{}",
        answer["text"].as_str().unwrap(),
        rest["text"].as_str().unwrap()
    );
    assert_eq!(joined, long);
    assert!(
        crate::mono::api::validate("sessions.read", &json!({"sessionId":1,"charOffset":"x"}))
            .is_err()
    );
    assert!(
        crate::mono::api::validate("sessions.read", &json!({"sessionId":1,"charOffset":10}))
            .is_ok()
    );
}

#[test]
fn char_offsets_count_like_reports_and_say_when_they_overshoot() {
    let blocks = vec![
        json!({"id":"u1","role":"user","text":"Go"}),
        json!({"id":"a1","role":"assistant","text":"  one\r\ntwo\rthree  "}),
    ];
    let page = conversation_page(&blocks, &json!({"limit":1,"maxChars":200})).unwrap();
    assert_eq!(page["turns"][0]["assistant"]["text"], "one\ntwo\nthree");
    let past = conversation_page(&blocks, &json!({"limit":1,"charOffset":50})).unwrap();
    let past = &past["turns"][0]["assistant"];
    assert_eq!(past["text"], "");
    assert_eq!(past["totalChars"], 13);
    assert_eq!(past["pastEnd"], true);
    let at_end = conversation_page(&blocks, &json!({"limit":1,"charOffset":13})).unwrap();
    assert_eq!(
        at_end["turns"][0]["assistant"]["pastEnd"], true,
        "nothing is left at the end"
    );
    let last = conversation_page(&blocks, &json!({"limit":1,"charOffset":12})).unwrap();
    assert_eq!(last["turns"][0]["assistant"]["text"], "e");
    assert!(last["turns"][0]["assistant"].get("pastEnd").is_none());
}

/// Calls written to #1341's instructions repeat a page's nextCharOffset
/// without a limit; that keeps working, and reads on in the latest message.
#[test]
fn char_offsets_without_a_limit_read_on_in_the_latest_message() {
    let long = "x".repeat(300);
    let blocks = vec![
        json!({"id":"u1","role":"user","text":"First"}),
        json!({"id":"a1","role":"assistant","text":"Earlier answer"}),
        json!({"id":"u2","role":"user","text":"Second"}),
        json!({"id":"a2","role":"assistant","text":format!("{long}THE END")}),
    ];
    let first = conversation_page(&blocks, &json!({"maxChars":300})).unwrap();
    assert_eq!(first["turns"].as_array().unwrap().len(), 2);
    let next = first["turns"][1]["assistant"]["nextCharOffset"].clone();
    assert_eq!(next, 300);
    let page = conversation_page(&blocks, &json!({"maxChars":300,"charOffset":next})).unwrap();
    assert_eq!(page["turns"].as_array().unwrap().len(), 1);
    assert_eq!(page["turns"][0]["turnId"], "u2");
    assert_eq!(page["turns"][0]["assistant"]["text"], "THE END");
    // An explicit limit still pages several exchanges, as it did before.
    let both = conversation_page(&blocks, &json!({"limit":2,"charOffset":5})).unwrap();
    assert_eq!(both["turns"].as_array().unwrap().len(), 2);
    assert_eq!(both["turns"][0]["assistant"]["text"], "er answer");
}

/// The completion report's suggested `sessions.read` call, run the way the
/// host runs it, must return exactly the part the report cut.
#[test]
fn completion_report_read_calls_reach_the_cut_text_in_both_stores() {
    use crate::response::{completion_report, read_call, TurnEnd};
    let mono = crate::mono::Mono {
        projects: vec!["/work/other".into(), "/work/repo".into()],
        ..Default::default()
    };
    let root = Path::new("/data/monos");
    let answer = format!(
        "Findings:\r\n{}THE CONCLUSION",
        "line of detail\r\n".repeat(1500)
    );
    let expected = crate::response::normalized(&answer);
    let tool = serde_json::to_string(&crate::tool::ToolCall {
        state: crate::tool::ToolState::Completed,
        ..crate::tool::ToolCall::new("t", "Read")
    })
    .unwrap();
    let mut transcript = crate::transcript::Transcript::default();
    for (role, text) in [
        ("user", "Investigate"),
        ("assistant", "Reading..."),
        ("tool", tool.as_str()),
        ("assistant", answer.as_str()),
        ("assistant", "\n\n"),
    ] {
        transcript.begin(role);
        transcript.append(text);
    }
    for shared in [false, true] {
        let mut store = if shared {
            Store::open_desktop(Path::new(":memory:")).unwrap()
        } else {
            Store::open(Path::new(":memory:")).unwrap()
        };
        let session = store.create("codex", "/work/repo").unwrap();
        store.write_rows(session.id, 0, &transcript.rows).unwrap();
        let rows = store.load(session.id).unwrap().rows;
        let call = read_call(
            session.id,
            mono.session_project(root, &session.cwd).as_deref(),
        );
        let report = completion_report(&rows, TurnEnd::Unknown, call.as_ref(), 12000);
        assert!(report.chars().count() <= 12000);
        let (marker, tail) = report.split_once("\n\n").unwrap();
        assert!(expected.ends_with(tail) && tail.ends_with("THE CONCLUSION"));
        let omitted = expected.chars().count() - tail.chars().count();
        assert!(marker.starts_with(&format!(
            "[the first {omitted} of {} characters",
            expected.chars().count()
        )));
        let json = &marker[marker.find('{').unwrap()..=marker.find('}').unwrap()];
        let mut input: Value = serde_json::from_str(json).unwrap();
        // The host's path: validate, resolve the Mono project, filter by cwd.
        crate::mono::api::validate("sessions.read", &input).unwrap();
        let project = mono.project(root, input["project"].as_str()).unwrap();
        assert!(store
            .sessions()
            .unwrap()
            .iter()
            .any(|s| s.id == session.id && s.cwd == project));
        let mut read = String::new();
        while read.chars().count() < omitted {
            let page = store
                .app_conversation(session.id, &input, false, false)
                .unwrap();
            let message = &page["turns"][0]["assistant"];
            read.push_str(message["text"].as_str().unwrap());
            input["charOffset"] = message["nextCharOffset"].clone();
            crate::mono::api::validate("sessions.read", &input).unwrap();
        }
        let cut: String = read.chars().take(omitted).collect();
        assert_eq!(format!("{cut}{tail}"), expected, "shared store: {shared}");
    }
    // A session outside the Mono's projects can't be read, so no call is offered.
    assert_eq!(mono.session_project(root, "/elsewhere"), None);
    assert_eq!(
        mono.session_project(root, "repo"),
        None,
        "a name match isn't the session's cwd"
    );
}

#[test]
fn thread_notes_action_manages_per_thread_notes_independently() {
    for shared in [false, true] {
        let store = if shared {
            Store::open_desktop(Path::new(":memory:")).unwrap()
        } else {
            Store::open(Path::new(":memory:")).unwrap()
        };
        let first = store.create("codex", "/project").unwrap();
        let second = store.create("codex", "/project").unwrap();
        assert!(
            thread_notes_action(&store, first.id, "sessions.notes.list", &json!({})).unwrap()
                ["notes"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let added = thread_notes_action(
            &store,
            first.id,
            "sessions.notes.add",
            &json!({"text": "Keep the public API stable"}),
        )
        .unwrap();
        let note_id = added["note"]["id"].as_str().unwrap().to_owned();
        assert_eq!(added["notes"].as_array().unwrap().len(), 1);
        // Add is idempotent for cosmetic duplicates.
        let again = thread_notes_action(
            &store,
            first.id,
            "sessions.notes.add",
            &json!({"text": "keep the public API stable."}),
        )
        .unwrap();
        assert_eq!(again["note"]["id"], note_id);
        // Other sessions stay isolated.
        assert!(
            thread_notes_action(&store, second.id, "sessions.notes.list", &json!({})).unwrap()
                ["notes"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let updated = thread_notes_action(
            &store,
            first.id,
            "sessions.notes.update",
            &json!({"id": note_id, "text": "Never write to main"}),
        )
        .unwrap();
        assert_eq!(updated["note"]["text"], "Never write to main");
        assert!(thread_notes_action(
            &store,
            first.id,
            "sessions.notes.update",
            &json!({"id": "missing", "text": "x"})
        )
        .is_err());
        let deleted = thread_notes_action(
            &store,
            first.id,
            "sessions.notes.delete",
            &json!({"id": note_id}),
        )
        .unwrap();
        assert_eq!(deleted["deleted"], true);
        assert!(
            thread_notes_action(&store, first.id, "sessions.notes.list", &json!({})).unwrap()
                ["notes"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn operator_notes_support_desktop_ids_partial_updates_empty_bodies_and_pagination() {
    let store = Store::open_desktop(Path::new(":memory:")).unwrap();
    let caller = store.create("codex", "/project").unwrap();
    let original = store
        .upsert_note(&NoteUpsert {
            id: "desktop-note-uuid".into(),
            title: "Original".into(),
            body: "Original body".into(),
            tags: vec!["keep".into()],
            source_cwd: Some("/project".into()),
            ..Default::default()
        })
        .unwrap();
    let updated = notes_action(
        &store,
        caller.id,
        "update",
        "notes.write",
        &json!({"id":original.id,"body":""}),
        &["/project".into()],
    )
    .unwrap();
    assert_eq!(updated["title"], "Original");
    assert_eq!(updated["body"], "");
    assert_eq!(updated["tags"], json!(["keep"]));
    assert!(
        updated["sourceSessionId"].is_null(),
        "an update keeps the original note provenance"
    );
    let alias = crate::store::desktop_session_handle(&original.id) as u64;
    let restored = notes_action(
        &store,
        caller.id,
        "legacy-read",
        "notes.read",
        &json!({"id":alias}),
        &["/project".into()],
    )
    .unwrap();
    assert_eq!(restored["id"], original.id);
    let created = notes_action(
        &store,
        caller.id,
        "create",
        "notes.write",
        &json!({"body":"# Inferred title\n\nUseful preview","tags":["#Work"]}),
        &["/project".into()],
    )
    .unwrap();
    assert_eq!(created["title"], "Inferred title");
    assert_eq!(created["tags"], json!(["work"]));
    let again = notes_action(
        &store,
        caller.id,
        "create",
        "notes.write",
        &json!({"body":"# Inferred title\n\nUseful preview","tags":["#Work"]}),
        &["/project".into()],
    )
    .unwrap();
    assert_eq!(created["id"], again["id"]);
    let page = notes_action(
        &store,
        caller.id,
        "list",
        "notes.list",
        &json!({"limit":1,"offset":1}),
        &["/project".into()],
    )
    .unwrap();
    assert_eq!(page["total"], 2);
    assert_eq!(page["notes"].as_array().unwrap().len(), 1);
    let unscoped = store
        .upsert_note(&NoteUpsert {
            id: "global-note".into(),
            title: "Global".into(),
            body: "Keep global".into(),
            ..Default::default()
        })
        .unwrap();
    let edited = notes_action(
        &store,
        caller.id,
        "global-edit",
        "notes.write",
        &json!({"id":unscoped.id,"title":"Still global"}),
        &["/project".into()],
    )
    .unwrap();
    assert!(edited["sourceCwd"].is_null());
    assert!(notes_action(
        &store,
        caller.id,
        "read",
        "notes.read",
        &json!({"id":original.id}),
        &["/other".into()]
    )
    .is_err());
}

#[test]
fn operator_todos_cover_crud_scope_pagination_and_legacy_notes_stay_intact() {
    let store = Store::open_desktop(Path::new(":memory:")).unwrap();
    let caller = store.create("codex", "/project").unwrap();
    let projects = vec!["/project".to_string()];
    let created = todos_action(
        &store,
        caller.id,
        "create-1",
        "todos.create",
        &json!({
            "title": "Ship the To-dos board",
            "body": "- [ ] Polish lanes\n- [ ] Test live updates",
            "priority": "high",
            "tags": ["#Release", "board"]
        }),
        &projects,
    )
    .unwrap();
    assert_eq!(created["status"], "todo");
    assert_eq!(created["priority"], "high");
    assert_eq!(created["project"], "/project");
    assert_eq!(created["tags"], json!(["release", "board"]));
    assert_eq!(
        created["sourceSessionId"].as_str(),
        store.persisted_session_id(caller.id).ok().as_deref()
    );
    let again = todos_action(
        &store,
        caller.id,
        "create-1",
        "todos.create",
        &json!({
            "title": "Ship the To-dos board",
            "body": "- [ ] Polish lanes\n- [ ] Test live updates",
            "priority": "high",
            "tags": ["#Release", "board"]
        }),
        &projects,
    )
    .unwrap();
    assert_eq!(
        created["id"], again["id"],
        "retries share one deterministic id"
    );

    let updated = todos_action(
        &store,
        caller.id,
        "update-1",
        "todos.update",
        &json!({"id": created["id"], "status": "in_progress", "body": "Only details changed", "priority": "urgent"}),
        &projects,
    )
    .unwrap();
    assert_eq!(updated["title"], "Ship the To-dos board");
    assert_eq!(updated["status"], "in_progress");
    assert_eq!(updated["priority"], "urgent");
    assert_eq!(updated["body"], "Only details changed");

    let general = todos_action(
        &store,
        caller.id,
        "create-general",
        "todos.create",
        &json!({"title": "Read the release notes", "project": "", "priority": "low"}),
        &projects,
    )
    .unwrap();
    assert!(general["project"].is_null());
    let page = todos_action(
        &store,
        caller.id,
        "list-1",
        "todos.list",
        &json!({"limit": 1, "offset": 0}),
        &projects,
    )
    .unwrap();
    assert_eq!(page["total"], 2);
    assert_eq!(page["todos"].as_array().unwrap().len(), 1);
    let filtered = todos_action(
        &store,
        caller.id,
        "list-status",
        "todos.list",
        &json!({"status": "in_progress", "project": "/project"}),
        &projects,
    )
    .unwrap();
    assert_eq!(filtered["total"], 1);
    assert_eq!(filtered["todos"][0]["id"], created["id"]);
    assert!(filtered["todos"][0]["preview"]
        .as_str()
        .unwrap()
        .contains("Only details changed"));

    let completed = todos_action(
        &store,
        caller.id,
        "complete-1",
        "todos.complete",
        &json!({"id": created["id"]}),
        &projects,
    )
    .unwrap();
    assert_eq!(completed["status"], "done");
    assert!(completed["completedAt"].is_number());
    let reopened = todos_action(
        &store,
        caller.id,
        "complete-2",
        "todos.complete",
        &json!({"id": created["id"], "done": false}),
        &projects,
    )
    .unwrap();
    assert_eq!(reopened["status"], "todo");
    assert!(reopened["completedAt"].is_null());

    assert!(todos_action(
        &store,
        caller.id,
        "outside",
        "todos.read",
        &json!({"id": created["id"]}),
        &["/other".into()]
    )
    .is_err());
    assert!(todos_action(
        &store,
        caller.id,
        "bad-project",
        "todos.create",
        &json!({"title": "Nope", "project": "/other"}),
        &projects
    )
    .is_err());
    assert!(todos_action(
        &store,
        caller.id,
        "empty-update",
        "todos.update",
        &json!({"id": created["id"]}),
        &projects
    )
    .is_err());
    let read = todos_action(
        &store,
        caller.id,
        "read",
        "todos.read",
        &json!({"id": created["id"]}),
        &projects,
    )
    .unwrap();
    assert_eq!(read["body"], "Only details changed");
    let deleted = todos_action(
        &store,
        caller.id,
        "delete",
        "todos.delete",
        &json!({"id": general["id"]}),
        &projects,
    )
    .unwrap();
    assert_eq!(deleted, json!({"id": general["id"], "deleted": true}));
    assert_eq!(store.list_todos().unwrap().len(), 1);

    // Legacy notes keep their own table and tool behavior for compatibility.
    let note = notes_action(
        &store,
        caller.id,
        "legacy-note",
        "notes.write",
        &json!({"body": "# Legacy\n\nStill readable"}),
        &projects,
    )
    .unwrap();
    assert_eq!(note["title"], "Legacy");
    assert_eq!(store.list_notes().unwrap().len(), 1);
    assert_eq!(store.list_todos().unwrap().len(), 1);
}

fn init_todo_git_repo(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
    let git = |args: &[&str]| crate::git::git(path, args).unwrap();
    git(&["init", "-b", "main"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    git(&["config", "user.name", "Fixture"]);
    std::fs::write(path.join("file"), "before").unwrap();
    git(&["add", "file"]);
    git(&["commit", "-m", "Initial"]);
}

#[test]
fn todos_scope_covers_worktrees_including_removed_ones_and_rejects_outside_paths() {
    let outer = tempfile::tempdir().unwrap();
    let root = outer.path().join("repo");
    init_todo_git_repo(&root);
    let root_s = root.to_string_lossy().replace('\\', "/");
    let live = crate::git::create_named_worktree(&root, "feature").unwrap();
    let live_s = live.path.clone();
    let custom = outer.path().join("custom-worktree");
    let custom_s = custom.to_string_lossy().replace('\\', "/");
    crate::git::git(
        &root,
        &["worktree", "add", "-b", "custom", custom_s.as_str(), "HEAD"],
    )
    .unwrap();

    let store = Store::open_desktop(Path::new(":memory:")).unwrap();
    let caller = store.create("codex", &root_s).unwrap();
    let projects = vec![root_s.clone()];

    // A registered worktree of an assigned project is manageable end to end.
    let created = todos_action(
        &store,
        caller.id,
        "wt-create",
        "todos.create",
        &json!({"title": "Worktree task", "project": live_s}),
        &projects,
    )
    .unwrap();
    let id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["project"], live_s);
    let filtered = todos_action(
        &store,
        caller.id,
        "wt-list",
        "todos.list",
        &json!({"project": live_s}),
        &projects,
    )
    .unwrap();
    assert_eq!(filtered["total"], 1);
    let root_filtered = todos_action(
        &store,
        caller.id,
        "root-list",
        "todos.list",
        &json!({"project": root_s}),
        &projects,
    )
    .unwrap();
    assert_eq!(root_filtered["total"], 1);
    let updated = todos_action(
        &store,
        caller.id,
        "wt-update",
        "todos.update",
        &json!({"id": id, "status": "in_progress", "project": live_s}),
        &projects,
    )
    .unwrap();
    assert_eq!(updated["status"], "in_progress");
    let read = todos_action(
        &store,
        caller.id,
        "wt-read",
        "todos.read",
        &json!({"id": id}),
        &projects,
    )
    .unwrap();
    assert_eq!(read["id"], id);

    // After Git forgets the removed worktree, the folder convention keeps it in scope.
    crate::worktree_management::remove(&root, Path::new(&live.path)).unwrap();
    let read_removed = todos_action(
        &store,
        caller.id,
        "wt-read-removed",
        "todos.read",
        &json!({"id": id}),
        &projects,
    )
    .unwrap();
    assert_eq!(read_removed["id"], id);
    let updated_removed = todos_action(
        &store,
        caller.id,
        "wt-update-removed",
        "todos.update",
        &json!({"id": id, "title": "Updated after removal"}),
        &projects,
    )
    .unwrap();
    assert_eq!(updated_removed["title"], "Updated after removal");
    let completed = todos_action(
        &store,
        caller.id,
        "wt-complete-removed",
        "todos.complete",
        &json!({"id": id}),
        &projects,
    )
    .unwrap();
    assert_eq!(completed["status"], "done");
    assert!(completed["completedAt"].is_number());
    let deleted = todos_action(
        &store,
        caller.id,
        "wt-delete-removed",
        "todos.delete",
        &json!({"id": id}),
        &projects,
    )
    .unwrap();
    assert_eq!(deleted, json!({"id": id, "deleted": true}));

    // A deleted custom worktree outside the convention resolves through the
    // session linked to it (the plan To-do keeps session_id).
    crate::git::git(
        &root,
        &["worktree", "remove", "--force", "--", custom_s.as_str()],
    )
    .unwrap();
    let worker = store.create("codex", &root_s).unwrap();
    store
        .save_agent_settings(
            worker.id,
            &crate::agent::Settings {
                worktree_cwd: Some(custom_s.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    let linked = store
        .create_todo(&crate::todos::TodoCreate {
            title: "Linked worktree step".into(),
            project: Some(custom_s.clone()),
            session_id: Some(worker.id),
            ..Default::default()
        })
        .unwrap();
    let read_linked = todos_action(
        &store,
        caller.id,
        "linked-read",
        "todos.read",
        &json!({"id": linked.id}),
        &projects,
    )
    .unwrap();
    assert_eq!(read_linked["project"], custom_s);
    let list_linked = todos_action(
        &store,
        caller.id,
        "linked-list",
        "todos.list",
        &json!({"project": custom_s}),
        &projects,
    )
    .unwrap();
    assert_eq!(list_linked["total"], 1);
    let root_linked = todos_action(
        &store,
        caller.id,
        "linked-root-list",
        "todos.list",
        &json!({"project": root_s}),
        &projects,
    )
    .unwrap();
    assert_eq!(root_linked["total"], 1);
    let completed_linked = todos_action(
        &store,
        caller.id,
        "linked-complete",
        "todos.complete",
        &json!({"id": linked.id}),
        &projects,
    )
    .unwrap();
    assert_eq!(completed_linked["status"], "done");

    // Another project and arbitrary paths stay outside the Bot's scope.
    let outside = store
        .create_todo(&crate::todos::TodoCreate {
            title: "Outside".into(),
            project: Some("/arbitrary/outside".into()),
            ..Default::default()
        })
        .unwrap();
    let other_project = vec!["/other/repo".to_string()];
    for project in [
        "/other/repo",
        "/other/repo-worktrees/feature",
        "/arbitrary/outside",
    ] {
        assert!(todos_action(
            &store,
            caller.id,
            &format!("outside-read-{project}"),
            "todos.read",
            &json!({"id": outside.id}),
            &other_project
        )
        .is_err());
        assert!(todos_action(
            &store,
            caller.id,
            &format!("outside-list-{project}"),
            "todos.list",
            &json!({"project": project}),
            &projects
        )
        .is_err());
        assert!(todos_action(
            &store,
            caller.id,
            &format!("outside-create-{project}"),
            "todos.create",
            &json!({"title": "Nope", "project": project}),
            &projects
        )
        .is_err());
    }
    assert!(todos_action(
        &store,
        caller.id,
        "other-project-linked-read",
        "todos.read",
        &json!({"id": linked.id}),
        &other_project
    )
    .is_err());
    let outside_page = todos_action(
        &store,
        caller.id,
        "outside-page",
        "todos.list",
        &json!({}),
        &other_project,
    )
    .unwrap();
    assert_eq!(outside_page["total"], 0);
}

#[test]
fn todos_validation_rejects_unknown_fields_and_bad_enums() {
    assert!(validate_operator("todos.create", &json!({"title": "Ok"})).is_ok());
    assert!(validate_operator("todos.create", &json!({"title": "Ok", "status": "doing"})).is_ok());
    assert!(validate_operator("todos.create", &json!({"title": "Ok", "status": "later"})).is_ok());
    assert!(validate_operator("todos.create", &json!({"title": "Ok", "status": "wip"})).is_err());
    assert!(
        validate_operator("todos.create", &json!({"title": "Ok", "priority": "asap"})).is_err()
    );
    assert!(validate_operator("todos.create", &json!({"title": "Ok", "typo": 1})).is_err());
    assert!(validate_operator("todos.complete", &json!({"id": "todo-1", "done": "yes"})).is_err());
    assert!(validate_operator("todos.complete", &json!({"id": 7})).is_err());
    assert!(validate_operator(
        "todos.create",
        &json!({"title": "Ok", "tags": vec!["a"; 21]})
    )
    .is_err());
}

#[test]
fn launch_identity_and_unsent_prompt_survive_reopen_without_duplicate_sessions() {
    let dir = tempfile::tempdir().unwrap();
    for shared in [false, true] {
        let path = dir
            .path()
            .join(if shared { "shared.db" } else { "legacy.db" });
        let open = || {
            if shared {
                Store::open_desktop(&path).unwrap()
            } else {
                Store::open(&path).unwrap()
            }
        };
        let store = open();
        let caller = store.create("codex", "/project").unwrap();
        let (child, fresh) = store
            .create_app_session(caller.id, "start", "fingerprint", "codex", "/project")
            .unwrap();
        assert!(fresh);
        store.save_started_link(child.id, caller.id).unwrap();
        store
            .prepare_app_prompt(child.id, "start", "Saved request")
            .unwrap();
        assert!(store.draft_sessions().unwrap().contains(&child.id));
        assert!(!store
            .session_sidebar_metadata(&["/project".into()])
            .sidebar_hidden
            .contains(&child.id));
        drop(store);
        let store = open();
        let (retried, fresh) = store
            .create_app_session(caller.id, "start", "fingerprint", "codex", "/project")
            .unwrap();
        assert!(!fresh);
        assert_eq!(retried.id, child.id);
        assert_eq!(store.sessions().unwrap().len(), 2);
        assert_eq!(
            store.follow_ups(child.id).unwrap().draft.unwrap().text,
            "Saved request"
        );
        assert!(store
            .create_app_session(caller.id, "start", "different", "codex", "/project")
            .is_err());
        let page = store
            .app_conversation(child.id, &json!({}), false, true)
            .unwrap();
        assert_eq!(page["hasDraft"], true);
        store
            .save_follow_ups(
                child.id,
                &State {
                    revision: 2,
                    ..Default::default()
                },
            )
            .unwrap();
    }
}

#[test]
fn operator_budget_actions_validate_scope_amount_period_and_resume_or_remove() {
    assert!(validate_operator("budgets.list", &json!({})).is_ok());
    assert!(validate_operator("budgets.list", &json!({"scope":"global"})).is_err());
    assert!(validate_operator(
        "budgets.set",
        &json!({"scope":"global","amountUsd":25.0,"warningPercent":80,"period":"weekly"})
    )
    .is_ok());
    assert!(validate_operator(
        "budgets.set",
        &json!({"scope":"bot","botId":"b1","botName":"Memoria","amountUsd":5.0})
    )
    .is_ok());
    assert!(validate_operator("budgets.set", &json!({"scope":"bot","amountUsd":5.0})).is_err());
    assert!(validate_operator("budgets.set", &json!({"scope":"global","amountUsd":0.0})).is_err());
    assert!(validate_operator(
        "budgets.set",
        &json!({"scope":"global","amountUsd":5.0,"period":"yearly"})
    )
    .is_err());
    assert!(validate_operator(
        "budgets.set",
        &json!({"scope":"global","amountUsd":5.0,"warningPercent":120.0})
    )
    .is_err());
    assert!(validate_operator("budgets.set", &json!({"scope":"global","resume":true})).is_ok());
    assert!(validate_operator(
        "budgets.set",
        &json!({"scope":"bot","botId":"b1","remove":true})
    )
    .is_ok());
    assert!(validate_operator(
        "budgets.set",
        &json!({"scope":"global","remove":true,"resume":true})
    )
    .is_err());
    assert!(validate_operator(
        "budgets.set",
        &json!({"scope":"global","remove":true,"amountUsd":5.0})
    )
    .is_err());
    assert!(validate_operator("budgets.set", &json!({"scope":"global"})).is_err());
}
