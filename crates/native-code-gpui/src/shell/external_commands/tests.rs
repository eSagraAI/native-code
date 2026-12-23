use super::*;
use gpui::TestAppContext;
use native_code_core::external_bridge::EXTERNAL_SESSION;
use std::sync::mpsc;

fn call(
    window: gpui::WindowHandle<Shell>,
    request: &str,
    action: &str,
    input: Value,
    cx: &mut TestAppContext,
) -> Result<Value, String> {
    let (reply, result) = mpsc::channel();
    window
        .update(cx, |shell, window, cx| {
            shell.handle_external_call(
                Call {
                    session: EXTERNAL_SESSION,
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
        .expect("the external action must settle after its writes")
}

#[gpui::test]
fn external_lists_projects_and_threads(cx: &mut TestAppContext) {
    let (window, a, b) = crate::shell::tests::window(cx);
    let projects = call(window, "p1", "projects.list", json!({}), cx).unwrap();
    let paths: Vec<_> = projects["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["path"].as_str().unwrap().to_owned())
        .collect();
    assert!(paths.contains(&"/work/native-code".to_owned()));
    assert!(paths.contains(&"/work/another-project".to_owned()));

    let listed = call(window, "l1", "sessions.list", json!({}), cx).unwrap();
    let sessions = listed["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    assert!(sessions.iter().any(|s| s["id"] == a));
    assert!(sessions.iter().any(|s| s["id"] == b));
    assert_eq!(sessions[0]["bot"], Value::Null);

    let filtered = call(
        window,
        "l2",
        "sessions.list",
        json!({"project": "/work/native-code"}),
        cx,
    )
    .unwrap();
    let sessions = filtered["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["id"], b);

    // Unknown fields and actions are rejected before any mutation.
    assert!(call(window, "l3", "sessions.list", json!({"force":true}), cx).is_err());
    assert!(call(window, "l4", "sessions.explode", json!({}), cx).is_err());
}

#[gpui::test]
fn external_reads_a_thread_transcript(cx: &mut TestAppContext) {
    let (window, a, _) = crate::shell::tests::window(cx);
    let read = call(window, "r1", "sessions.read", json!({"sessionId": a}), cx).unwrap();
    assert_eq!(read["sessionId"], a);
    assert!(read["title"].is_string());
    assert_eq!(read["busy"], false);
    assert!(call(window, "r2", "sessions.read", json!({"sessionId": 999}), cx).is_err());
}

#[gpui::test]
fn external_creates_reads_stops_archives_and_deletes_a_thread(cx: &mut TestAppContext) {
    let (window, _, _) = crate::shell::tests::window(cx);
    // The project must be a real directory; the fixture's /work paths are not.
    let dir = std::env::temp_dir().join(format!(
        "native-external-{}",
        native_code_core::mono::new_id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let project = dir.to_string_lossy().to_string();
    let created = call(
        window,
        "c1",
        "sessions.start",
        json!({"project": project, "prompt": "Review this project", "title": "MCP test", "draft": true}),
        cx,
    )
    .unwrap();
    let id = created["sessionId"].as_i64().unwrap();
    assert_eq!(created["draft"], true);
    assert_eq!(created["submitted"], false);
    assert_eq!(created["title"], "MCP test");

    // A retried create with the same request ID returns the same thread.
    let retry = call(
        window,
        "c1",
        "sessions.start",
        json!({"project": project, "prompt": "Review this project", "title": "MCP test", "draft": true}),
        cx,
    )
    .unwrap();
    assert_eq!(retry["sessionId"], id, "a retried create never duplicates");

    let listed = call(window, "l1", "sessions.list", json!({}), cx).unwrap();
    let session = listed["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id)
        .unwrap();
    assert_eq!(session["hasDraft"], true);
    assert_eq!(session["project"], project);

    let read = call(window, "r1", "sessions.read", json!({"sessionId": id}), cx).unwrap();
    assert_eq!(read["hasDraft"], true);

    // The saved draft blocks a send until the user deals with it.
    let sent = call(
        window,
        "s1",
        "sessions.send",
        json!({"sessionId": id, "prompt": "go"}),
        cx,
    );
    assert!(sent.unwrap_err().contains("draft"));

    let stopped = call(window, "t1", "sessions.stop", json!({"sessionId": id}), cx).unwrap();
    assert_eq!(stopped["stopped"], true);

    let archived = call(
        window,
        "a1",
        "sessions.archive",
        json!({"sessionId": id}),
        cx,
    )
    .unwrap();
    assert_eq!(archived["archived"], true);
    let listed = call(window, "l2", "sessions.list", json!({}), cx).unwrap();
    assert!(
        !listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == id),
        "archived threads are hidden by default"
    );
    let listed = call(
        window,
        "l3",
        "sessions.list",
        json!({"includeArchived": true}),
        cx,
    )
    .unwrap();
    assert!(
        listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == id && s["archived"] == true)
    );

    let deleted = call(
        window,
        "d1",
        "sessions.delete",
        json!({"sessionId": id}),
        cx,
    )
    .unwrap();
    assert_eq!(deleted["deleted"], true);
    let listed = call(
        window,
        "l4",
        "sessions.list",
        json!({"includeArchived": true}),
        cx,
    )
    .unwrap();
    assert!(
        !listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == id)
    );
}

#[gpui::test]
fn external_send_submits_to_a_ready_thread_without_a_real_provider(cx: &mut TestAppContext) {
    let (window, _, b) = crate::shell::tests::window(cx);
    window
        .update(cx, |shell, _, cx| {
            // An unsupported synthetic provider stops before any CLI I/O.
            shell.sessions[&b].update(cx, |view, _| view.summary.provider = "fixture".into());
        })
        .unwrap();
    cx.run_until_parked();
    let sent = call(
        window,
        "s1",
        "sessions.send",
        json!({"sessionId": b, "prompt": "Summarize this thread"}),
        cx,
    )
    .unwrap();
    assert_eq!(sent["submitted"], true);
}

#[gpui::test]
fn external_automations_dispatch_reads_and_runs_and_rejects_bad_ids(cx: &mut TestAppContext) {
    let (window, _, _) = crate::shell::tests::window(cx);
    for action in ["automations.read", "automations.run"] {
        let error = call(window, "auto-1", action, json!({"id":"missing"}), cx).unwrap_err();
        assert!(
            error.contains("Automation not found"),
            "{action} should dispatch to the automation service: {error}"
        );
    }
    assert!(
        call(window, "auto-2", "automations.run", json!({"id":7}), cx)
            .unwrap_err()
            .contains("Automation ID")
    );
    assert!(
        call(
            window,
            "auto-3",
            "automations.run",
            json!({"id":"missing","force":true}),
            cx
        )
        .unwrap_err()
        .contains("does not take force")
    );
}

#[gpui::test]
fn external_rejects_missing_sessions_and_unavailable_events(cx: &mut TestAppContext) {
    let (window, _, _) = crate::shell::tests::window(cx);
    assert!(
        call(window, "t1", "sessions.stop", json!({"sessionId": 999}), cx)
            .unwrap_err()
            .contains("not found")
    );
    // Tests skip the grant server, so event waits report it plainly.
    assert!(
        call(window, "e1", "events.wait", json!({"sessionId": 1}), cx)
            .unwrap_err()
            .contains("unavailable")
    );
    assert!(
        call(
            window,
            "w1",
            "worktrees.list",
            json!({"project": "/does/not/exist"}),
            cx
        )
        .unwrap_err()
        .contains("does not exist")
    );
}

#[gpui::test]
fn external_bot_actions_manage_bots_within_known_projects(cx: &mut TestAppContext) {
    let (window, _, _) = crate::shell::tests::window(cx);
    let listed = call(window, "b1", "bots.list", json!({}), cx).unwrap();
    assert_eq!(listed["count"], 0);

    let outside = call(
        window,
        "b2",
        "bots.create",
        json!({"name": "Out", "projects": ["/not-known"]}),
        cx,
    );
    assert!(outside.unwrap_err().contains("not a known"));

    let created = call(
        window,
        "b3",
        "bots.create",
        json!({"name": "Helper", "color": "#4f8ef7", "projects": ["/work/native-code"], "maxActiveSessions": 3}),
        cx,
    )
    .unwrap();
    let id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["name"], "Helper");
    assert_eq!(created["maxActiveSessions"], 3);
    assert_eq!(created["projects"], json!(["/work/native-code"]));

    // A retried create with the same request ID returns the same Bot.
    let retry = call(
        window,
        "b3",
        "bots.create",
        json!({"name": "Helper", "color": "#4f8ef7", "projects": ["/work/native-code"], "maxActiveSessions": 3}),
        cx,
    )
    .unwrap();
    assert_eq!(retry["id"], id);

    let read = call(window, "b4", "bots.read", json!({"id": id}), cx).unwrap();
    assert_eq!(read["name"], "Helper");

    let updated = call(
        window,
        "b5",
        "bots.update",
        json!({"id": id, "name": "Helper 2", "heartbeatMinutes": 15}),
        cx,
    )
    .unwrap();
    assert_eq!(updated["name"], "Helper 2");
    assert_eq!(updated["heartbeatMinutes"], 15);

    let escalated = call(
        window,
        "b6",
        "bots.update",
        json!({"id": id, "projects": ["/not-known"]}),
        cx,
    );
    assert!(escalated.unwrap_err().contains("not a known"));

    // Messaging a Bot queues the user message on its outbox.
    window
        .update(cx, |shell, _, cx| {
            let monos = shell.monos.as_ref().unwrap().clone();
            monos.update(cx, |m, cx| {
                if let Some(chat) = m.external_chat_view(&id) {
                    chat.update(cx, |view, _| {
                        // An unsupported synthetic provider stops before any CLI I/O.
                        view.summary.provider = "fixture".into();
                        view.settings.usage_limit = Some(Default::default());
                    });
                }
            });
        })
        .unwrap();
    cx.run_until_parked();
    let sent = call(
        window,
        "b7",
        "bots.send",
        json!({"id": id, "text": "hello bot"}),
        cx,
    )
    .unwrap();
    assert_eq!(sent["queued"], true);

    let archived = call(window, "b8", "bots.archive", json!({"id": id}), cx).unwrap();
    assert_eq!(archived["archived"], true);
    let listed = call(window, "b9", "bots.list", json!({}), cx).unwrap();
    assert_eq!(listed["count"], 0, "archived Bots are hidden by default");
    let listed = call(
        window,
        "b10",
        "bots.list",
        json!({"includeArchived": true}),
        cx,
    )
    .unwrap();
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["monos"][0]["busy"], false);

    let restored = call(window, "b11", "bots.restore", json!({"id": id}), cx).unwrap();
    assert_eq!(restored["archived"], false);

    // Bot chats are not threads: the thread tools point at the bots_* tools.
    let chat_session = window
        .update(cx, |shell, _, cx| {
            let monos = shell.monos.as_ref().unwrap().clone();
            monos.read(cx).roster.get(&id).unwrap().session_id.unwrap()
        })
        .unwrap();
    let rejected = call(
        window,
        "b12",
        "sessions.stop",
        json!({"sessionId": chat_session}),
        cx,
    );
    assert!(rejected.unwrap_err().contains("Bot's chat"));

    assert!(call(window, "b13", "bots.read", json!({"id": "missing"}), cx).is_err());
    assert!(
        call(
            window,
            "b14",
            "bots.send",
            json!({"id": id, "text": ""}),
            cx
        )
        .is_err(),
        "an empty message is rejected"
    );
    // A new Bot without explicit projects starts empty and gets a workspace.
    let bare = call(
        window,
        "b15-bare",
        "bots.create",
        json!({"name": "Bare"}),
        cx,
    )
    .unwrap();
    assert_eq!(bare["projects"], json!([]));
    let bare_id = bare["id"].as_str().unwrap();
    let bare_rust = call(window, "b16-read", "bots.read", json!({"id": bare_id}), cx).unwrap();
    assert_eq!(bare_rust["projects"], json!([]));
}
