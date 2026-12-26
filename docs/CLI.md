# CLI headless de conveniencia

Native Code expone un CLI headless para scripts y CI sobre el **servidor de
grant** que ya usa `native-code mcp serve`. Los comandos hablan con la app en
marcha mediante el mismo protocolo loopback autenticado
(`crates/native-code-core/src/external_bridge.rs`), reutilizan las acciones
existentes (`sessions.*`, `events.wait`, `bots.*`) y añaden las acciones
internas `automations.read` / `automations.run` para Automations. No duplican
lógica de negocio: la app sigue siendo la única que lee y modifica su base de
datos.

- **Implementación CLI**: `crates/native-code-core/src/headless_cli.rs`
  (parseo, cliente, salida JSON, códigos de salida y tests con mock del
  cliente) y la tabla de subcomandos en
  `crates/native-code-gpui/src/cli.rs`.
- **Lado app**: `crates/native-code-gpui/src/shell/external_commands.rs`
  (hilos, eventos y Automations) y
  `crates/native-code-gpui/src/bots/external.rs` (Bots, incluido `busy` en
  `bots.list`).
- **Requisito**: la app debe estar abierta. Si no lo está, el comando sale con
  código **4** y un mensaje que explica qué hacer.

## Comandos

```text
native-code run <prompt> [--project PATH] [--harness ID] [--model NAME]
    [--effort LEVEL] [--title TEXT] [--workspace current|worktree] [--draft]
    [--wait] [--timeout SECONDS] [--json] [--grant PATH]
native-code run <prompt> --bot <id|name> [--mode auto|steer|queue]
    [--wait] [--timeout SECONDS] [--json] [--grant PATH]
native-code send <session> <prompt> [--mode auto|steer|queue]
    [--json] [--grant PATH]
native-code wait <session> [--timeout SECONDS] [--json] [--grant PATH]
native-code status [--project PATH] [--all] [--json] [--grant PATH]
native-code stop <session> [--json] [--grant PATH]
native-code export <session> [dir] [--format md|json|both] [--json] [--grant PATH]
native-code automations run <id> [--wait] [--timeout SECONDS] [--json] [--grant PATH]
native-code thread-notes list <session> [--json] [--grant PATH]
native-code thread-notes add <session> <text> [--json] [--grant PATH]
native-code thread-notes update <session> <note-id> <text> [--json] [--grant PATH]
native-code thread-notes delete <session> <note-id> [--json] [--grant PATH]
native-code inbox list [--kind K] [--bot ID] [--session ID] [--limit N] [--json] [--grant PATH]
native-code inbox allow|deny|dismiss <item-id> [--json] [--grant PATH]
native-code inbox choose <item-id> <reply> [--json] [--grant PATH]
native-code inbox answer <item-id> <text> | --answers JSON [--json] [--grant PATH]
```

`native-code bot-desktop …` gestiona los escritorios de los Bots hablando con
Docker, sin necesitar la app abierta: ver [`BOT_DESKTOPS.md`](BOT_DESKTOPS.md#cli).

Todos los comandos aceptan `--help` / `-h` (imprime la ayuda y sale con 0 sin
conectarse a la app). `--grant PATH` equivale a `NATIVE_CODE_MCP_GRANT`; sin
ruta explícita se prueba el mismo orden de candidatos que en
[`MCP.md`](MCP.md): `$NATIVE_CODE_DATA_DIR/external-access.json`, el directorio
de datos de desarrollo y el de la app instalada.

### `run`

- Sin `--bot`: crea un hilo con `sessions.start`. `--project` por defecto es el
  directorio actual; `--harness`, `--model`, `--effort`, `--title`,
  `--workspace` y `--draft` se reenvían tal cual a la acción existente.
  `--draft` guarda el prompt sin enviar y no puede combinarse con `--wait`.
- Con `--bot <id|name>`: resuelve el Bot por id o por nombre (sin distinguir
  mayúsculas; un nombre ambiguo exige el id) y envía el prompt con
  `bots.send`. `--mode` (`auto`/`steer`/`queue`, por defecto `queue`) se
  reenvía en el campo `mode` y la salida incluye `status`, `mode`,
  `messageId` y `steerUnavailable?`. No admite `--project`, `--harness`,
  `--model`, `--effort`, `--title`, `--workspace` ni `--draft`. Sin `--bot`,
  `--mode` no aplica (usa `native-code send`).
- `--wait`: espera a que el turno termine. En hilos usa `events.wait` (más
  comprobación de estado con `sessions.read`) hasta ver `busy: false` y la
  respuesta del asistente; en Bots consulta `bots.chat` hasta ver un turno
  nuevo con respuesta y el chat inactivo. Devuelve `completed: true` y
  `reply` (texto del último mensaje del asistente).
- `--timeout SECONDS`: presupuesto de espera (por defecto **600**; `0` sin
  límite; admite decimales). Al agotarse sale con **3**.

### `send`

Envía un mensaje a un hilo existente con `sessions.send` sin crear otro:

```bash
native-code send 12 "Cambia el enfoque a los tests" --mode steer --json
```

`<session>` acepta id numérico o UUID guardado. `--mode` (`auto` por defecto,
`steer`, `queue`) aplica la misma semántica que `threads_send` y
`sessions.send`: si el hilo está ocupado y el harness admite steering, el
mensaje se inyecta en el turno activo; si no, se encola de forma durable y
visible (nunca falla por busy ni se duplica). La salida JSON incluye `status`
(`queued`/`steered`/`delivered`), `mode`, `messageId`, `duplicate`, `steered`,
`queued`, `delivered` y `steerUnavailable?`. Los chats de Bot se rechazan: para
ellos usa `native-code run <prompt> --bot <id|name> [--mode …]`.

### `wait`

Espera a que un hilo existente se asiente (long-polling con `events.wait` y
verificación con `sessions.read`). Si el hilo ya está inactivo y su último
turno tiene respuesta (o no tiene turnos), termina de inmediato. Un hilo con
un turno de usuario sin respuesta espera hasta recibirla o agotar el timeout.

### `status`

Lista hilos y Bots **en marcha**:

- `threads`: hilos con `busy: true` según `sessions.list` (incluye los hilos
  lanzados por Bots, con su campo `bot`).
- `bots`: Bots no archivados con el chat ocupado (`busy: true`), usando el
  campo añadido a `bots.list`.
- `--project PATH`: filtra los hilos por proyecto.
- `--all`: incluye todos los hilos y Bots no archivados, ocupados o no.

### `stop`

Envía `sessions.stop` al hilo indicado (`<session>` numérico o UUID guardado).

### `export`

Lee el transcript completo con `sessions.read` paginando de más nuevo a más
viejo (`nextBefore` → `before`) y continúa los mensajes largos con
`nextCharOffset` → `charOffset` (`maxChars: 6000`). Escribe:

- `thread-<session>.md`: Markdown legible (título, sesión, turnos con
  `User`/`Assistant`).
- `thread-<session>.json`: `{sessionId, title, turns:[{turnId, user,
  assistant, earlierAssistantMessages}]}`.

`--format` acepta `md`/`markdown`, `json` o `both` (por defecto `both`). `dir`
es opcional; por defecto el directorio actual y se crea si falta. Con `--json`
la salida del comando es un resumen JSON con `files`, no el transcript.

### `automations run`

Ejecuta manualmente una Automation existente con `automations.run`: la app
registra la ejecución (`run_now`), reutiliza `launch_automation` y su motor de
sesiones, y devuelve `runId`, `accepted` y `alreadyRunning`. Si ya hay una
ejecución `pending`/`running`, no lanza otra y devuelve su `runId`.

Con `--wait` consulta `automations.read` hasta que esa ejecución llega a
`pending` / `running` → terminal (`succeeded`, `failed`, `cancelled` o
`skipped`). `succeeded` sale con 0 y `sessionId`; el resto sale con 1 y el
error de la ejecución; el timeout sale con 3.

### `thread-notes`

Gestiona las notas cortas fijadas de un hilo (decisiones/hechos del hilo,
independientes de la memoria de un Bot) sobre las acciones
`sessions.notes.list/add/update/delete`:

- `list <session>`: devuelve `{ok, sessionId, notes}` e imprime una línea por
  nota con su id y texto.
- `add <session> <text>`: añade una nota (dedupe por texto normalizado, 1–500
  caracteres, máximo 50 por hilo, secretos redactados) y devuelve
  `{ok, sessionId, note, notes}`.
- `update <session> <note-id> <text>`: cambia el texto de una nota por id.
- `delete <session> <note-id>`: elimina una nota y devuelve
  `{ok, sessionId, deleted:true, id, notes}`.

`<session>` acepta id numérico o UUID guardado. También se admiten flags
`--session`, `--id` y `--text` (por ejemplo
`native-code thread-notes update --session 7 --id tnote-1 --text "..."`). Los
hilos de Bot se rechazan igual que en las demás tools de hilos: su memoria es
`memory.*`.

### `inbox`

Lee y resuelve lo que espera respuesta del usuario (**Needs you**) sobre las
acciones `inbox.list` e `inbox.resolve`. Sin el ajuste **Let agents answer
Needs you**, `allow` y `answer` fallan; `deny`, `choose` y `dismiss` funcionan.
Formato, reglas y límites en [INBOX.md](INBOX.md).

## Salida JSON estable

Con `--json`, stdout contiene **un único objeto JSON** por ejecución, tanto en
éxito como en error. Los errores llevan `"ok": false` y `"error"`; los timeouts
añaden `"timeout": true`; los fallos de Automations añaden `status` y `runId`.
En errores sin `--json`, el mensaje va a stderr y stdout queda vacío.

Ejemplos:

```json
{"ok":true,"kind":"thread","sessionId":12,"title":"Fix tests","project":"/repo","harness":"codex","model":"gpt-5.1","submitted":true,"draft":false,"waited":true,"completed":true,"reply":"Done."}
```

```json
{"ok":true,"kind":"thread","sessionId":12,"submitted":true,"status":"steered","mode":"steer","messageId":"app-send-…","duplicate":false,"steered":true,"queued":false,"delivered":false,"steerUnavailable":null}
```

```json
{"ok":true,"sessionId":9,"title":"Work","busy":false,"settled":true}
```

```json
{"ok":true,"threads":[{"id":1,"sessionId":1,"title":"Busy","project":"/a","harness":"codex","model":"m","busy":true,"hasDraft":false,"bot":null}],"bots":[{"id":"b1","name":"BusyBot","sessionId":11,"busy":true,"archived":false,"heartbeatMinutes":5,"launches":1,"projects":["/a"]}]}
```

```json
{"ok":false,"error":"Timed out after 600s waiting for session 9.","timeout":true,"sessionId":9,"title":"Work"}
```

## Códigos de salida

| Código | Significado |
| --- | --- |
| `0` | Éxito (incluye `--help` y `automations run` que termina en `succeeded`). |
| `1` | Error de la app o de la operación (proyecto inexistente, Bot/hilo/Automation no encontrado, escritura fallida, Automation `failed`/`cancelled`/`skipped`). |
| `2` | Uso incorrecto: comando/opción desconocida, argumento o valor inválido. |
| `3` | Timeout de `--wait` / `wait` (en hilos, Bots o Automations). |
| `4` | App no disponible: cerrada, sin grant, grant inválido o conexión rechazada; el mensaje indica abrir Native Code o pasar `--grant`. |

## Seguridad

- No se añaden listeners ni puertos: el CLI es un cliente del grant server
  loopback que ya abre la app.
- Se respeta el grant existente (`external-access.json`, `0600` en Unix y ACL
  del perfil en Windows). El token se envía solo en la línea JSON autenticada
  y **nunca** se imprime ni se incluye en errores o salida JSON.
- `NATIVE_CODE_DISABLE_EXTERNAL_ACCESS` sigue desactivando el acceso externo
  en la app, como para MCP.
- Las acciones `automations.read` / `automations.run` entran por la misma
  validación estricta de campos (`external_bridge::validate`), la misma sesión
  externa 0 y el mismo libro de recibos idempotentes por `requestId`.
- `native-code send` usa `sessions.send` con `mode`; `run --bot` lo usa en
  `bots.send`. Los envíos externos a Bots siguen siendo `unattended` y nunca
  se inyectan en un turno del usuario.
- El servidor MCP (`native-code mcp serve`) conserva sus tools y añade `mode` a
  `threads_send` y `botThread`/`mode` a `bots_send`; los comandos CLI añaden
  acciones internas al mismo dispatch sin alterar el protocolo.

## Pruebas

- `crates/native-code-core/src/headless_cli.rs`: parseo de argumentos, `--`,
  timeouts, códigos 0/1/2/3/4, JSON estable, `run` de hilo y Bot con `--wait`,
  `status`, `stop`, `wait` con `events.wait` y timeout, `export` paginado con
  mensajes largos y ficheros Markdown/JSON temporales, `automations run` con
  espera, fallo y timeout y `thread-notes` (`list`/`add`/`update`/`delete`)
  con flags y posicionales, todo con un cliente mock en memoria.
- `crates/native-code-core/src/external_bridge/tests.rs`: validación de
  `automations.read` / `automations.run` (id obligatorio, sin campos extra) y
  de `sessions.notes.*` / tools `thread_notes_list`/`thread_notes_add`.
- `crates/native-code-gpui/src/shell/external_commands/tests.rs`: dispatch real
  de `automations.read`/`automations.run` en la app (id ausente rechazado antes
  de mutar, id inexistente devuelve «Automation not found») y `busy` en
  `bots.list`.
