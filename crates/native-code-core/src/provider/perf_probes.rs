//! Mediciones de rendimiento del camino de envío de turno (probes, no aserciones).
//!
//! Se ejecutan con:
//! ```sh
//! cargo test -p native-code-core --profile native-dev -- provider::perf_probes -- --nocapture
//! ```
//! e imprimen líneas `PROBE ...` con los tiempos. Sirven para comparar antes y
//! después de una optimización: mismo probe, mismos fixtures, sin red real.
use super::*;
use std::time::Instant;

/// Un `Request` realista de turno: sesión reanudada, modelo elegido, Bot con
/// proyectos y el entorno que los bridges de capacidades inyectan.
fn realistic_request(cwd: &Path) -> Request {
    let mut environment = HashMap::new();
    for (prefix, port) in [
        ("VISUAL", 41001),
        ("BROWSER", 41002),
        ("COMPUTER", 41003),
        ("SANDBOX", 41004),
        ("VAULT", 41005),
        ("EMAIL", 41006),
        ("IMAGE", 41007),
    ] {
        environment.insert(
            format!("NATIVE_CODE_{prefix}_ENDPOINT"),
            format!("127.0.0.1:{port}"),
        );
        environment.insert(format!("NATIVE_CODE_{prefix}_TOKEN"), "token".repeat(8));
        environment.insert(format!("NATIVE_CODE_{prefix}_SESSION"), "42".into());
        environment.insert(
            format!("NATIVE_CODE_{prefix}_EXECUTABLE"),
            "C:\\apps\\native-code.exe".into(),
        );
    }
    Request {
        kind: Kind::Codex,
        binary: PathBuf::from("codex"),
        cwd: cwd.to_path_buf(),
        prompt: "Explain this repository".into(),
        provider_id: Some("thread-1".into()),
        model: Some("selected-model".into()),
        settings: Settings {
            environment,
            bot: Some(crate::agent::BotRuntime {
                bot: crate::bot::Bot {
                    id: "bot-1".into(),
                    name: "Ada".into(),
                    projects: vec!["C:\\repo\\one".into(), "C:\\repo\\two".into()],
                    ..Default::default()
                },
                root: cwd.join("bots"),
                executable: PathBuf::from("C:\\apps\\native-code.exe"),
            }),
            ..Default::default()
        },
    }
}

fn bench(label: &str, iterations: u32, mut work: impl FnMut()) {
    // Calentamiento fuera de la medida.
    for _ in 0..iterations.min(16) {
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

#[test]
fn probe_prompt_path_cpu() {
    let temp = tempfile::tempdir().unwrap();
    let request = realistic_request(temp.path());

    // 1. La clave del pool parked se serializa entera en cada turno.
    bench("parked::key", 2_000, || {
        std::hint::black_box(parked::key(&request));
    });

    // 2. Demostración de inestabilidad: dos entornos que solo difieren en el
    // puerto efímero de un bridge producen claves distintas (warm reuse roto).
    let mut other = request.clone();
    other.settings.environment.insert(
        "NATIVE_CODE_BROWSER_ENDPOINT".into(),
        "127.0.0.1:49999".into(),
    );
    assert_ne!(
        parked::key(&request),
        parked::key(&other),
        "un puerto efímero por turno debe cambiar la clave (baseline del bug)"
    );
    println!("PROBE parked::key_inestable_por_puerto_efimero: true (baseline)");

    // 3. Las reglas del Bot se reconstruyen y hashean en cada turno.
    let bot = request.settings.bot.as_ref().unwrap();
    bench("bot::instructions+hash", 2_000, || {
        let text = crate::bot::instructions(&bot.bot, &bot.root, &bot.executable);
        std::hint::black_box(crate::bot::files::content_hash(&text));
    });

    // 4. Carga de archivos del Bot + contexto (<native_code_context>) + hash.
    let root = temp.path().join("bots");
    std::fs::create_dir_all(&root).unwrap();
    let files = crate::bot::load_files(&root, &bot.bot).unwrap();
    bench("bot::load_files", 200, || {
        std::hint::black_box(crate::bot::load_files(&root, &bot.bot).unwrap());
    });
    bench("bot::context+hash", 500, || {
        let text = crate::bot::context(&bot.bot, &bot.root, &files, &bot.executable, false);
        std::hint::black_box(crate::bot::files::content_hash(&text));
    });

    // 5. El ensamblado de lanzamiento de Claude que run_operation construye
    // antes de consultar el pool parked (se tira en un warm hit): system
    // prompt, mcp-config y allowedTools.
    let env = &request.settings.environment;
    bench("claude_launch_assembly", 500, || {
        let mut system: Vec<String> = vec![crate::bot::instructions(
            &bot.bot,
            &bot.root,
            &bot.executable,
        )];
        let mut servers = serde_json::Map::new();
        let mut allowed: Vec<&str> = Vec::new();
        for (name, instructions, server, tools) in [
            (
                "native_code_visual",
                crate::visual_bridge::instructions(env, true),
                crate::visual_bridge::mcp_server(env),
                crate::visual_bridge::CLAUDE_ALLOWED_TOOLS,
            ),
            (
                "native_code_browser",
                crate::browser_bridge::instructions(env, true),
                crate::browser_bridge::mcp_server(env),
                crate::browser_bridge::CLAUDE_ALLOWED_TOOLS,
            ),
            (
                "native_code_computer",
                crate::computer_bridge::instructions(env, true),
                crate::computer_bridge::mcp_server(env),
                crate::computer_bridge::CLAUDE_ALLOWED_TOOLS,
            ),
            (
                "native_code_sandbox",
                crate::sandbox_bridge::instructions(env, true),
                crate::sandbox_bridge::mcp_server(env),
                crate::sandbox_bridge::CLAUDE_ALLOWED_TOOLS,
            ),
            (
                "native_code_vault",
                crate::vault_bridge::instructions(env, true),
                crate::vault_bridge::mcp_server(env),
                crate::vault_bridge::CLAUDE_ALLOWED_TOOLS,
            ),
            (
                "native_code_email",
                crate::email_bridge::instructions(env, true),
                crate::email_bridge::mcp_server(env),
                crate::email_bridge::CLAUDE_ALLOWED_TOOLS,
            ),
            (
                "native_code_image",
                crate::image_bridge::instructions(env, true),
                crate::image_bridge::mcp_server(env),
                crate::image_bridge::CLAUDE_ALLOWED_TOOLS,
            ),
            (
                "native_code_web",
                crate::web_bridge::instructions(env, true),
                crate::web_bridge::mcp_server(env),
                crate::web_bridge::CLAUDE_ALLOWED_TOOLS,
            ),
            (
                "native_code_connectors",
                crate::connectors_bridge::instructions(env, true),
                crate::connectors_bridge::mcp_server(env),
                crate::connectors_bridge::CLAUDE_ALLOWED_TOOLS,
            ),
        ] {
            if let Some(instructions) = instructions {
                system.push(instructions);
            }
            if let Some(server) = server {
                servers.insert(name.into(), server);
                allowed.push(tools);
            }
        }
        std::hint::black_box(system.join("\n\n"));
        std::hint::black_box(json!({"mcpServers":servers}).to_string());
        std::hint::black_box(allowed.join(","));
    });
}

/// Fixture de proceso con el protocolo app-server de Codex: responde al
/// initialize, al thread/start|resume y stream un delta de texto; espera
/// `FIXTURE_TAIL_MS` (100 por defecto) antes de cerrar el turno, para que la
/// latencia del primer texto no quede enmascarada por el `turn/completed`.
const FIXTURE_PY: &str = r#"import json, os, sys, time
def send(v):
    sys.stdout.write(json.dumps(v) + "\n")
    sys.stdout.flush()
tail = float(os.environ.get("FIXTURE_TAIL_MS", "100")) / 1000.0
for line in sys.stdin:
    v = json.loads(line)
    if v.get("id") == 1:
        send({"id": 1, "result": {}})
    elif v.get("id") == 2:
        send({"id": 2, "result": {"thread": {"id": "perf-thread"}, "model": "perf-model"}})
    elif v.get("id") == 3:
        send({"method": "item/agentMessage/delta", "params": {"itemId": "answer", "delta": "ok"}})
        time.sleep(tail)
        send({"method": "turn/completed", "params": {"turn": {"status": "completed"}}})
"#;

/// Escribe el fixture y devuelve el binario lanzable (`.cmd` en Windows, script
/// con shebang en Unix) más el directorio que lo contiene.
fn fixture() -> Option<(tempfile::TempDir, PathBuf)> {
    super::test_support::python_fixture(FIXTURE_PY)
}

/// Mide un turno completo: pared total y latencia hasta el primer evento de
/// texto que llega al emisor (TTFT extremo a extremo, sin red).
fn measure_turn(request: Request, label: &str) -> (Duration, Duration) {
    let started = Instant::now();
    let mut first_text = None;
    let mut done = false;
    run(request, Arc::new(AtomicBool::new(false)), |events| {
        for event in events {
            match event {
                Event::Text(_) if first_text.is_none() => {
                    first_text = Some(started.elapsed());
                }
                Event::Done => done = true,
                _ => {}
            }
        }
        Ok(())
    })
    .unwrap();
    assert!(done, "{label}: el turno debe terminar");
    let wall = started.elapsed();
    let ttft = first_text.unwrap_or(wall);
    println!("PROBE {label}: wall={:?} first_text={ttft:?}", wall);
    (wall, ttft)
}

#[test]
fn probe_warm_turn_first_token() {
    const CHILD: &str = "NATIVE_CODE_PERF_PROBE_CHILD";
    if std::env::var_os(CHILD).is_none() {
        // El pool parked es global del proceso: este probe se re-ejecuta en un
        // hijo aislado, como provider::parked::tests hace, para que ningún otro
        // test compita por el presupuesto de procesos idle.
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "provider::perf_probes::probe_warm_turn_first_token",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        print!("{}", String::from_utf8_lossy(&output.stdout));
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let Some((_temp, binary)) = fixture() else {
        eprintln!("PROBE turno_warm: sin intérprete Python, se omite");
        return;
    };
    let cwd = _temp.path().to_path_buf();
    configure_idle_agents(1);
    let mut settings = Settings::default();
    // Cola tras el delta: separa el primer texto del cierre del turno.
    settings
        .environment
        .insert("FIXTURE_TAIL_MS".into(), "150".into());
    let base = Request {
        kind: Kind::Codex,
        binary,
        cwd,
        prompt: "hello".into(),
        provider_id: None,
        model: None,
        settings,
    };
    // Turno frío: spawn + handshake completo.
    let (cold_wall, cold_ttft) = measure_turn(base.clone(), "turno_frio");
    // Turno warm: mismo provider_id y configuración → reutiliza el proceso.
    let mut warm = base.clone();
    warm.provider_id = Some("perf-thread".into());
    let (warm_wall, warm_ttft) = measure_turn(warm.clone(), "turno_warm_1");
    let (warm_wall2, warm_ttft2) = measure_turn(warm, "turno_warm_2");
    println!(
        "PROBE resumen: cold_wall={cold_wall:?} cold_ttft={cold_ttft:?} warm_wall={warm_wall:?}/{warm_wall2:?} warm_ttft={warm_ttft:?}/{warm_ttft2:?}"
    );
    configure_idle_agents(0);
}
