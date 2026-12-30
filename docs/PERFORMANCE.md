# Rendimiento

Registro de los arreglos de rendimiento y de lo que se midió de verdad. La
auditoría base está resumida en las secciones A–D del informe interno de
auditoría (referencias P0-1, P0-2, P1-1…). Lo que no se midió se indica como
**pendiente**.

## Transcripción y streaming (P0-1, pasos 1-2 y 6)

- `crates/native-code-gpui/src/transcript.rs`: `TranscriptView` mantiene
  `facts: Vec<Option<Arc<ToolFacts>>>` alineado con `source`; `ToolFacts` guarda
  `Arc<ToolCall>`, panel, paso web/imagen, conector, fallo y recibos de sesión.
  Se calcula solo para los mensajes modificados en `patch_view`, en
  `PreparedHistory::new` y al recortar historial; `stop_streaming` lo refresca
  en las filas que cancela.
- `transcript/phases.rs`, `transcript/activity_panel.rs`,
  `transcript/git_turns.rs`, `transcript/tools/{image,web}.rs`: rebuilds, fases,
  grupos web, lanzamientos, pasos fallidos, estadísticas de actividad y tarjetas
  leen `ToolFacts` / `Arc<ToolCall>` en vez de volver a parsear el JSON de cada
  fila.
- `conversation.rs` + `runtime.rs`: el bucle de recepción agrupa con `try_recv`
  las actualizaciones de progreso en un único parche por frame; no cruza
  `finished`, aprobaciones, preguntas, entrega, configuración, worktree,
  background ni título.
- Contador `transcript:tool_parse` (registro de frames): una lectura por fila
  modificada; cero en régimen de streaming con herramientas ya cargadas.

### Medición

Ventana de 8 s tras 3 s de calentamiento, `REPLAY_TOOLS=N REPLAY_TOOL_KB=16`
con el replay de `scripts/perf/fake-claude-stream.py`, binario **`native-dev`**
compilado en el worktree (`%TEMP%\nc-work-target`), registro de frames con
`NATIVE_CODE_FRAME_LOG`.

| Escenario | Antes (informe de auditoría) | Después (medido ahora, `native-dev`) |
| --- | --- | --- |
| 300 herramientas de 16 KB + texto | Hilo principal 70-85 %; 1 fps; hasta 450-670 ms/s en `rebuild_rows` | Media 36 fps (mín. 26), hilo principal medio 18,1 % (máx. 28,1 %), `transcript:tool_parse=0` en régimen |
| 800 herramientas de 16 KB + texto | 0 fps desde el segundo 6; 40,6 s de CPU en 45 s; congelación | Media 34,9 fps (mín. 25), hilo principal medio 16,1 % (máx. 21,7 %), ningún segundo sin frames, `transcript:tool_parse=0` |

Los datos de «Antes» son los publicados por la auditoría (perfil release y A/B);
no se reconstruyó el binario base para repetirlos. Los datos «Después» son de
esta rama.

## Presupuestos de Bots (P0-2)

- `bots/budgets.rs` lee `budget_overview` en memoria (`BudgetOverview::block_for`
  en core) sin candado del almacén.
- `bots/scheduler.rs` calcula `blocked_bot_ids` una vez por tick, solo notifica
  si cambia el resumen del planificador, refresca presupuestos tras registrar
  gasto y vuelve a comprobar el límite en el trabajo de fondo antes de lanzar.
- Test `bots::tests::scheduler_tick_returns_while_the_store_lock_is_held`: el
  tick termina en menos de 5 ms con el candado retenido en otro hilo.

## Persistencia y consultas ligeras (P1-1, P1-2, P0-3 paso 4)

- `Store::session_account_id` y `Store::save_turn_info` evitan descodificar la
  conversación para el chequeo de cuenta y el recibo de turno; el bloque de
  contexto del guardado usa un solo candado. Paridad nativa/compartida/remota
  probada, incluso con `blocks_json` ilegible.
- P1-4 parcial: `Conversation::new` registra la suscripción de cambios de
  planes/tareas en segundo plano (sin candado en el hilo de interfaz) y
  `Conversation::load` lee ajustes, historial, contexto, follow-ups, cursor de
  historial, capacidad de sandbox, backdrop y chat meta bajo un solo candado.
- `projects_threads.rs` toma el candado una vez por hilo al pedir extractos y
  lee extractos cacheados por `updated_at` desde el sidecar en una sola pasada;
  los hilos sin extracto o con `updated_at` nuevo se cargan y guardan su
  extracto para la siguiente vez. Al cerrar un turno, `runtime` guarda el
  extracto de la última respuesta (`Store::update_session_snippet`).
- Escritores SQLite: `WAL` + `synchronous=NORMAL` + `cache_size=-65536`
  (seguro ante cierre de la app; un corte de luz puede perder el último commit).
  El escritor compartido conserva los bloques descodificados del último
  `load`/`write_rows` y los reutiliza mientras `PRAGMA data_version` no cambie;
  si otra conexión confirma, recarga y mantiene la comprobación de revisión.
- **Pendiente:** codificar fuera del candado y bloques por fila (P0-3 pasos 2-3
  / migración P1-14); sin eso `write_rows` de un cambio de 15 MB sigue
  reescribiendo el blob completo. Tiempos de bloqueo de Projects con 120 hilos
  no medidos tras el cambio.

## Paleta de comandos (P1-6)

- `search::fuzzy_score` puntúa sin crear rangos; `search::filenames` conserva
  los 40 mejores en un montículo y solo construye `Hit` para esos, con el mismo
  orden y resaltados (test de paridad contra la implementación ingenua).
- `SearchView` calcula nombres de fichero en segundo plano con control de
  consulta/cancelación; títulos, proyectos y resultados conocidos siguen
  inmediatos. **Pendiente:** medir teclas/ms con 20.000 ficheros.

## Diagnóstico y plataformas (P1-8, P3-2, P3-3)

- `frame_log.rs` escribe segundos con 0 frames si el hilo principal superó el
  50 %; `hang_watchdog.rs` registra la última operación marcada de la interfaz;
  `runtime::locked` nombra a quien retiene y a quien espera más de 100/250 ms;
  el resumen de arranque se registra en `info`.
- `resources::usage` implementa CPU y presión de memoria en Windows
  (`GetSystemTimes` / `GlobalMemoryStatusEx`) y Linux (`/proc/stat`,
  `/proc/meminfo`), con la misma escala que macOS (1 normal, 2 aviso, 4 crítico).
- `fs_watch.rs` en Linux registra vigilantes no recursivos solo en directorios
  relevantes (omite `node_modules`, `target`, objetos de `.git`…).
- Cachés de hover de GitHub y salud MCP limitadas a 256 entradas.
- `shell.rs` agrupa los guardados de estado de ventana por mover/redimensionar
  en un único trabajo 250 ms después del último cambio; `latest_state` se
  actualiza al instante y `on_app_quit` guarda sin espera (los tests usan la
  ruta inmediata).

## Lo que queda fuera de esta rama

Sin implementar (o solo parcial): agregados incrementales por turno y
actualización de solo filas reveladas en `animate_frame` (P0-1 pasos 3-5),
conexión de lectura aparte (P0-3 paso 1 / P1-8), bloques por fila con migración
y copia (P0-3 paso 3 / P1-14), capacidades/tareas/cola de salas en segundo plano
(P1-3, P1-4), resto de accesos al almacén en el hilo principal (P1-5), chats de
Bot incrementales (P1-7), listas de Email/Inbox (P2-2), sondeos/suscripciones
(P2-4, P2-5), shell separado del chat (P2-3), CPU de arranque (P2-1) y perfil
LTO (P3-1). El estado de ventana (P2-6) queda solo con debounce, sin medir el
redimensionado de 5 s con el candado ocupado.
