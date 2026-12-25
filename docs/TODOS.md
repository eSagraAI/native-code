# To-dos nativos

Los **To-dos** sustituyen a la vista Notes como el lugar del trabajo accionable:
título, detalles, estado, prioridad, proyecto, tags y un hilo vinculado. La
biblioteca de documentos y entregables sigue siendo **Artifacts**; un To-do no
duplica documentos, solo representa trabajo que se puede mover, completar y
convertir en una conversación.

| Necesidad | Destino |
| --- | --- |
| Trabajo accionable (qué falta, quién lo hace, en qué estado está) | **To-dos** (`todos.*`) |
| Documento, informe, código, diagrama Mermaid, visual o imagen versionada | **Artifacts** (`artifact_*` / `native-code artifact`) |
| Referencias antiguas `@note/slug` y herramientas `notes.*` | Tabla `notes` heredada, sin pérdida |

## Modelo

Tabla `todos` en SQLite, creada de forma idempotente al abrir una base
escribible; la base puede abrirse en solo lectura sin crear tablas.

| Campo | Tipo | Notas |
| --- | --- | --- |
| `id` | texto | `todo-<ms>-<rand>` o `app-todo-<sesión>-<hash>` para agentes; ASCII alfanumérico, `-`, `_`; máx. 200 |
| `title` | texto | Obligatorio; 1–200 caracteres; espacios normalizados |
| `body` | texto | Markdown/notas/checklist; máx. 100 000 bytes |
| `status` | enum | `backlog`, `todo` (por defecto), `in_progress`, `done` |
| `priority` | enum | `none` (por defecto), `low`, `medium`, `high`, `urgent` |
| `project` | ruta opcional | Proyecto/cwd del To-do; vacío o `~` lo deja sin proyecto |
| `tags` | lista | Hasta 20 tags normalizados (`#`, espacios y mayúsculas); 48 caracteres cada uno |
| `sessionId` / `sessionProvider` | opcional | Hilo nativo vinculado y su proveedor |
| `sourceSessionId` | opcional | Hilo/Bot que creó el To-do |
| `migratedFromNote` | opcional | Id de la nota heredada de la que se copió |
| `position` | real | Orden dentro del carril; se normaliza al mover |
| `createdAt`, `updatedAt`, `completedAt` | fechas | Milisegundos Unix; `completedAt` se limpia al reabrir |

Los estados y prioridades aceptan alias comunes en las acciones de agentes
(`doing` → `in_progress`, `completed` → `done`, `critical` → `urgent`,
`normal` → `none`). Los valores canónicos son los de la tabla.

## Tablero

La entrada **To-dos** del sidebar principal izquierdo (icono de check, contador
de To-dos abiertos, preferencia `todos` en Settings → General y pestaña de app
propia) abre el tablero nativo:

- cabecera con icono, contador de abiertos/en progreso/completados, filtro por
  proyecto y búsqueda;
- quick-add inline sobre el tablero: escribe el título y pulsa `Enter` o `Add`.
  La píldora de estado elige el carril destino (por defecto `To do`, o el carril
  cuyo `+` pulsaste) y la de proyecto elige entre el proyecto activo, sin
  proyecto o cualquier proyecto conocido;
- cuatro carriles (**Backlog**, **To do**, **In progress**, **Done**) con
  contador, lavado de color por estado y estados vacíos contextuales;
- tarjetas con checkbox para completar/reabrir, título, vista previa de
  detalles, tags, prioridad, proyecto, tiempo relativo y una franja de hilo:
  `Work on this` si aún no tiene hilo o el título del hilo vinculado con botón
  para abrirlo;
- arrastrar y soltar con `on_drag`/`on_drop` de GPUI entre carriles y sobre
  tarjetas para reordenar; el carril destino se ilumina al arrastrar;
- animaciones de entrada y de check (respetan movimiento reducido), hover
  elevado, tema oscuro/claro y layout adaptable al ancho del sidebar.

### Drawer de detalle

Pulsar una tarjeta abre el panel lateral de detalle:

- edición de título y detalles (autoguardado con debounce de 450 ms, `Ctrl+S`
  fuerza el guardado y el cierre hace flush);
- estado y prioridad como píldoras semánticas con contraste AA;
- selector de proyecto con búsqueda;
- tags con alta por coma/Enter y borrado;
- sección de hilo: si existe, muestra el proveedor, el título y `Open thread`;
  si no, explica qué hará `Work on this` y ofrece la casilla **Start in a new
  git worktree**;
- acciones de copiar como Markdown y eliminar con confirmación en dos pasos.

### Atajos

| Atajo | Acción |
| --- | --- |
| `Ctrl/Cmd + N` | Enfocar el quick-add |
| `Ctrl/Cmd + F` | Enfocar la búsqueda |
| `Ctrl/Cmd + S` | Guardar cambios del detalle |
| `Enter` | Añadir el To-do del quick-add / confirmar tag |
| `Backspace` vacío en tags | Quitar el último tag |
| `Esc` | Cerrar selector, drawer o volver al hilo |

## Abrir un hilo desde un To-do

`Work on this` (en la tarjeta o en el detalle) crea una conversación real en el
proyecto/cwd del To-do con el flujo normal de `sessions`/`NewChatChoice`:

1. título derivado del To-do (máximo 120 caracteres);
2. composer **pre-cargado** con el prompt `Work on this to-do: <título>`, el
   cuerpo/checklist, el proyecto y el id del To-do; no se envía solo, para que
   puedas revisarlo o ampliarlo;
3. enlace bidireccional: el To-do guarda `sessionId` y `sessionProvider`, pasa a
   `in_progress` si estaba en Backlog/To do, y la tarjeta muestra el hilo
   vinculado; el botón `Open thread` (tarjeta o detalle) abre esa conversación;
4. si se marca **Start in a new git worktree**, el hilo arranca con
   `settings.new_worktree`, por lo que al enviar el prompt se crea el worktree
   con el flujo existente de la conversación. En proyectos que no son Git el
   error se muestra en el propio hilo.

Si el proyecto del To-do ya no existe en disco, el lanzamiento falla con un
error visible y no crea un hilo huérfano. Si la navegación cambia mientras se
crea el hilo, la sesión se añade y enlaza sin secuestrar la vista actual.

## Agentes y Bots

Las acciones nativas `todos.*` están disponibles desde hilos con `/operator`
(CLI/MCP `native-code app`) y desde Bots a través del puente `native_code_app`.
Comparten implementación (`app_access::todos_action`) y respetan el alcance de
proyectos del llamador: los To-dos sin proyecto son visibles; los de proyecto
solo si pertenece a los proyectos asignados o a un **worktree** de uno de
ellos. `ProjectScope` (`crates/native-code-core/src/project_scope.rs`) resuelve
esa pertenencia con los worktrees registrados en Git, la convención de carpeta
`<proyecto>-worktrees/...` y las sesiones vinculadas (su `worktree_cwd` o cwd);
un To-do `session-plan` conserva `session_id`, por lo que su worktree sigue
resolviéndose aunque se haya eliminado del registro y del disco. Crear o mover
un To-do a un proyecto o worktree fuera de alcance se rechaza.

- `todos.list {project}` acepta la ruta de un proyecto o de uno de sus
  worktrees; un filtro por la ruta del proyecto raíz incluye también los
  To-dos guardados con la ruta de sus worktrees. Sin filtro, el alcance sigue
  siendo los proyectos asignados (y sus worktrees) más los To-dos generales.
- Los pasos nuevos de un plan de sesión creados desde un hilo que ejecuta en
  un worktree guardan como `project` la ruta del proyecto raíz cuando se
  identifica (sesión, registro Git o convención); si no, dejan el cwd actual.
- Al eliminar el worktree de un hilo (`worktree_management::remove_and_detach`
  / `Store::detach_worktree`), los To-dos `session-plan` abiertos de las
  sesiones vinculadas pasan a `done` con `completedAt` y `session_plan::load`
  muestra el plan completado. No se modifican To-dos manuales ni planes de
  worktrees vivos.

| Acción | Entrada | Resultado |
| --- | --- | --- |
| `todos.list` | `{status?, project?, limit?, offset?}` | `{total, offset, todos: [{id,title,preview,status,priority,project,tags,sessionId,createdAt,updatedAt,completedAt}]}` |
| `todos.read` | `{id}` | To-do completo |
| `todos.create` | `{title, body?, status?, priority?, project?, tags?}` | To-do creado; proyecto por defecto = proyecto del hilo/Bot; `project:""` lo deja general |
| `todos.update` | `{id, title?, body?, status?, priority?, project?, tags?}` | To-do actualizado; `project:""`/`"~"` lo desasigna |
| `todos.complete` | `{id, done?}` | `done:true` (por defecto) lo completa; `done:false` lo reabre en `todo` |
| `todos.delete` | `{id}` | `{id, deleted:true}` |

Ejemplos:

```sh
native-code app todos.list --json '{"status":"in_progress"}'
native-code app todos.create --json '{"title":"Revisar checklist de release","priority":"high","tags":["release"]}'
native-code app todos.update --json '{"id":"app-todo-12-...","status":"in_progress","body":"- [ ] Revisar\n- [ ] Publicar"}'
native-code app todos.complete --json '{"id":"app-todo-12-..."}'
```

- Las acciones de lectura no son mutantes; `create/update/complete/delete`
  pasan por los recibos idempotentes `requestId` del puente existente.
- `todos.create` deriva el id del `requestId`, de modo que un reintento con el
  mismo id no duplica el To-do.
- Los prompts de `/operator` (`runtime.rs`) y de los Bots (`mono.rs`) explican
  que el trabajo accionable va a `todos.*`, los documentos/visuales a
  Artifacts/`visual_show`, y que `notes.*` es compatibilidad heredada.
- El tablero abierto y el contador del sidebar se refrescan en vivo: las
  acciones del hilo (`Effect::Todos` en `shell/app_commands.rs`) y de los Bots
  (`monos/host.rs`) llaman a `Shell::todos_changed`, que recarga el contador y
  vuelve a leer los To-dos sin recargar la app. Guardar una respuesta del chat
  como To-do (`Save as to-do`) emite `SessionChanged` y actualiza el contador.

## Migración de Notes

Al abrir por primera vez una base escribible existente, las notas reales
(`notes.content_kind = 'note'`, nunca filas de artifact) se copian **una sola
vez** a `todos`:

- estado inicial `backlog`, prioridad `none`;
- se conservan título, cuerpo, tags, proyecto (`source_cwd`), sesión de origen
  (`source_session_id`) y timestamps originales;
- el id del To-do es determinista (`todo-note-<hash>`) y se registra
  `migrated_from_note`; el marcador `todo_migrations(name='notes-to-todos-v1')`
  evita duplicados en aperturas posteriores;
- la tabla `notes` y sus filas quedan intactas: `@note/slug`, la finalización
  del composer, `notes.list/read/write` y los documentos de Bots siguen
  funcionando sin pérdida. Las notas creadas después por la API heredada
  `notes.*` no se importan automáticamente; para trabajo nuevo los agentes usan
  `todos.*`.

La vista Notes ya no existe en el sidebar ni en el menú; las respuestas del
transcript se guardan como To-do (`Save as to-do` / `Add to to-dos`), no como
notas invisibles. El texto de los documentos y entregables vive en Artifacts.

## Demostración local y capturas

Con datos aislados y el fixture de To-dos (exige `--dev-data`, nunca toca la
base de producción):

```sh
NATIVE_CODE_DATA_DIR=/tmp/nc-todos cargo run --manifest-path crates/native-code-gpui/Cargo.toml --locked \
  -p native-code-gpui --profile native-dev -- --dev-data --todo-fixture --cwd /tmp/atlas-app
```

El fixture crea ocho To-dos repartidos en los cuatro carriles, con dos
proyectos, tags, prioridades y un hilo vinculado real. Las capturas de
verificación son locales y no se versionan en el repositorio.

## Limitaciones

- No hay fechas de vencimiento ni recordatorios propios: los timestamps son de
  creación/actualización/completado y el hilo vinculado aporta el trabajo real.
- El worktree opcional depende de que el proyecto sea un repositorio Git; el
  error se comunica en la conversación.
- Los To-dos viven en la base local (no se sincronizan con el móvil ni entre
  máquinas).
- Esta rama toca `app_access.rs`, `mono/api.rs`, `mono/bridge.rs`,
  `monos/host.rs`, `runtime.rs` y `shell/app_commands.rs`: al integrarse con la
  línea de Computer Use/capacidades por hilo y Bot hay que conservar ambos
  conjuntos de acciones (`todos.*` y las nuevas capacidades) y sus listas de
  solo lectura/validación.
