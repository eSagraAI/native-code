# Bots

Un **Bot** (en el código, `Bot`) es un agente persistente con identidad propia
—avatar, color, nombre y, opcionalmente, proyectos asignados— con el que el
usuario habla como en una aplicación de mensajería. Vive en el sidebar, en pestañas, en ventanas flotantes y en el dock; puede delegar trabajo en sesiones
en segundo plano, hablar con otros Bots (`bots.send`), programar hábitos,
revisar su entorno con *heartbeats* y mantener memoria y diario entre turnos.
Cada Bot puede mantener varios hilos de conversación (chats) agrupados en
carpetas, con su chat original como hilo principal.

Los Bots **nacen sin proyectos asignados** y trabajan en su **propio workspace
persistente**, creado bajo demanda en `<datos>/bots/<id>/workspace`. Ese
directorio es el `cwd` de sus conversaciones nuevas y el proyecto por defecto
de sus herramientas (`sessions.*`, `folders.*`, `worktrees.*`) cuando no tienen
proyectos; los proyectos del usuario se añaden después desde el perfil, los
ajustes o `bots.update`. Los chats ya existentes conservan su `cwd` guardado.

> **Móvil.** Las menciones a «la app móvil» de este documento describen el diseño
> previsto para la app heredada (`mobile/`, fuera del árbol público y aún sin
> adaptar ni verificar) sobre el transporte de `crates/mobile-link`. Hasta que
> se retome (F4 del [`ROADMAP.md`](ROADMAP.md)), léelas como diseño previsto, no
> como función verificada.

**Runs on.** Un Bot vive por defecto en este PC. En su perfil se puede elegir un
Mac o un Linux añadido en Settings → Connections: allí tiene su carpeta
(`~/Native Code/Bots/<id>/workspace`), corre su agente y sigue trabajando con el
PC apagado. Al moverlo conserva identidad, alma, memoria y hábitos; cada
conversación se queda donde ocurrió y vuelve si el Bot regresa. Allí también usa
el Vault, los sandboxes, las imágenes, los MCP de la app y su escritorio Docker,
que siguen en este PC y responden mientras la app está abierta. Guía, permisos y
límites en [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md).

## Identidad y archivos

El roster (`bot-roster` en ajustes del store) guarda identidad, proyectos,
outbox, launches monitorizados y overrides de capacidades. Las instalaciones
anteriores guardan el roster como `mono-roster` con la clave `monos` y los
datos en `<datos>/monos/<id>/`; al abrir se migran de forma idempotente a
`bot-roster`, `bots` y `<datos>/bots/<id>/` (también `codex-monos/` →
`codex-bots/`, `monoCard` → `botCard`, `monoSpawnedSessions` →
`botSpawnedSessions`, `monoHabit` → `botHabit`, `monoSessionCompletion` →
`botSessionCompletion` y `monoId` → `botId`). Los documentos viven fuera de
los repositorios, en `<datos>/bots/<id>/`:

| Archivo | Uso |
| --- | --- |
| `SOUL.md` | Instrucciones permanentes del usuario; lo edita el usuario o el Bot con `soul.update` y `expectedHash`. Se inyecta con tope de 12 000 caracteres (marcador `soul truncated` si crece más) para no desplazar a la memoria ni al mensaje. |
| `MEMORY.md` | Hechos fechados; se carga en cada turno con presupuesto (200 líneas / 24 KiB, conservando lo más reciente) y secretos redactados. Los duplicados cercanos vivos (similitud Jaccard ≥ 0,85) se colapsan a una sola entrada (gana una copia fijada frente a una sin fijar y, entre iguales, la más reciente; siempre sobrevive una copia fijada); en ficheros estructurados el historial tachado no se inyecta y en legacy solo se recorta al desbordar el presupuesto. Al desbordarse, `memory::fit` archiva lo antiguo/superado en `memory/archive.md`. |
| `DIARY.md` | Diario de continuidad: notas cortas fechadas (`## YYYY-MM-DD`, `- HH:MM · texto`). Las últimas ~2000 letras viajan en el contexto del turno, incluso tras rotar la sesión del proveedor. |
| `habits.json` | Hábitos programados, historial de las últimas 20 ejecuciones, estado de ejecución y error. |
| `heartbeat.json` | Cursor del último heartbeat, propuestas recientes y racha silenciosa para el backoff. |
| `memory/<tema>.md` | Notas temáticas bajo demanda (`memory.read`/`memory.add` con `topic`); `memory/archive.md` es el archivo. |
| `memory/revisions.sqlite3` | Journal inmutable de escrituras de memoria (hasta 200 revisiones): snapshots antes/después, acción, origen, tema y entrada afectada. La rotación nunca toca `MEMORY.md` ni los temas vivos. |
| `workspace/` | Directorio de trabajo propio del Bot (cwd de su chat nuevo y proyecto por defecto sin proyectos asignados). Se crea on-demand. |

Campos relevantes de `Bot`:

- `projects`: proyectos asignados por el usuario. Al crear un Bot queda vacío
  por defecto; `bots.create`/`bots.update` solo lo rellenan si se pasan
  `projects` explícitos (validados contra los proyectos del llamante o los
  conocidos por la app). `Bot::project(None)` devuelve el workspace propio
  cuando no hay proyectos, `works_on` acepta siempre el workspace y
  `session_project` resuelve sesiones que viven en él.
- `delegations`: libreta persistente de hilos de delegación con otros Bots
  (lado saliente/entrante, remitente y destinatario, texto, respuesta, estado
  `sent`/`working`/`replied`/`failed`, salto, timestamps y mensajes de outbox).
  Cada registro recuerda en `botThread` el hilo del Bot dueño donde vive su
  tarjeta (`None` es el principal).
- `threads`, `activeThread`, `threadsCollapsed` y `collapsedFolders`: hilos de
  conversación del Bot (`BotThread`: id, título, carpeta, timestamps, no
  leídos, estado `idle`/`working`/`waiting`/`blocked`, archivado, preview,
  `sessionId`, `unavailableSession`, `seenRows` y `pendingReports`), hilo
  seleccionado y estado plegado del sidebar. El primer hilo es `main`, el chat
  original; los rosters guardados antes de existir hilos se normalizan con un
  único `main` que conserva `sessionId`, `seenRows` y `pendingReports`.
- `Roster.threadFolders`: carpetas de hilos (`ThreadFolder`: id, nombre y
  `botId` opcional; sin `botId` son globales y visibles para todos los Bots).
- `archived`: un Bot archivado conserva archivos, memoria, historial y
  proyectos, pero no aparece en el rail, no se puede abrir ni ejecutar, y no
  programa hábitos ni heartbeats. Se detienen su turno abierto, sus runs
  programados y sus sub-agentes. Tampoco se le puede enviar una delegación.
- `maxActiveSessions` (1–20, por defecto 6): máximo de sub-agentes en segundo
  plano que puede tener corriendo a la vez. `sessions.start` responde con un
  error accionable al alcanzarlo.
- `subsessions`: harness/modelo/effort que heredan las sesiones que arranca
  cuando no elige otros.
- `capabilities`: overrides de Browser, Cloud Sandboxes, Bot desktops y el resto
  de capacidades (`inherit`/`on`/`off`). La resolución efectiva es hilo → Bot →
  global. Computer Use es solo global.
- `workplace`: dónde trabaja (`place`) y sus permisos sobre este PC (`allowHost`,
  `hostUnattended`). Sin él, hereda el valor global y no toca este PC. Ver
  [`BOT_DESKTOPS.md`](BOT_DESKTOPS.md).
- `role` (opcional, hasta 120 caracteres): qué hace el Bot. Lo aceptan
  `bots.create`/`bots.update`, se edita en el perfil y se muestra bajo el
  nombre en la cabecera del chat, la tarjeta del rail y el saludo vacío.

### Telegram por Bot

Cada Bot puede vincular su propio bot de Telegram creado con @BotFather desde
**Settings → Telegram** (o con `telegram.connect`): token enmascarado validado
con `getMe`, estado del runner (long polling en segundo plano), código de
emparejamiento de un solo uso + deep link `https://t.me/<username>?start=<code>`
(alternativa `/start <code>` o `/pair <code>`), lista de chats vinculados con
desvincular y desconexión que para el runner, borra los chats y elimina el
secreto del Vault. El perfil del Bot muestra `@username` y estado de la
conexión. Los mensajes normales de chats emparejados entran al hilo vinculado
(`main` por defecto; `/new` crea y vincula un hilo nuevo) con cola/steering,
permisos, presupuesto y modo de ejecución del Bot; `/status` resume conexión e
hilo y `/stop` detiene el turno. Guía completa: [`TELEGRAM.md`](TELEGRAM.md).

## Hilos de conversación y carpetas

- **Modelo**: cada Bot puede tener hasta 200 hilos (títulos de hasta 60
  caracteres) y el roster hasta 100 carpetas (nombres de hasta 40). El primer
  hilo, `main`, es su chat original —donde aterrizan salas, hábitos,
  heartbeats y webhooks— y se puede renombrar y mover, pero nunca archivar.
  Cada hilo es una sesión independiente con su historial, `sessionId`, cursor
  de leídos y outbox propios; alma, memoria, diario, hábitos y ajustes del Bot
  se comparten. Las notas por hilo (`sessions.notes.*`) se retiraron y sus
  datos antiguos quedan inertes. Las capacidades se resuelven hilo → Bot → global.
  Un hilo nuevo hereda harness, modelo y permisos del chat principal (nunca
  más acceso) y arranca en el workspace persistente del Bot.
- **Claves y sesiones**: la clave de chat en runtime es el id del Bot para el
  hilo principal y `bot/thread` para los demás (`chat_key`/`split_key`), de
  modo que dos hilos de un mismo Bot se cargan a la vez sin pisarse. Las
  sesiones de cualquier hilo se ocultan del listado normal de sesiones y se
  resuelven al Bot dueño (`Roster.of_session`/`owner_of_session`). Los
  documentos y sesiones lanzadas se reconcilian desde todos los hilos; cada
  `Launch` recuerda el hilo que lo originó y su informe combinado vuelve a ese
  hilo.
- **Archivar y restaurar**: archivar un hilo conserva su historial, detiene su
  turno abierto y descarga su chat. Los mensajes internos en cola, las
  delegaciones entrantes en espera y los informes pendientes de ese hilo pasan
  al principal para que nada quede huérfano; los mensajes del usuario sin
  enviar permanecen con su hilo y vuelven si se restaura. Un hilo archivado no
  admite mensajes nuevos; la UI y `bots.threads.archive {archived:false}` lo
  restauran. El hilo principal no se archiva y un Bot no puede archivar el hilo
  en el que está respondiendo.
- **Carpetas**: agrupan hilos por Bot (`botId`) o para todos los Bots
  (`global:true`). Un nombre no puede repetirse entre las carpetas visibles
  para un mismo Bot. Borrar una carpeta solo desfila sus hilos (ni se archivan
  ni se borran); borrar un Bot elimina sus carpetas propias y deja las
  globales. Al cargar, el roster descarta carpetas o hilos inválidos y desfila
  los hilos cuya carpeta ya no existe.
- **UI (tema monocromo)**:
  - Selector de chat en la cabecera del Bot (`bot-chat-selector`) con el
    hilo activo, punto si otro hilo tiene no leídos y menú agrupado para
    cambiar de hilo, crear, renombrar, mover a carpeta, archivar, restaurar y
    gestionar carpetas. Sigue visible aunque el Bot solo tenga un chat.
  - Sección **Chats** en el perfil del Bot (`bot-profile-chats`): lista de
    hilos vivos, archivados con botón **Restore** y **New chat**.
  - Lista por Bot en el sidebar (`bot-chats-*`): aparece cuando el Bot tiene
    más de un hilo vivo, alguno en carpeta o carpetas propias. Cabecera
    plegable «Chats · N» (con insignia de no leídos al plegar), filas con
    título, preview de la última línea, insignia de no leídos y punto de
    actividad/estado; carpetas plegables con contador, marca de compartida,
    botón «+» y menú propio. Menú por clic derecho o `F10` en filas y
    carpetas. Búsqueda: si la consulta coincide con títulos de hilos, la lista
    se filtra y despliega las carpetas para mostrar las coincidencias.
  - Estados vacíos: «No messages yet» en hilos sin mensajes, «Empty folder»
    en carpetas sin hilos y «No archived chats» (deshabilitado) en el menú
    cuando no hay archivados.
  - Responsive: filas y selector truncan su texto con `min-width: 0`; los
    menús miden 260 px y se anclan al selector o al punto del clic. La paleta
    sale de `content()`/`background_base()` para respetar el tema monocromo.
- **Acciones `bots.threads.*`** (app/CLI; `id` es un Bot, por defecto el
  llamante; `thread` es un hilo por id o título único sin distinguir
  mayúsculas; `folder` es una carpeta por id o nombre):
  - `bots.threads.list {id?, includeArchived?}` → `{threads, folders}`;
    `includeArchived:true` añade los archivados. El preview solo se incluye
    para los hilos del Bot llamante.
  - `bots.threads.create {id?, title?, folder?}` → hilo creado;
    `bots.threads.rename {id?, thread, title}`;
    `bots.threads.archive {id?, thread, archived?}` (por defecto archiva);
    `bots.threads.move {id?, thread, folder|null}` (`null` o vacío desfila).
  - `bots.threads.folders.list {id?}`;
    `bots.threads.folders.create {id?, name, global?}`;
    `bots.threads.folders.rename {id?, folder, newName}`;
    `bots.threads.folders.delete {id?, folder}`.
  - Validación en `bot/api.rs` (campos, tipos y cadenas no vacías de hasta
    256 bytes), recibos idempotentes por `requestId` y rechazo de mutaciones
    sobre un Bot archivado (solo `list`/`folders.list` están permitidas).

## Perfil y conversación

- **Abrir un Bot** aterriza siempre en su conversación del workspace (desde el
  rail, la tarjeta, el dock o el popup flotante, que se oculta si estaba
  abierto), con el historial completo restaurado tras reiniciar. Mientras
  carga se ve avatar + nombre con skeletons, y si falla un botón «Try again».
- **Enviar desde el dock** encola el mensaje y muestra la respuesta en el chat
  del propio dock, sin traer la ventana principal al frente. El trabajo de un
  Bot (chat propio, hábitos y sesiones lanzadas)
  no cuenta como «thread working» en el dock: se lee en el estado del Bot.
- **Perfil** (`bot-profile-button` en la barra superior del chat o menú de la
  tarjeta): avatar grande con estado, nombre y rol editables en vivo,
  proyectos asignados (con quitar), **workspace propio** con la ruta y botones
  para copiarla o abrir la carpeta, modelo/harness, memoria, actividad reciente
  y accesos a los ajustes o archivar. Se cierra con `Escape`. La cabecera del
  chat muestra además un chip de estado (`Thinking`, `Working`, `Needs you`,
  `Blocked`) mientras el Bot no está ocioso.
- **Chat vacío**: chips de sugerencias según los proyectos del Bot (o de su
  workspace) que rellenan el composer y le dan foco.
- **Mensajes de otro Bot**: las delegaciones entrantes se dibujan como
  tarjetas con el avatar y nombre del remitente (`Leader - NativeCode → Correo`)
  y estado, distintas de los mensajes del usuario; las respuestas de vuelta
  llevan tarjeta «respondió a».

## Avatares

Cada Bot es un personaje [Botijo](https://github.com/zamarrowski/botijo): una
forma, unos ojos y un acabado, pintados con su color. `mascot` guarda quién es:

| Texto | Qué es |
| --- | --- |
| `ghost`, `cat`, `rocket`, `brain`, `star`, `cloud`, `egg`, `book`, `shield`, `bunny`, `blob`, `mochi`, `bean`, `sprout`, `pebble`, `puff` | El reparto, 16 personajes con nombre. |
| `botijo:<forma>/<ojos>/<acabado>` | Cualquier otra combinación, por ejemplo `botijo:heart/big/pearl`. |
| `…~<estado>` | Humor opcional: el estado en el que descansa, por ejemplo `cat~shy`. |

`bots.create`, `bots.update`, las salas, las plantillas y el móvil aceptan
cualquiera de las tres. Un id desconocido se rechaza al escribirlo.

**Lo que ya estaba guardado** se convierte solo al leer el roster, siempre al
mismo personaje y sin que dos ids distintos acaben iguales:

- Los 16 nombres del reparto se conservan.
- `flat:<forma>` pasa a la misma forma en acabado `flat` (`capsule` → píldora,
  `droplet` → gota, `square` y `pentagon` → squircle y hexágono con ojos
  `block`, `jellyfish` → trébol, `octopus` → flor).
- `plush:<personaje>` pasa a acabado `plush`: `nexo` squircle, `vita`
  hexágono, `cloe` triángulo, `malu` círculo, `yoshi` píldora y `fred` hexágono
  con ojos `big`.
- Los sprites de píxel (`invader`, `robot`, `skull`, `crab`, `mushroom`,
  `dino`, `frog`) pasan a siete personajes en acabado `matte`.
- La expresión tras `~` pasa al humor equivalente: `attentive` → `listening`,
  `wary` → `warning`, `curious` → `searching`, `proud` → `success`,
  `unimpressed` → `waiting`, `sleepy` → `sleeping`; las demás se llaman igual.

**Reacciones.** El estado del Bot decide qué hace su avatar:

| Estado del Bot | Avatar |
| --- | --- |
| Pensando | `thinking` |
| Trabajando | `working` |
| Escribiendo la respuesta (dentro del chat) | `speaking` |
| Dictado activo en su compositor | `listening` |
| Espera aprobación o respuesta | `waiting` e insignia `?` |
| Límite de uso | `warning` e insignia de aviso |
| Termina | `success` 2,6 s y vuelve al reposo |
| Falla | `error` 3,2 s; la insignia se queda |
| Respuestas sin leer | reposo e insignia de punto |

Además mira al puntero cuando pasa cerca y salta al ponerse encima. Con
movimiento reducido se queda en el dibujo fijo que mejor resume cada estado.

**Editor.** El menú del Bot y Settings → General abren el mismo editor: una
vista previa viva (al pulsarla hace un gesto), seis reacciones para probar, un
botón para barajar y, por grupos, reparto, forma, ojos, acabado y humor, con
los nueve colores y el selector libre debajo.

## Ciclo de vida

- **Crear**: botón `+` del rail (`New bot`), `+` del panel flotante,
  `bots.create` desde la CLI/app de un Bot, o `bot.create` desde la app móvil.
  Todo Bot nuevo nace **sin proyectos** y con su workspace propio listo; la UI
  ya no preasigna el proyecto activo. `bots.create` deriva el id del
  `sessionId` llamante y del `requestId`, de modo que un reintento devuelve el
  mismo Bot en lugar de duplicarlo.
- **Editar**: menú de opciones del Bot (nombre, avatar, color, fondo), ajustes
  del Bot (General: modelo, permisos, proyectos, sesiones que inicia, límite
  de sub-agentes, Tools, heartbeat, conversación) y `bots.update`.
- **Archivar / restaurar**: menú de opciones, Settings → Bots → Archived bots
  o `bots.archive` / `bots.restore`. Al restaurar se siembra el cursor de
  heartbeat para que una ausencia larga no dispare un chequeo inmediato.
- **Eliminar**: solo desde la UI de escritorio, con confirmación (la app móvil
  heredada también lo permite, pero no está verificada). `bots.*` expone
  archivar/restaurar, no borrar; un Bot tampoco puede archivarse a sí mismo.
- **Reset de conversación**: limpia mensajes y outbox; conserva alma, memoria,
  diario y hábitos.

## Prompt y contexto entre turnos

- Las reglas permanentes (`bot::instructions`) se envían como system prompt
  en Claude/Codex (Codex las recibe al crear el hilo y, si cambian, también en
  el mensaje al reanudar). El resto de proveedores las reciben en el mensaje
  junto con `<native_code_context>`: alma, memoria presupuestada, temas y
  diario.
- La hora local viaja fuera del contexto hasheado (`<local_time>`), así que el
  reloj no provoca reenvíos del bloque de reglas.
- Al rotar el contexto del proveedor se inyecta un `rotation_brief` acotado
  (`ROTATION_BRIEF_MAX_CHARS = 15 000`) con el plan actual (título, progreso,
  pasos y detalle del paso activo), hasta 10 intercambios antiguos sin bloques
  de código y deduplicados, y los 2 intercambios recientes. Los cortes son por
  palabra, no a mitad de token; si no hay intercambios el brief es vacío. El
  umbral de rotación sale de `CompactionPolicy::for_kind(kind).enter` (0,80 por
  defecto; 0,85 en Codex) y el diario conserva la continuidad de trabajo.
- La tool `app` describe el catálogo de acciones en ~550 caracteres: la lista
  completa (`HELP`, antes embebida en el schema MCP) se sirve bajo demanda con
  `action:"help"` sin contactar con la app (`native-code app help` sigue
  funcionando por CLI). El prompt de Operator también es compacto y, en
  harnesses con capa de control, viaja en las instrucciones del sistema en vez
  de repetirse en cada mensaje del usuario.

## Herramientas (app tool / CLI)

Los Bots acceden a Native Code por el MCP `native_code_app` (una sola tool
`app`) o por `native-code app ACTION --json '{...}'`, con una capability
efímera ligada a su sesión. Todas las llamadas se revalidan contra el Bot y
sus proyectos asignados; las mutaciones son idempotentes por `requestId` con
recibo persistente.

Acciones disponibles:

- `models.list`
- `sessions.list {project?}` / `sessions.read {sessionId, project?, before?, limit?, maxChars?, charOffset?}`
- `sessions.start {prompt, project?, harness?, model?, modelSettings?, effort?, runtimeMode?, title?, draft?, reveal?, workspaceMode?, worktreeBase?, worktreeCwd?, placement?, besideSessionId?, notifyOnComplete?}`
- `sessions.send` / `sessions.draft` `{sessionId, prompt, project?, notifyOnComplete?, mode?}` (`mode`: `auto` por defecto, `steer` o `queue`; ver «Steering, cola y entrega»)
- `sessions.stop` / `sessions.archive` / `sessions.delete` `{sessionId, project?}`
- `worktrees.list` / `worktrees.create`, `folders.list` / `folders.move`
- `todos.*` (tablero de trabajo accionable), `notes.*` (compatibilidad)
- `artifacts.list/read/write` (documentos y visuales)
- `soul.read/update`, `memory.read/search/add/replace/remove/pin/fit`
- `memory.history {topic?, limit?}`, `memory.show_revision {id}`, `memory.diff {id}`, `memory.revert {id}`
- `diary.read {limit?}` / `diary.add {text}` (continuidad diaria, secretos redactados)
- `habits.list/add/update/run/remove`
- `automations.list/read/create/update/pause/resume/run/delete/undo`
- `webhooks.list/read/create/update/delete/rotate_secret/test/deliveries` (webhooks entrantes con scoping por Bot/eventos; nunca devuelven secretos; `native-code webhooks docs` tiene la guía con `curl` y verificación HMAC en Python/Node)
- `telegram.status/connect/disconnect/chats/unlink_chat/regenerate_code` (bot de Telegram propio por Bot con @BotFather; el token vive solo en el Vault y nunca se devuelve; scoping propio del Bot u Operator sobre los Bots de su proyecto; `native-code telegram docs` tiene la guía completa, ver [`TELEGRAM.md`](TELEGRAM.md))
- `chat.note {text, kind?: "progress"}` (nota breve de progreso en el turno en curso), `chat.card` (pr, session, choices, habit), `cards.list {limit?}`, `cards.dismiss {id}`
- `bots.list {includeArchived?}`, `bots.read {id}`, `bots.create`, `bots.update` (incluye `proactivity`, `notesPerTurn`, `quietHours`), `bots.archive`, `bots.restore`
- `bots.send {id|name, text, threadId?, botThread?, mode?}`: envía un mensaje visible a otro Bot como delegación; `botThread` elige su hilo por id o título; `mode` (`queue` por defecto, `steer` o `auto`) decide si intenta unirse al turno activo o espera
- `bots.threads.list/create/rename/archive/move` y `bots.threads.folders.list/create/rename/delete`: gestiona los hilos y carpetas de conversación de un Bot (ver «Hilos de conversación y carpetas»)
- `bots.groups.list/read/create/update/delete`: gestiona Salas de Bots (miembros no archivados, líder, instrucciones compartidas, transcript y enrutado por `@`/líder)

Notas de seguridad y alcance:

- Sin proyectos asignados, el proyecto por defecto es el workspace propio del
  Bot (`<datos>/bots/<id>/workspace`); `sessions.start`, `sessions.list`,
  `folders.*`, `worktrees.*` y las herramientas del Bot funcionan ahí sin
  indicar `project`. Si hay varios proyectos asignados, las operaciones que
  eligen destino siguen pidiendo `project`.
- `workspaceMode` acepta solo `current` o `worktree`; `besideSessionId` exige
  `placement` `right`/`down`; `notifyOnComplete` no se admite en un borrador.
- `sessions.send`/`sessions.draft` rechazan prompts que intenten activar
  `/operator` en otra sesión.
- Las acciones sobre sesiones pueden inferir el proyecto desde `sessionId`
  cuando el Bot tiene varios proyectos; `sessions.list` y `sessions.start`
  siguen pidiendo `project` para elegir el destino.
- `bots.create`/`bots.update` solo pueden asignar proyectos que ya tenga el
  Bot llamante; al crear sin `projects` el Bot queda con la lista vacía (no
  hereda los del llamante). No se puede archivar al Bot llamante;
  `bots.archive`/`bots.restore` lo gestiona el usuario u otro Bot.
- Un Bot archivado no puede usar su capability de app ni recibir `bots.send`.
- `bots.send` rechaza enviarse a sí mismo, resuelve el destino por `id` o por
  nombre único sin distinguir mayúsculas y encola el mensaje en el outbox del
  destinatario con atribución del remitente. `botThread` resuelve un hilo del
  destinatario por id o título único y rechaza los archivados; sin `botThread`
  la delegación responde en el hilo donde ya vive la cadena o en el principal.
  La tarjeta y la respuesta quedan en el hilo del remitente donde se inició.
- `automations.*` solo ve y gestiona automatizaciones cuyo `cwd` esté en los
  proyectos asignados al Bot o en su workspace propio; el `runtimeMode` pedido
  nunca puede superar el permiso efectivo del Bot y las automatizaciones con un
  modo superior solo pueden listarse/leerse. Un run programado (hábito o
  heartbeat) no puede mutar automatizaciones.
- `webhooks.*` solo ve y gestiona webhooks que despiertan al propio Bot o
  eventos usados por automatizaciones con trigger `webhook` en sus proyectos o
  workspace; crear/editar fuera de ese ámbito se rechaza. Los secretos viven
  solo en el Vault y nunca se devuelven a un agente (se copian desde Settings →
  Webhooks). Los payloads de webhooks llegan al Bot y a las automatizaciones
  envueltos como datos no confiables.
- `telegram.*` solo gestiona la conexión Telegram del propio Bot (un Bot no
  puede leer ni tocar la de otro); un hilo Operator administra las de los Bots
  no archivados de su proyecto. El token se guarda en el Vault (tag `telegram`)
  y nunca se devuelve en vistas, acciones, errores o logs. Solo los chats de
  Telegram emparejados con un código de un solo uso ejecutan turnos; los
  desconocidos reciben una respuesta neutra. Cada mensaje entrante deja una
  tarjeta `telegram` en el hilo del Bot y se envuelve como datos externos no
  confiables; la respuesta vuelve solo al chat que originó el turno, troceada
  a 4096 caracteres. Un Bot archivado no procesa Telegram y su runner se para.
  Detalle, comandos (`/start`, `/help`, `/new`, `/status`, `/stop`), límites y
  configuración en [`TELEGRAM.md`](TELEGRAM.md).

## Orquestación multi-hilo y notificaciones

- `sessions.start` crea una sesión real con el prompt preparado y un `Launch`
  que registra `origin_turn = (sesión_origen << 32) | turno`. Por defecto los
  lanzamientos no roban foco ni abren pestaña; `placement` `right`/`down` abre
  una división explícita.
- Con `notifyOnComplete` (por defecto `true` en lanzamientos no borrador), al
  detenerse todas las sesiones del mismo grupo de origen se genera un único
  informe combinado (`response::completion_report`), que se encola en el chat
  del Bot como mensaje interno. Si el Bot está ocupado, el informe espera en
  el outbox hasta que termine su turno.
- `check_completions` espera a que las sesiones no estén ocupadas y descarta
  el informe si una sesión arrancó un turno nuevo mientras se leía, para
  reconstruirlo con los datos definitivos. El informe vuelve al hilo del Bot
  que lanzó la sesión (`Launch.thread`).
- Las notificaciones de un Bot abren el hilo de la sesión notificada
  (`bot_notification_open`), no siempre el principal; el estado del rail/dock
  (`working`, `waiting`, `blocked`, no leídos) agrega todos los hilos vivos del
  Bot y el punto de un hilo concreto refleja su propio chat.
- `sessions.send` con `notifyOnComplete:true` re-arma el seguimiento de una
  sesión existente sin crear otra (útil para continuar trabajo).
- Tarjetas de sesión lanzada (`bot-launch-card-*`) y tarjetas `session` en el
  chat reflejan estado vivo (Working / Needs input / Draft / Failed / Stopped /
  Done / Unavailable) y se refrescan sin abrir el proveedor.
- El límite de sub-agentes (`maxActiveSessions`) evita bucles de delegación y
  costes descontrolados; el error indica cuántos hay activos, el límite y que
  se puede esperar o usar `sessions.stop`.

### Quién firma una notificación

Las notificaciones de sistema del chat de un Bot y de sus ejecuciones de
hábitos (fin de turno, preguntas y aprobaciones) se titulan con el nombre
actual del Bot. En Windows llevan además su avatar en reposo. El título que la
sesión del chat guarda en la base es el nombre que tenía el Bot al crearlo y no
se usa para presentarlo. Las sesiones que un Bot lanza son hilos normales y se
notifican con su propio título.

## Delegación entre Bots

`bots.send {id|name, text, threadId?, botThread?}` permite que un Bot delegue
un mensaje en otro Bot del roster:

- **Entrega y atribución**: el destino se resuelve por `id` o por nombre único
  (sin distinguir mayúsculas); se rechazan el propio Bot y los archivados. El
  mensaje se encola en el outbox del destinatario como mensaje interno con
  metadatos `MessageDelegation` (hilo, remitente, destinatario, salto,
  `is_reply`) y se registra en la libreta `delegations` de ambos Bots. Con
  `botThread` la entrega y la respuesta van al hilo indicado del destinatario
  (rechazando hilos archivados); la tarjeta saliente y el mensaje de
  integración viven en el hilo del remitente donde se originó la delegación.
- **Chat del destinatario**: antes de arrancar el turno se añade una tarjeta
  `bot-card` de tipo `delegation` (`direction: incoming`) con avatar y nombre
  del remitente, el texto y un chip de estado. El prompt del turno avisa de que
  escribe otro Bot y que la respuesta final se relayará de vuelta.
- **Chat del remitente**: se añade la tarjeta `delegation` saliente («Leader -
  NativeCode sent to Correo») con estado `sent` → `working` → `replied` /
  `failed` y acceso para abrir el chat del otro Bot.
- **Respuesta**: cuando el destinatario termina su turno con texto, su
  respuesta se guarda en la libreta, se actualiza la tarjeta entrante a
  `replied`, se actualiza la saliente del remitente y se entrega una tarjeta
  `delegation-reply` («Correo replied to Leader - NativeCode») en el chat del
  remitente, además de encolar un mensaje interno que despierta al remitente
  para integrar la respuesta.
- **Anti-bucles e idempotencia**: las respuestas automáticas llevan
  `is_reply: true` y no crean un registro entrante en el remitente, así que su
  turno de integración nunca re-delega solo. Las cadenas están acotadas a
  `MAX_DELEGATION_HOPS = 4`: continuar un hilo con `threadId` incrementa el
  salto y se rechaza al alcanzar el límite; `bots.send` es idempotente por
  `requestId`/hilo y un reintento no encola duplicados. Un turno interrumpido
  por cierre se marca `failed` al recargar en vez de relayar una respuesta
  vieja.
- **Persistencia**: la libreta vive en el roster (`Bot.delegations`, con
  `botThread` para el hilo dueño de cada tarjeta) y las tarjetas son filas
  `bot-card` del transcript; ambas sobreviven a recargas y se reconcilian al
  cargar el chat (`Bots::sync_delegation_cards`). Los estados se reflejan en
  el dock/sidebar a través del estado normal del Bot. Al archivar un hilo, las
  delegaciones entrantes en espera y sus mensajes pasan al hilo principal.

## Steering, cola y entrega entre Bots e hilos

Todas las superficies que envían trabajo a una conversación en curso comparten
el mismo modelo (`native_code_core::delivery`):

- **Intención (`mode`)**: `auto` (por defecto en APIs de envío: intenta steering
  si el turno está activo y el harness lo permite; si no, encola), `steer`
  (prefiere steering y degrada a cola indicando `steerUnavailable`) y `queue`
  (siempre espera en orden FIFO al siguiente turno). Los mensajes persistidos
  antiguos sin `mode` se cargan como `queue`, de modo que una actualización
  nunca empieza a inyectar steering por su cuenta.
- **Estados (`status`/`delivery`)**: `queued` (aceptado y esperando turno),
  `steered` (inyectado en el turno activo mediante el control de steering del
  proveedor), `delivered` (aceptado por el proveedor/turno y comprometido en el
  transcript) y `failed` (rechazado o interrumpido; conserva el error y se
  puede reintentar). Las respuestas de `sessions.send`, `bots.send` y
  `threads_send` devuelven `status`, `mode`, `messageId`, `duplicate`,
  `steered`/`queued`/`delivered` y, si procede, `steerUnavailable`; las
  tarjetas de delegación/sala y la cola visible del composer muestran esos
  estados en vivo.
- **Orden e idempotencia**: los mensajes en cola son FIFO por hilo; un steering
  explícito puede adelantar a la cola para unirse al turno actual. Cada envío
  tiene un `messageId` determinista derivado del `requestId` (y en
  delegaciones del hilo/eslabón), se comprueba el recibo durable
  `bot-delivered:<sesión>:<id>` y la libreta de delegaciones guarda
  `requestId`, por lo que un reintento con el mismo `requestId` —incluso al
  continuar una cadena con `threadId`— devuelve el mismo estado y nunca encola
  ni inyecta dos veces. Un fallo de aceptación deja el mensaje visible con
  `error` y botones Retry/Discard en lugar de perderse.
- **Dónde actúa**:
  - **Chats del Bot e hilos del Bot**: el composer muestra **Steer**/**Queue**
    (con `Ctrl`/`Cmd` invirtiendo la preferencia) cuando el Bot está ocupado;
    si el harness no permite steering solo ofrece **Queue**. El mensaje
    encolado aparece en el transcript con su estado y los mensajes internos de
    coordinación (delegaciones/salas) en la cola discreta sobre el composer.
    Un mensaje de usuario solo hace steering en un turno normal del usuario; si
    el Bot está respondiendo a otro Bot o a una sala, espera. Los informes de
    hilo (`[Delegated work completed]`) se encolan y siguen su tarjeta de hilo.
  - **Hilos lanzados/delegados** (`sessions.send` desde app access, MCP/CLI
    `native-code send`, `threads_send` externo): si el hilo está ocupado y el
    harness admite steering, se inyecta en el turno activo; si no, se encola en
    la cola durable de follow-ups del hilo con el mismo `messageId`. Un
    borrador sin enviar del composer se preserva y sigue rechazando el envío.
    La cola del composer muestra `Queued`, `Steer queued`, `Steering…` o
    `Sending…`.
  - **Bot↔Bot** (`bots.send`): por defecto encola. Con `mode: "steer"`/`"auto"`
    solo se une al turno activo si ese turno pertenece a la **misma cadena de
    delegación** (`threadId`) en el hilo indicado; entonces el nuevo eslabón
    pasa a `working`/`steered` y los eslabones anteriores aún `working`/`sent`
    se marcan `failed` («Superseded by a steered follow-up»), de modo que la
    respuesta se relaya solo al eslabón vigente y nadie queda esperando. En
    cualquier otro caso (turno del usuario, otra cadena, otra sala) se encola
    con `steerUnavailable` y el límite de saltos (`MAX_DELEGATION_HOPS`) sigue
    vigente.
  - **Salas**: el composer ofrece un pill **Steer**/**Queue** cuando hay
    miembros ocupados (si el harness no permite steering muestra **Queue**).
    Un mensaje en modo Steer dirigido al mismo Bot y la misma sala se une a su
    turno activo de sala; la petición anterior de ese Bot en la sala pasa a
    `stopped` («Superseded by a newer steered message») y solo la vigente
    recibe la respuesta. Si el Bot está en un turno de usuario, otra sala o
    una delegación, el mensaje espera en cola.
- **Actividad visible con steering**: cuando un mensaje se une al turno activo
  antes de que el Bot hable, los pasos y el indicador de actividad del grupo
  siguen contando tras el prompt unido; si el steering llega después de que el
  Bot habló, abre su propio grupo y sigue mostrando sus pasos. El grupo vivo
  solo se toma de prompts de la ejecución en curso, nunca de turnos en
  historial.
- **Permisos y límites**: un mensaje `unattended` (otra app/CLI externa) nunca
  se inyecta en un turno del usuario para no prestarle sus permisos; las
  delegaciones y salas conservan el ámbito de proyectos y capacidades del Bot
  destinatario, y los mensajes internos de fondo (webhooks, hábitos, informes)
  se encolan siempre. Las tarjetas y la cola se reconcilian al recargar; los
  campos nuevos (`mode`, `delivery`, `requestId`) tienen `serde(default)` y no
  requieren migración destructiva.

## Salas de Bots (Rooms)

Una **sala** (`BotGroup`, `crates/native-code-core/src/bot/room.rs`) es una
conversación compartida entre el usuario y varios Bots. El roster guarda
`Roster.groups`:

- `id`, `name` (1–40 caracteres, único sin distinguir mayúsculas),
  `mascot`/`color` (avatar propio de la sala; por defecto hereda el look
  del primer miembro), `bot_ids` (1–8 miembros activos, en orden, sin
  duplicados), `lead_bot_id` opcional (debe ser miembro), `instructions`
  compartidas (≤4000 caracteres), `session_id` (sesión oculta que guarda el
  transcript de la sala) y `created_at`.
- `requests`: libreta persistente de cada mensaje del usuario enrutado a un
  Bot (`room_id`, `message_id`, `bot_id`, identidad `from`, texto, estado
  `queued`/`working`/`replied`/`failed`/`stopped`, `reply`, `error`, `hop` y
  timestamps). Se recorta a 160 entradas conservando las 120 últimas y las
  activas.
- **Validación y limpieza**: `Roster::normalize_groups` y los métodos
  `create_group`/`update_group`/`delete_group` rechazan salas vacías, nombres
  duplicados, más de 8 miembros, Bots inexistentes o archivados, líderes que no
  son miembros e instrucciones demasiado largas. Al archivar o eliminar un Bot
  (`normalize_groups`) se limpia de todas las salas y, si era líder, la sala
  queda sin líder. Borrar una sala nunca borra Bots; sí elimina su sesión de
  transcript.

### Enrutado e instrucciones compartidas

- **Con `@menciones`**: `@Nombre`, `@slug` (nombre en minúsculas con guiones),
  el `id` o un alias del Bot resuelven al miembro correspondiente; se admite
  varios `@` en un mensaje (sin duplicados, en orden de mención). Un `@token`
  desconocido produce un error/aviso en lugar de caer silenciosamente al
  líder; un email (`equipo@example.com`) no cuenta como mención.
- **Sin `@menciones`**: responde `lead_bot_id`. Si la sala no tiene líder
  activo, el mensaje no se envía: la UI conserva el texto en el composer y
  muestra un aviso para mencionar a un Bot o elegir líder en los ajustes de la
  sala.
- **Mecanismo real**: cada destinatario recibe una entrada en su outbox
  (`Message.room: MessageRoom`) con `internal: true`, su propio chat,
  permisos/capacidades y cola; se encola como turno interno (si el Bot está
  ocupado espera en su outbox) y pasa por `Bots::dispatch` y
  `Conversation::bot_dispatch`. Cada Bot participante recibe el prefijo
  `[Bot room: <sala>]` con los miembros presentes y una nota con las
  **instrucciones compartidas** de la sala inyectadas como contexto del turno
  (`MessageRoom::prompt`). Las instrucciones no se guardan como SOUL ni memoria
  del Bot: son contexto de la sala y viajan en cada mensaje de sala.
- **Atribución y streaming**: el transcript de la sala es una única secuencia
  de filas `user` y tarjetas `bot-card` tipo `room-message` (con `from`
  `{id,name,mascot,color}`, estado, respuesta y error). Mientras un Bot
  trabaja, la vista de sala lee su chat en vivo (texto en streaming y estado
  `Thinking`/`Working`/`Needs you`/`Blocked`) y muestra el avatar,
  nombre y color de cada Bot; al terminar el turno, `Bots::finish_room_turn`
  fija la respuesta final en la tarjeta persistida
  (`Bots::sync_room_cards` reconcilia tarjetas al abrir/recargar).
- **Stop por Bot**: cada miembro/burbuja activa ofrece Stop; `stop_room_bot`
  detiene solo el turno de ese Bot (o retira su mensaje aún en cola y marca
  `stopped`) sin afectar a los demás.
- **Anti-bucle**: las respuestas de un Bot en la sala nunca re-disparan
  automáticamente a otro Bot (no se crea otro turno ni otro mensaje; solo se
  actualiza la tarjeta). Además `MAX_ROOM_HOPS = 4`: cualquier mensaje de sala
  con `hop` fuera de rango se rechaza antes de despacharse
  (`Bots::reject_room_hop`) y queda `failed` con el motivo. Las delegaciones
  privadas que un Bot decida hacer con `bots.send` siguen su propio límite
  (`MAX_DELEGATION_HOPS`) y permisos.

### UI y acciones

- **Sidebar**: sección **Rooms** (`bot-rooms-header`, contador y botón `+`
  `bot-room-new`) junto a Pinned/categorías/Bots, con filas focusables
  (`bot-room-row-<id>`, avatar, nombre, miembros y punto de actividad);
  `Enter`/`Space` abre la sala, `F10`/clic derecho/editar abre el editor.
- **Panel principal**: vista de sala (`room-view`) con cabecera (avatar,
  nombre, miembros, líder, chip de instrucciones compartidas, editar/eliminar),
  tira de miembros con estado vivo y Stop por Bot, transcript único con
  burbujas del usuario y tarjetas de cada Bot, estado vacío con chips `@` para
  dirigir y composer «Message room — @name to direct a message» (Enter envía).
  Cuando hay miembros ocupados o peticiones activas, el composer muestra el
  pill `room-delivery-mode` **Steer**/**Queue** (foco visible; sin steering
  disponible queda en Queue) y las tarjetas de sala muestran
  `Queued`/`Steered`/`Working`/`Replied`/`Failed`/`Stopped` con el detalle de
  sustitución cuando aplica.
  El editor (`room-editor`) permite crear/editar nombre, miembros (hasta 8, no
  archivados), líder y instrucciones; eliminar exige confirmación
  (`room-delete-confirm`). El tema es monocromo y reutiliza los tokens del chat.
- **Acciones app/CLI** (`bots.groups.*`, exponen también la API externa
  `bots.groups.*` y las tools MCP `bots_groups_*`):
  `bots.groups.list {}`, `bots.groups.read {id|name}`,
  `bots.groups.create {name, botIds, leadBotId?, instructions?, mascot?,
  color?}`, `bots.groups.update {id|name, name?, botIds?, leadBotId?,
  instructions?, mascot?, color?}` (con `leadBotId: null` se limpia el líder) y
  `bots.groups.delete {id|name}`. Las mutaciones pasan por el flujo idempotente
  de recibos de `bots.*`.

```bash
native-code app bots.groups.create --json '{"name":"Equipo","botIds":["<bot-1>","<bot-2>"],"leadBotId":"@Marea","instructions":"Responde en español y cita archivos."}'
native-code app bots.groups.list --json '{}'
native-code app bots.groups.update --json '{"id":"<room-id>","instructions":"Solo el resultado final."}'
native-code app bots.groups.delete --json '{"id":"<room-id>"}'
```

Límites conocidos: una sala no ejecuta turnos propios ni usa el proveedor de
la sesión oculta de transcript (solo guarda filas); los Bots participan con sus
chats y permisos existentes, por lo que un Bot bloqueado por cuota o aprobación
queda en `queued`/`Needs you` hasta que su chat lo resuelva. Las plantillas
portables (`bots.export_template`/`import_template`) todavía exportan Bots y
equipos por categoría, no salas; los team packs (`native_code_core::bot::packs`)
sí crean una sala con sus Bots, pero esas salas no viajan en las plantillas
exportadas/importadas.

## Hábitos y heartbeats

- Los hábitos (`hourly`, `daily`, `weekdays`, `weekly`) se reclaman en worker
  con escritura hash-check; una ejecución que queda a medias por cierre se
  registra como `interrupted`. Si la app estuvo cerrada más de `GRACE_MS` (2 h)
  se reprograma en vez de ejecutarse tarde. Los runs manuales de un hábito
  pausado funcionan y no reprograman la siguiente hora; pedir `Run` sobre un
  hábito ya en curso devuelve `alreadyRunning`.
- Cada Bot tiene como máximo un run programado activo a la vez, pero varios
  Bots pueden ejecutar hábitos/heartbeats en paralelo (`MAX_PARALLEL_RUNS = 3`).
  Si el chat del Bot tiene `usage_limit` activo (cuota del proveedor agotada),
  no se reclaman nuevos runs para ese Bot; se reanudan cuando la cuota vuelve.
- Los runs de hábito y los heartbeats usan los permisos efectivos del Bot (los
  de su chat: Read-only, Supervised, Auto-accept edits, Auto o Full access),
  incluso cuando su chat aún no está cargado (leen la configuración persistida
  de su conversación). Nunca elevan a `FullAccess` por su cuenta: para subir de
  permisos hay que cambiarlo explícitamente en el chat o en los ajustes del
  Bot. Un heartbeat usa además un modelo barato del catálogo cuando hay uno
  disponible, con backoff exponencial tras tres chequeos silenciosos (hasta
  4 h).
- Los heartbeats que no tienen nada que reportar ni tarjetas se descartan sin
  dejar sesión ni historial; los que proponen algo responden con un mensaje
  breve y, como mucho, tarjetas de opciones. Sus tarjetas se entregan aunque el
  run no deje texto (con una línea breve del Bot si su política lo permite) y
  esperan fuera del horario de silencio (`quietHours`). Hablar en cualquier
  hilo de un Bot cuenta como actividad para su intervalo de heartbeat, y los
  heartbeats y hábitos siguen ejecutándose y publicando en el hilo principal.
  Si un Bot tiene cualquier hilo ocupado o en vuelo, no se le reclaman
  heartbeats nuevos.

## Automatizaciones

Las automatizaciones programadas o disparadas por eventos de Inbox ya existían
en la app; los Bots las gestionan con las mismas acciones `automations.*`:

- `automations.list {project?, limit?, offset?}` y `automations.read {id}`
  (incluye las últimas ejecuciones).
- `automations.create {name, prompt, project?, schedule?, triggers?, harness?,
  model?, modelSettings?, runtimeMode?, workspaceMode?, reuseSession?,
  missedRunGraceMinutes?, onLimit?, enabled?}` y `automations.update {id,
  ...campos}`. `onLimit` acepta `queue`, `skip` o `fallback` (por defecto
  `skip`, que conserva el comportamiento anterior). Las automatizaciones
  creadas por un Bot guardan su `botId` interno (las legacy `monoId` se migran)
  para resolver el fallback del Bot en el runner.
- `automations.pause {id}`, `automations.resume {id}`, `automations.run {id}`,
  `automations.delete {id}` y `automations.undo {id}`.

`schedule` es `{kind: hourly|daily|weekdays|weekly, time?, minute?, dayOfWeek?}`
y `triggers` es un array de disparadores de tiempo, eventos de Inbox o
webhooks entrantes (`time|github|linear|jira|gitlab|gitea|azuredevops|webhook`
con `event`, `repos?`, `repo?`, `branch?`, `actor?`). Los triggers `webhook`
exigen un `event` no vacío y ejecutan la automatización cuando un webhook con
`destination: "automation"` y `target: <event>` recibe una petición firmada;
quedan cubiertos por el dedupe durable `automation_event_claims`. No se pueden
enviar `schedule` y `triggers` a la vez.
`create` usa por defecto un disparador `weekdays` a las 09:00, hereda harness y
modelo del chat del Bot y usa `workspaceMode: worktree` salvo que se indique
`current`; `reuseSession: true` exige `workspaceMode: current`. Si el turno de
un run acaba por cuota agotada (`usage_limit` o error equivalente), el runner
aplica `onLimit`: `queue` reprograma la próxima ejecución al reset de cuota
(o +15 min si no se conoce) y marca el run actual `queued` (o `skipped` si el
disparador no es temporal); `skip` deja el run en `skipped` con el motivo
visible en el historial; `fallback` usa el `fallback` del Bot (configurado en
General → Model, `Bot.fallback`) para reintentar una sola vez el turno, y si
no hay fallback o también falla el run queda `failed` normal. `delete` guarda
un snapshot que `automations.undo` restaura (rearma la próxima ejecución desde
ahora; el historial anterior de ejecuciones no se conserva). Crear con el mismo
`requestId` es idempotente y `automations.run` rechaza una automatización que ya
tiene un run pendiente o en curso.

Las automatizaciones respetan el permiso efectivo del Bot: `runtimeMode` no
puede superar el suyo (si se omite, hereda el permiso del Bot) y cualquier
automatización con un modo superior solo puede listarse o leerse; el Bot no
puede cambiarla, ejecutarla, pausarla, reanudarla, borrarla ni restaurarla. Un
run programado (hábito o heartbeat) tampoco puede mutar automatizaciones.

Cada acción que afecta a una automatización mantiene una única tarjeta viva
(`type: "automation"`) en el chat del Bot: título, disparador, proyecto, estado
(`Active`/`Paused`/`Deleted`), próxima y última ejecución, error reciente y
controles reales (toggle, pausar/reanudar, ejecutar ahora, editar en la vista de
Automations y deshacer tras borrar). La tarjeta se refresca desde el motor de
automatizaciones y sus controles emiten las mismas acciones validadas.

## Tarjetas

`chat.card` valida campos y solo admite `pr`, `session`, `choices` y `habit`
(con `note` opcional). Las tarjetas se guardan como filas `bot-card` en el
transcript y aparecen en el chat y en la app móvil. `cards.list` devuelve el
catálogo actual (más reciente primero, con `answered` en `choices` y `started`
en `habit`); `cards.dismiss` marca la tarjeta como retirada y el chat deja de
mostrarla sin borrar la fila histórica.

## Progreso en vivo, actividad y narración

Cada Bot tiene una política de mensajes (`Bot.proactivity`, `notes_per_turn`
y `quiet_hours`), editable en la sección **Chat narration** de los ajustes del
Bot y por `bots.create`/`bots.update` (`proactivity`, `notesPerTurn`,
`quietHours`) o en sus plantillas portables. Esa política es la **narración en
chat**; la **Proactividad de producto** (uno o varios agentes que escriben por
iniciativa propia, con temas, seguimiento, avisos y fuentes) vive en
**Settings → Proactivity** y se documenta en [`PROACTIVITY.md`](PROACTIVITY.md):

- `proactivity`: `off` (solo respuestas y tarjetas), `milestones` (por
  defecto; notas solo en hitos de turnos largos y mensajes de eventos o
  fallos) o `narrated` (nota en cada paso relevante y mensajes también cuando
  una automatización acierta).
- `notesPerTurn`: tope de notas por turno (1–5, por defecto 3).
- `quietHours`: `{from, to}` en `HH:MM` local (puede cruzar medianoche, inicio
  incluido y fin excluido; `null` para desactivar). En horario de silencio no
  salen notas de turnos iniciados por la app, mensajes de eventos ni
  heartbeats; los hábitos y automatizaciones siguen ejecutándose, y el Bot
  sigue respondiendo lo que le pediste y sus notas en esos turnos.

Las instrucciones del Bot incluyen `## Progress and follow-ups` generadas
desde esa política: qué hitos narrar, cómo usar `chat.note` y cuándo ofrecer
seguimientos con `chat.card` tipo `choices` (hasta 3 respuestas cortas como
«¿Abro el PR?»; solo se mantiene pendiente una tarjeta de elecciones a la vez
por turno).

`chat.note {text, kind?: "progress"}` (tool de app, MCP y CLI) encola una nota
de 1–200 caracteres (espacios colapsados, secretos redactados) en el turno en
curso del Bot. El runtime del turno —único escritor de sus filas— la guarda
como fila `bot-card` tipo `progress` (`id: note-…`, `at`) antes del siguiente
lote de eventos, o al cerrar el turno si aún estaba en cola, así que persiste
y se recarga con el chat. No es una respuesta final y `cards.list` no la
lista. La respuesta es `{"posted":true,"note":id,"remaining":n}` o un rechazo
informativo `{"posted":false,"reason":…}` cuando la proactividad está apagada,
el turno ya alcanzó su tope, corre en horario de silencio sin que el usuario lo
pidiera o es un run programado; fuera de un turno en curso (o si el turno ya
cerró o se está deteniendo) devuelve error.

En el chat las notas de un grupo de turno se muestran como burbujas discretas
(`bot-progress-note-{turn}-{k}`): mientras el turno trabaja aparecen una a
una; al terminar, si hay dos o más se pliegan en un botón «N updates»
(`bot-progress-toggle-{turn}`, accesible por clic, Enter y Espacio) que las
despliega; una sola nota queda como burbuja. Su aparición anima solo con
motion activo (respetan reduced motion). En móvil se presentan como `notice`.
Una nota al final no oculta las acciones de la respuesta del turno.

**Trabajos en segundo plano**: cada tarea viva que el proveedor entrega al
yield muestra una tarjeta `running-job-card-{id}` con spinner, comando y reloj;
al llegar el aviso final, la tarjeta viva desaparece y el resultado queda en el
chat como tarjeta `job-surface-{inicio}` (también en chats de Bot) con estado,
frase, comando, aviso de fallo y detalle desplegable por clic, Enter o Espacio
(comando completo, coincidencias y salida acotada con copia). Los informes
intermedios reemplazados por uno posterior se ocultan; la bandeja «Running in
background» sobre el composer sigue mostrando las tareas activas.

**Hilos lanzados por un Bot**: `run_launches` pinta la tarjeta
`bot-launch-card-{sessionId}` en cuanto el Bot abre el hilo, aunque el turno
siga en streaming. La tarjeta anima entrada y cambio de estado (anillo, chip y
barra de progreso viva; quieta con `reduce-motion`), conserva proyecto, modelo,
harness, tiempo y error, y emite la acción `session` al pulsarla o con
Enter/Espacio para abrir y seguir el hilo.

Las interacciones con el usuario —`ask_user`, peticiones de Vault, aprobaciones
y preguntas del proveedor, **Needs you** y el plan del hilo— comparten la
tarjeta de cristal y los controles de `interaction_ui.rs`: foco visible,
atajos mostrados (`A`/`S`/`D`, `Esc`, `Ctrl+Enter`), estados pendiente,
respondido, error y cancelado, y `reduce-motion` sin spinners ni transiciones.

La **tarjeta de actividad en vivo** (`bot-live-step-{turn}`) sigue el paso
actual del turno del Bot a partir de los mismos eventos de tools del runtime
(«Leyendo…», «Ejecutando…» más ruta o comando si aplica), con los pasos y el
tiempo transcurrido, y se expande a la tarjeta de actividad completa al hacer
clic o pulsar Enter/Space (`bot-activity-header-{turn}`); comparte clave con
el panel para cambiar en el sitio y desaparece al asentarse el turno. Con
reduced motion no muestra spinner ni shimmer (`bot-live-step-static`).

Los avisos proactivos llegan también como mensaje del Bot junto a su tarjeta:

- Webhooks entrantes: mensaje breve antes de la tarjeta cuando la política lo
  permite y fuera de quiet hours, sin notificación independiente.
- Eventos de app/automatizaciones (`app_event`): mensaje que presenta la
  tarjeta nueva, con notificación; un cambio de estado de la misma tarjeta o
  una ráfaga del mismo origen no repite mensaje (cooldown de 10 min por Bot y
  origen).
- Runs de automatización: las tarjetas de un fallo avisan siempre que el Bot
  pueda hablar; las de éxito solo en `narrated`; al llegar la tarjeta nueva se
  retira la anterior del mismo id (`dismissed`).
- Heartbeats y hábitos: sus tarjetas se entregan aunque el run no deje texto
  (en ese caso con una línea breve si la política y las quiet hours lo
  permiten) y un heartbeat no se reclama dentro del horario de silencio.

Con `quiet hours` activo los mensajes de aviso se guardan sin notificación; en
`off` solo llegan las tarjetas.

## Proactividad de producto

Independiente de la narración de cada Bot: **Settings → Proactivity** elige un
agente líder y, opcionalmente, más agentes; filtros de temas (fechas límite,
respuestas, próximos pasos e ideas), ventana local de avisos (09:00–19:00 por
defecto) con nivel, fuentes (chats/hilos, memoria/notas/tareas, email y
automatizaciones, heredando permisos de cada Bot) y un tablero **Following**
con pendientes e historial por agente. Las propuestas se admiten con
deduplicación, cooldown, topes por nivel y coordinación determinista (el líder
gana duplicados); las ideas se guardan sin aviso. Los avisos entregados son un
mensaje más del Bot en su hilo principal (no leído + notificación de escritorio
respetando horario, quiet hours, nivel y preferencias). Acciones de app:
`proactivity.list|propose|complete|dismiss|clear`. Detalle completo en
[`PROACTIVITY.md`](PROACTIVITY.md).

## Revisiones de memoria, historial y revert

Cada escritura de memoria (`memory.add/replace/remove/pin/fit`, ediciones de
temas y `memory.revert`) deja una revisión inmutable en
`<datos>/bots/<id>/memory/revisions.sqlite3`:

- **Contenido**: id (`rev-…`), timestamp en ms, acción (`add`, `replace`,
  `remove`, `pin`, `revert`, `fit`, `edit`), origen (`agent`, `user`, `api`),
  tema/archivo (`MEMORY.md` o `memory/<tema>.md`), entrada afectada, snapshot
  completo `before` y `after`, sus hashes y, en reversiones,
  `reverted_from`.
- **Rotación**: se conservan las **200** revisiones más recientes. Las más
  antiguas se eliminan del journal; los archivos vivos (`MEMORY.md` y temas)
  nunca se modifican por rotar.
- **Concurrencia e idempotencia**: las escrituras se serializan con un lock de
  proceso y las lecturas/escrituras de archivo siguen comprobando hash con
  reintentos (`files::CONFLICT`), por lo que un `revert` concurrente con una
  escritura no deja archivos parciales ni corrompe el journal. `revert`
  restaura el snapshot `before` de la revisión de forma atómica, registra una
  revisión nueva con acción `revert` y `reverted_from`, y si el archivo ya
  coincide con ese snapshot responde `reverted: false` sin crear otra revisión.
  Repetir la petición con el mismo `requestId` reutiliza el recibo idempotente.
- **APIs**:
  - `memory.history {topic?, limit?}`: lista más reciente primero con fecha,
    acción, origen, entrada y diff simple (`added`/`removed`). Sin `topic` (o
    vacío/`*`) devuelve todos los archivos; `main` o `MEMORY.md` filtra
    `MEMORY.md`; un nombre de tema filtra ese tema (`archive` no se revisa).
    `limit` se acota a 1–200.
  - `memory.show_revision {id}`: revisión completa con `before`/`after` y
    hashes.
  - `memory.diff {id}`: diff simple de líneas (`added`/`removed`), sin
    snapshots.
  - `memory.revert {id}`: restaura `before` y devuelve `{hash, reverted,
    revision?, revertedRevision, file, topic?}`.
- **UI**: el panel de Memoria del Bot tiene pestañas **Facts** e **History**.
  History muestra fecha, acción, origen, archivo, entrada y líneas `-`/`+` de
  cada revisión, con botón **Revert** y confirmación modal antes de revertir.
- **Notas por hilo (retiradas)**: «Thread notes» se eliminó de la UI, de la
  app/CLI (`sessions.notes.*`), de MCP (`thread_notes_*`) y del prompt del hilo
  (ya no se inyecta `<thread_notes>`). Los ajustes antiguos
  `thread-notes:<sessionId>` permanecen en disco sin usarse ni borrarse.

## Límites y costes

- La cuota del proveedor (`usage_limit`) bloquea turnos y programación; al
  reanudar la conversación se reintenta el outbox y se desbloquean los runs.
- Un `fallback` configurado en el hilo o en el Bot solo afecta a un turno: se
  reintenta una vez y el aviso queda en el transcript. El modelo seleccionado
  del hilo no cambia y el uso del turno se atribuye al modelo que respondió.
- En automatizaciones, `onLimit` decide entre reprogramar (`queue`), saltar con
  motivo visible (`skip`, por defecto) o usar el fallback del Bot (`fallback`).
- Los heartbeats silenciosos no gastan modelo cuando el digest está vacío y no
  hay instrucciones permanentes; si lo gastan, usan el modelo más ligero
  disponible y aumentan el intervalo.
- Un Bot archivado no consume nada.
- Las mutaciones de la app son idempotentes por `requestId`; los reintentos con
  el mismo `requestId` e input devuelven el resultado guardado en disco.
- Los secretos en memoria y diario se redactan antes de persistirse.

## Comandos de ejemplo

```bash
native-code app bots.list --json '{}'
native-code app bots.create --json '{"name":"Revisor","projects":["/ruta/al/repo"],"heartbeatMinutes":0,"maxActiveSessions":3}'
native-code app bots.update --json '{"id":"<bot-id>","maxActiveSessions":2}'
native-code app bots.archive --json '{"id":"<bot-id>"}'
native-code app bots.restore --json '{"id":"<bot-id>"}'
native-code app bots.send --json '{"name":"Correo","text":"Revisa el PR 42 y resume hallazgos"}'
native-code app bots.threads.list --json '{"id":"<bot-id>"}'
native-code app bots.threads.create --json '{"id":"<bot-id>","title":"Release notes","folder":"Releases"}'
native-code app bots.threads.folders.create --json '{"id":"<bot-id>","name":"Releases"}'
native-code app bots.threads.move --json '{"id":"<bot-id>","thread":"Release notes","folder":"Releases"}'
native-code app bots.threads.archive --json '{"id":"<bot-id>","thread":"Release notes"}'
native-code app bots.send --json '{"name":"Correo","text":"Prepara el triage","botThread":"Triage"}'
native-code app diary.add --json '{"text":"Revisado el PR #42; queda un test pendiente."}'
native-code app diary.read --json '{"limit":10}'
native-code app automations.create --json '{"name":"Morning digest","prompt":"Summarize the repository","project":"/ruta/al/repo","schedule":{"kind":"weekdays","time":"09:00"}}'
native-code app automations.list --json '{}'
native-code app automations.pause --json '{"id":"<automation-id>"}'
native-code app automations.run --json '{"id":"<automation-id>"}'
native-code app automations.delete --json '{"id":"<automation-id>"}'
native-code app automations.undo --json '{"id":"<automation-id>"}'
native-code app cards.list --json '{}'
native-code app cards.dismiss --json '{"id":"<card-id>"}'
native-code app sessions.start --json '{"project":"/ruta/al/repo","title":"Revisar PR","prompt":"Revisa el PR #42 y resume hallazgos","notifyOnComplete":true}'
```

## Límites conocidos

- `bots.*` vive detrás de la capability de app de un Bot; no existe un
  subcomando `native-code bots` que opere sobre el roster de una app abierta
  sin esa capability. La gestión directa del usuario está en la UI, Settings y
  la app móvil.
- El contador de no leídos del rail se calcula cuando el chat del Bot está
  cargado; los informes pendientes de un Bot nunca abierto se publican al
  abrirlo.
- Archivar no borra el historial ni las sesiones que el Bot creó; solo detiene
  su actividad.
- Las plantillas portables (`bots.export_template`/`import_template`) no
  incluyen los hilos ni carpetas del Bot: al importar, la plantilla crea un Bot
  con un único hilo principal.
- La memoria, el alma y el diario son del Bot, no de cada hilo; lo específico
  de un hilo son su sesión, su historial y su outbox.


## Plantillas portables de Bots y equipos

Un Bot o un equipo (varios Bots) se puede exportar como plantilla portable y
versionada en JSON, con un resumen Markdown opcional, para reutilizarlo o
compartirlo sin arrastrar datos privados ni rutas de proyecto. Servicio:
`native_code_core::bot::template` (`export_template`/`export_bot`,
`parse`/`parse_value`, `preview_import`, `apply_import`, `to_markdown`).

**Esquema** (`format: "native-code-bot-template"`, `version: 1`):

- `name` / `description` de la plantilla (1–80 / ≤500 caracteres).
- `bots` (1–20): `name` (1–40), `role`, `mascot`, `color` RGB, `settings`
  (`heartbeatMinutes`, `maxActiveSessions`, `showStartedSessionsInSidebar`,
  `useSidebarFolders`, `subsessions` con harness/model/effort y `capabilities`),
  `soul`, `memorySeeds`, `skills` (referencias o definiciones embebidas),
  `disabledSkills` y `habits` (`name`, `instructions`, `schedule`).
- `#[serde(deny_unknown_fields)]` en todo el esquema: campos desconocidos
  (incluidos `apiKey`, tokens de conector, `projects`, `sessionId`, `outbox`)
  se rechazan como esquema inválido. La versión se comprueba antes de
  deserializar: una versión futura devuelve un error preciso.

**Qué nunca viaja**: proyectos/workspaces, historial de chats, sesiones,
outbox, delegaciones, documentos, lanzamientos, categorías, fondo,
credenciales de proveedores, cuentas ni tokens de conectores. Los secretos
detectados en SOUL, seeds, hábitos o skills se **rechazan al importar** y se
**redactan/omiten al exportar** (`memory::redact`/`contains_secret`). Las
semillas de memoria son los hechos curados del Bot (o `seeds` explícitos por
id en `ExportOptions`), nunca transcripciones; los hábitos se exportan sin
historial y **al importar siempre nacen desactivados/pausados**
(`enabled: false`, `run_requested: false`, `next_run_at: 0`).

**Skills**: las skills instaladas en la biblioteca del Bot se exportan como
definiciones embebidas (con su versión y estado habilitado/deshabilitado por
Bot); las referencias deshabilitadas que no están en la biblioteca viajan como
referencias por nombre. Al importar, las definiciones embebidas se instalan o
actualizan en la biblioteca local solo si cambia la versión (ver
[`SKILLS.md`](SKILLS.md)); las referencias no instaladas se reportan como no
resueltas y el nombre queda en `disabledSkills` del Bot.

**Vista previa e importación segura**:

- `preview_import` no escribe nada: devuelve por Bot el nombre final, la
  acción (`create`, `rename`, `replace`), rol/avatar/color, tamaño de SOUL,
  semillas, hábitos, skills y referencias sin resolver; y por skill la acción
  (`install`, `update`, `unchanged`).
- Por defecto nunca se sobrescribe un Bot existente: si el nombre coincide
  (sin distinguir mayúsculas), el importado se renombra con sufijo numérico
  (`Alpha` → `Alpha 2`, `Alpha 3`, …) y se deduplican también nombres
  repetidos dentro de la misma plantilla.
- Solo con `overwrite: true` (en la UI, activar el switch explícito *Replace
  existing Bots with the same name* y confirmar con el botón destructivo) se
  reemplazan identidad, rol, avatar/color, settings, SOUL, seeds, hábitos y
  skills del Bot existente, conservando su `id`, historial de conversación,
  proyectos asignados, outbox y documentos. Los Bots nuevos reciben IDs
  seguros generados (`new_id`) sin aceptar IDs del archivo.
- Si falla la escritura de archivos de un Bot nuevo, se limpia su carpeta y el
  roster queda intacto; el roster solo se sustituye al completar todo.
- La UI de importación muestra un modal con el preview detallado (Bots,
  acciones, SOUL/seeds/hábitos/skills, referencias sin resolver, avisos) y
  exige confirmación; Cancelar/Escape no aplica nada.

**UI**: acciones en el perfil del Bot y menú de opciones del Bot (*Export
template…*, *Import template…*), menú de categoría (*Export team template…*,
exporta los Bots no archivados de la categoría), y Settings → Bots → Templates
(*Describe…*, *Team packs…*, *Import template…*, *Export team…* y acción de
exportar por Bot). El guardado usa el diálogo nativo y escribe el JSON
versionado más un `.md` compañero; el error/success se muestra con un aviso
nativo claro.

**Acciones de app/CLI** (`bots.export_template`, `bots.import_template`):

```bash
# Exporta el Bot llamante (o id/ids) sin escribir archivos; markdown opcional.
native-code app bots.export_template --json '{"id":"<bot-id>","name":"Reviewer","markdown":true}'
# Preview por defecto (no aplica nada):
native-code app bots.import_template --json '{"template":{...}}'
# Aplicar solo con preview:false; overwrite es explícito:
native-code app bots.import_template --json '{"template":{...},"preview":false,"overwrite":false,"importSkills":true}'
```

## Descripción de Bot y team packs listos

Dos flujos de creación en la UI, con servicios puros en `native_code_core::bot`
que no necesitan red ni proveedor:

**Describe your Bot** (`native_code_core::bot::describe`):

- `describe(texto)` (≤4000 caracteres) construye un borrador determinista
  `BotDraft { name, role, mascot, color, instructions }` sin tocar el roster ni
  el disco: detecta un nombre explícito (*named X*, *called X*, *name: X*,
  *se llama X*, *llamado/llamada X*, *nombre: X*), infiere rol, avatar y color
  por palabras clave (release, DevOps, email, research, support, docs, code; si
  no hay coincidencia usa un hash estable sobre `COLORS_BOT`/`MASCOTS`),
  redacta el SOUL con hasta 6 frases de la descripción más las guardas
  genéricas y la regla del arquetipo, y valida el resultado contra el esquema
  de plantilla portable (secretos y caracteres de control se rechazan).
- `BotDraft::to_template()` y `apply_draft(root, roster, &draft)` reutilizan
  `template::apply_import`: el Bot solo se crea al confirmar en la tarjeta de
  revisión editable (nombre, rol, avatar, color e instrucciones); los conflictos
  de nombre se renombran con sufijo numérico (`Nova` → `Nova 2`).
- UI (`crates/native-code-gpui/src/bots/creator.rs`): pestaña *Describe your
  Bot* del diálogo de creación; *Generate draft* → tarjeta *Review your Bot*
  con campos editables, selector de avatar/color y botones *Back*, *Cancel* y
  *Create Bot*. Cancelar, Escape o cerrar no crean nada.

**Team packs** (`native_code_core::bot::packs`):

- 5 packs en `packs()`: `devops` (DevOps Crew: Pipeline, Sentinel, Runbook),
  `email` (Inbox Crew: Sorter, Drafts, FollowUp), `research` (Research Crew:
  Scout, Analyst, Citation), `release` (Release Crew: Captain, Notes,
  Gatekeeper) y `support` (Support Crew: Frontline, Escalation, Knowledge).
  Cada uno son 3 Bots (rol, mascota, color, SOUL y semillas opcionales) más una
  sala con líder e instrucciones compartidas; `TeamPack::template()` produce la
  `BotTemplate` validada.
- `preview_pack(roster, pack, &ImportOptions::default(), root)` no escribe nada:
  devuelve las acciones por Bot (`create` / `rename` / `replace` vía
  `template::preview_import`) y el nombre final de la sala con su líder e
  instrucciones.
- `apply_pack(root, roster, pack, ...)` reutiliza `apply_import` para los Bots y
  `Roster::create_group` para la sala; por defecto nunca sobrescribe: nombres
  de Bot y de sala ocupados reciben sufijo numérico (`Release Crew` →
  `Release Crew 2`, `Captain` → `Captain 2`), por lo que aplicar dos veces es
  seguro y claramente nombrado. Con `overwrite: true` se reemplazan los Bots
  existentes (conservando su `id`) pero la sala nueva siempre recibe nombre
  único. Si falla la creación de la sala se eliminan las carpetas de los Bots
  nuevos y el roster queda intacto.
- UI: pestaña *Team packs* del diálogo de creación; lista de packs a la
  izquierda, preview a la derecha (Bots con acción y aspecto, sala, líder e
  instrucciones) y botón *Create N Bots + room*; al aplicar se abre la sala
  creada. *Cancel*, Escape o cerrar no aplican nada.

**Entradas**: estado vacío de la columna Bots (*Describe your Bot*, *Team
packs*), cabecera de la sección Bots de la sidebar (iconos `sparkles` y
`package`), paso *Start* del onboarding (*Describe your Bot*, *Team packs*) y
Settings → Bots → Templates (*Describe…*, *Team packs…*). La UI está en inglés,
usa anillo de foco inset y el diálogo no anima (`without_animation`, respeta
reduce-motion). No hay comandos `bots.*` de app/CLI para estos dos flujos.

## Skills instalables y asignación por Bot

Native Code añade una biblioteca de skills versionadas instalables desde
archivo/carpeta/catálogo local, con vista previa antes de instalar,
actualización cuando cambia la versión, desinstalación y enable/disable por Bot
(`Bot.disabledSkills`). El descubrimiento de archivos existente se conserva y
las skills instaladas se añaden con `source: "library"` sin pisar skills de
proyecto/personales/harness. Detalle completo, límites de seguridad y acciones
`skills.*` en [`SKILLS.md`](SKILLS.md).
