# Sandboxes en la nube

Native Code se conecta **directamente** a proveedores de sandboxes en la nube:
sin runtime local, sin servicio intermedio. Cada proveedor guarda su clave en
esta máquina, la app valida la conexión, y los agentes reciben herramientas
tipadas para crear máquinas, ejecutar comandos, mover ficheros y pararlas.

La UI vive en **Settings → Sandbox Providers**. Las herramientas se exponen por
turno (MCP `native_code_sandbox` y CLI `native-code sandbox …`) igual que el
navegador integrado, Computer Use o los artifacts.

## Proveedores soportados

| Proveedor | API (base por defecto) | Autenticación | Crear | Estado | Exec | Ficheros | Parar | Borrar | URL |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **Boat** | `https://boat.dev/api/v1` | `Authorization: Bearer` (`boat_…`/`bx_…`) | `POST /sandboxes` | `GET /sandboxes/{id}` | `POST /sandboxes/{id}/commands` | JSON `GET/PUT /sandboxes/{id}/files` | `POST /sandboxes/{id}/stop` | `DELETE` + `X-Ascii-Confirm-Delete` | `sandbox.url` o `GET /ports` |
| **Instabox** | `https://api.instabox.sh/v1` | `X-API-Key` (`ibk_…`) | `POST /machines` (`Idempotency-Key`) + polling `/operations/{id}` | `GET /machines/{id}` (listado paginado) | `POST /machines/{id}/exec` | raw `GET /files/content`, `PUT /files` | `POST /machines/{id}/stop` (`Idempotency-Key`) + polling | `DELETE /machines/{id}?now=true` (`Idempotency-Key` + `X-Confirm-Delete`) + polling | `GET /machines/{id}/ports` |
| **Agent37** | `https://api.agent37.com/v1` + `https://sandbox.agent37.app/v1` | `Bearer` (control) y `X-Agent37-Key` (sandbox) | `POST /instances` | `GET /instances/{id}` | `POST {sandbox}/instances/{id}/exec` | `GET/PUT https://{id}.agent37.app/v1/files/content` | `POST /instances/{id}/stop` | `DELETE /instances/{id}` | `https://{id}.agent37.app`, `https://{id}-{port}.agent37.app` |
| **E2B** | `https://api.e2b.app` + `https://sandbox.e2b.app` | `X-API-Key` + `X-Access-Token` de envd | `POST /v2/sandboxes` | `GET /sandboxes/{id}` | `POST /process.Process/Start` (Connect) | `GET/POST /files` (multipart) | `POST /sandboxes/{id}/pause` | `DELETE /sandboxes/{id}` | `https://{port}-{id}.{domain}` |
| **Daytona** | `https://app.daytona.io/api` | `Authorization: Bearer` | `POST /sandbox` | `GET /sandbox/{id}` | `POST {toolbox}/process/execute` | `GET {toolbox}/files/download`, `POST {toolbox}/files/upload-v2` | `POST /sandbox/{id}/stop` | `DELETE /sandbox/{id}` | `GET /sandbox/{id}/ports/{port}/preview-url` |
| **Runloop** | `https://api.runloop.ai` | `Authorization: Bearer` | `POST /v1/devboxes` | `GET /v1/devboxes/{id}` | `POST /v1/devboxes/{id}/execute` + polling | `POST …/read_file_contents`, `…/write_file_contents` (texto) | `POST /v1/devboxes/{id}/shutdown` | `shutdown` (no hay borrado aparte) | túneles/gateways (no por defecto) |

Todas las rutas se verificaron contra la documentación oficial y, cuando existe,
contra el OpenAPI publicado por el proveedor (Boat, Instabox, Daytona, Runloop) o
la referencia de envd de E2B.

### Detalles por proveedor

**Boat** (`docs.boat.dev/api/v1`). Los estados son
`init/provisioning/provisioned/cloning/ready/idle/running/archiving/archived/error/cancelled`.
Crear responde `202` con `sandbox.id`; el `environment` del cuerpo es el
equivalente al *template* en la UI. `commands` limita `timeoutSeconds` a 1–600 y
devuelve `exitCode/stdout/stderr/timedOut/*Truncated`. Leer/escribir ficheros
por JSON admite 5 MiB y rutas bajo `/home/user` o `/tmp`; para más tamaño hay
`/files/upload-url` y `/files/download-url`. El borrado exige la cabecera
`X-Ascii-Confirm-Delete` con el id exacto y es asíncrono (`202`).

**Instabox** (`instabox.sh/docs`). El API llama «machine» al sandbox: mismos
paths y campos (`machineId`, `machines:read`). Los POST/DELETE que mutan
(`POST /machines`, `POST /machines/{id}/stop` y `DELETE /machines/{id}`) exigen
`Idempotency-Key` (1–200 caracteres ASCII imprimibles, nueva por acción) y
responden `202` con una `Operation`; el adaptador sondea
`GET /v1/operations/{id}?wait=25s` hasta `succeeded`/`failed` y devuelve la
máquina de `operation.machine` o, si falta, `GET /machines/{machineId}`. El
borrado envía además `X-Confirm-Delete` con el id. `exec` acepta `cmd` (shell)
o `argv` y `timeoutSeconds` (1–600), y devuelve
`exitCode/stdout/stderr/timedOut/truncated`; no lleva `Idempotency-Key` porque
no es idempotente. Los ficheros se escriben con el cuerpo crudo
(`PUT /files?path=…&parents=true`, hasta 5 GiB) y se leen con
`GET /files/content?path=…`. El listado sigue `nextCursor`. El «template» de la
UI acepta un id de plantilla (`agent-browser`, `ci`, … o `id@version`) o un id
de snapshot (`sn_…` nuevo / `im_…` antiguo), que se envía como `snapshotId`.
Si Instabox rechaza una plantilla, el error lista las plantillas creables que
devuelve `GET /v1/templates` (sin asumir una lista fija) y dice cómo corregir
**Settings → Sandbox Providers**; **Validate** hace la misma comprobación para
el template guardado, salvo snapshots. Las URLs públicas existen solo tras
publicar un puerto (`POST /ports`); `sandbox_url` las lee y explica cómo
publicarlas. `stop`, `suspend`, `start` y `resume` son operaciones distintas.

**Agent37** (`agent37.com/docs`). Dos planos: control en `api.agent37.com`
(`Bearer`) y Sandbox API en `sandbox.agent37.app` (`X-Agent37-Key`) para `exec`,
que limita cada salida a 512 KB y devuelve `exit_code/stdout/stderr/truncated`.
Los ficheros viven en la URL de cada instancia y solo existen en las plantillas
de agente (`PUT/GET /v1/files/content?path=…`). El «Sandbox host» del formulario
permite apuntar a un proxy propio; es también lo que usan las pruebas.

**E2B** (`e2b.dev/docs`). El control es REST puro (`X-API-Key`): crear con
`templateID`, listar en `/v2/sandboxes`, pausar y borrar. `exec` y los ficheros
pasan por **envd**, el agente dentro del sandbox: `sandbox.e2b.app` con las
cabeceras `E2b-Sandbox-Id` y `E2b-Sandbox-Port: 49983`, autenticado con el
`envdAccessToken` que devuelve crear/consultar (no con la clave del proyecto).
`exec` usa el protocolo **Connect**: un marco de 5 bytes (flag + longitud
big-endian) seguido de JSON, y la respuesta se decodifica marco a marco; un
error final llega con HTTP 200 y se convierte en error accionable. Los ficheros
usan `GET/POST /files` (multipart con campo `file`). La URL de un puerto es
`https://{puerto}-{id}.{domain}` y el dominio se puede fijar en el formulario.

**Daytona** (`daytona.io/docs`). El control crea (`snapshot` = template),
lista con cursor, para, arranca y borra. Cada sandbox publica su
`toolboxProxyUrl`, que sirve `process/execute` (`{command, timeout}` →
`{exitCode, result}`) y los ficheros (`files/download`, `files/upload-v2`).
`state` usa `started/stopped/…`; el adaptador lo normaliza. La URL de preview se
pide por puerto.

**Runloop** (`docs.runloop.ai`). Los sandboxes son *devboxes*: crear con
`blueprint_name`, listar, consultar y `shutdown`. `execute` es asíncrono
(`command_id` UUIDv7 + `optimistic_timeout` ≤ 25 s) y el adaptador sondea
`/executions/{id}` hasta `completed` (o el timeout de la herramienta).
`read_file_contents` devuelve texto; `write_file_contents` escribe texto y los
binarios se escriben por `exec` en base64. No hay URL pública sin túnel: la
herramienta lo dice y enlaza la documentación.

## Configuración

1. **Settings → Sandbox Providers**.
2. Elige un proveedor, pega la **API key** y ajusta, si hace falta, la **Base
   URL**, el **Sandbox host** (solo E2B y Agent37), el **template** por defecto y
   la región/dominio.
3. **Connect** guarda la conexión y **valida** contra el proveedor con una
   llamada autenticada barata (listar); en Instabox también comprueba que el
   template guardado sea creable (los snapshots `sn_…`/`im_…` se aceptan como
   tales). El resultado aparece en la página.
4. **Validate** repite la comprobación; **Disconnect** borra la clave del disco.
5. Con la conexión activa: **New sandbox**, **Refresh**, **Stop**, **Delete** y
   **Copy URL** por sandbox.

El interruptor **Cloud sandbox tools** de la misma página decide si los turnos
reciben las herramientas; los hilos y Bots pueden desactivarlas por su cuenta en
**Settings → Computer Use → Thread and Bot access**.

### Dónde se guardan las claves

`<datos de la app>/sandbox/providers.json`, escrito de forma atómica y con modo
`0600` en Unix (en Windows hereda las ACL del perfil). El fichero contiene las
claves en claro: es el mismo modelo que el resto de credenciales locales de la
app. Las vistas de UI, los errores y las herramientas nunca incluyen la clave:
solo si existe y sus últimos cuatro caracteres. Los errores HTTP se limpian con
`SandboxError::scrub` antes de mostrarse.

## Entorno del hilo

El composer tiene un selector **Environment** (junto a Model y Access) que fija
dónde trabajan las herramientas de sandbox de ese hilo:

- **Local default**: sin sandbox asociado; cada herramienta exige `provider` e
  `id`.
- **Boat · api-debug**: el sandbox queda asociado al hilo y `sandbox_exec`,
  `sandbox_status`, `sandbox_upload`, `sandbox_download`, `sandbox_url`,
  `sandbox_stop` y `sandbox_delete` usan su id cuando la llamada lo omite. Un
  `id` explícito siempre gana.

El selector solo aparece cuando la capacidad **Cloud sandboxes** está activa y
hay algún proveedor conectado, o cuando el hilo ya tiene un sandbox asociado
(para poder volver a Local). La visibilidad del selector consulta las
conexiones activas en cada pintado, así que conectar o desconectar un proveedor
en Settings se refleja al volver al hilo sin reabrirlo. La lista se lee de los
proveedores conectados en segundo plano y se cachea 60 s; **Refresh sandboxes**
la vuelve a pedir. Si un proveedor falla, el menú muestra su error sin ocultar
los demás.

El sandbox asociado vive en los ajustes del hilo (`agent:{id}`), no en la
configuración del proveedor: sobrevive reinicios y no toca las claves. Si el
proveedor se desconecta, las herramientas responden con su error accionable en
vez de usar un id muerto.

## Herramientas para agentes

MCP `native_code_sandbox` (Claude Code/Codex/ACP) y CLI equivalente. Prefijo
`sandbox_` opcional en la CLI. Con un sandbox asociado al hilo, `id` es opcional
en las siete herramientas que actúan sobre uno.

| Herramienta | Argumentos | Salida |
| --- | --- | --- |
| `sandbox_docs` | — | La guía completa |
| `sandbox_providers` | — | `providers[]` con `connected`, `enabled`, `baseUrl`, `template`, `docs` |
| `sandbox_list` | `provider?`, `limit?` | `sandboxes[]` compactos + `errors[]` por proveedor |
| `sandbox_create` | `provider`, `template?`, `name?`, `timeout?` | `created` con id y estado |
| `sandbox_status` | `provider`, `id` | `sandbox` |
| `sandbox_exec` | `provider`, `id`, `command`, `timeout?` | `exit`, `stdout`, `stderr`, `truncated` |
| `sandbox_upload` | `provider`, `id`, `path`, `content?`/`contentBase64?`, `encoding?` | `bytes` |
| `sandbox_download` | `provider`, `id`, `path`, `encoding?`, `maxBytes?` | `bytes`, `content` o `contentBase64`, `truncated` |
| `sandbox_url` | `provider`, `id`, `port?` | `url` |
| `sandbox_stop` | `provider`, `id` | `stopped` |
| `sandbox_delete` | `provider`, `id` | `deleted` (marcada como destructiva) |

Límites de las herramientas: comando ≤ 64 KiB, `contentBase64` ≤ 1 MiB,
descarga por defecto 256 KiB (máximo 1 MiB), 12 000 caracteres por flujo de
salida (con `truncated: true`), timeout de comando 1–600 s. El servicio rechaza
escrituras mayores de 8 MiB.

### CLI y MCP

```bash
native-code sandbox docs
native-code sandbox providers
native-code sandbox list --json '{}'
native-code sandbox create  --json '{"provider":"e2b","template":"base"}'
native-code sandbox exec    --json '{"provider":"e2b","id":"…","command":"uname -a"}'
native-code sandbox upload  --json '{"provider":"boat","id":"…","path":"/home/user/a.txt","content":"hola"}'
native-code sandbox-mcp     # MCP stdio (lo lanza el proveedor)
```

Dentro de un turno, el binario del proveedor recibe
`NATIVE_CODE_SANDBOX_ENDPOINT/TOKEN/SESSION/EXECUTABLE`, un token por turno
sobre loopback que solo sirve para esa sesión. Si se ejecuta `native-code
sandbox …` desde una terminal sin esas variables, el mismo binario abre las
conexiones locales de Settings (`<datos>/sandbox/providers.json`) y ejecuta la
herramienta directamente. Nunca se imprimen esas variables ni las claves.

## Seguridad

- Las herramientas no piden claves en el chat: si falta un proveedor, el error
  dice que se conecte en Settings.
- `sandbox_delete` es destructiva y está marcada como tal (`destructiveHint`).
- El puente por turno valida sesión, token y tamaño de marco antes de ejecutar
  nada; los argumentos deben ser un objeto JSON.
- Las salidas de `exec` son contenido del sandbox: si un comando imprime un
  secreto, se devuelve tal cual. No se inyectan credenciales de Native Code en
  los sandboxes.

## Límites conocidos

- **E2B**: `exec`/ficheros requieren `envdAccessToken`; un sandbox creado por
  otra vía y ya expirado no se puede abrir. Connect no se usa en streaming: se
  lee la respuesta completa (con tope de 8 MiB) y se decodifica.
- **Agent37**: los ficheros dependen de la plantilla de agente. En plantillas
  base, usa `sandbox_exec` con `base64` o SSH.
- **Daytona**: el toolbox se resuelve por sandbox en cada operación (una llamada
  extra a `GET /sandbox/{id}`).
- **Runloop**: no hay `delete` separado (se apaga el devbox); las lecturas de
  fichero son de texto y las escrituras binarias van por `exec`.
- **Instabox**: publicar un puerto es una acción aparte; la herramienta solo lee
  los puertos ya publicados. Crear, parar y borrar son operaciones asíncronas:
  el adaptador las sondea hasta 300 s (crear) o 180 s (parar/borrar); si expira
  el plazo, el error pide consultar el estado antes de reintentar para no crear
  un sandbox duplicado. `stop` sobre un sandbox pausado devuelve
  `409 operation_conflict`; las operaciones no se reintentan solas.
- **Boat**: el borrado es asíncrono; la UI lo confirma con el id exacto.
- Ninguna operación se reintenta automáticamente: un `exec` puede haber
  ejecutado ya algo. La app devuelve el error y deja decidir.

## Proveedores evaluados y no incluidos

Se revisaron también **Fly Machines**, **Modal**, **Cloudflare Sandboxes**,
**Blaxel**, **Vercel Sandbox**, **Morph**, **Freestyle** y **Northflank**. No
entran en esta pasada por una razón concreta, no por falta de catálogo:

- **Cloudflare Sandboxes** exige desplegar tu propio contenedor con su imagen;
  no hay una API de proveedor con credenciales que crear y ejecutar.
- **Modal** y **Vercel Sandbox** publican su creación/ejecución principalmente a
  través de SDK y *web endpoints* por sandbox, no de un REST estable de control
  con `exec` y ficheros equivalente al de los seis anteriores.
- **Fly Machines** sí tiene REST documentado (máquinas + `exec`), pero los
  ficheros solo existen vía shell; se deja para una segunda pasada.
- **Blaxel** documenta REST de sandboxes; falta verificar el ciclo completo de
  `exec` y ficheros con la misma profundidad antes de añadirlo.
- **Morph**, **Freestyle** y **Northflank** no ofrecían, en el momento de la
  revisión, una superficie REST verificable para crear + ejecutar + ficheros sin
  SDK propietario.

## Pruebas

`crates/native-code-core/src/sandbox/integration_tests.rs` habla con un servidor
HTTP local que implementa las respuestas documentadas de los seis proveedores
(incluidos los marcos Connect de E2B y el toolbox de Daytona). No se contacta
ningún proveedor ni se gasta cuota. Los tests cubren crear, listar, ejecutar,
leer/escribir ficheros, URL, parar, borrar, cabeceras de autenticación, cuerpos
de petición y errores 401 redactados. Para Instabox reproducen el fallo real:
`Idempotency-Key` distinta por acción en crear/parar/borrar, `X-Confirm-Delete`,
creación asíncrona `202` con polling de `GET /v1/operations/{id}?wait=25s`
(incluido el fallo de operación), paginación del listado, snapshots `sn_…`
enviados como `snapshotId` y errores de template con la lista de plantillas
creables de `GET /v1/templates`.

Comandos:

```bash
cargo test -p native-code-core --lib sandbox
cargo test -p native-code-gpui --profile native-dev sandbox
```

### Capturas

La página **Settings → Sandbox Providers** capturada en una instancia aislada
(`NATIVE_CODE_DATA_DIR=<tmp> --dev-data --cwd <repo>`), sin claves reales y con
los proveedores en estado «Not connected»:

| Tema | Archivo |
| --- | --- |
| Oscuro | [`screenshots/sandbox-dark.png`](screenshots/sandbox-dark.png) |
| Claro | [`screenshots/sandbox-light.png`](screenshots/sandbox-light.png) |

El selector **Environment** del composer, con el menú abierto y dos sandboxes de
prueba servidos por un mock local de Boat:

| Tema | Archivo |
| --- | --- |
| Oscuro | [`screenshots/sandbox-environment-dark.png`](screenshots/sandbox-environment-dark.png) |
| Claro | [`screenshots/sandbox-environment-light.png`](screenshots/sandbox-environment-light.png) |
