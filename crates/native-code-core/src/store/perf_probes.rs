//! Probes de rendimiento acotados del almacén de sesiones (no aserciones de
//! tiempo estrictas). Comparan antes/después de una optimización con los
//! mismos fixtures, sin red ni disco real salvo SQLite en memoria.
//!
//! ```sh
//! cargo test --locked -p native-code-core --profile native-dev \
//!   -- store::perf_probes --nocapture
//! ```
use super::*;
use std::path::Path;
use std::time::Instant;

fn bench(label: &str, iterations: u32, mut work: impl FnMut()) {
    for _ in 0..iterations.min(4) {
        work();
    }
    let started = Instant::now();
    for _ in 0..iterations {
        work();
    }
    let elapsed = started.elapsed();
    let per_call = elapsed.as_secs_f64() * 1e6 / f64::from(iterations);
    println!("PROBE {label}: {per_call:.1} us/llamada ({iterations} iteraciones)");
}

fn bench_ms(label: &str, iterations: u32, mut work: impl FnMut()) {
    for _ in 0..iterations.min(2) {
        work();
    }
    let started = Instant::now();
    for _ in 0..iterations {
        work();
    }
    let elapsed = started.elapsed();
    let per_call = elapsed.as_secs_f64() * 1e3 / f64::from(iterations);
    println!("PROBE {label}: {per_call:.2} ms/llamada ({iterations} iteraciones)");
}

fn seed_native_sessions(count: usize) -> Store {
    let mut store = Store::open(Path::new(":memory:")).unwrap();
    for i in 0..count {
        let cwd = if i % 2 == 0 { "/work/one" } else { "/work/two" };
        let session = store.create("codex", cwd).unwrap();
        let mut transcript = Transcript::default();
        transcript.begin("user");
        transcript.append("Explain the repository layout");
        transcript.begin("assistant");
        transcript.append("The workspace has two crates and a vendored GPUI fork.");
        store.write_rows(session.id, 0, &transcript.rows).unwrap();
        let settings = crate::agent::Settings {
            worktree_cwd: (i % 3 == 0).then(|| format!("/work/wt-{i}")),
            ..Default::default()
        };
        store.save_agent_settings(session.id, &settings).unwrap();
    }
    store
}

#[test]
fn probe_native_startup_queries() {
    let store = seed_native_sessions(600);
    let projects = vec!["/work/one".to_string(), "/work/two".to_string()];
    bench("native::sessions(600)", 10, || {
        std::hint::black_box(store.sessions().unwrap());
    });
    bench("native::session_worktrees(600)", 10, || {
        std::hint::black_box(store.session_worktrees().unwrap());
    });
    bench("native::mobile_session_metadata(600)", 10, || {
        std::hint::black_box(store.mobile_session_metadata().unwrap());
    });
    bench("native::session_sidebar_metadata(600)", 10, || {
        std::hint::black_box(store.session_sidebar_metadata(&projects));
    });
    let id = store.sessions().unwrap()[0].id;
    bench("native::session_provider_matches(600)", 1000, || {
        std::hint::black_box(store.session_provider_matches(id, "codex").unwrap());
    });
    bench("native::sessions+any(600)", 100, || {
        let found = store
            .sessions()
            .unwrap()
            .iter()
            .any(|session| session.id == id && session.provider == "codex");
        std::hint::black_box(found);
    });
}

fn seed_shared_session(blocks: usize) -> (Store, i64, usize) {
    let store = Store::open_desktop(Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let id = session.id;
    let values: Vec<serde_json::Value> = (0..blocks)
        .map(|i| {
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            serde_json::json!({
                "id": format!("block-{i}"),
                "role": role,
                "text": format!("Message {i:03} {}\n\nSecond paragraph with **markdown** and `code`.", "lorem ipsum dolor sit amet ".repeat(12)),
                "future": {"index": i},
            })
        })
        .collect();
    store.shared_store_blocks(id, &values, &[]).unwrap();
    let transcript = store.load(id).unwrap();
    let start = transcript.rows.len() - 1;
    (store, id, start)
}

#[test]
fn probe_capability_refresh_per_frame() {
    let store = seed_native_sessions(60);
    let sessions: Vec<_> = store.sessions().unwrap().into_iter().take(50).collect();
    for (i, session) in sessions.iter().enumerate() {
        if i % 2 == 0 {
            let caps = crate::capabilities::CapabilityOverrides {
                browser: if i % 4 == 0 {
                    crate::capabilities::CapabilityOverride::Off
                } else {
                    crate::capabilities::CapabilityOverride::On
                },
                ..Default::default()
            };
            store.save_session_capabilities(session.id, &caps).unwrap();
        }
    }
    let ids: Vec<i64> = sessions.iter().map(|session| session.id).collect();
    bench("capabilities::settings_context_loop(50)", 20, || {
        for &id in &ids {
            let overrides = store.session_capabilities(id).unwrap_or_default();
            let effective = store.resolve_session_capabilities(id, None);
            std::hint::black_box((overrides, effective));
        }
    });
    bench("capabilities::batch_refresh(50)", 20, || {
        let overrides = store.session_capabilities_many(&ids);
        let roster = crate::bot::Roster::load(&store).ok();
        for &id in &ids {
            let thread = overrides.get(&id).copied().unwrap_or_default();
            let effective = crate::capabilities::resolve(
                crate::capabilities::global(),
                thread,
                roster
                    .as_ref()
                    .and_then(|roster| roster.owner_of_session(id))
                    .map(|bot| bot.capabilities),
            );
            std::hint::black_box(effective);
        }
    });
}

#[test]
fn probe_shared_session_saves_and_loads() {
    let (mut store, id, start) = seed_shared_session(120);
    let mut transcript = store.load(id).unwrap();
    assert_eq!(start, transcript.rows.len() - 1);
    bench_ms("shared::load(120 bloques)", 5, || {
        std::hint::black_box(store.load(id).unwrap());
    });
    let baseline = transcript.rows[start].text.clone();
    let mut saves = 0u32;
    let started = Instant::now();
    for step in 0..20 {
        transcript.rows[start].text = format!("{baseline} streamed delta {step:02}");
        store
            .write_rows(id, start, &transcript.rows[start..])
            .unwrap();
        saves += 1;
    }
    let per_save = started.elapsed().as_secs_f64() * 1e3 / f64::from(saves);
    println!("PROBE shared::write_rows_streaming(120 bloques): {per_save:.2} ms/guardado ({saves} guardados)");
}

#[test]
fn probe_shared_sessions_and_sidebar_metadata() {
    let store = Store::open_desktop(Path::new(":memory:")).unwrap();
    for i in 0..400 {
        let cwd = if i % 2 == 0 { "/work/one" } else { "/work/two" };
        let session = store.create("codex", cwd).unwrap();
        let original = store.persisted_session_id(session.id).unwrap();
        store
            .conn
            .execute(
                "UPDATE sessions SET model=?2, worktree_cwd=?3, updated_at=?4 WHERE id=?1",
                rusqlite::params![
                    original,
                    format!("codex:model-{}", i % 5),
                    (i % 3 == 0).then(|| format!("/work/wt-{i}")),
                    i as i64,
                ],
            )
            .unwrap();
    }
    let projects = vec!["/work/one".to_string(), "/work/two".to_string()];
    bench("shared::sessions(400)", 10, || {
        std::hint::black_box(store.sessions().unwrap());
    });
    bench("shared::session_sidebar_metadata(400)", 10, || {
        std::hint::black_box(store.session_sidebar_metadata(&projects));
    });
}

/// Un historial guardado con el peso de los hilos largos reales: prosa corta y
/// muchas llamadas a herramientas con salida.
fn seed_long_thread(path: &Path, megabytes: usize) -> (Store, i64) {
    let store = Store::open_desktop(path).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    let output =
        "    Compiling crate v0.1.0 (C:\\work\\crate)\n\"quoted\" output line\n".repeat(60);
    let mut size = 0;
    let mut blocks = Vec::new();
    while size < megabytes * 1024 * 1024 {
        let i = blocks.len();
        let block = match i % 10 {
            0 => {
                serde_json::json!({"id":format!("gpui-u{i}"),"role":"user","text":format!("Question {i}")})
            }
            1 => {
                serde_json::json!({"id":format!("gpui-a{i}"),"role":"assistant","text":"An answer with **markdown** and `code`. ".repeat(12)})
            }
            _ => serde_json::json!({"id":format!("gpui-t{i}"),"role":"tool","text":"Bash","tool":{
                "callId":format!("call-{i}"),"kind":"execute","title":"cargo check","status":"completed",
                "nativeName":"Bash","nativeInput":"{\"command\":\"cargo check\"}","detail":output}}),
        };
        size += block.to_string().len();
        blocks.push(block);
    }
    store.shared_store_blocks(id, &blocks, &[]).unwrap();
    (store, id)
}

/// Lo que retiene el candado del almacén cada guardado de un turno en vivo.
#[test]
fn probe_streaming_saves_of_a_long_thread() {
    for megabytes in [1, 5, 15] {
        let dir = std::env::temp_dir().join(format!("native-probe-{}", crate::bot::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut store, id) = seed_long_thread(&dir.join("native-code.db"), megabytes);
        let started = Instant::now();
        let mut transcript = store.load(id).unwrap();
        println!(
            "PROBE long::load({megabytes} MB): {:.1} ms",
            started.elapsed().as_secs_f64() * 1e3
        );
        let prompt = transcript.begin("user");
        transcript.append("Continue");
        transcript.begin("assistant");
        store
            .write_rows(id, prompt, &transcript.rows[prompt..])
            .unwrap();
        let mut holds = Vec::new();
        for step in 0..6 {
            let at = transcript.append(&format!("streamed delta {step} "));
            let started = Instant::now();
            store.write_rows(id, at, &transcript.rows[at..]).unwrap();
            holds.push(started.elapsed().as_secs_f64() * 1e3);
        }
        holds.sort_by(f64::total_cmp);
        println!(
            "PROBE long::write_rows({megabytes} MB): mediana {:.1} ms, máx {:.1} ms con el candado cogido",
            holds[holds.len() / 2],
            holds[holds.len() - 1]
        );
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// Prepared saves: merge/encode outside the writer lock, then commit only the
/// encoded blob while holding the lock. Reports prepare and commit medians.
#[test]
fn probe_prepared_write_of_a_long_thread() {
    for megabytes in [5, 15] {
        let dir = std::env::temp_dir().join(format!("native-probe-prep-{}", crate::bot::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("native-code.db");
        let (mut store, id) = seed_long_thread(&path, megabytes);
        let reader = store.open_reader().unwrap();
        let mut transcript = store.load(id).unwrap();
        let prompt = transcript.begin("user");
        transcript.append("Continue");
        transcript.begin("assistant");
        store
            .write_rows(id, prompt, &transcript.rows[prompt..])
            .unwrap();
        let Some(ticket) = store.write_ticket(id) else {
            println!("PROBE long::prepared({megabytes} MB): skipped, row-indexed session");
            drop(store);
            drop(reader);
            std::fs::remove_dir_all(dir).unwrap();
            continue;
        };
        let mut prepare_ms = Vec::new();
        let mut commit_ms = Vec::new();
        for step in 0..6 {
            let at = transcript.append(&format!("streamed delta {step} "));
            let ticket = if step == 0 {
                ticket
            } else {
                store.write_ticket(id).unwrap()
            };
            let started = Instant::now();
            let plan = reader
                .prepare_shared_write(id, at, &transcript.rows[at..], None, ticket)
                .unwrap()
                .unwrap();
            prepare_ms.push(started.elapsed().as_secs_f64() * 1e3);
            let started = Instant::now();
            assert!(store.commit_prepared_write(plan).unwrap());
            commit_ms.push(started.elapsed().as_secs_f64() * 1e3);
        }
        prepare_ms.sort_by(f64::total_cmp);
        commit_ms.sort_by(f64::total_cmp);
        println!(
            "PROBE long::prepared({megabytes} MB): prepare/encode mediana {:.1} ms, commit con candado mediana {:.1} ms, máx {:.1} ms",
            prepare_ms[prepare_ms.len() / 2],
            commit_ms[commit_ms.len() / 2],
            commit_ms[commit_ms.len() - 1]
        );
        drop(store);
        drop(reader);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// What every Shell update paid for capabilities: reloading the roster from
/// the store versus using the Bot already in memory.
#[test]
fn probe_capability_resolution_reloads_roster() {
    let store = seed_native_sessions(20);
    let session = store.sessions().unwrap()[0].id;
    let mut roster = crate::bot::Roster::default();
    for _ in 0..20 {
        roster.create(vec!["/work/one".into()]);
    }
    roster.bots[0].session_id = Some(session);
    roster.bots[0].name = "Atlas".into();
    roster.save(&store).unwrap();
    let owner = roster.owner_of_session(session).cloned();
    bench(
        "capabilities::resolve_session(roster reloaded)",
        200,
        || {
            std::hint::black_box(store.resolve_session_capabilities(session, None));
        },
    );
    bench(
        "capabilities::resolve_session(owner in memory)",
        5000,
        || {
            std::hint::black_box(store.resolve_session_capabilities(session, owner.as_ref()));
        },
    );
}
