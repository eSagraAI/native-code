# Proactividad

Proactividad permite que un **agente líder** —o varios agentes seleccionados—
escriban al usuario por iniciativa propia con una pregunta, una novedad o un
borrador, y que el usuario revise y gestione lo propuesto en **Settings →
Proactivity**.

No sustituye la *narración* por Bot: `Bot.proactivity` (`off | milestones |
narrated`), `notes_per_turn` y `quiet_hours` siguen controlando las notas de
progreso `chat.note` dentro de un turno y los mensajes de eventos. En el panel
del Bot esa sección se llama ahora **Chat narration** y remite a Settings →
Proactivity para lo que el agente dice fuera de un chat. Los valores guardados
no cambian: no hace falta migrar rosters ni plantillas.

## Página Settings → Proactivity

- **Maestro**: «Your agents can write to you on their own with a question, a
  heads-up or a draft.» Apagado por defecto (opt-in explícito).
- **Temas** (`Topics`): *Deadlines*, *Replies*, *Next steps* e *Ideas*, con
  toggles independientes. *Ideas* guarda sugerencias para más tarde y nunca
  envía aviso ni mensaje.
- **Seguimiento** (`Following`): pestañas **Pending / History**, filtro por
  agente (incluido *All agents*), acción **Clear** con confirmación que limpia
  solo la lista visible (pendientes o historial, del agente filtrado o de
  todos). Cada elemento muestra agente, icono/tema, título, detalle, origen y
  acciones: abrir en su chat/hilo (`proactivity-open-<id>`), marcar hecha
  (`proactivity-done-<id>`), descartar (`proactivity-dismiss-<id>`). El
  historial conserva lo hecho y lo descartado (máximo 100 entradas).
- **Avisos** (`Notices`): toggle **Notify me**, zona horaria local detectada
  (`Europe/Madrid` o equivalente, con respaldo UTC±HH:MM), ventana **Send
  notices from / until** (por defecto 09:00–19:00, admite cruzar medianoche,
  pasos de 30 min) y **Notice level**:
  - *Quiet*: solo lo que vence ahora o espera al usuario.
  - *Normal* (por defecto): los avisos llegan cerca de la fecha límite.
  - *Frequent*: avisos antes y también ideas de próximos pasos.
- **Fuentes** (`Sources`): chats/hilos, memoria/notas/tareas, email (solo si
  hay una cuenta conectada) y automatizaciones/conectores. Los permisos se
  heredan de cada Bot: Proactividad nunca concede acceso nuevo.
- **Agentes**: selector de agente líder (obligatorio entre los incluidos) y
  toggles para incluir más agentes. El líder coordina las duplicadas. Sin
  agentes seleccionados no se ejecuta ninguna comprobación.
- Pie de privacidad: el proveedor del modelo revisa fragmentos breves de los
  mensajes seleccionados; las comprobaciones pueden consumir plan/créditos; se
  respetan presupuestos, redacción, horarios y límites de avisos.

## Modelo y persistencia

Implementación en `crates/native-code-core/src/proactivity.rs` (el módulo
`bot::proactivity` sigue siendo la narración por Bot).

- `Settings` se guarda en `native_settings['proactivity']` y el tablero
  `Board` en `native_settings['proactivity-board']` (SQLite del store). Todos
  los campos usan `#[serde(default)]` y las claves ausentes o corruptas leen
  valores por defecto; un roster o plantilla antiguos no se rompen.
- `Settings`: `enabled`, `topics`, `notices { enabled, from, to, level }`,
  `sources { chats, memory, email, automations }`, `selected: [agentId]` y
  `lead: agentId?`. `Settings::normalize(&roster)` elimina agentes archivados o
  inexistentes, mantiene al líder dentro de `selected` y lo coloca primero.
- `Board`: `pending`, `history` y `agents` (`AgentState`: última comprobación,
  racha silenciosa, avisos recientes). `Pending` se guarda del más nuevo al más
  viejo; `History` igual; `normalize()` deduplica claves/ids y acota tamaños.
- `Proposal`: `id` (`followup-…`), `agentId`, `topic`, `title`, `detail`,
  `key` (huella de deduplicación), `source`, `session?`, `thread?`,
  `createdAt`, `updatedAt`, `notified`, `status` (`pending | done |
  dismissed`).
- Ventana horaria: `Notices::is_open_at(now_ms)` usa `chrono::Local` (hora de
  pared del sistema, por lo que los cambios de DST mueven la ventana con el
  reloj). Se combina con `Bot.quiet_hours` (`Bot::quiet_at`), que sigue
  aplicándose por Bot.

## Detección, coordinación y límites

`Bots::tick` (cada 10 s) llama a `check_habits` y este, dentro del mismo
scheduler, prepara comprobaciones de Proactividad para los agentes
seleccionados:

- Solo con maestro activo, algún tema activo y la ventana global abierta; como
  máximo dos comprobaciones por tick y dentro de `MAX_PARALLEL_RUNS`.
- Un agente está *due* cada 30 min (`CHECK_MINUTES`); las rachas sin propuestas
  aplican backoff exponencial hasta 4 h (`heartbeat::interval_ms`). Se saltan
  Bots archivados, ocupados, con outbox, con presupuesto agotado o en sus
  quiet hours.
- `prepare_proactivity` arma un resumen mínimo según `sources`: últimos dos
  intercambios del chat, sesiones ociosas de sus proyectos, notas y to-do
  abiertos, correos no leídos (si existe la base de Email) y automatizaciones
  activas. No envía conversaciones completas. El prompt (`check_message`) solo
  enumera temas y fuentes activos y pide un array JSON estricto o
  `PROACTIVITY_NONE`.
- El run es una sesión oculta (`habit = "proactivity"`, modelo económico de
  triaje) que nunca queda como historial: al cerrar, `parse_output` valida y
  redacta (secretos y longitudes máximas), y `plan` coordina a todos los
  agentes de forma determinista:
  1. Orden: líder primero, después el orden de selección.
  2. La huella (`topic` + título normalizado sin mayúsculas, signos ni
     palabras vacías) se reclama una vez por ronda: gana el primero en orden,
     de modo que el líder gana duplicados entre agentes sin importar el orden
     de las salidas.
  3. `admit` rechaza maestro apagado, agente no seleccionado/archivado, tema
     apagado, título vacío, duplicados (`pending` o historial dentro de 3 días)
     y topes de pendientes por agente según el nivel (3/6/10). Máximo 60
     pendientes y 4 propuestas por agente y ronda.
- **Entrega**: `Board::mark_delivered` decide qué pendientes no avisados pueden
  llegar al chat en `now`: requiere `notices.enabled`, ventana abierta, tema
  activo y distinto de *Ideas*, Bot fuera de quiet hours, cooldown por agente
  (6 h / 2 h / 45 min según nivel) y tope diario rodante (1 / 3 / 6 avisos).
  Los avisos retenidos por horario o nivel permanecen pendientes y se entregan
  cuando la ventana/cooldown lo permiten. *Ideas* nunca se marcan `notified`.
- Cada aviso entregado se encola como mensaje del Bot en su hilo principal
  (`proactive-report:<id>`), se publica como fila `assistant` con estado no
  leído si el chat no está abierto, emite `ProactivityPosted` para el toast de
  escritorio (categoría `proactive`, que respeta las preferencias de
  notificación por proyecto, el foco de ventana y los permisos del sistema) y
  `NotificationPosted` para el push móvil (`botMessages`). El destino móvil es la
  app heredada (`mobile/`), todavía sin adaptar ni verificar; el evento existe y
  el host móvil lo emite, pero ningún teléfono lo recibe hoy.

## Acciones de app

Disponibles para Bots y Operator (validación en `bot::api` y
`app_access::validate_operator`):

- `proactivity.list {}` → `{ settings, pending, history }`.
- `proactivity.propose { topic, title, detail?, source?, session?, agent? }`
  → admite una propuesta real bajo las mismas reglas (temas, dedupe, ventana,
  quiet hours, nivel) y responde `{ proposal, delivered }`; `agent` por
  defecto es el Bot llamante (o el líder seleccionado en Operator).
- `proactivity.complete { id }` / `proactivity.dismiss { id }` → mueven la
  propuesta al historial como `done` o `dismissed`.
- `proactivity.clear { agent?, pending?, history? }` → limpia lo indicado:
  requiere al menos `pending:true` o `history:true` (ambos para las dos
  listas); `agent` es opcional y sin él limpia a todos los agentes.

## Tests y selectores

- Core (`crates/native-code-core/src/proactivity.rs::tests`): opt-in y
  defaults, toggles de temas y huellas, ventana/DST/cruce de medianoche,
  niveles y topes, líder/miembros normalizados, admisión, ideas silenciosas,
  dedupe/cooldown/topes, coordinación multiagente determinista, parseo/redacción,
  prompt filtrado, backoff, tablero/limpieza, persistencia y contrato de
  acciones.
- GPUI (`settings/layout_tests.rs`): `settings-toggle-proactivity-*`,
  `settings-proactivity-tabs-*`, `settings-select-proactivity-lead`,
  `settings-option-proactivity-lead-*`, `proactivity-item-<id>`,
  `proactivity-open/done/dismiss-<id>`, `proactivity-clear*`,
  `proactivity-empty-pending|history`, `settings-proactivity-privacy`.
- Bots (`bots/tests.rs`): entrega única al chat, no duplicados, ideas sin
  mensaje, estado no leído, acciones `proactivity.*`, coordinación de un run
  estructurado y recarga desde el store.

## Límites

- La detección usa el proveedor del Bot (modelo de triaje del catálogo); sin
  proveedor disponible la comprobación falla, cuenta como ronda silenciosa y no
  publica nada.
- La zona horaria mostrada es la del sistema; no hay selector de zona distinta
  a la local.
- El historial se acota a 100 entradas y los pendientes a 60; *Clear* no mueve
  pendientes al historial, las elimina.
- Los presupuestos existentes (`blocked_bot_ids`, usage limits) y las
  preferencias de notificación se aplican, pero Proactividad no añade un
  presupuesto propio.
