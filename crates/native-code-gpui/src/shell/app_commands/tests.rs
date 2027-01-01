use super::*;
use gpui::{TestAppContext, WindowHandle};
use native_code_core::store::Store;
use std::sync::mpsc;

fn setup(cx: &mut TestAppContext) -> (WindowHandle<Shell>, i64, i64) {
    let (window, other, caller) = crate::shell::tests::window(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&caller].update(cx, |v, cx| {
                v.install_transfer(
                    Settings {
                        operator_enabled: true,
                        ..Default::default()
                    },
                    None,
                    cx,
                );
            });
        })
        .unwrap();
    cx.run_until_parked();
    (window, other, caller)
}
fn call(
    window: WindowHandle<Shell>,
    caller: i64,
    request: &str,
    action: &str,
    input: Value,
    cx: &mut TestAppContext,
) -> Result<Value, String> {
    let (reply, result) = mpsc::channel();
    window
        .update(cx, |shell, window, cx| {
            shell.handle_app_call(
                Call {
                    session: caller,
                    request_id: request.into(),
                    action: action.into(),
                    input,
                    reply,
                },
                window,
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    result
        .try_recv()
        .expect("the app action must settle after its writes")
}
fn launch(
    window: WindowHandle<Shell>,
    caller: i64,
    request: &str,
    input: Value,
    cx: &mut TestAppContext,
) -> i64 {
    let mut input = input;
    input["draft"] = json!(true);
    input["prompt"] = json!("Review this project");
    call(window, caller, request, "sessions.start", input, cx).unwrap()["sessionId"]
        .as_i64()
        .unwrap()
}

#[gpui::test]
fn submitted_operator_access_survives_the_composer_reset(cx: &mut TestAppContext) {
    let (window, _, caller) = crate::shell::tests::window(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&caller].update(cx, |view, cx| {
                // Save the turn, then fail without starting a real provider.
                view.summary.provider = "fixture".into();
                view.quick_submit(
                    "/operator Start a test session".into(),
                    Settings::default(),
                    cx,
                );
                assert!(view.busy);
                assert!(!view.settings.operator);
                assert!(view.settings.operator_enabled);
            });
            let (reply, _) = mpsc::channel();
            shell
                .authorize_app_call(
                    &Call {
                        session: caller,
                        request_id: "after-submit".into(),
                        action: "sessions.list".into(),
                        input: json!({}),
                        reply,
                    },
                    cx,
                )
                .unwrap();
        })
        .unwrap();
    cx.run_until_parked();
    assert!(call(window, caller, "later", "sessions.list", json!({}), cx).is_ok());
    window
        .update(cx, |shell, _, cx| {
            let saved = locked(&shell.store)
                .unwrap()
                .agent_settings(caller)
                .unwrap()
                .unwrap();
            assert!(!saved.operator);
            assert!(saved.operator_enabled);
            shell.sessions[&caller].update(cx, |view, cx| {
                view.quick_submit("List my sessions".into(), saved, cx);
                assert!(!view.settings.operator);
                assert!(view.settings.operator_enabled);
            });
        })
        .unwrap();
    assert!(call(window, caller, "next-turn", "sessions.list", json!({}), cx).is_ok());
    let child = launch(
        window,
        caller,
        "after-reset",
        json!({"harness":"codex"}),
        cx,
    );
    window
        .update(cx, |shell, _, cx| {
            assert!(!shell.sessions[&child].read(cx).settings.operator_enabled);
        })
        .unwrap();
}

#[gpui::test]
fn unsent_operator_selection_does_not_grant_app_access(cx: &mut TestAppContext) {
    let (window, _, caller) = crate::shell::tests::window(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&caller].update(cx, |view, cx| view.enable_mode("operator", cx));
        })
        .unwrap();
    assert_eq!(
        call(window, caller, "unsent", "sessions.list", json!({}), cx).unwrap_err(),
        "Operator is not enabled for this thread."
    );
}

#[gpui::test]
fn operator_planning_turns_keep_read_only_app_access_after_submission(cx: &mut TestAppContext) {
    for mode in ["plan", "orchestrator"] {
        let (window, _, caller) = setup(cx);
        window
            .update(cx, |shell, _, cx| {
                shell.sessions[&caller].update(cx, |view, cx| {
                    view.summary.provider = "fixture".into();
                    view.quick_submit(
                        format!("/{mode} Inspect my sessions"),
                        view.settings.clone(),
                        cx,
                    );
                    assert!(view.busy);
                    assert!(!view.settings.plan && !view.settings.orchestrator);
                });
            })
            .unwrap();
        assert!(call(window, caller, "plan-read", "sessions.list", json!({}), cx).is_ok());
        assert!(
            call(
                window,
                caller,
                "plan-write",
                "notes.write",
                json!({"title":"Do not save", "body":"Plan only"}),
                cx,
            )
            .unwrap_err()
            .contains("read-only")
        );
    }
}

#[gpui::test]
fn operator_scopes_sessions_and_preserves_an_unsent_draft(cx: &mut TestAppContext) {
    let (window, other, caller) = setup(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&caller].update(cx, |v, cx| {
                v.input
                    .update(cx, |i, cx| i.set_text("keep my draft".into(), cx))
            })
        })
        .unwrap();
    let list = call(window, caller, "list", "sessions.list", json!({}), cx).unwrap();
    assert!(
        list["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == caller)
    );
    assert!(
        !list["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == other)
    );
    assert!(
        call(
            window,
            caller,
            "outside",
            "sessions.read",
            json!({"sessionId":other}),
            cx
        )
        .is_err()
    );
    assert!(
        call(
            window,
            caller,
            "self-draft",
            "sessions.draft",
            json!({"sessionId":caller,"prompt":"replace"}),
            cx
        )
        .is_err()
    );
    window
        .update(cx, |shell, _, cx| {
            assert_eq!(
                shell.sessions[&caller].read(cx).input.read(cx).content,
                "keep my draft"
            );
            shell.sessions[&caller].update(cx, |v, _| {
                v.settings.access = native_code_core::agent::AccessMode::ReadOnly
            });
        })
        .unwrap();
    assert!(
        call(
            window,
            caller,
            "readonly",
            "notes.write",
            json!({"title":"Do not save","body":"Read only"}),
            cx
        )
        .unwrap_err()
        .contains("read-only")
    );
}

#[gpui::test]
fn operator_children_are_visible_durable_and_do_not_navigate_by_default(cx: &mut TestAppContext) {
    let (window, _, caller) = setup(cx);
    let child = launch(
        window,
        caller,
        "draft",
        json!({"runtimeMode":"read-only"}),
        cx,
    );
    window
        .update(cx, |shell, _, cx| {
            assert_eq!(shell.workspace.active, Some(caller));
            assert!(shell.sidebar_session_ids(cx).contains(&child));
            assert!(!shell.sidebar_hidden_sessions.contains(&child));
            assert!(!shell.bots.as_ref().unwrap().read(cx).hidden_session(child));
            let view = shell.sessions[&child].read(cx);
            assert_eq!(
                view.settings.access,
                native_code_core::agent::AccessMode::ReadOnly
            );
            assert!(view.has_saved_draft());
            assert!(!view.busy);
            let db = locked(&shell.store).unwrap();
            assert_eq!(
                db.follow_ups(child).unwrap().draft.unwrap().text,
                "Review this project"
            );
            assert_eq!(db.started_links().unwrap()[&child], caller);
            assert!(db.draft_sessions().unwrap().contains(&child));
        })
        .unwrap();
    let opened = launch(window, caller, "visible", json!({"reveal":true}), cx);
    window
        .update(cx, |shell, _, _| {
            assert_eq!(shell.workspace.active, Some(opened))
        })
        .unwrap();
    assert!(
        call(
            window,
            caller,
            "hidden",
            "sessions.start",
            json!({"prompt":"Do not hide","draft":true,"sidebarHidden":true}),
            cx
        )
        .is_err()
    );
}

#[gpui::test]
fn operator_launches_can_build_nested_splits(cx: &mut TestAppContext) {
    let (window, _, caller) = setup(cx);
    let right = launch(window, caller, "right", json!({"placement":"right"}), cx);
    let down = launch(
        window,
        caller,
        "down",
        json!({"placement":"down","besideSessionId":right}),
        cx,
    );
    window
        .update(cx, |shell, _, _| {
            let tab = shell.workspace.tab_of(caller).unwrap();
            let layout = shell.workspace.layout(tab);
            assert!(layout.contains(right) && layout.contains(down));
            assert_eq!(layout.leaf_ids().len(), 3);
            assert_eq!(shell.workspace.active, Some(down));
        })
        .unwrap();
}

#[gpui::test]
fn operator_archive_delete_and_folder_actions_settle_after_persistence(cx: &mut TestAppContext) {
    let (window, _, caller) = setup(cx);
    let archived = launch(window, caller, "archive-child", json!({}), cx);
    let deleted = launch(window, caller, "delete-child", json!({"reveal":true}), cx);
    let folder = call(
        window,
        caller,
        "folder",
        "folders.move",
        json!({"sessionId":deleted,"newFolderName":"Review tasks"}),
        cx,
    )
    .unwrap();
    assert!(folder["folderId"].is_string());
    assert_eq!(
        call(
            window,
            caller,
            "archive",
            "sessions.archive",
            json!({"sessionId":archived}),
            cx
        )
        .unwrap()["archived"],
        true
    );
    assert_eq!(
        call(
            window,
            caller,
            "delete",
            "sessions.delete",
            json!({"sessionId":deleted}),
            cx
        )
        .unwrap()["deleted"],
        true
    );
    window
        .update(cx, |shell, _, _| {
            assert!(shell.session_summaries[&archived].archived);
            assert!(!shell.session_summaries.contains_key(&deleted));
            assert!(shell.workspace.tab_of(deleted).is_none());
            assert!(
                shell
                    .groups
                    .values()
                    .all(|g| g.folder_of(deleted).is_none())
            );
            let db = locked(&shell.store).unwrap();
            assert!(
                db.sessions()
                    .unwrap()
                    .iter()
                    .find(|s| s.id == archived)
                    .unwrap()
                    .archived
            );
            assert!(!db.sessions().unwrap().iter().any(|s| s.id == deleted));
        })
        .unwrap();
    assert!(
        call(
            window,
            caller,
            "self-delete",
            "sessions.delete",
            json!({"sessionId":caller}),
            cx
        )
        .is_err()
    );
}

#[gpui::test]
fn operator_retries_use_durable_receipts_and_reject_changed_input(cx: &mut TestAppContext) {
    let (window, _, caller) = setup(cx);
    let child = launch(window, caller, "repeat", json!({}), cx);
    window
        .update(cx, |shell, _, _| shell.app_results.clear())
        .unwrap();
    let retry = launch(window, caller, "repeat", json!({}), cx);
    assert_eq!(retry, child);
    assert!(
        call(
            window,
            caller,
            "repeat",
            "sessions.start",
            json!({"draft":true,"prompt":"Different input"}),
            cx
        )
        .unwrap_err()
        .contains("different input")
    );
    window
        .update(cx, |shell, _, _| {
            assert_eq!(
                shell
                    .started_by
                    .values()
                    .filter(|id| **id == caller)
                    .count(),
                1
            )
        })
        .unwrap();
}

#[gpui::test]
fn operator_notes_and_conversation_paging_use_the_project_api(cx: &mut TestAppContext) {
    let (window, _, caller) = setup(cx);
    let child = launch(window, caller, "read-child", json!({}), cx);
    let note = call(
        window,
        caller,
        "note",
        "notes.write",
        json!({"body":"# Review notes\n\nKeep this","tags":["work"]}),
        cx,
    )
    .unwrap();
    let changed = call(
        window,
        caller,
        "note-edit",
        "notes.write",
        json!({"id":note["id"],"tags":["done"]}),
        cx,
    )
    .unwrap();
    assert_eq!(changed["body"], note["body"]);
    assert_eq!(changed["tags"], json!(["done"]));
    let page = call(
        window,
        caller,
        "note-page",
        "notes.list",
        json!({"limit":1,"offset":0}),
        cx,
    )
    .unwrap();
    assert_eq!(page["total"], 1);
    assert_eq!(page["notes"][0]["id"], note["id"]);
    let read = call(
        window,
        caller,
        "read",
        "sessions.read",
        json!({"sessionId":child,"limit":1,"maxChars":200}),
        cx,
    )
    .unwrap();
    assert_eq!(read["hasDraft"], true);
    assert_eq!(read["turns"], json!([]));
    assert!(
        call(
            window,
            caller,
            "ignored-field",
            "sessions.read",
            json!({"sessionId":child,"typo":1}),
            cx
        )
        .is_err()
    );
}

#[gpui::test]
fn operator_todos_refresh_the_open_board_and_sidebar_live(cx: &mut TestAppContext) {
    let (window, _, caller) = setup(cx);
    window
        .update(cx, |shell, window, cx| shell.open_todos(window, cx))
        .unwrap();
    cx.run_until_parked();
    let created = call(
        window,
        caller,
        "todo-create",
        "todos.create",
        json!({"title":"Ship the To-dos board","body":"- [ ] Polish lanes","priority":"high","tags":["ui"]}),
        cx,
    )
    .unwrap();
    let id = created["id"].as_str().unwrap().to_owned();
    cx.run_until_parked();
    window
        .read_with(cx, |shell, cx| {
            let view = shell.todos.as_ref().expect("open To-dos view").read(cx);
            let todo = view
                .items()
                .iter()
                .find(|todo| todo.id == id)
                .expect("created To-do landed in the open board");
            assert_eq!(todo.status, native_code_core::todos::TodoStatus::Todo);
            assert_eq!(todo.project.as_deref(), Some("/work/native-code"));
            assert_eq!(shell.todo_count, Some(1));
        })
        .unwrap();
    let completed = call(
        window,
        caller,
        "todo-complete",
        "todos.complete",
        json!({"id": id}),
        cx,
    )
    .unwrap();
    assert_eq!(completed["status"], "done");
    cx.run_until_parked();
    window
        .read_with(cx, |shell, cx| {
            let view = shell.todos.as_ref().expect("open To-dos view").read(cx);
            assert_eq!(
                view.items()
                    .iter()
                    .find(|todo| todo.id == id)
                    .unwrap()
                    .status,
                native_code_core::todos::TodoStatus::Done
            );
            assert_eq!(shell.todo_count, Some(0));
        })
        .unwrap();
    let read = call(
        window,
        caller,
        "todo-read",
        "todos.read",
        json!({"id": id}),
        cx,
    )
    .unwrap();
    assert_eq!(read["body"], "- [ ] Polish lanes");
    let page = call(window, caller, "todo-list", "todos.list", json!({}), cx).unwrap();
    assert_eq!(page["total"], 1);
    let deleted = call(
        window,
        caller,
        "todo-delete",
        "todos.delete",
        json!({"id": id}),
        cx,
    )
    .unwrap();
    assert_eq!(deleted["deleted"], true);
    cx.run_until_parked();
    window
        .read_with(cx, |shell, cx| {
            let view = shell.todos.as_ref().unwrap().read(cx);
            assert!(view.items().is_empty());
        })
        .unwrap();
}

#[gpui::test]
fn operator_creates_selects_and_validates_real_worktrees(cx: &mut TestAppContext) {
    let root = std::env::temp_dir().join(format!(
        "operator-worktrees-{}",
        native_code_core::bot::new_id()
    ));
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(&project)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q"]);
    std::fs::write(project.join("README.md"), "Fixture\n").unwrap();
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Operator Test",
        "-c",
        "user.email=test@example.invalid",
        "commit",
        "-qm",
        "Fixture",
    ]);
    let project = project.to_string_lossy().into_owned();
    let store = Arc::new(Mutex::new(Store::open(&root.join("native.db")).unwrap()));
    let caller = locked(&store).unwrap().create("codex", &project).unwrap();
    let id = caller.id;
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| Shell::new(store, vec![caller], project.clone(), None, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            shell.ensure_session(id, cx).unwrap().update(cx, |v, cx| {
                v.install_transfer(
                    Settings {
                        operator_enabled: true,
                        ..Default::default()
                    },
                    None,
                    cx,
                );
            })
        })
        .unwrap();
    cx.run_until_parked();
    let tree = call(
        window,
        id,
        "create-tree",
        "worktrees.create",
        json!({"branch":"operator-review","base":"HEAD"}),
        cx,
    )
    .unwrap();
    let path = tree["path"].as_str().unwrap();
    assert!(std::path::Path::new(path).join("README.md").is_file());
    let listed = call(window, id, "list-trees", "worktrees.list", json!({}), cx).unwrap();
    assert!(
        listed["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["path"] == path)
    );
    let selected = launch(window, id, "select-tree", json!({"worktreeCwd":path}), cx);
    window
        .update(cx, |shell, _, cx| {
            assert_eq!(
                shell.sessions[&selected]
                    .read(cx)
                    .settings
                    .worktree_cwd
                    .as_deref(),
                Some(path)
            )
        })
        .unwrap();
    let fresh = launch(
        window,
        id,
        "new-tree",
        json!({"workspaceMode":"worktree","worktreeBase":"HEAD"}),
        cx,
    );
    window
        .update(cx, |shell, _, cx| {
            let path = shell.sessions[&fresh]
                .read(cx)
                .settings
                .worktree_cwd
                .as_deref()
                .unwrap();
            assert_ne!(path, project);
            assert!(std::path::Path::new(path).join("README.md").is_file());
        })
        .unwrap();
    let before = window
        .update(cx, |shell, _, _| {
            locked(&shell.store).unwrap().sessions().unwrap().len()
        })
        .unwrap();
    assert!(
        call(
            window,
            id,
            "invalid-checkout",
            "sessions.start",
            json!({"prompt":"Must not launch","draft":true,"worktreeCwd":"/unrelated-checkout"}),
            cx
        )
        .is_err()
    );
    window
        .update(cx, |shell, _, _| {
            assert_eq!(
                locked(&shell.store).unwrap().sessions().unwrap().len(),
                before
            )
        })
        .unwrap();
    // The open store still holds the database on Windows; close the window
    // first and tolerate any remaining handle so the test's cleanup matches
    // the rest of the suite.
    let _ = window.update(cx, |_, window, _| window.remove_window());
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(root);
}

#[gpui::test]
fn app_launch_submission_uses_the_saved_message_identity(cx: &mut TestAppContext) {
    let (window, _, caller) = setup(cx);
    let child = launch(window, caller, "queued-seed", json!({}), cx);
    let expected = window
        .update(cx, |shell, _, cx| {
            let view = shell.sessions[&child].clone();
            let expected = locked(&shell.store)
                .unwrap()
                .follow_ups(child)
                .unwrap()
                .draft
                .unwrap()
                .id;
            view.update(cx, |v, cx| {
                // Hold the provider boundary: verify queue acceptance without starting
                // a real CLI or making an inference request.
                v.busy = true;
                v.install_app_launch(v.settings.clone(), true, cx);
            });
            expected
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            let state = locked(&shell.store).unwrap().follow_ups(child).unwrap();
            assert!(state.draft.is_none());
            assert_eq!(state.messages.len(), 1);
            assert_eq!(state.messages[0].id, expected);
            assert_eq!(state.messages[0].text, "Review this project");
            shell.sessions[&child].update(cx, |v, _| v.busy = false);
        })
        .unwrap();
}

#[gpui::test]
fn operator_budgets_api_lists_sets_gates_sends_and_resumes(cx: &mut TestAppContext) {
    use native_code_core::usage_ledger::{Tokens, UsageRecord, local_day};
    let (window, _, caller) = setup(cx);
    let set = call(
        window,
        caller,
        "budget-set",
        "budgets.set",
        json!({"scope":"global","amountUsd":1.0,"warningPercent":80,"period":"daily"}),
        cx,
    )
    .unwrap();
    assert_eq!(set["target"]["scope"], "global");
    assert_eq!(set["status"]["amountUsd"], 1.0);
    let list = call(window, caller, "budget-list", "budgets.list", json!({}), cx).unwrap();
    assert_eq!(list["budgets"]["global"]["state"], "active");

    // One $2 turn exceeds the $1 daily cap; the next send must be refused.
    window
        .update(cx, |shell, _, _| {
            let db = locked(&shell.store).unwrap();
            let day = local_day(native_code_core::time::now_ms().min(i64::MAX as u64) as i64);
            db.record_usage(&UsageRecord {
                session_id: 1,
                turn_key: "seed".into(),
                at_ms: 0,
                day,
                project: "/work/native-code".into(),
                agent: "Main".into(),
                agent_id: String::new(),
                model: "claude-sonnet-5".into(),
                harness: "claude".into(),
                tokens: Tokens {
                    input: 1_000_000,
                    ..Default::default()
                },
                user_messages: 1,
                assistant_messages: 1,
                has_token_data: true,
                cost_usd: Some(2.0),
            })
            .unwrap();
        })
        .unwrap();
    // A settled turn records usage and bumps the epoch; the Bots tick then
    // refreshes the overview that the send and launch gates read.
    crate::runtime::note_usage_recorded();
    window
        .update(cx, |shell, _, cx| shell.budgets_changed(cx))
        .unwrap();
    cx.run_until_parked();
    let err = call(
        window,
        caller,
        "blocked-send",
        "sessions.send",
        json!({"sessionId":caller,"prompt":"Hello"}),
        cx,
    )
    .unwrap_err();
    assert!(err.contains("Budget exceeded"), "got: {err}");
    let start = call(
        window,
        caller,
        "blocked-start",
        "sessions.start",
        json!({"prompt":"Hello"}),
        cx,
    )
    .unwrap_err();
    assert!(start.contains("Budget exceeded"), "got: {start}");

    let resumed = call(
        window,
        caller,
        "budget-resume",
        "budgets.set",
        json!({"scope":"global","resume":true}),
        cx,
    )
    .unwrap();
    assert_eq!(resumed["status"]["state"], "active");
    assert_eq!(resumed["status"]["resumed"], true);
    let list = call(
        window,
        caller,
        "budget-list-2",
        "budgets.list",
        json!({}),
        cx,
    )
    .unwrap();
    assert_eq!(list["budgets"]["global"]["state"], "active");
}

fn backup_operator_dir(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nc-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn backup_operator_window(
    cx: &mut TestAppContext,
    data_root: &std::path::Path,
) -> (WindowHandle<Shell>, i64, i64) {
    let store = Store::open_desktop(&data_root.join("native-code.db")).unwrap();
    let caller = store.create("codex", "/work/native-code").unwrap();
    let other = store.create("claude", "/work/other-project").unwrap();
    store
        .save_setting(
            "bot-roster",
            r#"{"version":1,"bots":[{"id":"bot-1","name":"Atlas"}],"categories":[],"threadFolders":[],"hiddenSessions":[]}"#,
        )
        .unwrap();
    let mut state = crate::workspace::Workspace {
        new_layout_boxy: false,
        ..Default::default()
    };
    state.add_project("/work/native-code");
    state.add_project("/work/other-project");
    state.open(caller.id);
    state.open(other.id);
    let saved = serde_json::to_string(&state).unwrap();
    let store = std::sync::Arc::new(std::sync::Mutex::new(store));
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| {
                let mut shell = Shell::new(
                    store,
                    vec![caller.clone(), other.clone()],
                    "/work/native-code".into(),
                    Some(saved),
                    cx,
                );
                shell.ensure_session(caller.id, cx);
                shell
            })
        })
        .unwrap()
    });
    cx.refresh().unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&caller.id].update(cx, |view, cx| {
                view.install_transfer(
                    native_code_core::agent::Settings {
                        operator_enabled: true,
                        ..Default::default()
                    },
                    None,
                    cx,
                );
            });
        })
        .unwrap();
    cx.run_until_parked();
    (window, caller.id, other.id)
}

#[gpui::test]
fn operator_backup_actions_export_inspect_and_stage_a_restore(cx: &mut TestAppContext) {
    let data_root = backup_operator_dir("backup-operator-data");
    let files = backup_operator_dir("backup-operator-files");
    let vault_root = backup_operator_dir("backup-operator-vault");
    let vault = native_code_core::vault::init_global(vault_root.clone()).unwrap();
    if !vault.status().initialized {
        let master = "operator-master-passphrase";
        vault
            .initialize(native_code_core::vault::KeyMode::Passphrase, Some(master))
            .unwrap();
        #[cfg(windows)]
        if vault.status().migration_required {
            vault.migrate_passphrase_to_dpapi(master).unwrap();
        }
    } else if vault.status().locked {
        let _ = vault.unlock(None);
    }
    std::fs::create_dir_all(data_root.join("bots/bot-1")).unwrap();
    std::fs::write(data_root.join("bots/bot-1/SOUL.md"), "# Soul").unwrap();
    let (window, caller, other) = backup_operator_window(cx, &data_root);
    let archive = files.join("operator.ncbak");

    // A thread without /operator cannot run backup actions.
    let denied = call(
        window,
        other,
        "backup-denied",
        "backup.export",
        json!({"path": archive}),
        cx,
    )
    .unwrap_err();
    assert!(denied.contains("Operator is not enabled"), "{denied}");
    assert!(!archive.exists());

    // A supplied passphrase is rejected, not logged and not used.
    let error = call(
        window,
        caller,
        "backup-export-supplied",
        "backup.export",
        json!({"path": archive, "passphrase": "supplied-export-secret"}),
        cx,
    )
    .unwrap_err();
    assert!(error.contains("does not take a passphrase"), "{error}");
    assert!(!error.contains("supplied-export-secret"));
    assert!(!archive.exists());

    // Relative or unreadable paths are rejected with actionable errors.
    let error = call(
        window,
        caller,
        "inspect-relative",
        "backup.inspect",
        json!({"path": "relative.ncbak"}),
        cx,
    )
    .unwrap_err();
    assert!(error.contains("absolute"), "{error}");
    let missing = files.join("missing.ncbak");
    let error = call(
        window,
        caller,
        "inspect-missing",
        "backup.inspect",
        json!({"path": missing}),
        cx,
    )
    .unwrap_err();
    assert!(error.contains("Cannot read backup"), "{error}");

    // Export snapshots the live store and writes one encrypted file. The
    // app generates the passphrase and stores it in the Vault.
    let report = call(
        window,
        caller,
        "backup-export-1",
        "backup.export",
        json!({"path": archive}),
        cx,
    )
    .unwrap();
    let mut keys: Vec<&str> = report
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(keys, ["bytes", "path", "vaultEntry"]);
    assert_eq!(report["path"], archive.display().to_string());
    assert_eq!(
        report["bytes"],
        json!(std::fs::metadata(&archive).unwrap().len())
    );
    assert!(archive.is_file());

    let entry_name = report["vaultEntry"].as_str().unwrap();
    let entries = vault
        .list(
            None,
            Some(native_code_core::vault::EntryKind::Password),
            None,
        )
        .unwrap();
    let entry = entries
        .into_iter()
        .find(|entry| entry.name == entry_name)
        .expect("export passphrase should be stored in the vault");
    assert!(entry.notes.contains(&archive.display().to_string()));
    let passphrase = vault.reveal(&entry.id).unwrap().to_string();
    assert!(passphrase.chars().count() >= 8);
    assert!(!report.to_string().contains(&passphrase));
    let bytes = std::fs::read(&archive).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("# Soul"));
    assert!(!text.contains(&passphrase));

    // Inspect returns the preview without a passphrase.
    let info = call(
        window,
        caller,
        "backup-inspect-1",
        "backup.inspect",
        json!({"path": archive}),
        cx,
    )
    .unwrap();
    assert_eq!(info["summary"]["threads"], 2);
    assert_eq!(info["summary"]["bots"], 1);
    assert_eq!(info["fileBytes"], report["bytes"]);
    assert!(info["createdAtMs"].as_i64().unwrap() > 0);

    // Restore stages the verified backup without touching live data.
    let staged = call(
        window,
        caller,
        "backup-restore-1",
        "backup.restore",
        json!({"path": archive, "passphrase": passphrase}),
        cx,
    )
    .unwrap();
    assert_eq!(staged["staged"], true);
    assert_eq!(staged["requiresRestart"], true);
    assert_eq!(staged["info"]["summary"], info["summary"]);
    assert!(
        native_code_core::backup::pending_restore(&data_root)
            .unwrap()
            .is_some()
    );
    assert!(data_root.join("native-code.db").is_file());

    // A wrong passphrase fails cleanly and keeps the pending restore.
    let error = call(
        window,
        caller,
        "backup-restore-wrong",
        "backup.restore",
        json!({"path": archive, "passphrase": "wrong-passphrase"}),
        cx,
    )
    .unwrap_err();
    assert!(error.contains("Incorrect passphrase"), "{error}");
    assert!(
        native_code_core::backup::pending_restore(&data_root)
            .unwrap()
            .is_some()
    );

    assert!(native_code_core::backup::discard_pending_restore(&data_root).unwrap());
    let _ = std::fs::remove_dir_all(&data_root);
    let _ = std::fs::remove_dir_all(&files);
    let _ = std::fs::remove_dir_all(&vault_root);
}
