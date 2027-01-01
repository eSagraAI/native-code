# MCP en Native Code: capa de control y servidor externo

Este documento cubre dos piezas distintas:

1. **La capa de control MCP propia de Native Code** (`mcp_registry.rs` +
   `control.rs`), que registra servidores en datos de la app y los inyecta de
   forma efímera en cada turno de cualquier harness (Claude, Codex, ACP, Pi,
   omp, OpenCode), sin escribir en las configs de las CLIs.
2. **El servidor MCP externo** (`native-code mcp serve`), que expone hilos y
   Bots de la app a clientes externos.

## Capa de control MCP (registro Native Code)

### Registro y modelo

- **Fuente de verdad**: `<datos>/mcp-servers.json` (versionado,
  `format: "native-code-mcp-registry"`, `version: 1`, `enabled` global,
  `lazyTools` global —ausente en ficheros antiguos equivale a `true`—). No se
  escribe en `.cursor/mcp.json`, configs de Claude/Codex ni similares. Los
  campos nuevos son aditivos y no suben `version`, así que instalaciones
  anteriores siguen leyendo el registro.
- **Servidor** (`McpServerDef`): `name` (slug `[a-z0-9][a-z0-9_-]*`, 1–64;
  prefijo `native_code_` reservado para los bridges internos), `enabled`,
  `description` opcional, `timeoutMs` opcional (1–600 s, por defecto 30 s),
  `toolLoading` opcional (`"lazy"` por defecto o `"eager"` para forzar carga
  directa en ese servidor) y transporte:
  - `stdio`: `command`, `args`, `env`, `cwd` opcional.
  - `http` (Streamable HTTP): `url` http/https sin credenciales en la URL,
    `headers` opcionales.
- **Secretos**: los valores de `env`/`headers` son referencias
  `vault:<id o nombre único>` (también inline, p. ej. `Bearer vault:token`).
  La validación **rechaza secretos literales** en claves sensibles
  (`Authorization`, `*token*`, `*key*`, `*secret*`, `*password*`, `cookie`).
  El valor se resuelve solo en ejecución contra `VaultService::peek`; nunca se
  guarda en claro en el JSON, la UI, los logs ni los prompts. La UI solo
  muestra las claves y las referencias, nunca los valores.
- **Validación estricta** de nombres, JSON, comando/URL, args/env/headers
  acotados, sin caracteres de control y sin duplicados.
- **CRUD y test** vía `app` access (Bots y Operator; CLI
  `native-code app ACTION --json JSON`):
  - `mcp.list {}` → `{enabled, servers:[metadatos sin valores], discovered:[...]}`.
  - `mcp.add {name, server, enabled?}` / `mcp.update {name, server, enabled?}`.
  - `mcp.remove {name}`.
  - `mcp.test {name}` → handshake real MCP.
  - `mcp.import {provider?, name?}` → importa configs de CLIs al registro.
- **Test/health real** en segundo plano (`mcp_registry::test_server`):
  handshake `initialize` + `notifications/initialized` + `tools/list` por
  stdio (proceso hijo con timeout, kill al terminar) o HTTP (JSON o SSE,
  cabecera `Mcp-Session-Id`), con timeout, latencia, nº de tools y error
  legible; el resultado se cachea en memoria por huella del servidor y se
  invalida al guardar el registro.
- **Importación desde CLIs** (`mcp::discover_raw` + `mcp_registry::from_raw`):
  lee Claude (`.claude.json`, `.mcp.json`), Codex (`config.toml`),
  Cursor, Claude Desktop, OpenCode, Pi y omp. Cada servidor descubierto se
  muestra en Settings con su origen (`CLI: Claude/Codex/…`) y puede importarse.
  Si una config trae un secreto literal, la importación lo mueve al Vault y
  guarda `vault:<id>`; si el Vault no está disponible, ese servidor se omite
  con un motivo legible (nunca se escribe el secreto en claro). Los valores con
  interpolación de entorno de la CLI (`${VAR}`, `{env:VAR}`) se omiten con
  aviso para añadirlos manualmente con referencia al Vault.

### Inyección efímera por turno

En cada turno (hilos normales y chats/subsessions de Bots pasan por
`runtime::run_turn`), `control::prepare_turn` compone:

- registro Native Code habilitado (si el toggle global está activo),
- los bridges internos `native_code_*` como hasta ahora (se añaden por el
  camino existente de cada harness),
- los servidores propios preexistentes de la CLI, deduplicados por nombre con
  precedencia determinista **Native Code primero**: si choca con un servidor
  del registro/bridge se omite el de la CLI y la colisión se muestra en
  Settings → MCP («From your CLIs») y en `mcp.list`.

`TurnControl` viaja en `Settings.control` con `#[serde(skip)]` (nunca se
persiste ni entra en transcripts). Los valores resueltos se pasan al proceso
hijo como variables de entorno efímeras y los payloads usan referencias
(`${VAR}` / `{env:VAR}`), de modo que los secretos no aparecen en `argv` ni en
ficheros de configuración. Los turnos `text_only` no reciben tools ni control.

| Harness | Mecanismo MCP por turno | Carga perezosa | Colisión con config propia de la CLI |
| --- | --- | --- | --- |
| Claude | `--strict-mcp-config` + `--mcp-config` con bridges + registro + servidores Claude no colisionantes | Nativa: ToolSearch diferido de Claude (los servidores se inyectan directos; no se usa gateway) | **Native Code gana**: el servidor CLI homónimo se omite del merge estricto |
| Codex | `-c mcp_servers.<name>.command/args/env_vars/cwd` y para HTTP `url` + `env_http_headers` | Nativa: tool_search de Codex (servidores directos) | **Native Code gana**: `-c` sobrescribe el mismo nombre de `config.toml` |
| ACP (Cursor, Grok, Mistral Vibe, etc.) | `mcpServers` en `session/new`, `session/load`, `session/resume` | **Gateway** `native_code_mcp` (salvo motores ACP personalizados, que reciben inyección directa) | El servidor Native Code se inyecta en la sesión; si el agente lee además su propio archivo con el mismo nombre, su configuración puede prevalecer (se avisa en Settings) |
| OpenCode v2 | `OPENCODE_CONFIG_CONTENT` inline (`mcp.servers`); con control activo cada hilo usa su propio `serve` (no el servicio compartido) | Nativa: Code Mode de OpenCode con `codemode: true` explícito en servidores lazy y `false` en eager; con `lazyTools:false` todos `false` | **Native Code gana**: el config inline tiene la máxima precedencia y reemplaza el objeto del mismo nombre |
| OpenCode v1 | `OPENCODE_CONFIG_CONTENT` inline (`mcp`); con control activo cada hilo usa su propio `serve` | **Gateway** `native_code_mcp` | Igual que v2 |
| Pi | Extensión temporal `-e <datos>/control/mcp/pi-<hash>/native-code-mcp.js` que llama `pi.registerMcpServer(name, config)` | **Gateway** `native_code_mcp` | `mcp.json` de Pi tiene prioridad sobre la extensión si coincide el nombre; Settings lo marca como colisión |
| omp | Plugin temporal `--plugin-dir <datos>/control/mcp/omp-<hash>/` con `package.json` + `.mcp.json` (`${VAR}`) | **Gateway** `native_code_mcp` | El `.omp/mcp.json` del proyecto o `~/.omp/agent/mcp.json` tiene prioridad si coincide el nombre; Settings lo marca como colisión |

Los bridges internos (`native_code_visual`, `native_code_app`,
`native_code_interact`, `native_code_browser`, `native_code_computer`,
`native_code_sandbox`, `native_code_vault`, `native_code_email`,
`native_code_web`, `native_code_connectors`) y los servidores directos de
Connectors siguen funcionando igual; el registro se añade encima sin romperlos.
`native_code_web` expone las tools nativas `web_docs`, `web_search` y
`web_fetch` (DuckDuckGo + lector HTTP integrado por defecto, sin clave) y no
sustituye a SearxNG ni Crawl4AI del registro, que siguen siendo servidores MCP
independientes; detalle en [`SEARCH.md`](SEARCH.md). Claude sigue recibiendo
`--strict-mcp-config --mcp-config {"mcpServers":{}}` en `text_only`.

### Carga perezosa y gateway MCP (`native_code_mcp`)

Por defecto `lazyTools` está activo y cada servidor del registro es `lazy`.
En los harnesses sin búsqueda nativa de herramientas (Pi, omp, ACP no custom y
OpenCode v1), los servidores lazy no se inyectan uno a uno: se sustituyen por
un único servidor MCP stdio, `native_code_mcp`, que expone solo dos meta-tools
compactas:

- `find_tools {query?, server?, limit?}`: busca por nombre/descripción/servidor
  y devuelve las coincidencias con su `inputSchema` (máx. 20, por defecto 8).
  Sin consulta ni servidor devuelve el índice de servidores y su número de
  tools. El catálogo upstream se consulta una vez y se cachea en el proceso
  del gateway (éxitos 5 min, errores 30 s).
- `call_tool {server?, tool, arguments?}`: invoca la tool real por el
  transporte del servidor; acepta `server`+`tool`, `server.tool` o
  `server/tool`, y un nombre suelto solo si es único entre servidores. El
  resultado del upstream se devuelve tal cual (incluidos `content` e
  `isError`); los fallos de transporte o de credencial se convierten en un
  resultado `isError:true` legible. Nunca imprime valores de credenciales.

El servidor directo `eager` sigue inyectándose como antes. La configuración
del gateway es content-addressed en
`<datos>/control/mcp/gateway-<hash>/config.json` y **nunca contiene secretos**:
solo nombres de variables de entorno generados por `control::bindings`
(`NATIVE_CODE_MCP_<SLUG>_ENV_<n>` / `..._HEADER_<n>`). El proceso hijo del
proveedor recibe esas variables con `control::apply_bindings` y el gateway las
resuelve al invocar cada servidor. El comando interno es
`native-code mcp-gateway --config <ruta>` (se despacha en `cli.rs` antes de
inicializar la GUI).

Reglas de selección y fallback:

- `lazyTools:false` o un servidor con `toolLoading:"eager"` desactiva/evita el
  gateway para ese servidor y restaura la inyección directa.
- Claude y Codex conservan su ToolSearch/tool_search nativo; OpenCode v2 usa
  Code Mode nativo (`codemode`), sin gateway.
- Si falta el ejecutable de Native Code, `data_dir`, o falla el staging del
  gateway, se inyectan todos los servidores directamente (mismo
  comportamiento anterior) y no se añade la sección de instrucciones del
  gateway.
- La sección compacta «Native Code MCP gateway» se añade a las instrucciones
  efectivas del turno solo cuando el gateway está activo.
- Los turnos `text_only` no reciben servidores ni control.

### Agentes en una máquina remota

Los servidores activos se ofrecen como `native_code_user_mcp`, con el mismo
gateway perezoso. Se arrancan en este PC y ni su configuración ni sus claves se
copian a la máquina; por eso ven los archivos de este PC.

### Settings → MCP

Rediseñado en el tema monocromo y sin listas pesadas:

- **MCP tools** (toggle global), **Load tools on demand** (toggle global de
  `lazyTools`, activo por defecto) y **Servers**: una fila por servidor con
  nombre, qué ejecuta (con sufijo `· on demand` si está diferido), salud del
  último test (`OK · N tools · latencia` / error, con clic para repetirlo) e
  interruptor. **Edit…** y **Remove** están en su menú **⋯**.
- **Formulario de alta/edición** (`Add server`): nombre, descripción,
  transporte (stdio/http), comando/args/env/cwd o URL/headers, selector
  **Tools** (`On demand` / `Always loaded` por servidor), toggle Enabled y
  ayuda con ejemplos Docker (`searxng`, `crawl4ai`) y `host.docker.internal`.
- **From your CLIs**: sección compacta con los servidores descubiertos en
  configs de CLIs, su origen y botones **Import** / **Import all**; los que
  chocan con el registro se marcan como colisión. Nada de overrides por Bot ni
  por hilo.

### Pruebas

- `crates/native-code-core/src/control.rs` (tests): payloads por harness con
  referencias de entorno y sin secretos en argv/config, colisiones, catálogo,
  staging content-addressed, `prepare_turn` con refs de Vault rotas.
- `crates/native-code-core/src/mcp_registry.rs` (tests): validación estricta,
  round-trip, rechazo de secretos literales, import desde configs crudas, CRUD
  `mcp.*`, **handshake real stdio** (servidor MCP de prueba implementado por el
  propio binario de test) y **HTTP local** (initialize/tools/list, sesión SSE).
- `crates/native-code-core/src/mcp_gateway.rs` (tests): config content-addressed
  sin secretos, resolución de bindings, entrega lazy/eager y fallback, meta-tools
  < 2,5 KB, y gateway extremo a extremo contra servidores MCP falsos por stdio
  (búsqueda, `inputSchema`, invocación por servidor/nombre único/ambiguo,
  `isError` passthrough, errores de credencial sin filtrar valores).
- `crates/native-code-core/src/context_audit.rs` (tests): auditoría de
  instrucciones/catálogo/modos de entrega, memoria/alma/diario de Bot, y
  `probe` real contra un servidor HTTP MCP falso para medir esquemas y ahorro
  frente al gateway.
- `crates/native-code-core/src/provider.rs`, `provider/acp.rs`,
  `provider/pi.rs` (tests): args/payload de Claude, Codex, ACP, Pi y omp con
  servidores del registro y colisión con la CLI; `opencode` cubierto por los
  payloads v1/v2 en `control.rs` y el test de `shared_service`.

---

### Auditoría de contexto

`native-code context audit --json '{...}'` (o `--data-dir/--cwd/--harness/
--bot-root/--probe`) informa de la composición de un turno sin abrir la GUI:
instrucciones base y efectivas, catálogo de skills, servidores activos
lazy/eager, modo de entrega por harness (`gateway`, `native_tool_search`,
`native_codemode` o `direct`) y, con `botRoot`, tamaños de alma/memoria/diario
y el ahorro de la deduplicación de memoria. Con `"probe":true` conecta a los
servidores habilitados y mide sus `tools/list` reales (tools, chars, tokens
estimados) frente al coste fijo de las dos meta-tools del gateway. Como el
proceso CLI no tiene el Vault desbloqueado, los servidores con referencias
`vault:` se listan en `unresolvedServers`, se contabilizan con transporte
placeholder para que el reparto lazy/eager y el modo de entrega reflejen el
registro real, y en `probe` se reportan `ok:false`; el resto se mide
igualmente. El estimador de tokens es una heurística local
(`context::estimate_tokens`, ~4 chars/token en ASCII con recargo para Unicode y
código denso), no un tokenizer del proveedor.

## Servidor MCP externo de Native Code

Native Code exposes a real [Model Context Protocol](https://modelcontextprotocol.io)
server so external clients — Claude Desktop, Cursor, T3 Code, other agents — can
use and manage **threads** (conversations) and **Bots** from outside the
app, the same way the in-app `native_code_app` MCP serves a Bot's own provider
process.

- **Entry point**: `native-code mcp serve` (stdio JSON-RPC, newline-delimited
  frames). It runs before any GUI initialization and never opens a window.
- **Target**: the **running** Native Code app, never a copy of the data. If the
  app is not open, every tool call fails with an actionable error.
- **Implementation**: `crates/native-code-core/src/external_bridge.rs` (grant
  server, client, validator, MCP stdio server), `headless_cli.rs` (CLI
  headless de conveniencia sobre el mismo grant server; ver [`CLI.md`](CLI.md))
  plus the app-side dispatch in
  `crates/native-code-gpui/src/shell/external_commands.rs` (threads, projects,
  worktrees, events, Automations) and `crates/native-code-gpui/src/bots/external.rs` (Bots).
  Business logic is reused from the existing app-access layer
  (`app_access`, `store::app_access`, `bot::api`, the Operator/Bot
  dispatchers); nothing is re-implemented against the database behind the app's
  back.

## Cómo se conecta (y qué tan seguro es)

1. Al arrancar, la app abre un servidor TCP **solo en loopback**
   (`127.0.0.1`, puerto efímero) y escribe un **grant file**
   `external-access.json` **junto a su base de datos** con
   `{"endpoint": "127.0.0.1:PORT", "token": "…"}`. El token es aleatorio en
   cada arranque; al cerrar, la app borra el grant solo si sigue siendo suyo.
   The grant is written atomically (unique temp file + rename) and a launch
   refuses to replace a grant whose loopback endpoint still accepts
   connections; a crashed instance leaves a dead endpoint that is replaced
   normally. Only one app process may own a data directory (single-instance
   guard in `crates/native-code-core/src/single_instance.rs`); a second launch
   focuses the existing window and exits without touching the grant or store.
   See [`ARCHITECTURE.md`](ARCHITECTURE.md#single-instance-per-data-directory).
2. Si el proceso hereda la credencial de un turno (`NATIVE_CODE_APP_ENDPOINT`,
   `NATIVE_CODE_APP_TOKEN` y `NATIVE_CODE_APP_SESSION`), la usa en lugar del
   grant: la app lo identifica como la sesión de ese turno, con su alcance y sin
   poder resolver sus propias peticiones, y si la credencial ya no vale falla sin
   volver al grant (ver [`INBOX.md`](INBOX.md)). Fuera de un turno, el servidor
   MCP descubre el grant, en este orden:
   - `--grant PATH` o la variable `NATIVE_CODE_MCP_GRANT` (ruta explícita),
   - `$NATIVE_CODE_DATA_DIR/external-access.json` (instancia de desarrollo),
   - el directorio de datos de desarrollo por defecto
     (`…/Native Code Development/external-access.json`),
   - el directorio de la app instalada
     (`…/ai.esagra.nativecode/external-access.json`).
     Prueba cada candidato con un `ping` autenticado y usa el primero que
     responda, así que reiniciar la app (que rota el token) no exige reiniciar
     el cliente.
3. Cada llamada viaja por el **mismo protocolo de una línea JSON** que usan los
   bridges internos (`bot::bridge`): petición `{token, requestId, action,
   input}` → respuesta `{ok, result|error, requestId}`, con comparación del
   token en tiempo constante, límites de tamaño (1 MiB de petición, 4 MiB de
   respuesta) y timeouts. Las llamadas hechas con el grant llegan a la app como
   **sesión 0**, que ningún hilo ni chat de Bot tiene nunca, así que los recibos
   de idempotencia no colisionan con los de un Operator o un Bot; las hechas
   con la credencial de un turno llegan como esa sesión.

**Modelo de confianza.** El grant file es la capacidad: vive en el directorio de
datos del usuario (permisos `0600` en Unix; ACL de perfil de usuario en
Windows), de modo que leerlo exige el mismo acceso que leer la base de datos de
sesiones directamente. No hay escalada de privilegios respecto a lo que el
propio usuario ya puede hacer. El token **nunca se imprime ni se registra**;
los errores no lo devuelven. Para desactivar el acceso externo por completo,
arranca la app con `NATIVE_CODE_DISABLE_EXTERNAL_ACCESS=1`: no se abre el
servidor ni se escribe el grant.

**Aislamiento.** El cliente externo actúa con nivel de usuario (sus proyectos,
sus hilos, sus Bots). Los Bots conservan sus propios límites: sus procesos
provider siguen autorizándose por su capability de sesión y por los proyectos
asignados, igual que antes. Las acciones `bots.*` solo pueden asignar a un Bot
proyectos que la app conoce (abiertos o con hilos); un proyecto nuevo se abre
primero en la app.

## Configuración del cliente

El servidor es stdio: el cliente arranca `native-code mcp serve` como proceso
hijo y habla JSON-RPC por sus pipes. Ejemplo `mcpServers` (Claude Desktop,
Cursor, T3 Code y cualquier cliente compatible):

```json
{
  "mcpServers": {
    "native-code": {
      "command": "C:\\Users\\<tu-usuario>\\...\\native-code.exe",
      "args": ["mcp", "serve"]
    }
  }
}
```

- Usa la ruta absoluta al **mismo binario** con el que arrancas la app
  (desarrollo: `target/native-dev/native-code.exe`; instalado: el de la app).
- Si la app corre con un directorio de datos aislado
  (`NATIVE_CODE_DATA_DIR=…`), pasa la misma variable al servidor o usa
  `"args": ["mcp", "serve", "--grant", "C:\\ruta\\al\\external-access.json"]`.
- `native-code mcp help` imprime el uso. stdout lleva **solo** tramas MCP;
  cualquier diagnóstico va a stderr.

Verificación rápida a mano (PowerShell): arranca el servidor, escribe
`{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}` en su stdin y
deberías recibir `serverInfo.name = "native_code"`.

## CLI headless

Sobre el mismo grant server y protocolo, `native-code` expone comandos de
conveniencia para scripts y CI: `run` (hilo o Bot), `wait`, `status`, `stop`,
`export` (Markdown/JSON) y `automations run`. Reutilizan las acciones
`threads_*`/`bots_*`/`events.wait` y añaden `automations.read` /
`automations.run` al dispatch externo; no abren listeners nuevos ni cambian las
tools MCP. Salida JSON estable con `--json`, códigos 0/1/2/3 y 4 si la app no
está abierta. Detalles y ejemplos en [`CLI.md`](CLI.md).

## Tools

Salidas compactas en JSON (contenido `text`). Los errores llegan como
`isError: true` con un mensaje accionable. Las tools mutadoras aceptan un
`requestId` opcional: **reintenta una mutación incierta con el mismo
`requestId` y los mismos argumentos**; la app deduplica por recibos durables.

### Proyectos y worktrees

| Tool | Entrada | Qué hace |
| --- | --- | --- |
| `projects_list` | — | Proyectos conocidos (abiertos o con hilos) con nº de hilos y si están abiertos. Usa estos paths como `project`. |
| `worktrees_list` | `{project}` | Worktrees y ramas git del proyecto. |

### Hilos (threads)

| Tool | Entrada | Qué hace |
| --- | --- | --- |
| `threads_list` | `{project?, includeArchived?}` | Lista hilos. Excluye los chats de Bot (se leen con `bots_chat`) y los archivados salvo `includeArchived`. Cada hilo trae `busy`, `hasDraft`, `archived`, `hidden` y `bot` (dueño). |
| `threads_read` | `{sessionId, before?, limit?, maxChars?, charOffset?}` | Transcript en exchanges de prosa con estado. Pagina con `nextBefore`→`before` y `nextCharOffset`→`charOffset`. |
| `threads_create` | `{project, prompt, title?, harness?, model?, modelSettings?, effort?, runtimeMode?, workspaceMode?, worktreeBase?, worktreeCwd?, draft?, notifyOnComplete?, requestId?}` | Crea un hilo en un directorio de proyecto existente. `workspaceMode` es `current` o `worktree`. `draft:true` guarda el prompt como borrador sin enviar. `notifyOnComplete:true` emite una `notifications/message` cuando settle el primer turno. |
| `threads_send` | `{sessionId, prompt, mode?, requestId?}` | Envía un mensaje al hilo. `mode` (`auto` por defecto, `steer`, `queue`): con el turno activo y un harness que admita steering lo inyecta; si no, lo encola en la cola durable (nunca falla por busy ni lo duplica). Devuelve `status` (`queued`/`steered`/`delivered`), `messageId`, `duplicate` y `steerUnavailable?`. Un borrador sin enviar se conserva y sigue rechazando el envío. |
| `threads_stop` | `{sessionId, requestId?}` | Detiene el turno en curso. |
| `threads_archive` | `{sessionId, requestId?}` | Archiva (detiene el turno antes). |
| `threads_delete` | `{sessionId, requestId?}` | Borra el hilo y sus datos. Irreversible. |

 Los chats de los Bots **no** son hilos: las tools de hilos los rechazan con un
 error que apunta a las tools `bots_*`. `threads_send` y `bots_send` comparten
 la semántica de entrega de [`BOTS.md`](BOTS.md#steering-cola-y-entrega-entre-bots-e-hilos):
 `queued` espera turno, `steered` se une al turno activo, `delivered` queda
 aceptado en el transcript y `failed` conserva el error para reintentar; el
 mismo `requestId` con el mismo input reproduce el resultado sin duplicar.

### Bots

| Tool | Entrada | Qué hace |
| --- | --- | --- |
| `bots_list` | `{includeArchived?}` | Lista Bots con su configuración resumida. |
| `bots_read` | `{id}` | Lee un Bot. |
| `bots_create` | `{name?, mascot?, color?, projects?, heartbeatMinutes?, maxActiveSessions?, showStartedSessionsInSidebar?, useSidebarFolders?, subsessions?, requestId?}` | Crea un Bot. `mascot` es un id del reparto o `botijo:<forma>/<ojos>/<acabado>` con `~<ánimo>` opcional (ver [BOTS.md](BOTS.md#avatares)). `projects` solo admite rutas de proyecto válidas (hasta 20); omitido, el Bot nace **sin proyectos asignados** y trabaja en su propio workspace, como desde la interfaz (ver [BOTS.md](BOTS.md)); no hereda ninguno. `heartbeatMinutes` 0 (off) o 5–1440; `maxActiveSessions` 1–20. El id deriva del `requestId`: reintentar no duplica. |
| `bots_update` | `{id, …mismos campos…, requestId?}` | Actualiza solo los campos dados. |
| `bots_archive` / `bots_restore` | `{id, requestId?}` | Archiva (detiene turnos, heartbeats y sub-agentes; conserva archivos, memoria e historial) o restaura. |
| `bots_send` | `{id, text, botThread?, mode?, requestId?}` | Envía un mensaje de usuario al chat o hilo indicado del Bot; la respuesta llega asíncrona. `mode` es `queue` por defecto (`steer`/`auto` solo intenta unirse a un turno del mismo hilo cuando está permitido y nunca presta permisos de usuario a envíos `unattended`); devuelve `status`, `messageId`, `botThread` y `duplicate`. |
| `bots_chat` | `{id, before?, limit?, maxChars?, charOffset?}` | Lee la conversación del Bot, paginada como `threads_read`. |
| `bots_cards_list` | `{id, limit?}` | Tarjetas guardadas del chat del Bot, más nuevas primero. |
| `bots_cards_dismiss` | `{id, cardId, requestId?}` | Retira una tarjeta obsoleta sin borrar historial. |
| `bots_diary_read` | `{id, limit?}` | Últimas entradas del diario del Bot. |

### Needs you

| Tool | Entrada | Qué hace |
| --- | --- | --- |
| `inbox_list` | `{kind?, botId?, sessionId?, limit?}` | Todo lo que espera respuesta del usuario en hilos y Bots, con las acciones que este cliente puede tomar. |
| `inbox_resolve` | `{id, action, answers?, option?, requestId?}` | Resuelve un elemento. `deny`, `choose` y `dismiss` siempre; `allow` y `answer` solo con el ajuste **Let agents answer Needs you**. Los secretos solo los introduce el usuario. Ver [INBOX.md](INBOX.md). |

## Límites y comportamiento

- Las notas por hilo (`thread_notes_*`, `sessions.notes.*`, CLI
  `thread-notes` y el bloque `<thread_notes>`) se retiraron. Los ajustes
  antiguos `thread-notes:<sessionId>` quedan inertes en disco.
- `threads_read`/`bots_chat` devuelven hasta 3 exchanges por página
  (`maxChars` 200–6000 por mensaje, por defecto 1200); los mensajes largos se
  siguen con `charOffset`.
- `events.wait` (interno, lo usa `notifyOnComplete`) hace long-polling de hasta
  55 s por llamada; el servidor MCP reintenta hasta que llega el evento o la app
  cierra.
- Si la app no está abierta, no hay grant o el token rotó, la tool devuelve un
  error que lista las rutas buscadas y qué hacer («Open Native Code and try
  again»).
- Concurrencia: hasta 16 conexiones simultáneas al grant server, como los
  bridges internos.

## Solución de problemas

| Síntoma | Causa probable | Qué hacer |
| --- | --- | --- |
| `Native Code is not running (no external-access.json found)` | La app está cerrada o corre con otro directorio de datos | Abre la app; si usas `NATIVE_CODE_DATA_DIR`, pásala también al servidor o usa `--grant`. |
| `Native Code accepted no connection at: …` | Grant viejo (app cerrada sin limpiar) o acceso desactivado | Cierra y reabre la app; revisa que `NATIVE_CODE_DISABLE_EXTERNAL_ACCESS` no esté puesto. |
| `Request ID was already used with different input` | Reutilizaste un `requestId` con otros argumentos | Usa un `requestId` nuevo por mutación distinta. |
| La tool tarda ~60 s y falla | La app no respondió a tiempo | Reintenta con el mismo `requestId`; la app deduplica. |

## Pruebas

- Unitarias e integración del protocolo en
  `crates/native-code-core/src/external_bridge/tests.rs` (auth, framing,
  validate, mapeo tool→acción, máquina de estados de `events.wait`, stack
  completo MCP→TCP→app simulada).
- De la app real en `crates/native-code-gpui/src/shell/external_commands/tests.rs`
  (listar/leer/crear/enviar/parar/archivar/borrar hilos, gestión de Bots,
  rechazo de chats de Bot, idempotencia por `requestId`).
- End-to-end real con la app arrancada en datos aislados y un cliente MCP stdio
  de verdad: ver la sección correspondiente en [`VERIFICATION.md`](VERIFICATION.md).
