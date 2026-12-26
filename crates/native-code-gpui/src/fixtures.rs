//! Local reference layout for the chat presentation.
use native_code_core::{
    tool::{ToolCall, ToolState},
    transcript::Transcript,
};
/// The conversations of someone who has used the app for months: several
/// projects, hundreds of threads and some archived ones. The Settings profile
/// (`NATIVE_CODE_PERF_SETTINGS`) measures against it, once per data folder.
pub(crate) fn busy_workspace(db: &native_code_core::store::Store, cwd: &str) {
    let _ = db.save_setting(crate::onboarding::STORE_KEY, "1");
    if db.sessions().is_ok_and(|sessions| sessions.len() >= 400) {
        return;
    }
    for ix in 0..400 {
        let project = match ix % 12 {
            0 => cwd.to_owned(),
            project => format!("{cwd}-{project}"),
        };
        let provider = if ix % 3 == 0 { "claude" } else { "codex" };
        let Ok(session) = db.create(provider, &project) else {
            return;
        };
        let _ = db.title(session.id, &format!("Thread {ix} about the release"));
        if ix % 10 == 0 {
            let _ = db.set_archived(session.id, true);
        }
    }
}
pub(crate) fn chat() -> Transcript {
    let mut t = Transcript::default();
    t.begin("user");
    t.append("Review the test coverage, check the build and launch the app.");
    t.begin("assistant");
    t.append("The new regression tests pass. They cover Markdown across storage chunks, repeated tool snapshots, and expanding reasoning while output changes. I also fixed a scroll issue where opening a disclosure could jump to the tail, and limited syntax highlighting to one background job at a time.");
    for (id, name, input, output, state) in [
        (
            "read",
            "Read",
            r#"{"file_path":"docs/ARCHITECTURE.md"}"#,
            "",
            ToolState::Completed,
        ),
        (
            "edit1",
            "Edit",
            r#"{"file_path":"crates/native-code-core/src/provider.rs"}"#,
            "",
            ToolState::Completed,
        ),
        (
            "cmd1",
            "Bash",
            r#"{"command":"python3 — <<'PY'"}"#,
            "",
            ToolState::Completed,
        ),
        (
            "cmd2",
            "Bash",
            r#"{"command":"cargo fmt --all"}"#,
            "error: let chains are only allowed in Rust 2024 or later",
            ToolState::Failed,
        ),
        (
            "edit2",
            "Edit",
            r#"{"file_path":"crates/native-code-core/src/provider.rs"}"#,
            "",
            ToolState::Completed,
        ),
        (
            "find",
            "Grep",
            r#"{"pattern":"fn simulate_click|fn bounds_for|debug_bounds"}"#,
            "",
            ToolState::Running,
        ),
    ] {
        t.begin("tool");
        t.rows.last_mut().unwrap().text = serde_json::to_string(&ToolCall {
            id: id.into(),
            name: name.into(),
            input: input.into(),
            output: output.into(),
            state,
            panel: None,
            display: None,
        })
        .unwrap();
    }
    for (custom_type, text) in [
        (
            "async-result",
            "<system-notice>\nBackground job cargo-check (cargo check -p native-code-core\ncargo test -p native-code-core transcript::notice) has completed.\nResume your work using the result below.\nrunning 6 tests\ntest transcript::notice::tests::async_result_with_multiline_command_and_nonzero_exit_is_failed ... ok\ntest transcript::notice::tests::launch_completion_exit_zero_and_255_are_humanized ... ok\ntest result: ok. 6 passed; 0 failed; 0 ignored\n     Running tests in 0.42s\n\nexit=0\n</system-notice>",
        ),
        (
            "async-result",
            "<system-notice>\nBackground job cargo-test (cargo test -p native-code-gpui 2>&1) has completed.\nResume your work using the result below.\nerror[E0425]: cannot find value `channel` in this scope\nnote: for a better failure message, add a type annotation\n\nexit=101\n</system-notice>",
        ),
        (
            "async-notify",
            "<system-notice>\nBackground job npm-check-3 (npm run check) is still running. Its output matched /Comprobación completa|error|FAILED|failed|test result/:\n✔ failed macOS packaging keeps the current app running (574.763ms)\n  building renderer bundle…\n</system-notice>",
        ),
        (
            "launch-completion",
            "Supervised process nc-app failed with exit code 255.",
        ),
        (
            "launch-completion",
            "Supervised process nc-app-light completed with exit code 0.",
        ),
    ] {
        let note = native_code_core::transcript::Interjection {
            text: text.into(),
            custom_type: custom_type.into(),
            severity: None,
        };
        t.begin("interjection");
        t.append(&serde_json::to_string(&note).unwrap());
    }
    t.begin("assistant");
    t.append(
        "The build is clean and the background check is still reporting its matched output. The supervised app exited with code 255, so I kept the logs collapsed for you:\n\n```rust\nfn main() {\n    println!(\"ready\");\n}\n```\n\nOpen the process card for the full status or the background job card for the complete log.",
    );
    t
}

/// Normal-session examples; no provider credentials or live turn are needed.
pub(crate) fn visuals() -> Transcript {
    let mut transcript = Transcript::default();
    transcript.begin("user");
    transcript
        .append("Show interactive examples for exploring data and three-dimensional geometry.");
    for (id, title, source) in [
        (
            "example-dashboard",
            "Throughput explorer",
            include_str!("../assets/examples/visual-dashboard.js"),
        ),
        (
            "example-geometry",
            "Geometry explorer",
            include_str!("../assets/examples/visual-scene.js"),
        ),
    ] {
        let document = native_code_core::visual::VisualDocument {
            id: id.into(),
            title: title.into(),
            source: source.into(),
            removed: false,
        };
        transcript.begin("visual");
        transcript.append(&serde_json::to_string(&document).unwrap());
    }
    transcript.begin("assistant");
    transcript.append("The examples use a sample dataset. Their controls update locally, so you can explore them without starting an agent turn.");
    transcript
}

/// An answer that alternates prose with the visuals it placed, as an agent
/// writes one after publishing each visual with visual_show.
pub(crate) fn visual_story() -> Transcript {
    let mut transcript = Transcript::default();
    transcript.begin("user");
    transcript.append("How did deploys go this quarter? Anything I should worry about?");
    transcript.begin("assistant");
    transcript.append("I'll pull the deploy history and chart what changed.");
    let tool = |id: &str, name: &str, input: String| {
        let mut call = ToolCall::new(id, name);
        call.input = input;
        call.state = ToolState::Completed;
        serde_json::to_string(&call).unwrap()
    };
    transcript.begin("tool");
    transcript.append(&tool(
        "read-deploys",
        "Read",
        r#"{"file_path":"ops/deploys.json"}"#.into(),
    ));
    transcript.begin("tool");
    transcript.append(&tool(
        "count-deploys",
        "Bash",
        r#"{"command":"jq length ops/deploys.json"}"#.into(),
    ));
    for (id, title, source) in [
        (
            "deploys-weekly",
            "Deploys per week, last 12 weeks",
            r#"return () => visual.chart('bar', [{label: 'Deploys', values: [42, 48, 45, 55, 51, 58, 54, 63, 52, 61, 68, 74]}], {labels: ['W1','W2','W3','W4','W5','W6','W7','W8','W9','W10','W11','W12'], height: 200});"#,
        ),
        (
            "deploy-health",
            "Pipeline health this week",
            r#"return () => visual.grid([
  visual.stat('Success rate', '97.3%', {delta: '+1.2%', detail: 'vs last week', trend: [94, 95, 95.5, 94.8, 96, 96.4, 97.3]}),
  visual.stat('Median build', '6m 12s', {delta: '-48s', better: 'lower', detail: 'after the cache fix', trend: [8.1, 7.9, 7.6, 7.7, 6.9, 6.4, 6.2]}),
  visual.gauge('Runner capacity used', 82, {unit: '%', color: 'warning'}),
], {columns: 3, gap: 16});"#,
        ),
        (
            "failure-causes",
            "Where the 23 failed deploys came from",
            r#"return () => visual.donut([
  {label: 'Flaky e2e tests', value: 11},
  {label: 'Migrations', value: 6},
  {label: 'Config drift', value: 4},
  {label: 'Other', value: 2},
], {label: 'Failures', value: '23'});"#,
        ),
    ] {
        let document = native_code_core::visual::VisualDocument {
            id: id.into(),
            title: title.into(),
            source: source.into(),
            removed: false,
        };
        let input = serde_json::json!({"title": title, "source": source}).to_string();
        transcript.begin("tool");
        transcript.append(&tool(
            &format!("check-{id}"),
            "native_code_visual:visual_check",
            input.clone(),
        ));
        transcript.begin("tool");
        transcript.append(&tool(
            &format!("show-{id}"),
            "native_code_visual:visual_show",
            input,
        ));
        transcript.begin("visual");
        transcript.append(&serde_json::to_string(&document).unwrap());
    }
    transcript.begin("assistant");
    transcript.append(
        "Deploys had a strong quarter: volume climbed steadily and finished at a record 74 in the last week.

![Deploys per week, last 12 weeks](visual:deploys-weekly)

The dips in weeks 3, 5 and 9 line up with the release freezes, so they aren't a reliability signal. What changed is the pipeline itself. The CI cache fix landed in week 10, and builds have been faster and steadier since:

![Pipeline health this week](visual:deploy-health)

The one thing to watch is runner capacity. At 82% you'll start queueing builds during the Monday rush, and the trend is still rising.

Failures are low overall, but they're concentrated:

![Where the 23 failed deploys came from](visual:failure-causes)

Nearly half come from flaky end-to-end tests rather than real regressions. Quarantining the five worst tests would remove most of that noise. I'd do that before adding runners.",
    );
    transcript
}

/// Native artifacts demo: one of each main kind, a document with two
/// versions and the cards an agent publishes into the chat.
pub(crate) fn artifacts(
    store: &native_code_core::store::Store,
    session: &native_code_core::store::Session,
) -> Transcript {
    use base64::Engine;
    use native_code_core::artifacts::{
        Artifact, ArtifactCardRef, ArtifactDraft, ArtifactKind, ROLE,
    };
    let project = session.cwd.as_str();
    let author = session.provider.as_str();
    let publish = |draft: ArtifactDraft| -> Artifact {
        store
            .publish_artifact(draft, session.id, project, author)
            .expect("seed artifact fixture")
    };
    let report_v1 = publish(ArtifactDraft {
        id: Some("release-report".into()),
        kind: Some(ArtifactKind::Document),
        title: Some("Release readiness report".into()),
        summary: Some("Checklist, risks and the rollout plan for this week's release.".into()),
        body: Some(
            "# Release readiness\n\nAll blocking checks passed and the rollout can start on Thursday.\n\n## Checklist\n\n- [x] Regression suite green\n- [x] Migrations rehearsed on staging\n- [ ] On-call rota confirmed\n\n## Risk register\n\n| Area | Signal | Mitigation |\n| --- | --- | --- |\n| Queue latency | 99p up 18% | Add two workers before noon |\n| Cache | Hit rate steady | No change |\n\n## Recommendation\n\nShip behind the flag, watch 99p for 30 minutes, then widen to everyone.\n".into(),
        ),
        language: None,
        streaming: false,
    });
    let report = publish(ArtifactDraft {
        id: Some(report_v1.id.clone()),
        kind: None,
        title: Some("Release readiness report".into()),
        summary: Some("Final checklist, risk register and rollout plan for this week's release.".into()),
        language: None,
        body: Some(
            "# Release readiness\n\nAll blocking checks are green and the rollout starts Thursday at 09:00.\n\n## Checklist\n\n- [x] Regression suite green\n- [x] Migrations rehearsed on staging\n- [x] On-call rota confirmed\n\n## Risk register\n\n| Area | Signal | Mitigation |\n| --- | --- | --- |\n| Queue latency | 99p up 18% | Two extra workers on standby |\n| Cache | Hit rate steady | No change |\n\n## Recommendation\n\nShip behind the flag, watch 99p for 30 minutes, then widen to everyone.\n".into(),
        ),
        streaming: false,
    });
    let pipeline = publish(ArtifactDraft {
        id: Some("deploy-pipeline".into()),
        kind: Some(ArtifactKind::Mermaid),
        title: Some("Deploy pipeline".into()),
        summary: Some("From pull request to production with the new approval gate.".into()),
        body: Some(
            "flowchart LR\n  PR[Pull request] --> CI[Tests & lint]\n  CI --> Review[Review & merge]\n  Review --> Stage[Staging deploy]\n  Stage --> Gate{Approval gate}\n  Gate --> Prod[Production]\n  Prod --> Watch[Watch 99p 30m]\n".into(),
        ),
        language: None,
        streaming: false,
    });
    let limiter = publish(ArtifactDraft {
        id: Some("token-bucket".into()),
        kind: Some(ArtifactKind::Code),
        title: Some("Token bucket rate limiter".into()),
        summary: Some("Small Rust limiter with capacity, refill rate and a monotonic clock.".into()),
        body: Some(
            "pub struct TokenBucket {\n    capacity: f64,\n    tokens: f64,\n    refill_per_sec: f64,\n    last: std::time::Instant,\n}\n\nimpl TokenBucket {\n    pub fn new(capacity: f64, refill_per_sec: f64) -> Self {\n        Self { capacity, tokens: capacity, refill_per_sec, last: std::time::Instant::now() }\n    }\n\n    pub fn allow(&mut self, now: std::time::Instant) -> bool {\n        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();\n        self.tokens = (self.tokens + elapsed * self.refill_per_sec).min(self.capacity);\n        self.last = now;\n        if self.tokens >= 1.0 {\n            self.tokens -= 1.0;\n            true\n        } else {\n            false\n        }\n    }\n}\n".into(),
        ),
        language: Some("rust".into()),
        streaming: false,
    });
    let visual = publish(ArtifactDraft {
        id: Some("throughput-explorer".into()),
        kind: Some(ArtifactKind::Visual),
        title: Some("Throughput explorer".into()),
        summary: Some("Interactive dashboard with charts, tabs and controls.".into()),
        body: Some(include_str!("../assets/examples/visual-dashboard.js").into()),
        language: None,
        streaming: false,
    });
    let image = {
        let pixels = image::RgbaImage::from_fn(360, 96, |x, y| {
            let t = x as f32 / 359.;
            let sheen = 1.0 - (y as f32 / 95.).min(1.0) * 0.28;
            image::Rgba([
                ((38. + 48. * t) * sheen) as u8,
                ((128. + 72. * t) * sheen) as u8,
                (232. * sheen).min(255.) as u8,
                255,
            ])
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        pixels
            .write_to(&mut bytes, image::ImageFormat::Png)
            .expect("encode fixture image");
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes.into_inner());
        publish(ArtifactDraft {
            id: Some("release-banner".into()),
            kind: Some(ArtifactKind::Image),
            title: Some("Release banner".into()),
            summary: Some("Blue gradient banner for the release announcement.".into()),
            body: Some(format!("data:image/png;base64,{encoded}")),
            language: None,
            streaming: false,
        })
    };

    let mut t = Transcript::default();
    t.begin("user");
    t.append("Turn this week's deploy notes into artifacts I can review: the readiness report, the pipeline diagram, the limiter code and a visual for throughput.");
    let artifacts = [report, pipeline, limiter, visual, image];
    for artifact in &artifacts {
        let input = serde_json::json!({
            "kind": artifact.kind.id(),
            "title": artifact.title,
            "summary": artifact.summary,
        });
        let mut call = ToolCall::new(
            &format!("publish-{}", artifact.id),
            "native_code_visual:artifact_publish",
        );
        call.input = input.to_string();
        call.output = serde_json::json!({
            "id": artifact.id,
            "version": artifact.version,
            "saved": true
        })
        .to_string();
        call.state = ToolState::Completed;
        t.begin("tool");
        t.append(&serde_json::to_string(&call).unwrap());
        t.begin(ROLE);
        t.append(&serde_json::to_string(&ArtifactCardRef::of(artifact)).unwrap());
    }
    t.begin("assistant");
    t.append("I published five native artifacts from this thread. The readiness report tracks the rollout plan, the pipeline diagram shows the approval gate, the limiter is ready to review, the throughput explorer is interactive and the banner is ready for the announcement.\n\nOpen any card to read it, switch between versions or inspect the source in the Artifacts viewer.");
    t
}

/// Demo thread for the To-dos fixture: the board links one To-do to it.
pub(crate) fn todo_thread() -> Transcript {
    let mut t = Transcript::default();
    t.begin("user");
    t.append("Let's finish the release readiness report and get it ready to share.");
    t.begin("assistant");
    t.append("I'll tighten the rollout section, cross-check the checklist and link the latest artifact from this thread.");
    t
}

/// Native To-dos demo: one To-do per lane plus a linked thread and a second
/// project so filters, projects and linked-thread rows are real.
pub(crate) fn todos(
    store: &native_code_core::store::Store,
    session: &native_code_core::store::Session,
) -> usize {
    use native_code_core::todos::{TodoCreate, TodoPriority, TodoStatus};
    let cwd = session.cwd.as_str();
    let sibling = |name: &str| {
        std::path::Path::new(cwd)
            .with_file_name(name)
            .to_string_lossy()
            .into_owned()
    };
    let orbit = sibling("orbit-web");
    let pulse = sibling("pulse-api");
    let add = |title: &str,
               status: TodoStatus,
               priority: TodoPriority,
               project: &str,
               tags: &[&str],
               body: &str|
     -> native_code_core::todos::Todo {
        store
            .create_todo(&TodoCreate {
                title: title.into(),
                body: body.into(),
                status,
                priority,
                project: Some(project.into()),
                tags: tags.iter().map(|tag| tag.to_string()).collect(),
                source_session_id: store.persisted_session_id(session.id).ok(),
                ..Default::default()
            })
            .expect("seed todo fixture")
    };
    add(
        "Explore a keyboard-first command palette for the board",
        TodoStatus::Backlog,
        TodoPriority::Low,
        &orbit,
        &["idea", "ux"],
        "Compare with `/` search and keep shortcuts discoverable without taking over typing.\n\n- [ ] Sketch the flow\n- [ ] Decide the shortcut",
    );
    add(
        "Ship onboarding checklist for the new workspace",
        TodoStatus::Todo,
        TodoPriority::High,
        cwd,
        &["release", "docs"],
        "## Checklist\n- [ ] Record a 60-second walkthrough\n- [ ] Update the README quickstart\n- [ ] Link the checklist from the empty state",
    );
    add(
        "Add empty states to the To-dos board",
        TodoStatus::Todo,
        TodoPriority::Medium,
        cwd,
        &["design"],
        "Friendly copy when a lane or project has no cards. Keep the accent wash subtle in both themes.",
    );
    add(
        "Audit Bot bridge scopes after Computer Use",
        TodoStatus::Todo,
        TodoPriority::Urgent,
        &pulse,
        &["backend", "security"],
        "Verify `todos.*` and `sessions.*` stay inside assigned projects and document any merge overlap with the Computer Use branch.",
    );
    let release = add(
        "Polish release readiness report",
        TodoStatus::InProgress,
        TodoPriority::High,
        cwd,
        &["release"],
        "Tighten the rollout section, confirm the checklist and link the latest artifact from this thread.",
    );
    store
        .attach_todo_session(&release.id, session.id, Some(&session.provider), false)
        .expect("link fixture thread");
    add(
        "Migrate Notes into To-dos without losing history",
        TodoStatus::Done,
        TodoPriority::Medium,
        cwd,
        &["migration"],
        "Legacy notes now land in Backlog; the `notes` table stays untouched for @note references.",
    );
    add(
        "Design luminous cards for the board",
        TodoStatus::Done,
        TodoPriority::Low,
        &orbit,
        &["design", "board"],
        "Priority chips, linked-thread strip and a calm wash per lane.",
    );
    store.list_todos().map(|todos| todos.len()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use native_code_core::artifacts::ROLE;
    use native_code_core::store::Store;

    #[test]
    fn todo_fixture_seeds_every_lane_and_links_a_thread() {
        use native_code_core::todos::TodoStatus;
        let store = Store::open_desktop(std::path::Path::new(":memory:")).unwrap();
        let session = store.create("codex", "/work/atlas-app").unwrap();
        assert_eq!(super::todos(&store, &session), 7);
        let todos = store.list_todos().unwrap();
        for status in TodoStatus::ALL {
            assert!(todos.iter().any(|todo| todo.status == status), "{status:?}");
        }
        let linked = todos
            .iter()
            .find(|todo| todo.session_id == Some(session.id))
            .expect("a linked thread");
        assert_eq!(linked.session_provider.as_deref(), Some("codex"));
        assert!(todos.iter().any(|todo| todo.priority.id() == "urgent"));
        assert!(
            todos
                .iter()
                .any(|todo| todo.tags.contains(&"release".into()))
        );
        // The fixture derives sibling projects with `Path::with_file_name`,
        // whose separators are platform-native; mirror that here.
        let orbit = std::path::Path::new("/work/atlas-app")
            .with_file_name("orbit-web")
            .to_string_lossy()
            .into_owned();
        assert!(
            todos
                .iter()
                .any(|todo| todo.project.as_deref() == Some(orbit.as_str()))
        );
        assert_eq!(store.todo_open_count().unwrap(), 5);
    }

    #[test]
    fn artifact_fixture_seeds_every_kind_and_cards_match_the_store() {
        let store = Store::open_desktop(std::path::Path::new(":memory:")).unwrap();
        let session = store.create("codex", "/repo").unwrap();
        let transcript = super::artifacts(&store, &session);
        let summaries = store
            .artifact_summaries(&native_code_core::artifacts::ArtifactFilter {
                session_id: Some(session.id),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(summaries.len(), 5);
        let kinds: std::collections::HashSet<_> = summaries.iter().map(|item| item.kind).collect();
        assert_eq!(kinds.len(), 5);
        let cards: Vec<_> = transcript
            .rows
            .iter()
            .filter(|row| row.role == ROLE)
            .collect();
        assert_eq!(cards.len(), 5);
        for card in cards {
            let reference: native_code_core::artifacts::ArtifactCardRef =
                serde_json::from_str(&card.text).unwrap();
            assert!(store.artifact(&reference.id).unwrap().is_some());
        }
        let report = store.artifact("release-report").unwrap().unwrap();
        assert_eq!(report.version, 2);
        assert_eq!(store.artifact_versions(&report.id).unwrap().len(), 2);
        let visual = store.artifact("throughput-explorer").unwrap().unwrap();
        native_code_core::visual::check(&visual.body).unwrap();
    }

    #[test]
    fn native_visual_examples_pass_the_real_runtime_and_persist_as_messages() {
        let rows = super::visuals().rows;
        let mut index = 0;
        let mut count = 0;
        while index < rows.len() {
            let end = (index + 1..rows.len())
                .find(|&next| rows[next].first)
                .unwrap_or(rows.len());
            if rows[index].role == "visual" {
                let source = rows[index..end]
                    .iter()
                    .map(|row| row.text.as_str())
                    .collect::<String>();
                let document: native_code_core::visual::VisualDocument =
                    serde_json::from_str(&source).unwrap();
                document.validate().unwrap();
                native_code_core::visual::check(&document.source).unwrap();
                count += 1;
            }
            index = end;
        }
        assert_eq!(count, 2);
    }

    #[test]
    fn the_story_answer_places_every_visual_it_publishes() {
        let rows = super::visual_story().rows;
        let answer: String = rows
            .iter()
            .skip_while(|row| row.role != "assistant")
            .map(|row| row.text.as_str())
            .collect();
        let mut placed = std::collections::HashSet::new();
        crate::transcript::placements(&answer, &mut placed);
        assert_eq!(placed.len(), 3);
        let mut index = 0;
        let mut published = 0;
        while index < rows.len() {
            let end = (index + 1..rows.len())
                .find(|&next| rows[next].first)
                .unwrap_or(rows.len());
            if rows[index].role == "visual" {
                let source: String = rows[index..end].iter().map(|r| r.text.as_str()).collect();
                let document: native_code_core::visual::VisualDocument =
                    serde_json::from_str(&source).unwrap();
                native_code_core::visual::check(&document.source).unwrap();
                assert!(placed.contains(&document.id));
                published += 1;
            }
            index = end;
        }
        assert_eq!(published, 3);
    }
}
