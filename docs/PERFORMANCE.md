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
- El guardado de streaming (`PendingSave::flush`) usa `prepare_shared_write`
  sobre la conexión de lectura: mezcla los bloques y codifica el JSON fuera
  del candado del escritor. `commit_prepared_write` abre una transacción
  `BEGIN IMMEDIATE`, comprueba un ticket (`PRAGMA data_version` del escritor +
  generación local por sesión) y escribe el blob ya codificado en un solo
  `UPDATE`; si otro commit o edición externa cambió la sesión, rechaza o pide
  reintento y conserva la comprobación de revisión. La prueba
  `prepared_blob_write_rejects_stale_tickets_and_external_edits` cubre ticket
  obsoleto y edición externa.
Medido con `probe_prepared_write_of_a_long_thread` (`native-dev`, WAL,
6 guardados tras calentar): 5 MB — preparar/codificar mediana 30,3 ms,
commit con candado mediana 29,4 ms (máx 30,3); 15 MB — preparar/codificar
mediana 91,3 ms, commit con candado mediana 88,9 ms (máx 90,1). La
preparación ya queda fuera del candado, pero el `UPDATE` del blob dentro de
`BEGIN IMMEDIATE` sigue reteniéndolo ~89 ms con 15 MB: **no cumple** el
objetivo de <20 ms; hace falta la migración a bloques por fila (P1-14), que
no se implementó. Tiempos de bloqueo de Projects con 120 hilos no medidos.

## Paleta de comandos (P1-6)

- `search::fuzzy_score` puntúa sin crear rangos; `search::filenames` conserva
  los 40 mejores en un montículo y solo construye `Hit` para esos, con el mismo
  orden y resaltados (test de paridad contra la implementación ingenua).
- `SearchView` calcula nombres de fichero en segundo plano con control de
  consulta/cancelación; títulos, proyectos y resultados conocidos siguen
  inmediatos. **Pendiente:** medir teclas/ms con 20.000 ficheros.

## Conexión de lectura, capacidades y presupuestos (P0-3 paso 1, P1-4)

- `Store::open_reader` abre una conexión `SQLITE_OPEN_READ_ONLY` sobre el mismo
  WAL; `runtime::read_store` la cachea por identidad del escritor y cae al
  escritor en almacenes en memoria. `main` la precalienta antes de abrir la
  primera ventana. Historial, paginación, extractos de Projects, presupuestos,
  plan de sesión, uso de la barra, lectura de ajustes/necesidades/notificaciones
  y comprobaciones de recuperación de edición leen por ahí. La revisión
  (`snapshots`) se comparte entre escritor y lector (`Arc<Mutex<…>>`) para que
  la detección de sobrescritura obsoleta siga activa; el escritor conserva su
  caché de bloques por `PRAGMA data_version`.
- Capacidades: `capabilities::generation()` se invalida al guardar overrides
  globales, de hilo o de Bot; `Shell::active_capabilities` cachea el resultado
  del Bot/hilo activo y no toca el almacén en cada actualización.
- Envío: `runtime::publish_budget_overview` guarda el resumen en memoria por
  almacén (publicado por Bots y por el sondeo de presupuestos) y
  `Conversation::budget_block_for_send` lee de ahí sin candado; el trabajo de
  fondo sigue comprobando el límite antes de lanzar. Test con candado retenido:
  `active_capabilities` y el envío bloqueado terminan en <16 ms.
- Suscripción de plan y carga de conversación ya no bloquean el hilo de
  interfaz (se registran/leen en segundo plano o con la conexión de lectura).
  **Pendiente:** `subscribe_todo_changes` sigue necesitando el candado para
  registrarse (se hace fuera del hilo de interfaz); medir apertura, cambio de
  pestaña y envío con el candado retenido 2 s en la app real no se hizo.

## Correo, Inbox y suscripciones (P2-2, P2-4, P2-5)

- `Email::message_list` usa `ListState` (lista virtualizada) en lugar de
  construir hasta 200 filas por render; `list_scroll` pasa a `ListState` y
  `move_selection` usa `scroll_to_reveal_item`.
- `Inbox::visible_items` cachea la lista filtrada por fuente, búsqueda,
  filtros serializados, equipos ocultos, revisión de snapshot y minuto; se
  invalida al cambiar cualquiera de ellos.
- `Shell::session_observations` guarda las suscripciones por sesión y las borra
  al olvidar/eliminar una sesión (local o remota). Browser y PiP ocultos ya no
  consultan al servicio (solo comprueban vida cada 500 ms; al mostrarse hacen
  un `tick` inmediato). Los chats ocultos sondean interacción cada 2 s en vez
  de 450 ms. `needs_you` baja de 500 ms a 2 s con ventana activa y 5 s oculta;
  el último mensaje de un Bot para el catálogo móvil se busca desde el final
  (`mobile::transcript::last_message`) y las lecturas de historial móvil usan
  la conexión de lectura.
- **Pendiente:** medir el peor frame con 200 correos / 1.000 elementos; no se
  hizo una prueba de abrir/cerrar 200 sesiones para contar suscripciones; no se
  hicieron canales `watch` para eliminar los sondeos restantes.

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
bloques por fila con migración/copia (P0-3 paso 3 / P1-14), cola de escritura
de salas y tarjetas (P1-3), resto de escrituras en el hilo principal (P1-5),
chats de Bot incrementales (P1-7), sondeos restantes sin canales de aviso
(P2-4), shell separado del chat (P2-3), CPU de arranque (P2-1) y perfil LTO
(P3-1). P2-2 tiene virtualización de Email y caché de Inbox sin medir el peor
frame; P2-6
queda con debounce sin medir el redimensionado de 5 s con el candado ocupado.
P1-5 ya migró lecturas enumeradas, pero quedan escrituras síncronas (To-dos,
Inbox, salas, capacidades/backdrop de conversación) y el aviso de desarrollo
para detectar futuras llamadas en el hilo principal.

## Remaining checklist: transcript tail caches (item 4, P0-1 steps 3-5)

- `transcript/phases.rs`: `Activity` caches the phase scan for the whole
  source. A patch confined to the last message restores the committed prefix
  and re-processes only the tail; supported tail rows (plain tool calls,
  reasoning, prose and passing rows) update the open phase incrementally.
  Pinned panels, connector runs, compactions, background jobs and
  leading-thought hiding fall back to the full collector. `Phases::Group`
  keeps its source members and an incremental `SummaryState`, so a phase
  header no longer re-summarises every tool call.
- `transcript.rs`: `TurnCache` keeps each turn's assistant rows, work rows,
  failed plain rows, connector rows and launch candidates; `turn_snapshot`
  derives the final/awaiting answer, fold target, cached connector runs,
  cached git card and failed-step count without rescanning the turn. Tail
  patches refresh only the affected message's cache entries; prose-only
  streamed updates do not invalidate the derived runs/git card.
- Tail-only patches (a supported `Activity::sync` outside the fold transition
  and without web/image card tools) rebuild only the changed message instead
  of rewinding to the first tool of the group or the turn. The phase header
  (title, counts, active state), the previous member's rail tail and the
  windowed-phase set are refreshed in place. `animate_frame` takes the same
  tail path when only the live assistant message reveals words.
- `ToolFacts` stores a precomputed `SummaryItem`; `activity::summary` remains
  as a thin wrapper over `SummaryState` for other callers.
- `scripts/perf/fake-claude-stream.py` supports `REPLAY_TOOLS` and
  `REPLAY_TOOL_KB` (tool calls with 10 ms spacing followed by the streamed
  reply), as used by the measurements below.

### Measurements

Windows x64, `native-dev` profile from this branch, isolated `NATIVE_CODE_DATA_DIR`,
replay run with `REPLAY_SECONDS=40`, `REPLAY_TOOLS={300,800}`,
`REPLAY_TOOL_KB=16` (`REPLAY_MARK` is created when tool emission ends and the
text delta stream starts). `main` is the frame log's per-second main-thread
CPU. "Burst" covers the tool-emission seconds (3 s for 300 tools, 8 s for 800
tools after the first app frame); "text" covers the seconds after
`REPLAY_MARK`.

| Scenario | Before (base `9109d7a`, same replay) | After (this branch) |
| --- | --- | --- |
| 300 tools of 16 KB, burst | up to 70–85 % in the audit profile; 24.8–35.5 % in the captured burst seconds (`fps=1` stalls) | 10.9–33.8 % (mean 23.2 %), no stall second |
| 300 tools of 16 KB, text after tools | 24.8–45.1 % (mean 28.5 %) | 7.8–18.7 % (mean 14.0 %) |
| 800 tools of 16 KB, burst | 43.3–93.9 %, three seconds above 50 % | 23.4–48.4 % (mean 30.9 %), no second above 50 % |
| 800 tools of 16 KB, text after tools | 17.0–27.8 % | 15.6–24.7 % |

`transcript:tool_parse` stays at one parse per modified tool row (two per tool
call: Running and Completed) and zero during the text stream. The summary
pass only runs when a rendered phase header exists; folded phases skip it.

Checks after the last edit: `cargo fmt --manifest-path
crates/native-code-gpui/Cargo.toml --all -- --check`; `cargo check --locked
--manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile
native-dev`; `cargo test ... transcript::` — 224 passed, 1 failed (the
pre-existing `phases::tests::a_failed_job_stands_out_once_and_routine_ones_join_the_phase`
failure already documented on `dev`).

## Remaining checklist: room/card write queues and UI-thread store access (items 10 and 12)

### Item 10 — serialized room and card writes (P1-3)

- `runtime/row_queue.rs` adds `RowWriteQueue` and `RowWriters`: one serial
  queue per session. A job takes the store on the background executor, runs in
  enqueue order, and stays at the head after a failure; up to three automatic
  attempts are spaced by one second and every attempt is reported to the owner
  so the failure can be shown. The UI applies room rows and Bot cards in memory
  first; the queued job only commits them.
- Rooms (`bots/rooms.rs`): `open_room`/`save_room_editor` create the hidden
  session off the UI thread; `load_room_rows` loads through the session queue
  (so it observes earlier queued writes) and reconciles cards in memory when it
  finishes; `append_room_row` appends to `room_rows` without touching the store;
  `sync_room_cards` patches in memory for the active room and runs
  load+reconcile on the session queue for background rooms. Room write errors
  appear in `room_error` (cleared once a retry/write succeeds).
- Bot cards (`conversation/bot.rs`): `bot_patch_card`, `bot_post` and
  `bot_append_card` queue their row writes on the conversation's queue. A
  failure sets `card_save_error` (shown as `card-save-error`), cleared when a
  write succeeds. The transcript remains authoritative in memory.
- Test: `bots::tests::room_writes_stay_off_the_interface_thread_and_commit_in_order`
  holds the store lock for two seconds while sending a room message, asserts the
  submit returns quickly and the in-memory row is visible, then asserts the
  stored rows equal the on-screen rows in order. `runtime::row_queue::tests`
  cover retry reporting, failure-at-head ordering and recovery on a new change.

### Item 12 — remaining UI-thread store access (P1-5)

- To-dos (`todos.rs`): edits, quick add, complete, status, priority, drag move,
  patch and delete run through one chained background writer per board; close
  and navigation proceed immediately with the local draft, failures keep the
  draft dirty for a retry and show the error.
- Inbox (`inbox.rs`): view-state saves are chained on the background executor
  with the latest state winning; errors land in `error`.
- Rooms: session deletion spawned off the UI thread in the room editor, external
  API and host API paths; a session created for a room deleted meanwhile is
  removed again in the background.
- Conversation: thread capability overrides are loaded with the session and
  cached (`thread_capabilities`), so `capability_menu_items` and
  `refresh_sandbox_capable` no longer read the store; capability toggles and
  backdrop changes write in the background, with optimistic backdrop state and
  rollback on error.
- Development warning: `main.rs` marks the UI thread. In debug builds
  `locked()` logs one `native_code_gpui::main_thread_db` warning per call site
  when invoked on that thread outside `MAIN_THREAD_DB_EXCEPTIONS` in
  `runtime.rs`. The allowlist holds startup construction (`Shell`, `Bots`,
  onboarding, first read connection), the initial capability cache miss and
  pre-existing UI paths outside this pass.

### Verification

- `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml --profile native-dev --bin native-code`
  then launching with an isolated `NATIVE_CODE_DATA_DIR` and `--dev-data`:
  startup produces zero `main_thread_db` warnings after the allowlist (before it,
  the 11 startup sites were reported).
- Targeted tests (`--test-threads=1`): `conversation::menu_tests::thread_tool*`,
  `conversation::bot::tests`, `todos::tests`, `inbox::ui::tests`,
  `bots::tests::room*`, `runtime::row_queue::tests` — all passed (27 tests in the
  combined run, plus the 3 row-queue tests).
- Not verified here: a full click-through of every remaining view with the
  warning enabled; the allowlist covers the statically identified remaining
  sites, and the UI flows listed above are covered by their unit tests.

## Remaining checklist: incremental Bot chats (item 13, P1-7)

- Bot transcripts (`TranscriptView::bot_mode`) reuse the tail path from item 4 for
  hidden tool rows only; Bot prose and attachment manifests rebuild the group
  because they can reorder follow-ups or refresh a prompt's attachments. When a
  patch appends a new source message, `rebuild_rows_inner` rewinds by one message
  to the previous source row's display start so the previous row's transient
  `Actions`/`Activity` rows are replaced rather than kept (this also fixes the
  same duplication in regular chats). The Bot group prompt rewind is skipped when
  the tail path is active.
- Bot tool rows still produce no display rows, but the turn snapshot, activity
  cache and per-row work stay constant per update; `bot_tool_burst_takes_the_tail_path_without_growing_rows`
  checks 40 tool rows with `tail_rebuilds` counts, `Actions` count <= 1 and
  bounded row count, and checks streaming prose updates.
- Profiling hooks: `NATIVE_CODE_PERF_BOT=1` opens a Bot chat at startup (debug
  builds); `NATIVE_CODE_PERF_BOT_FULL=1` forces Bot full-turn rebuilds for an A/B
  comparison on the same binary.

### Measurements

Windows x64, `native-dev`, isolated `NATIVE_CODE_DATA_DIR`, fake Claude replay
with `REPLAY_TOOLS=300`/`800`, `REPLAY_TOOL_KB=16`, `REPLAY_SECONDS=40`,
`NATIVE_CODE_PERF_BOT=1` and `NATIVE_CODE_PERF_PROMPT=stream`. `main` is the
frame log's per-second main-thread CPU during the tool-emission seconds (3 s for
300 tools, 8 s for 800 tools).

| Scenario | Bot full-turn baseline (`NATIVE_CODE_PERF_BOT_FULL=1`) | Bot tail path |
| --- | --- | --- |
| 300 tools burst, run 1 | 13.9 / 18.7 / 18.5 % | 12.4 / 24.9 / 7.7 % |
| 300 tools burst, run 2 | 10.9 / 17.0 / 15.6 % | 12.4 / 21.8 / 26.3 % |
| 300 tools total process CPU (14 s) | 4.5 s | 4.6 s |
| 800 tools burst | 16.9-26.3 % | 9.3-32.7 %, mostly < 25 % |

Honest result: the Bot tail path does not lower per-second main CPU versus the
full-turn baseline on this synthetic replay because after item 4 the Bot's
hidden tool rows are a small fraction of the frame cost (frame throughput was
identical, ~70 fps during the burst). The 300-tool Bot target (< 25 % main
CPU) is met on average (15.0 % and 20.2 % in the two runs) but one sampled second
reached 26.3 %; the full baseline also occasionally spends 18.7 %. The tail path
removes the O(turn) row rescan per update and keeps display rows bounded, and is
covered by the incremental parity tests; no claim of a CPU reduction at this
scale is made.

Checks: `cargo build ... --profile native-dev --bin native-code`; transcript
tests (`transcript::incremental_tail_tests`, `transcript::phases`,
`transcript::history`) — 19 passed, 1 pre-existing failure
(`phases::tests::a_failed_job_stands_out_once_and_routine_ones_join_the_phase`).

## Remaining checklist: profile, platforms and caches (item 19, P3)

Verified on Windows x64 in this branch:

- P3-3 caches are bounded: `transcript::user_links::{ITEMS, DETAILS}` use
  `CACHE_LIMIT = 256` with oldest-entry eviction, and
  `native_code_core::mcp_registry::HEALTH_CACHE` uses
  `HEALTH_CACHE_LIMIT = 256`; tests assert the user-links bound and the
  registry cache path is exercised by the core test suite.
- P3-2 Windows memory pressure uses `GlobalMemoryStatusEx` and Linux uses
  `/proc/meminfo`; the Linux `fs_watch` path registers only relevant folders.
  These platform branches were not run on macOS or Linux in this worktree.

Not done / not verified:

- P3-1 release LTO was left unchanged. The audit measured thin LTO with one code
  unit at 127.4 MB vs 134.9 MB and no startup improvement (438 ms vs 408 ms
  median, within noise), so it was not enabled without a size-driven request;
  no release build or size comparison was rerun here.
- macOS and Linux builds/tests, including platform resource pressure and
  inotify watches, were not executed; report them as unverified until run on
  those hosts.

## Remaining checklist: polling, subscriptions and space state (item 16, P2-4..P2-6)

- P2-4 browser: `BrowserView` and `BrowserPip` park their polling task on an
  `async_channel` receiver while hidden; `set_visible`/`set_active` sends one
  wake and ticks immediately. No 500 ms hidden wake-up remains.
- P2-4 conversations: Ask and Vault requests publish to a bounded global
  `native_code_core::interact` channel (`watch_pending_changes`), so every
  conversation wakes on a pending interaction instead of polling at display
  rate. `wait_for_changes` races that channel with a 2 s visible / 30 s hidden
  safety timer. `needs_you` keeps its 2 s visible / 5 s hidden cached board
  poll (`HIDDEN_POLL`) and mobile polling was not changed.
- P2-4 idle wakes: `machines::list` now notifies only when the paired machine
  picture actually changed (it previously redrew the Shell every 10 s via
  `Bots`), and the Bot scheduler tick fingerprint no longer includes the
  transient `scheduling` flag that made every 10 s tick redraw every Bot view.
- GPUI Windows fork: the `VSyncProvider` thread used to call `DwmFlush` and
  `RedrawWindow` for every visible window at display refresh forever, burning
  ~1.5–2 % CPU while idle. It now parks on a condition variable until GPUI asks
  for a frame (`PlatformWindow::schedule_frame` / `frame_waker`), then waits one
  vsync and redraws; frame-triggered animations and input stay responsive.
  Empty-profile release idle dropped from 2.19 % to **0.08 %** and 10-chat idle
  from 1.56–2.06 % to **0.16 %** (`TotalProcessorTime`, 20 s sample).
- P2-5 subscriptions: `Shell::session_observations` removes the entry when a
  session is forgotten. Test
  `shell::classic_surface_tests::session_subscriptions_return_to_zero_after_open_close_cycles`
  opens, closes and forgets one session 200 times and asserts the closed
  session keeps no subscriptions and the total does not grow above the
  post-close baseline.
- P2-6 workspace state: saving already goes through the 250 ms background
  debounce and `on_app_quit`; no change was needed.
- Measurement: `native-dev` and `release` Windows builds, isolated data dir,
  10 saved empty chats opened with the profiling hook
  `NATIVE_CODE_PERF_OPEN_CHATS=10` (available in debug and release), 20 s
  warm-up then 20 s CPU sample via `TotalProcessorTime`. Before the GPUI
  on-demand vsync fix, release idle was 1.56–2.06 % with 10 chats and 2.19 %
  empty; after it, **0.16 % with 10 chats** and **0.08 % empty** (release).
  `native-dev` earlier measured 1.25–2.14 % before the GPUI fix. The frame log
  shows no idle frames in the sample window, and the item 16 `< 1 %` idle
  target is met in release; the process still wakes occasionally for
  conversation/account/usage timers. Item 16 is claimed complete for the
  Windows release idle target; macOS/Linux frame scheduling was not measured.
- Verification: `cargo fmt --check`, `cargo check --all-targets --profile
  native-dev`, targeted interaction/Bot/machine/shell tests and the two idle
  runs above.

## Row-block storage (item 14, P0-3 step 3 / P1-14)

- Existing shared blob transcripts migrate once at open to `bot_transcripts`
  (`window=0`) + `bot_blocks` rows after a `VACUUM INTO` backup
  (`<db>.pre-row-blocks.bak`, skipped when already present). The migration is
  idempotent: sessions with a row marker are skipped, and a non-empty
  `blocks_json` written by an older reader makes that session fall back to the
  blob path until opened again. New sessions are marked `window=0` and write
  rows directly; legacy Bot sessions keep `window=1` paging.
- `bot_blocks` gained `content_hash` and a covering metadata index; triggers
  maintain a per-session revision in `bot_transcripts` so revision guards catch
  direct edits without re-hashing the transcript. `shared_write_rows` caches
  the decoded blocks and per-block row counts, fast-paths tail updates, and
  writes only changed suffix rows.
- Measured `store::perf_probes::probe_streaming_saves_of_a_long_thread`
  (`native-dev`, WAL, 6 saves after warmup): 1 MB median 0.3 ms; 5 MB 0.3 ms;
  **15 MB median 0.3 ms, max 0.4 ms** under the writer lock. The old blob path
  was 175.8 ms in the release baseline; the item 11/14 `< 5 ms` target is met.
- Loads remain whole-history reads (15 MB load 100.6 ms in the probe); the
  follow-up optimization is reading only the newest rows for display.
- Tests: `store::shared::tests::row_block_migration_is_repeatable_and_keeps_one_backup`,
  the existing shared store suite (42 passed), and the updated index/legacy
  tests. Backup rollback is the `.pre-row-blocks.bak` file.

## Remaining checklist: Email and Inbox lists (item 15, P2-2)

- `Inbox::list_view` now uses `ListState`/`list` with a lazily built row
  (`item_row`); only the visible rows are constructed. `item_list` is reset
  when `visible_items` changes and the old all-rows `.children(rows)` path is
  gone. Email already used `list`.
- Tests:
  - `email::ui::tests::email_list_virtualizes_two_hundred_messages` (200
    messages): 48 rows built, worst 1.89 ms/frame, average 1.68 ms.
  - `inbox::ui::tests::inbox_list_virtualizes_a_thousand_items` (1,000 items):
    54 rows built, worst 2.75 ms/frame, average 2.65 ms.
- Measured in the `native-dev` GPUI test window (1100x700), five refreshes per
  run; the target `< 8 ms` worst frame is met by both. These are test-window
  numbers, not a release-build desktop profile.

## Remaining checklist: shell split and startup CPU (items 17 and 18)

- Item 17 (shell separated from chat) was not implemented. The session
  observers do not notify Shell on every chat frame; the GPUI dispatch tree
  marks ancestor views dirty when a child view paints, so `render:shell` still
  counts each streaming frame. Splitting chrome/sidebar/right panel into cached
  sibling views (or a root wrapper that hosts chat outside Shell) and verifying
  accessibility remains open. No accessibility verification was run.
- Item 18 (startup CPU): release Windows build, isolated profile, 6 s sample
  before the GPUI vsync change: 4.39 s total CPU (first 2 s: 4.27 s); warm
  second run 4.00 s, 87–93 threads. After the on-demand vsync fix: **2.25–2.31 s**
  (first second 1.69 s, second 0.44 s, then ~0.02 s/s); top threads 0.52/0.31/
  0.14 s rather than one 1.5–1.6 s thread. The first frame is presented at
  621–718 ms; Shell construction is 45–79 ms. The VSyncProvider thread was a
  large part of the old startup drain (~2 s removed), but the `< 1.5 s` target
  is still not met; remaining CPU is spread across several short-lived/worker
  threads not identified in this pass. Threads could not be named through
  `GetThreadDescription` (Rust thread names are not exposed on this Windows
  build).

## LTO y arranque en release (2027-01-01, Hito 0)

Medido en Windows 10.0.26300 x64 (16 núcleos lógicos, Rust 1.100.1) con el
binario **release** del worktree `NativeCode-wt-hito0`, compilado con el nuevo
perfil (`lto = "thin"`, `codegen-units = 1`) y con el opt-out de
`scripts/package-host.sh` para los paquetes del host remoto. Los hilos/etapas
se perfilaron con el registro de frames (`NATIVE_CODE_FRAME_LOG`), las líneas
`Startup:` del log de la app (los pasos de `Shell::new_with_metadata` ahora
aparecen también en el resumen INFO) y muestreo de CPU por hilo cada ~100 ms.
El muestreo de CPU por hilo se hace desde PowerShell con
`Process.TotalProcessorTime`/`Process.Threads`; los nombres de hilo de Rust no
se exponen por `GetThreadDescription` en esta build.

### Build y tamaño

| Medida | Base v0.9.5 | Con LTO thin + 1 CGU |
| --- | --- | --- |
| `native-code.exe` release | 139 361 280 B (portable) | **131 122 176 B** (−8 239 104 B, −5,9 %) |
| Instalador NSIS | 29 437 252 B | no reempaquetado en esta pasada |
| Build en frío (`cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --release --bin native-code`, `CARGO_TARGET_DIR` temporal vacío, jobs por defecto) | — | **975 s (16 min 14 s)**, con otra compilación de tests concurrente en la misma máquina |

El binario se verificó con `--version` (`Native Code 0.9.5`). No se generó
instalador ni paquete portable nuevo en esta pasada.

### Arranque (CPU del proceso, muestra de 6 s)

Perfil aislado (`NATIVE_CODE_DATA_DIR` temporal, `--dev-data --cwd <temp>`),
binario release con LTO, `TotalProcessorTime` muestreada cada ~100 ms y proceso
matado por PID al acabar la muestra (nunca contra los datos del usuario).

| Perfil | Total CPU (6 s) | 1.er segundo | 2.º segundo | 3.er segundo | Primer frame |
| --- | --- | --- | --- | --- | --- |
| Primera ejecución (onboarding visible) | 3,922–4,094 s | 1,328–1,547 s | 2,188–2,234 s | 0,141–0,406 s | empezado 570–578 ms, presentado 676–677 ms |
| Perfil ya usado (sin onboarding) | 2,063–2,359 s | 0,922–0,969 s | 1,000–1,141 s | 0,078–0,234 s | empezado ~622 ms |
| Instalada v0.9.5 sin LTO, mismo perfil usado | 1,953–2,141 s | 1,563–1,781 s | 344–359 ms | 16–31 ms | empezado 620–627 ms, presentado 627–644 ms |

- El objetivo `< 1,5 s` **no se alcanza**: el perfil usado queda en
  2,06–2,36 s y la primera ejecución en 3,9–4,1 s. LTO no cambia el arranque
  (coincide con la auditoría anterior: 438 vs 408 ms en el primer frame); su
  beneficio medido es el tamaño del ejecutable.
- `Shell::new_with_metadata` tarda 72–75 ms en frío y 301–310 ms en el perfil
  usado; de esos ~300 ms, **261 ms son espera de pared sin CPU** en
  `external_bridge::Server::start`: la sonda `grant_is_live` conecta con
  `connect_timeout(250 ms)` al endpoint de un `external-access.json` muerto que
  dejó una ejecución matada. El timeout se redujo a 60 ms (un listener loopback
  vivo acepta de inmediato), lo que recorta ~200 ms de arranque tras un cierre
  sucio; no cambia el CPU total.
- El resto de pasos de la app suma poco: `connectors` 9–13 ms, `email` 5–13 ms,
  `webhooks` 1–14 ms, `telegram` 1–8 ms, `bots` 2–3 ms, `vault` 1–3 ms; el
  resto de servicios <1 ms cada uno. `active session` 0 ms en este perfil.
- En el registro de frames del perfil usado, el hilo principal consume
  `main=` 0–10 % durante los primeros segundos (en el primer segundo, `draw` medio 2,5–2,8 ms, máximo 15–18 ms). La primera ejecución con onboarding dibuja a
  16–18 fps con `draw` medio 62–72 ms y máximo 134–136 ms en el primer segundo
  (`InkField` + animaciones), lo que explica sus ~2 s de CPU extra.
- El muestreo por hilo (resolución ~0,1–0,5 s desde PowerShell) apunta el CPU
  restante a hilos de plataforma/GPU: uno de ~0,5 s que nace al crear la
  ventana y muere ~1,2 s después, otro persistente de ~0,25–0,33 s (renderer
  DirectX/DirectComposition) y varios workers de ≤0,16 s. No hay tareas de la
  app por encima de ~30 ms fuera de `Shell::new`; sin nombres de hilo nativos no
  se puede atribuir cada worker a un componente concreto.
- Conclusión honesta: el arranque sigue por encima de 1,5 s de CPU y el margen
  está en el renderizador/plataforma (GPUI/DirectX/DirectWrite) y en la
  animación de onboarding del primer arranque, no en los servicios de la app.
  El hook `Startup:` del log permite seguir midiendo por etapas.
