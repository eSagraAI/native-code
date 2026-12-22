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
    store.shared_store_blocks(id, &values).unwrap();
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
        let roster = crate::mono::Roster::load(&store).ok();
        for &id in &ids {
            let thread = overrides.get(&id).copied().unwrap_or_default();
            let effective = crate::capabilities::resolve(
                crate::capabilities::global(),
                thread,
                roster
                    .as_ref()
                    .and_then(|roster| roster.owner_of_session(id))
                    .map(|mono| mono.capabilities),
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
