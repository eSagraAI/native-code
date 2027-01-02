# Arquitectura

> Documento vivo. Refleja el estado de la base importada. El rebranding interno
> (F0) está completado según el
> [`ADR 0007`](adr/0007-nomenclatura-y-datos-native-code.md) y la identidad
> visual (F1) está definida en [`BRANDING.md`](BRANDING.md); el plan de fases
> vive en [`ROADMAP.md`](ROADMAP.md).

## Principios

1. **Nativo primero**: la interfaz se dibuja con GPUI (GPU) y el motor es Rust.
   No hay webview de aplicación, React, Tauri ni Node en tiempo de ejecución.
   El único uso de `WebKit.framework` en macOS es el `WKWebView` aislado que
   muestra los documentos HTML generados por los Bots.
2. **Rendimiento percibido**: la E/S de proveedores, el parseo, el acceso a
   archivos y la persistencia se ejecutan fuera del hilo de UI.
3. **Procesamiento integrado**: el editor, los diagramas Mermaid, los visuales
   interactivos y el terminal se interpretan/renderizan en el propio proceso
   nativo, sin depender de servicios externos.
4. **Reutilizar los CLIs del usuario**: Native Code orquesta agentes ya
   instalados y autenticados (Claude Code, Codex, Cursor, etc.) reutilizando su
   login y sus IDs de conversación.

## Vista general

```
┌──────────────────────────────────────────────────────────────────────┐
│ crates/native-code-gpui  (binario de escritorio, GPUI)                  │
│  shell · workspace · composer · transcript · editor · terminal       │
│  markdown/mermaid · visuales · ajustes · notificaciones · móvil      │
└───────────────┬──────────────────────────────────────────────────────┘
                │ usa
┌───────────────▼──────────────────────────────────────────────────────┐
│ crates/native-code-core  (motor sin dependencia de UI)                  │
│  providers/transports · store SQLite · accounts · git/scm/worktrees  │
│  files/search/checkpoint/diff · inbox · remote SSH · mobile host     │
│  automations · orquestación · visual bridge · todos/notes/skills     │
│  email (IMAP/SMTP + caché SQLite) · vault                            │
└───────┬───────────────────────────┬──────────────────────────────────┘
        │                           │
┌───────▼────────┐          ┌───────▼──────────────┐
│ vendor/gpui-*  │          │ crates/mobile-link   │
│ GPUI 0.3.9     │          │ enlace móvil (TLS)   │
│ (parcheado)    │          └──────────────────────┘
└────────────────┘
```

## Crates y carpetas

| Ruta | Responsabilidad |
| --- | --- |
| `crates/native-code-core/` | Motor: transportes de proveedores, persistencia, cuentas, Git/archivos, conexiones remotas y servicios compartidos. Sin dependencia de GPUI ni Tauri. |
| `crates/native-code-gpui/` | Shell nativo GPUI: composer, transcript, editor, ajustes, terminal, visuales y UI de plataforma. Incluye el workspace Cargo raíz (`Cargo.toml` + `Cargo.lock`). |
| `crates/native-code-host/` | Host de máquinas remotas (macOS, Linux y Windows): sesiones, agentes y Bots que corren allí. Reutiliza `native-code-core`. Ver [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md) y el [ADR 0008](adr/0008-host-propio-para-maquinas-remotas.md). |
| `crates/native-code-cloud-protocol/` | Protocolo E2E del relay (X25519, HKDF-SHA256 y AES-256-GCM): handshake con clave fijada, frames de petición/respuesta cifrados, límites y API para host y escritorio. Ver [`CLOUD.md`](CLOUD.md) y el [ADR 0009](adr/0009-cuentas-propias-y-relay.md). |
| `services/relay/` | Servicio `nativecode-relay` (API de cuentas y máquinas + relay WebSocket opaco), con workspace Cargo y `Cargo.lock` propios; la app no lo compila. Ver [`CLOUD.md`](CLOUD.md) y [`services/relay/README.md`](../services/relay/README.md). |
| `crates/mobile-link/` | Transporte/encriptación del enlace con la app móvil; dependencia de `native-code-core`. |
| `vendor/gpui-pre/` | Framework GPUI (`gpui-pre` 0.3.9) con parches locales y guardas de dependencias. |
| `vendor/gpui-pre-apple/`, `-linux/`, `-windows/`, `-macos/` | Backends de plataforma de GPUI fijados a la misma instantánea de Zed. |
| `assets/branding/` | Identidad visual de Native Code: SVG fuente, iconos ICO/ICNS/PNG, plantilla de barra de menú y entitlements. |
| `crates/native-code-gpui/assets/` | Iconos, paletas, bundles JS embebidos (editor, formateo, arcade), ejemplos de visuales y sus licencias. |
| `scripts/` | `dev-native.mjs`, `build-native.mjs`, `bundle-native-macos.sh`, `package-native.mjs`, `native-installer.nsi`, `native-update-lib.mjs`, `version.mjs`, `update-key.mjs`, `release-native.mjs`, `perf/` y pruebas de scripts. |
| `scripts/editor-tools/` | Proyecto Node.js separado (npm ci propio) que regenera `native-editor.js`, `native-format.js`, `editor-palettes.json`, `settings-arcade.js` y `native-editor.LICENSE.txt`; su manifiesto `sources.lock.json` permite detectar deriva sin dependencias npm. |
| `scripts/gpui-fork/` | Instantánea upstream fijada (`upstream.lock.json`), parches locales (`patches/*.patch`), manifiesto `local.lock.json` y materializador `sync.mjs` del fork GPUI. |
| `docs/` | Documentación del proyecto, ADR, licencias y guías. |

## Workspace Cargo y build

- El workspace Cargo vive en `crates/native-code-gpui/Cargo.toml`:
  - `members = [".", "../native-code-cloud-protocol", "../native-code-core", "../native-code-host"]`
  - `crates/mobile-link` entra como dependencia de path de `native-code-core`.
  - El lockfile es `crates/native-code-gpui/Cargo.lock` (usar siempre `--locked`).
  - `services/relay` es un workspace Cargo aparte (su propio `Cargo.lock`), no
    un miembro de la app; depende por ruta de `crates/native-code-cloud-protocol`.
- `[patch.crates-io]` redirige `gpui-pre*` a `vendor/gpui-pre*`.
- Perfiles:
  - `native-dev`: hereda de `dev`, `debug = 0`, `incremental = false`,
    `opt-level = 1` para dependencias y para el binario. Es el perfil usado por
    `npm run dev`, `clippy` y las pruebas.
  - `release`: build optimizada que usan `npm run build` y el empaquetado.
- `crates/native-code-gpui/build.rs`:
  - Lee `package.json` (fuente única de versión), comprueba que coincide con
    `CARGO_PKG_VERSION` y expone `NATIVE_CODE_VERSION`; los endpoints y la
    clave pública del updater (`NATIVE_CODE_UPDATER_ENDPOINT`,
    `NATIVE_CODE_UPDATER_PUBKEY`) se leen en tiempo de compilación y sin clave
    el updater queda desactivado.
  - En Windows incrusta `assets/branding/icon.ico` (9 resoluciones) y un
    recurso `VERSIONINFO` (producto, descripción, versión y copyright) como
    recursos del ejecutable.
  - Ejecuta `dependency_guard::check`, que rechaza cualquier aparición de
    `zed-scap` (captura de pantalla) en el lockfile.
- `vendor/gpui-pre/build.rs` rechaza la feature `screen-capture` antes de
  compilar su implementación.

## Cuentas y relay en la nube

- **Identidad** con Zitadel en `https://auth.nativecode.zeryn.pro` (cliente
  público de escritorio con PKCE; tokens en el Vault local) y **relay** Rust en
  `https://relay.nativecode.zeryn.pro` detrás de Traefik, decidido en el
  [ADR 0009](adr/0009-cuentas-propias-y-relay.md) y detallado en
  [`CLOUD.md`](CLOUD.md).
- **Servicio**: `services/relay` (`nativecode-relay`), binario axum/tokio con
  Postgres, descubrimiento OIDC/JWKS con caché, API `/v1/health`, `/v1/me`,
  `/v1/machines` y sockets `/v1/relay/machine` y `/v1/relay/client`. El relay
  reenvía frames sin interpretarlos.
- **Túnel E2E**: `crates/native-code-cloud-protocol` con X25519 estático del
  host fijado por el escritorio, efímero del escritorio, HKDF-SHA256 y
  AES-256-GCM por frame con AAD de dirección e id. El relay no ve el contenido.
- **Límites y operación**: 20 MiB por mensaje WebSocket, 64 conexiones por
  cuenta, cola saliente acotada, ping de 25 s, migración automática y Dockerfile
  multi-stage no root. Ver [`CLOUD.md`](CLOUD.md) y
  [`services/relay/README.md`](../services/relay/README.md).
- **Pendiente de la fase 3**: conectar el host y el escritorio a los sockets del
  relay; la identidad/onboarding en la app va en otro hilo. El acceso remoto
  activo sigue siendo el túnel SSH de [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md).

## Instalador y auto-update propio (F5)

- **Empaquetado Windows:** `scripts/package-native.mjs` renderiza
  `scripts/native-installer.nsi` y ejecuta `makensis`; genera
  `NativeCode_<versión>_x64-setup.exe` (instalación por usuario en
  `%LOCALAPPDATA%\Programs\Native Code`, accesos directos, desinstalador y
  registro de versión, sin borrar datos salvo solicitud explícita). Firma
  Authenticode opcional con `signtool` si hay certificado en variables de
  entorno. El portable y los checksums los produce `scripts/release-native.mjs`.
- **Feed y claves propias:** `latest.json` es un feed JSON versionado con
  `schema`, `app_id`, `channel`, `version`, `notes`, `targets` (URL HTTPS,
  archivo, SHA-256, tamaño y firma) y firma superior sobre JSON canónico. La
  firma es Ed25519 en formato Minisign prehashed con una clave propia de Native
  Code; la pública se incrusta en el binario y la privada queda fuera del repo.
  `scripts/native-update-lib.mjs` implementa firma/verificación en Node con
  criptografía nativa y `crates/native-code-core/src/app_update` la verificación
  en Rust (`minisign-verify`, `sha2`, `semver`). Detalle en
  [`RELEASES.md`](RELEASES.md).
- **Updater:** `crates/native-code-core/src/app_update` descarga con progreso,
  verifica firma, SHA-256 y tamaño, guarda el paquete en un temporal y lo
  re-verifica antes de instalar. En Windows lanza el instalador NSIS con
  `/S /UPDATEPID=<pid> /D=<carpeta>` y la app se cierra para que el instalador
  intercambie el ejecutable con rollback y la relance. `native-code-gpui` expone
  el estado en Ajustes, comprueba al arrancar y cada 4 h, y además refresca en
  silencio al recuperar foco si el último check tiene más de 30 min (sin avisos
  molestos si falla). Cuando hay versión nueva muestra una tarjeta proactiva
  (`notifications/app_update.rs`, `AvailableUpdateNotice`) en la pila de avisos
  superior derecha con notas del feed, **Update now** con progreso real y
  **Later**, que persiste la versión descartada (`native-code.dismissedUpdate`)
  hasta la siguiente release o hasta que un check manual desde Ajustes confirme
  esa versión nueva. La misma
  entidad `Updater` alimenta Ajustes, la tarjeta y el aviso discreto del pie de
  la barra lateral; las builds sin instalación nativa no muestran tarjeta.
- **Releases:** `scripts/release-native.mjs` (`npm run release`) compila
  release con la clave pública, empaqueta, firma, calcula `SHA256SUMS.txt`,
  escribe `latest.json`, verifica con el ejemplo Rust `verify_native_update` y
  publica con `gh release create` (`--dry-run` omite solo la publicación). Los
  paquetes del host remoto se compilan en local con `scripts/package-host.sh`
  (macOS y Linux) y `scripts/package-host-windows.ps1` (Windows x64), y
  `npm run release` los toma de `dist/host` verificando su SHA-256.

## Motores personalizados y transporte OpenAI-compatible

- **Registro**: `crates/native-code-core/src/engines.rs` define el esquema
  versionado `<datos>/engines.json` (`version: 1`), la validación estricta
  (slug, campos por transporte, sin secretos literales), la resolución del
  binario ACP (PATH/directorios habituales o ruta absoluta), las referencias
  `vault:<entrada>` para `api_key`/`env`/`headers`, el parseo de `/models` y la
  detección concurrente de servidores locales (`127.0.0.1:11434` Ollama y
  `127.0.0.1:1234` LM Studio, timeout 450 ms). Los motores OpenAI-compatible
  admiten `headers` opcionales (hasta 32, nombres token HTTP, sin saltos de
  línea, sin cabeceras del transporte ni `Authorization` junto con `api_key`);
  los valores sensibles deben ser `vault:<entrada>` y se resuelven al construir
  cada petición con `Engine::resolved_headers()`, sin filtrar secretos en
  errores. `engines::initialize(root)` se llama una vez al abrir la base de
  datos; la UI de Settings y el onboarding usan `engines::load_at`/`save_at`
  sobre `SettingsContext::data_dir`.
- **Transporte**: `Request.settings.engine` (transport-only, `#[serde(skip)]`)
  lleva la configuración del motor al turno. Los motores ACP usan `Kind::Hermes`
  como transporte genérico y reutilizan `provider/acp.rs` con ramas
  `Request::custom_acp()` para omitir quirks de vendedores, no forzar modos no
  anunciados y aplicar permisos en el cliente; el pool en reposo incluye la
  huella del motor en su clave. Los motores OpenAI-compatible usan
  `provider/openai.rs`: `POST /chat/completions` en streaming SSE (texto,
  razonamiento y uso), respuestas JSON completas, cabeceras resueltas y errores
  explícitos para `tool_calls` o límites de tamaño. `Request.settings.history`
  (también transport-only) lleva los turnos previos mapeados por
  `Transcript::chat_history` (`user`/`assistant`, en orden, con tope de 256 KiB)
  y el transporte los envía tras el mensaje `system`; ya no se inyecta el
  resumen textual «Continue this conversation». El modelo configurado se usa por
  defecto y también se añade al catálogo de `/models`.
- **Catálogo y API**: `catalog::models_for_engine`, `catalog::launch_models_for`
  y `app_access::models_catalog_with_engines` exponen cada motor como harness
  `custom:<slug>` en `models.list`; `app_access::launch_settings_for` y
  `model_controls_for` validan modelos/effort sin depender de `Kind`. La UI
  (`pickers.rs`, `conversation.rs`, `runtime.rs`, `shell/*`, `bots/host.rs`)
  usa harness ids `String` para el picker y los comandos `sessions.start`,
  resolviendo el motor en el worker de lanzamiento. La UI de Settings →
  Providers (`settings/pages/providers.rs`) mantiene `CustomEnginesState` con
  formulario, prueba de conexión y detección local; los tests GPUI cubren el
  picker custom y el parsing del formulario.
- **Límites**: los motores custom no se ofrecen en proyectos remotos, móvil,
  automatizaciones/subsessions de Bots ni en compactación/rewind/btw; el
  transporte OpenAI-compatible es solo de chat (sin herramientas/MCP).

## Sidebar principal unificado

- El layout Focused organiza la navegación izquierda en dos regiones
  (`shell/layout.rs`): un **rail primario de iconos** de 52 px
  (`shell/icon_rail.rs`, `Shell::icon_rail`, ancho en
  `Shell::icon_rail_drawn_width`) y la **columna secundaria** centrada en
  Bots (el sidebar de siempre, `Workspace::sidebar_width`, 300 px por defecto
  en el layout Focused). El rail (52 px) solo existe fuera del layout clásico y
  lleva la marca arriba, los destinos reales como iconos (Bots/Hilos, Projects
  & threads, Search, Needs you, Inbox, Email, To-dos, Artifacts, Automations,
  Marketplace), dos anillos compactos de uso local —hoy/semana/mes derivados
  del usage ledger (`icon_rail::rail_usage_from`)—, el engranaje de Settings y
  el avatar vivo del Bot activo al pie, con tooltip, estado activo monocromo e
  insignias; Marketplace (`AppView::Marketplace`) y
  Projects & threads (`AppView::Projects`) viven también en la navegación del
  sidebar clásico, en el rail compacto colapsado, en el menú View, en el
  command palette y en atajo (`Ctrl/Cmd+Shift+M` y `Ctrl/Cmd+Shift+T`
  respectivamente); cada icono respeta los interruptores de
  `sidebar_options_menu_items`. La cabecera de la columna
  (`Shell::unified_sidebar_header` en `sidebar_list.rs`) apila dos filas: un
  campo de búsqueda redondeado (la misma `query` que filtra los Bots,
  compartida con el input clásico `classic_session_search`), el botón de filtro
  y el botón New; debajo, las pestañas **All / Unread** con subrayado fino y el
  botón Sidebar options en el extremo derecho (`Workspace::sidebar_unread_only`);
  «Unread» filtra `Bots::sidebar_rail` por Bots con respuestas sin ver
  (`Bots::bot_unread`) y el contador es `Shell::sidebar_unread_count`.
- `crates/native-code-gpui/src/shell/sidebar_list.rs` construye la navegación
  izquierda del layout Focused como una columna **solo de Bots**: Projects &
  threads ya no es una sección del sidebar, sino el destino de primer nivel
  `AppView::Projects`. El selector de proyecto de la cabecera y su
  `MenuTarget::Header` no existen en el layout Focused; las acciones del
  proyecto (New thread, Open project, Switch worktree, Theme colors, Background
  image) viven en el menú de cada tarjeta de proyecto (`MenuTarget::Project {
  rail: false }`).
- **La conversación del Bot es de primera clase** (`bots/mod.rs`,
  `conversation/bot.rs`): abrir un Bot (`Bots::open`, desde el dock, el
  rail, la tarjeta o el panel flotante) oculta antes el flotante si lo
  hubiera y aterriza en su chat del workspace; el historial se restaura
  completo tras reiniciar y `Bots::chat_pending` pinta avatar + nombre,
  skeletons mientras carga y «Try again» si falla, nunca un panel en blanco.
  Enviar desde el dock (`Shell::dock_send`) encola el mensaje con
  `Bots::dock_send` y la respuesta se lee allí, sin traer la ventana principal
  al frente. El trabajo de un Bot (chat propio,
  runs de hábitos y sesiones lanzadas) se reconoce con `Bots::owns_session`
  y queda fuera de `Shell::live_agents`: un Bot ocupado se lee en su estado
  (`bot_state`), nunca como «1 thread working»; la cabecera del chat añade un
  chip de estado (`bot-chat-status`). Cada Bot nace **sin proyectos** y con
  un **workspace propio** persistente en `<datos>/bots/<id>/workspace`
  (`bot::workspace`), creado on-demand: es el `cwd` de los chats nuevos y el
  proyecto por defecto de `sessions.*`/`folders.*`/`worktrees.*` cuando no hay
  proyectos (`Bot::project(None)`, `works_on` y `ensure_workspace`); los chats
  existentes conservan su cwd. Al abrir una instalación anterior, los datos de
  `<datos>/monos/` y las claves legacy (`mono-roster`, `monos`, `monoCard`,
  `monoSpawnedSessions`, `monoHabit`, `monoSessionCompletion`, `monoId`) se
  migran de forma idempotente a sus nombres actuales. El popover **Perfil del Bot**
  (`bots/profile.rs`, `bot-profile`) muestra avatar grande con estado,
  edita nombre y rol en vivo (`Bot.role`, `bots.*` lo acepta), lista
  proyectos con quitar, muestra la ruta del workspace con copiar/abrir
  (`bot-profile-workspace`), modelo/harness, memoria, actividad y acciones; se
  abre desde `bot-profile-button` en la barra superior del chat o desde el
  menú de la tarjeta. El chat vacío ofrece chips de sugerencias generados por
  sus proyectos o su workspace (`greeting_suggestions`) que rellenan y enfocan
  el composer.
- **Progreso, actividad en vivo y proactividad de Bots**
  (`crates/native-code-core/src/bot/proactivity.rs`,
  `crates/native-code-gpui/src/bots/proactive.rs`,
  `runtime.rs`, `transcript/progress.rs`,
  `transcript/activity_panel.rs`, `bots/panels.rs`): `Bot.proactivity`
  (`off`/`milestones`/`narrated`), `notes_per_turn` (1–5) y `quiet_hours`
  (`{from,to}` local, opcional) se persisten en el roster y en las plantillas
  portables y se editan en **Settings → Messages** del Bot. `chat.note`
  (app/MCP/CLI) valida la nota y la encola en el `NoteInbox` del turno, que el
  runtime escribe en el transcript (también las tardías al cerrar) como filas
  `bot-card` tipo `progress`. `TranscriptView` agrupa las notas del turno en
  `Body::Progress` (burbujas discretas plegables «N updates», con
  reduced-motion) y añade `Body::LiveStep`, una tarjeta viva del paso actual
  que se expande al panel de actividad. `Bots::post_note` aplica la política
  (apagado, tope, quiet hours en turnos no pedidos, runs programados);
  `bots/proactive.rs` añade mensajes breves con cooldown junto a las tarjetas
  de webhooks, eventos de app y runs de automatización (`bot-announce:` en
  `pending_reports`), y la app móvil presenta las notas como `notice`.
- **Delegación visible entre Bots** (`bots/delegation.rs`,
  `bot/delegation.rs`, `bots/cards.rs`): `bots.send {id|name, text,
  threadId?}` encola en el outbox del destino un mensaje interno con
  `MessageDelegation` y registra el hilo en la libreta `Bot.delegations` de
  ambos Bots (remitente/destinatario, texto, respuesta, estado
  `sent`/`working`/`replied`/`failed`, salto y timestamps). El transcript del
  destinatario recibe una tarjeta `bot-card` tipo `delegation` (`incoming`)
  con avatar/nombre del remitente y el remitente una tarjeta saliente con chip
  de estado y acceso para abrir el chat del otro Bot; al terminar el turno, la
  respuesta se enruta de vuelta con una tarjeta `delegation-reply` y un mensaje
  interno que despierta al remitente (`Bots::finish_delegation_turn`). Las
  respuestas automáticas llevan `is_reply` y no se re-delegan; las cadenas se
  acotan a `MAX_DELEGATION_HOPS = 4` y `Bots::sync_delegation_cards` reconcilia
  las tarjetas desde la libreta persistida sin entrar en bucles de dispatch
  (`dispatch_guard`).
- **Salas de Bots (Rooms)** (`crates/native-code-core/src/bot/room.rs`,
  `bots/rooms.rs`, `bots/mod.rs`, `bots/host.rs`, `bots/external.rs`):
  `BotGroup` se persiste en `Roster.groups` (id, nombre, avatar,
  `bot_ids` de 1–8 miembros no archivados, `lead_bot_id` opcional,
  `instructions` compartidas ≤4000 caracteres, `session_id` de transcript
  oculto, `created_at` y libreta `requests`). `Roster::normalize_groups`
  limpia miembros borrados/archivados y líderes huérfanos; las APIs
  `bots.groups.list/read/create/update/delete` (alias externo `bots.groups.*`
  y tools MCP `bots_groups_*`) validan y persisten con recibos idempotentes.
  `room::route_message` envía un mensaje sin `@` al líder (si no hay líder,
  aviso y el composer conserva el texto) y con `@Nombre`/`@slug`/id solo a los
  miembros mencionados, sin caer al líder ante menciones desconocidas. Cada
  destinatario recibe en su outbox un `Message` interno con `MessageRoom`
  (sala, miembros, instrucciones, `hop`); `Conversation::bot_dispatch` inyecta
  el prefijo `[Bot room: …]` y las instrucciones compartidas como contexto del
  turno, con los permisos/capas propios del Bot y su cola. El transcript de la
  sala vive en una sesión oculta (filas `user` + tarjetas `bot-card` tipo
  `room-message` con avatar/nombre/color del Bot, estado y respuesta);
  `Bots::finish_room_turn` atribuye la respuesta final sin disparar a otros
  Bots (`MAX_ROOM_HOPS = 4` acota cualquier hop y `reject_room_hop` rechaza
  los fuera de rango), `sync_room_cards` reconcilia tarjetas tras recargas y
  `stop_room_bot` detiene solo al Bot elegido. La vista de sala
  (`Bots::render_room`, `room-view`) comparte tokens monocromos con el chat,
  muestra streaming/estado por Bot leyendo su chat vivo, Stop por Bot, estado
  vacío con chips `@`, composer «Message room» y editor modal
  (`room-editor`) para crear/editar/eliminar con confirmación. El sidebar
  (`Bots::rooms_section`) pinta la sección **Rooms** junto a Pinned y las
  categorías, con filas focusables y teclado (`Enter`/`Space` abre,
  `F10`/clic derecho edita).
- La sección Bots usa `Bots::sidebar_rail` (`bots/mod.rs`), que lista el
  roster completo (no archivados) sin depender del proyecto activo; la
  asignación de proyectos de cada Bot sigue siendo dato interno de gestión.
  Acepta la query de la cabecera y el flag Unread para filtrar el roster por
  nombre, rol, categoría o respuestas sin ver. El colapso se persiste en
  `Workspace::sidebar_bots_collapsed`.
- **Fijados y categorías de Bots** (`crates/native-code-core/src/bot.rs`,
  `bot/api.rs`, `store/bots.rs`, `crates/native-code-gpui/src/bots/categories.rs`):
  `Bot.pinned` y `Bot.category` (id de categoría o `None`) se persisten en
  el roster existente; `Roster.categories` guarda categorías ordenadas
  (`BotCategory { id, name, collapsed }`). `Roster::load` normaliza datos
  antiguos (Bots sin `pinned`/`category`, referencias huérfanas) sin perder
  nada; cada Bot vive en 0 o 1 categoría. `bots.update`/`bots.create`
  aceptan `pinned` y `category` (id o nombre, `null` = Uncategorized),
  `bots.list`/`bots.read` exponen ambos, y se añaden
  `bots.categories.list/create/rename/delete/reorder` (alias `bots.*` en la
  API externa). La columna muestra **Pinned** arriba (si hay), cabeceras de
  categoría colapsables con contador (colapso persistido en el roster),
  Bots sin categoría directamente cuando no hay categorías o bajo
  **Uncategorized** al final cuando sí existen. El menú contextual de Bot
  (hover/pin, click derecho, `p`/`Enter`/`Space`/`F10`) ofrece Fijar/Quitar
  fijado, Mover a categoría ▸ (incluida Nueva categoría…), Renombrar/Eliminar
  categoría, perfil, fondo, archivar/restaurar y eliminar; el menú de
  categoría permite renombrar, reordenar, eliminar (sus Bots pasan a
  Uncategorized) y editar el nombre en línea.
- Los Bots son los protagonistas de la columna, al estilo Dot:
  `Bots::rail_hero` pinta al Bot fijado en una **tarjeta hero centrada de
  112 px** (radio 16, fondo grafito elevado) con avatar de 64 px, nombre
  y chip de rol; `Bots::rail_card` pinta el resto como **filas densas de
  56 px** con avatar a **38 px** (frente a la fila de 32 px y avatar de
  16 px del rail clásico, que sigue en `Bots::rail_row`), nombre en semibold,
  chip de rol truncado (`bot-rail-role-*`), fecha corta como «20 dic»
  (`Bots::short_date_label`) y una segunda línea con snippet limpio de la
  última conversación (`Bots::rail_preview`/`rail_subtitle` y
  `preview_text::plain_preview`, que quita markdown crudo y trunca con elipsis;
  los estados «Thinking…»/«Responding…»/«Needs your approval»/«Usage limit
  reached» mandan), el pin visible y la insignia de no leídos a la derecha; el
  hover intercambia la insignia por las acciones de pin y opciones, y la fila
  activa lleva superficie monocroma. Un punto de estado sobre el avatar solo
  aparece cuando el Bot piensa, trabaja o espera. Los estados vacíos son «No
  bots yet» / «No bots match».
- **Plantillas portables y biblioteca de skills** (`crates/native-code-core/src/bot/template.rs`,
  `crates/native-code-core/src/skills/library.rs`, `bots/template.rs`,
  `bots/skills.rs`, `settings/pages/skills.rs`): `bot::template` define un
  esquema JSON versionado (`native-code-bot-template` v1) con validación
  estricta y sin secretos, exporta Bot/equipo (SOUL, seeds curados, skills
  embebidas/referenciadas, hábitos pausados, settings de modelo/capacidades) y
  lo importa con preview detallado, dedupe/renombrado de conflictos y reemplazo
  solo con confirmación explícita. `skills::library` persiste definiciones
  versionadas en `<datos>/skills-library/index.json`, las materializa como
  `SKILL.md` para el descubrimiento existente (precedencia más baja, source
  `library`), importa con preview desde archivo/carpeta/catálogo, actualiza
  solo al cambiar la versión, desinstala y permite desactivar por Bot
  (`Bot.disabledSkills`), que filtra el picker y la expansión de `/name` en
  prompts. La UI vive en Settings → Skills, el perfil/Ajustes del Bot y el
  modal de importación de plantillas; acciones `bots.export_template`,
  `bots.import_template` y `skills.*` reutilizan el mismo servicio.
- **Chat de Bot estilo Dot** (`conversation/bot.rs`, `bots/panels.rs`,
  `transcript.rs`, `transcript/activity_panel.rs`, `bots/avatar.rs`,
  `theme.rs`): fondo plano `chat_surface` sin tarjetas de fondo y columna
  centrada; topbar minimalista con avatar/nombre del Bot (abre perfil), nuevo
  hilo, píldora de modelo, selector de effort, pin y toggle del panel de
  herramientas; línea meta por turno (`N pasos · Memory: N saved/forgotten ·
  duración`) que abre la actividad inline; separador **NEW** con el acento del
  Bot entre lo leído y lo no leído; respuestas del asistente en burbuja grafito
  sin borde con markdown 15 px/1.5; mensajes del usuario en burbuja sólida con
  `identity_bubble_fill` del color del Bot (oscurecido para AA; hilos normales
  usan el acento del tema); composer en píldora flotante con botón «+», avatar
  vivo, emoji, envío circular blanco y toolbar de modelo/effort/access/tools/
  Environment/medidor de contexto. Los avatares de las superficies
  principales son vivos (`bots/avatar.rs`): mapeo estado→animación
  (`AvatarMotion`/`animation_for`), mirada limitada y suavizada siguiendo el
  cursor (`gaze_offset`, `smooth_gaze`), reacción hover, transiciones de
  `done`/`error`/`blocked`, anillo pulsante en trabajo/no leídos, pausa con
  `reduce_motion` y reloj compartido solo con ventana activa y avatar visible.
- **Destino Projects & threads** (`crates/native-code-gpui/src/projects_threads.rs`,
  `shell/app_views.rs::open_projects`, `shell/icon_rail.rs`,
  `shell/project_rail.rs`, `shell/projects_view_tests.rs`):
  `AppView::Projects` es una página completa con una sola columna de lectura.
  La cabecera lleva el título, una frase con lo que está pasando (`headline`:
  hilos esperando, en marcha y total), `Open project` y `New thread`, un
  control segmentado **All / Running / Changes / Archived** con contadores (se
  ocultan a cero) y la búsqueda. Cada proyecto con hilos es una sección
  (`section`): logo de 40 px, nombre, número de hilos, ruta como rastro corto
  (`project_trail`, `~ › Workspace › Apps`; la ruta completa va en el tooltip),
  resumen en texto (`waiting`/`running`/`changed`), un botón de archivados,
  hilo nuevo y menú, sobre un degradado suave del color del proyecto. Cada hilo
  es una fila de 58 px: estado, título, última respuesta, modelo/effort, rama y
  hora; al pasar el ratón o enfocarla con el teclado, la hora deja sitio a
  archivar/restaurar (`Event::ThreadAction`) y al menú. Un proyecto largo enseña
  6 hilos más los activos, fijados o abiertos (`preview`) y `Show N more`. Los
  proyectos sin hilos activos no abren tarjeta: van en `quiet_projects`, un
  lateral en páginas anchas y una rejilla de fichas iguales en el resto.
  `Fit::of` decide márgenes, columnas de la fila (`Full`/`Compact`/`Minimal`) y
  lateral según el ancho medido de la página. La búsqueda resalta lo encontrado
  en títulos y respuestas y mira dentro de proyectos plegados.
  **Rendimiento**: la página filtrada (`Page`) solo se recalcula en `turn_page`
  cuando cambian el snapshot, el filtro, la búsqueda o las respuestas leídas;
  como las alturas son fijas, `near_viewport` construye únicamente las filas
  cercanas a la pantalla. **Teclado**: `/` o `Ctrl+F` buscan, `↑ ↓ Inicio Fin`
  recorren todos los hilos, `← →` cambian de filtro y `Esc` limpia búsqueda y
  filtro antes de salir de la página. Las transiciones (placa del filtro,
  plegado, cambio de página) respetan `reduce_motion`. Los estados vacíos
  tienen icono y acción real y el primer frame sin snapshot muestra un skeleton.
  Shell empuja el snapshot (`Shell::refresh_projects_view`/`projects_snapshot`,
  ahora con `effort`, `location`, `work_item` y `loaded`) con cada invalidación
  y `ProjectsThreads` emite eventos `OpenThread`, `NewThread`, `ProjectMenu`,
  `ThreadMenu`, `ThreadAction`, `ProjectCollapsed`, `OpenProject`,
  `RenameThread` y `DeleteThread`. El snapshot mira la aprobación pendiente
  antes que `busy`: un hilo que espera al usuario sale como `Needs input`.
  El menú contextual de hilo (`MenuTarget::ProjectThread`,
  `project_thread_menu_items`/`run_project_thread_menu`) ofrece Abrir, Abrir
  en ventana (`open_thread_popup`), Renombrar… (edición inline en la vista con
  `begin_rename`/`finish_rename` y `Shell::rename_session`), Parar
  (`stop_app_session`), Copiar ID/carpeta/enlace, Archivar o Restaurar y
  Borrar… con confirmación nativa (`confirm_delete_session`); archivar un hilo
  con trabajo activo (running/waiting, worktree o cambios sin confirmar) pasa
  por `confirm_archive_session`. `Shell::set_archived` centraliza el cambio de
  estado, refresca listas/contadores y muestra un toast `Undo`
  (`shell/notifications.rs::ArchiveUndo`, 6 s, con `occlude`). Las filas usan
  el contexto de teclado `ProjectsThreadRow` (`projects_threads::bind`:
  `F2` renombrar, `F10`/`ContextMenu` menú, `Supr`/`Retroceso` borrar
  confirmado; `Enter`/`Espacio` abren vía click de teclado de GPUI) y
  `MobileSessionMetadata.effort` (core, esquemas desktop y compartido) aporta
  el effort de hilos sin vista viva. El menú de proyecto añade
  `Collapse project` / `Expand project` (`toggle-collapsed`) y conserva nuevo
  hilo, abrir proyecto, worktree/ramas, tema, fondo, revelar, editor externo,
  notificaciones, archivar y borrar. La vista sigue siendo accesible por
  teclado (`tab_stop`, `aria_label`, `aria_selected`/`aria_expanded`),
  respeta reduced-motion y los dos temas monocromos, y se navega igual desde
  el rail Focused, el rail clásico y el menú de la app.
- **Tarjetas vivas de hilos lanzados** (`crates/native-code-gpui/src/transcript.rs`,
  `bots/cards.rs`, `shell/bots.rs`, `crates/native-code-core/src/bot/work.rs`):
  `sessions.start` (CLI `native-code app`, shell o herramienta MCP
  `native_code_app`) y `sessions.send` se reconocen con
  `bot::work::app_session_receipts`; `transcript::run_launches` deduplica
  la sesión dentro del turno y `rebuild_rows` dentro de la conversación: cada
  hilo tiene **una sola** tarjeta, en el turno que lo inició, y un steer o un
  `sessions.send` posterior la actualiza en su sitio en vez de añadir otra (el
  móvil sigue la misma regla en `mobile/transcript.rs::bot_turn` y
  `Bot::apply_thread_work` guarda un único `Launch` por sesión aunque la hayan
  usado varios hilos). El recibo se sustituye por una tarjeta
  `Body::Launch` (`cards::launch`) con cabecera «<Bot> started a thread»,
  título, proyecto, modelo/harness, estado y tiempo. Mientras la sesión está
  `working` pinta punto pulsante/spinner (estático con reduced-motion) y
  contador que avanza con un ticker de 1 s (`sync_launch_ticker`); al terminar
  muestra tick verde y duración; si falla, estado/error rojo. `LaunchView` se
  deriva de la sesión viva (`launch_view_for`/`launch_views`/
  `session_launch_views`), de su resumen persistido y de
  `Bot::Launch { started_at, completed_at, failed, error }` para sobrevivir
  recargas (`Bots::refresh_cards`, `apply_launch_views`,
  `Shell::refresh_launch_cards_for` y `bot_track_sessions`, que recarga los
  resúmenes ocultos al abrir el chat); `TranscriptView::set_launches` ignora
  actualizaciones idénticas (dedupe sin rebuild/notify). Clic o `Enter`/`Space`
  emite `CardAction { type: "session", sessionId }`: en un chat de Bot abre la
  vista de sesión del Bot y en el shell abre el hilo lanzado. Funciona igual
  en hilos de Bots y en transcripts normales/paneles que reutilizan
  `TranscriptView`.
- El layout clásico mantiene su sidebar por proyecto (`prepare_classic_sidebar_list`,
  `sidebar_session_ids`, `classic_session_card_at_depth`) con sus Pinned,
  Folders, colapso, renombrado en línea, arrastre a carpetas/paneles y la
  opción Compact view (`Workspace::compact_session_cards`, que ahora también
  compacta las tarjetas clásicas); la paridad móvil no se toca. El layout
  Focused ya no lista hilos en el sidebar: `sidebar_navigation_ids` conserva
  el stepping de teclado sobre los proyectos visibles (respetando proyectos
  colapsados y carpetas) y `ProjectsThreads` cubre la navegación completa por
  proyectos.

## Sidebar derecho y hub de herramientas

- El sidebar derecho del layout Focused (redondeado o boxy) se abre en un
  **hub** de herramientas descrito por un registro ordenado en
  `crates/native-code-gpui/src/hub.rs`: cada entrada declara icono, etiqueta,
  acción y disponibilidad. La vista solo dibuja entradas con un destino real;
  `RightPanel` la mantiene como vista inicial y expone el botón `Open Hub` en
  la esquina superior derecha para volver desde cualquier herramienta.
- Acciones conectadas hoy: **Browser** (navegador integrado en el propio
  sidebar derecho) y **Terminal** (terminal del panel, del dock o en pestaña
  según `terminal_placement`; oculta en proyectos remotos). Archivos, cambios,
  historial, hilos y ajustes del agente se abren desde los botones superiores y
  el sidebar principal, no desde el hub.
- El hub es el estado por defecto al abrir el sidebar derecho con el toggle o
  al arrancar con él abierto en el layout Focused, pero no se persiste como
  pestaña: los accesos directos existentes (stat de cambios, búsqueda de
  archivos, terminal) siguen abriendo su herramienta directamente, y el layout
  clásico conserva sus pestañas de sidebar sin hub. La vista de Bots usa su
  propio panel de overview y no pasa por el hub.

## Navegador integrado

- `crates/native-code-core/src/browser/` encapsula un motor Chromium-family
  (Edge/Chrome/Brave/Chromium instalado) lanzado en modo headless con un perfil
  aislado bajo `<datos>/browser/profile`. Un cliente WebSocket/CDP propio
  mantiene las pestañas, recibe el screencast JPEG del tab activo, gestiona
  descargas (`Browser.setDownloadBehavior allowAndName` + renombrado al nombre
  sugerido), subidas (`DOM.setFileInputFiles`), diálogos JS y persiste
  historial/marcadores en JSON.
- `crates/native-code-gpui/src/browser.rs` dibuja la superficie en la pestaña
  `Browser` del sidebar derecho: pestañas, barra de navegación, zoom,
  búsqueda en página, historial/marcadores/descargas, inspector, diálogos y la
  capa de anotación. Las anotaciones emiten `PanelEvent::Annotation` y el shell
  las adjunta al composer del hilo activo mediante
  `Conversation::attach_browser_annotation`.
- `crates/native-code-gpui/src/browser_pip.rs` implementa la tarjeta flotante
  en vivo sobre el chat (superficie de cristal compartida con `floating_pip.rs`,
  cabecera arrastrable con icono/título/subtítulo de host y pill de estado,
  asa de redimensión, acciones para abrir en el sidebar/reintentar y pie
  translúcido con la URL monoespaciada y acción rápida). El shell persiste su
  geometría en `Workspace` y la recorta a la ventana actual en cada frame; el
  motor referencia los visores (`Sidebar`, `Pip`, `Manual`) para que cerrar uno
  no corte el screencast del otro.
- `crates/native-code-core/src/browser_bridge.rs` expone por turno un servidor
  MCP stdio (`browser-mcp`) y un CLI (`native-code browser …`) que reenvían las
  tools al proceso de la app por un socket loopback con capacidad efímera. Los
  proveedores con MCP por turno (Claude, Codex, ACP) lo reciben inyectado; OMP,
  Pi, OpenCode y los ACP reanudados sin `mcpServers` en su petición de reanudación
  (Grok, fx) reciben una referencia breve al CLI.
- La comparativa de alternativas (WebView2, CDP+screencast, Edge visible,
  Playwright/DevTools MCP y el `browser_exec` de Hermes Agent), el esquema de
  tools, la seguridad y las limitaciones están en [`BROWSER.md`](BROWSER.md).

## Computer Use y capacidades unificadas (Windows)

- `crates/native-code-core/src/computer/` implementa Computer Use nativo sobre
  **Cua Driver 0.87.0** (MIT, verificado por SHA-256): descubrimiento/versión,
  `doctor --json`, instalación gestionada bajo `<datos>/computer/driver`,
  runtime privado `cua-driver mcp --direct` por stdio, modo de permisos
  `standard`/`bounded` con manifiesto generado, cliente MCP con timeouts,
  capturas acotadas en `<datos>/computer/screenshots` y stream de preview
  adaptativo con un único frame en memoria.
- `crates/native-code-core/src/computer_bridge.rs` expone por turno el servidor
  MCP stdio `computer-mcp` y el CLI `native-code computer …`, que reenvían al
  proceso de la app por el socket loopback estable del proceso (`TurnHub`,
  token por sesión y puerta de turno activo; el hook de fin de turno cierra el
  router/sesión solo si esa generación sigue siendo la dueña) e incluyen
  capturas como bloques `image`.
- `crates/native-code-core/src/capabilities.rs` define el modelo único de
  capacidades con override: Browser, Sandbox, Vault, Email y Connectors
  (`Inherit`/`On`/`Off` por hilo en el store y por Bot en `Bot.capabilities`),
  más los defaults globales (`browser_enabled`, `computer_use_enabled`, etc.).
  **Computer Use es global-only**: no tiene override por hilo ni por Bot; los
  campos `"computer"` de datos antiguos se ignoran al leer. El runtime
  (`runtime.rs`) resuelve hilo → Bot → global en cada turno para las demás
  capacidades y solo inyecta los bridges MCP/CLI y las instrucciones cuando la
  capacidad efectiva está activa; la misma resolución oculta
  `Open Browser`/pestaña `Browser` en el hub y en el panel del Bot.
- `crates/native-code-gpui/src/settings/pages/computer.rs` (Settings → Computer
  Use) concentra el toggle global, estado/doctor/instalación, modo de permisos,
  background-only, preview y los toggles globales restantes, sin listas de
  hilos ni Bots. El menú **Tools** del composer y el perfil del Bot conservan
  los switches de las capacidades con override (sin Computer Use).
- `crates/native-code-gpui/src/floating_pip.rs` comparte la carcasa de cristal
  y la geometría (`FloatingPipState`) entre `browser_pip.rs` y
  `computer_pip.rs`: radio 18 px, backdrop blur con el marcador nativo de
  popovers en macOS/Windows (opaco en claro), borde hairline con highlight
  interior y sombras en capas; tinte/glow de acento solo en vivo o al
  redimensionar. La cabecera de 40 px (chip de icono, título + subtítulo,
  pill semántica con punto animado y acciones fantasma con tooltip/foco), el
  marco de pantalla redondeado con scrims, los placeholders con acciones
  reales (reintentar/abrir en sidebar/settings), el fade del primer frame y el
  pie translúcido con acción rápida viven una sola vez aquí; el gesto de
  arrastre/resize lo sigue resolviendo `shell.rs` con los mismos eventos. El
  PiP de Computer Use muestra un stream casi continuo de la ventana/escritorio
  objetivo solo mientras está visible y hay un turno activo, sin robar foco.
- El detalle de versión/licencia/procedencia, límites de la “copia” en Windows,
  esquema de tools, seguridad y verificación está en
  [`COMPUTER_USE.md`](COMPUTER_USE.md).

## Dónde trabaja cada Bot

- `crates/native-code-core/src/desktops/` decide la pantalla de cada turno de un
  Bot y gestiona sus escritorios en Docker: `place.rs` (elección persistida y
  política pura), `turn.rs` (de qué Bot es el turno y si hay alguien delante),
  `router.rs` (`TurnRouter`: destino perezoso en la primera llamada, cola,
  auditoría), `service.rs` (contenedores, imagen, drivers, miniaturas),
  `docker.rs` (CLI tras el trait `Runner`, simulable), `lease.rs` (cola justa) y
  `audit.rs`.
- `computer_bridge::Server::start_routed` es el mismo bridge por turno de
  Computer Use con un `TurnRouter` delante. `ComputerService::start_remote`
  reutiliza el cliente MCP del driver sobre `docker exec -i`.
- `runtime.rs` recorta `browser`, `sandbox` y `computer` según el plan antes de
  crear los bridges. Los hilos del usuario no pasan por ahí.
- En GPUI, `desktop_view.rs` es la entidad global con el estado de Docker;
  `bots/workplace.rs` pinta la tarjeta, el icono de la cabecera y el de la
  lista; `settings/pages/desktops.rs` es la página global.
- Detalle, seguridad y límites: [`BOT_DESKTOPS.md`](BOT_DESKTOPS.md).

## Sandboxes en la nube

- `crates/native-code-core/src/sandbox/` es el motor: `types.rs` (registro de
  proveedores, estados normalizados, errores accionables), `config.rs`
  (`providers.json` atómico con `0600` en Unix, solo metadatos no secretos y
  lectura compatible de `api_key` legacy para migrarlo), `http.rs` (cliente
  `ureq` compartido, cuerpos acotados y redacción), `service.rs` (servicio
  global con una operación por método; guarda/lee la API key del Vault como
  entrada `Instabox API key` con tags `sandbox` y `provider:instabox`, migra
  `providers.json` legacy con escritura atómica y resuelve la key del Vault en
  memoria solo durante cada llamada HTTP) y `adapters/` (un adaptador por
  proveedor; hoy solo Instabox, validado contra su API real). Cada adaptador
  traduce sus rutas, estados y cuerpos documentados al modelo común.
- Las API keys de proveedores viven en el Vault cifrado (DPAPI), no en
  `providers.json`: `service.rs` crea/actualiza/borra la entrada por proveedor
  con `VaultService`, el campo vacío del formulario conserva la key y un Vault
  ausente, no listo o legacy con passphrase devuelve un error accionable. El
  arranque (`shell.rs`) inicializa `vault::init_global` antes que
  `sandbox::init_global` para que la migración de claves antiguas ocurra al
  cargar; el CLI local abre el Vault hermano `<datos>/vault` y lee las
  conexiones sin imprimir secretos.
- `crates/native-code-core/src/sandbox_bridge.rs` expone por turno el servidor
  MCP stdio `sandbox-mcp` y el CLI `native-code sandbox …`, con el mismo patrón
  de capability efímera que el navegador: un socket loopback, token por sesión,
  validación de tamaño y `sandbox_docs` como guía. El runtime arranca el bridge
  solo si la capacidad `Sandbox` está activa y hay servicio global.
- `crates/native-code-core/src/capabilities.rs` suma `Sandbox` al modelo único
  (override por hilo → Bot → global, `sandbox_enabled=true` por defecto). Los
  `provider.rs`/`acp.rs` inyectan el MCP o la referencia al CLI junto a las
  instrucciones del sistema.
- El composer gana un selector **Environment** (`ComposerMenu::Environment` en
  `conversation.rs`) que asocia un sandbox al hilo. La elección es
  `sandbox::Binding` dentro de `agent::Settings`, así que se guarda con
  `configure_agent` y se restaura con el resto de ajustes del hilo sin tocar
  `providers.json`. `SandboxService::list_all` alimenta el menú desde
  `background_executor` con caché de 60 s; el runtime pasa el binding a
  `sandbox_bridge::Server::start_with_default`, que rellena el `id` omitido en
  las ocho herramientas que actúan sobre un sandbox.
- `crates/native-code-gpui/src/settings/pages/sandbox.rs` (Settings → Sandbox
  Providers) dibuja la lista de proveedores con monograma y estado, el
  formulario de conexión (clave, base URL, sandbox host, template, región),
  validación, alta/baja de sandboxes, parada, borrado y copia de URL. Todo el
  trabajo de red corre en `background_executor`; la página no guarda la clave
  más allá del campo de entrada. El detalle de API, límites y seguridad está en
  [`SANDBOXES.md`](SANDBOXES.md).

## Vault cifrado nativo

- `crates/native-code-core/src/vault/` es el motor: `crypto.rs` (AES-256-GCM
  con nonce de 96 bits nuevo por escritura, cabecera ligada como AAD; clave
  maestra de 256 bits envuelta con DPAPI —`CryptProtectData`, solo Windows— o
  con passphrase maestra vía PBKDF2-HMAC-SHA256 de 600 000 iteraciones;
  zeroización con `zeroize`), `types.rs` (entradas con nombre, tipo, valor,
  notas, etiquetas, ámbito global/proyecto, timestamps y último uso; sobre JSON
  versionado `native-code-vault` v1 con migration hooks), `file.rs` (escritura
  atómica tmp+sync+rename, `0600` en Unix, detección de manipulación sin
  sobrescribir el fichero, y backup cifrado antes de migrar), `service.rs`
  (arranque listo: creación DPAPI si no hay vault y auto-desbloqueo de vaults
  DPAPI; migración legacy passphrase→DPAPI no destructiva; CRUD, búsqueda,
  generador, import/export de compatibilidad, handles de agente con TTL ligados
  a la sesión, y solicitudes de secreto bloqueantes que espera el worker del
  bridge hasta que el usuario responde en la tarjeta inline; sin auto-lock),
  `tools.rs`/`tool_spec.rs` (las tools `vault_*` y su guía).
- `crates/native-code-core/src/vault_bridge.rs` expone por turno el servidor
  MCP stdio `vault-mcp` y el CLI `native-code vault …` con el mismo patrón de
  capability efímera que sandbox (socket loopback, token `SHA-256(secreto:
  sesión)` en tiempo constante, tramas acotadas); **sin fallback local fuera de
  un turno**. Los agentes nunca reciben valores: `vault_request` devuelve un
  handle con caducidad y `vault_exec` inyecta el secreto como variable de
  entorno o fichero temporal en un comando y redacta el valor de la salida.
  Al caer el bridge se revocan los handles del turno.
- `crates/native-code-core/src/capabilities.rs` suma `Vault` al modelo único
  (override por hilo → Bot → global; **opt-in**: `vault_enabled=false` por
  defecto en `settings/preferences.rs`). El runtime (`runtime.rs`) arranca el
  bridge solo si la capacidad efectiva está activa, inyecta el entorno y el
  `cli_hint` para los transportes sin MCP por turno; `provider.rs`/`acp.rs`
  inyectan el MCP y las instrucciones como con los demás bridges.
- `crates/native-code-gpui/src/settings/pages/vault.rs` (Settings → Vault) se
  limita a estado compacto (Ready · DPAPI), búsqueda, alta directa
  nombre/tipo/valor enmascarado, lista sin valores, borrado con confirmación
  inline, toggle de tools, una tarjeta puntual de migración legacy y el grupo
  **Move your vault** (export e import cifrados con passphrase enmascarada,
  diálogos nativos, trabajo en segundo plano y confirmación previa al import).
  No expone bloqueo, passphrase maestra, auto-lock, TTL, handles, generador ni
  cambio de passphrase.
  `crates/native-code-gpui/src/conversation/interaction.rs` dibuja la tarjeta
  nativa inline de `vault_request` (y de las preguntas secretas de
  `ask_user`) anclada sobre el composer del hilo/Bot que la pidió: valor
  enmascarado guardado en el Vault o selección de una entrada existente,
  Denegar/Escape/timeout limpios, cola `1 of N` y handle de vuelta al agente
  sin valor. El detalle está en [`VAULT.md`](VAULT.md).
- El servicio global se inicializa en `shell.rs` bajo `<data dir>/vault`
  (`vault::init_global`) antes que sandbox/browser/computer, porque sandbox,
  email, connectors, webhooks e images guardan sus secretos en el Vault. El
  modelo de amenaza, el formato de fichero, los permisos y los límites están en
  [`VAULT.md`](VAULT.md).

## Cliente de correo nativo (Email)

- `crates/native-code-core/src/email/` es el motor: `types.rs` (cuentas, carpetas,
  mensajes, reglas, compose y el modelo de render `RenderDoc`), `account.rs`
  (autodetección por dominio —Gmail, Outlook, iCloud, Proton Bridge…— y fallback
  genérico `imap./smtp.<dominio>`), `imap_client.rs` (cliente IMAP sobre el crate
  `imap` + `native-tls`: TLS implícito, STARTTLS o TCP plano solo para tests,
  con timeouts; login, LIST, SELECT, UID FETCH de cabeceras/preview/cuerpo,
  STORE de flags, COPY, EXPUNGE/UID EXPUNGE y APPEND), `smtp_client.rs`
  (cliente SMTP sobre `lettre`: test de conexión, construcción de mensajes
  multipart/mixed+alternative con adjuntos y cabeceras de respuesta, envío),
  `mime.rs` (parseo MIME con `mailparse`: multipart, charsets,
  quoted-printable/base64, Content-ID, threading por References/In-Reply-To y
  asunto normalizado), `sanitize.rs` (sanitización HTML con `html5ever` desde
  allowlist: sin scripts/iframes/formularios/estilos/handlers, URLs solo
  http(s)/mailto/tel, imágenes remotas como placeholder bloqueado por defecto, y
  construcción del modelo de render), `store.rs` (caché SQLite propia en
  `<data dir>/email/email.db`: cuentas sin secretos, carpetas con
  UIDVALIDITY/UIDNEXT y contadores, mensajes con flags y cuerpos bajo demanda,
  adjuntos, reglas), `sync.rs` (sync incremental por UID con re-sync al cambiar
  UIDVALIDITY, refresco de flags, threading y aplicación de reglas),
  `rules.rs` (motor de reglas), `service.rs` (fachada `EmailService` global:
  credenciales en el vault —entradas `Email: <dirección>`— nunca en SQLite ni
  logs; sync, fetch de cuerpos bajo demanda, flags/mover/borrar, borradores con
  UID pendiente offline, envío SMTP con copia a Sent, descarga de adjuntos e
  imágenes remotas, reply/forward) y `tools.rs`/`tool_spec.rs` (las tools
  `email_*`, que **nunca envían correo**).
- `crates/native-code-core/src/email_bridge.rs` expone por turno el servidor
  MCP stdio `email-mcp` y el CLI `native-code email …` con el mismo patrón de
  capability efímera que vault (socket loopback, token SHA-256 por sesión,
  tramas acotadas); la capability `Email` es **opt-in** en `capabilities.rs`.
- `crates/native-code-gpui/src/email/` es la vista de 3 paneles (carpetas con
  contadores y vistas inteligentes, lista de mensajes, lectura con HTML
  sanitizado renderizado desde `RenderDoc`, toggle «Mostrar imágenes» y
  adjuntos descargables) más el panel de compose con confirmación explícita de
  envío; se integra como `AppView::Email` en el shell (rail, sidebar, tabs,
  menú View) con atajos j/k/r/a/f/e/#/s/u. `settings/pages/email.rs` añade
  Settings → Email (tarjetas de cuentas, formulario con autodetección, test de
  conexión y reglas). Toda llamada al core corre en `background_executor`.
- El servicio global se inicializa en `shell.rs` bajo `<data dir>/email`
  (`email::init_global`), junto a vault/sandbox/browser/computer. El detalle
  completo, los tests con servidores mock TCP y los límites están en
  [`EMAIL.md`](EMAIL.md).

## Generación de imágenes

- `crates/native-code-core/src/image/` es el motor: `config.rs` (configuración
  versionada `<datos>/images.json` con proveedor, modelo, override opcional de
  endpoint, límites `1–10` por turno y `1–4` por llamada y solo una referencia
  `vault:<entrada>`, rechazando claves literales), `providers.rs` (clientes HTTP
  bloqueantes con `ureq` y timeouts para OpenAI Images `/images/generations` y
  `/images/edits` multipart, OpenRouter `/chat/completions` con modalidad de
  imagen y Google Gemini `generateContent`; respuestas acotadas y errores
  accionables con la clave redactada), `service.rs` (`ImageService` global bajo
  `<datos>`, resolución de la entrada del Vault por id o nombre único,
  normalización PNG/JPEG/WebP con límites de 20 MiB, 8192 px y 40 MP, y guardado
  atómico en `<datos>/generated/img-<hash>.<ext>` con nombre estable por
  contenido), `tools.rs` (`generate_image`, `edit_image`; argumentos `prompt`,
  `size`, `n`, fuentes `image`/`artifact`, contador atómico por turno y salida
  JSON compacta con `id`, `path`, `url` local, MIME, dimensiones, proveedor,
  modelo y tamaño) y `tool_spec.rs` (schemas y guía `image_docs`).
- `crates/native-code-core/src/image_bridge.rs` expone por turno el servidor
  MCP stdio `image-mcp` (`native_code_image`) y el CLI `native-code image …`
  con el patrón de capability efímera (socket loopback, token SHA-256 por
  sesión, tramas acotadas y presupuesto del turno); solo se inyecta cuando
  `image::available()` (habilitado, con referencia de Vault y configuración
  válida). `runtime.rs` lo arranca para hilos y Bots; `provider.rs`,
  `provider/acp.rs` y `provider/perf_probes.rs` lo añaden a Claude, Codex y ACP,
  y los transportes sin MCP reciben `cli_hint`. `tool/presentation.rs`
  reconoce `generate_image`/`edit_image`/`image_docs` bajo cualquier prefijo
  MCP y el CLI de respaldo `native-code image generate|edit`.
- `crates/native-code-gpui/src/settings/pages/images.rs` añade **Settings →
  Images** (sección `Images` del rail): habilitación, proveedor, modelo por
  defecto, referencia de Vault, base URL opcional y límites; todo en el estilo
  monocromo con labels y roles accesibles. El servicio global se inicializa en
  `shell.rs` junto a vault/sandbox/email.
- `crates/native-code-gpui/src/transcript/tools/image.rs` dibuja la tarjeta
  premium de imagen en hilos y chats de Bot: estados loading/error/cancelled/ok,
  imagen decodificada en segundo plano, chips de proveedor/modelo/tamaño,
  duración, botones **Open** (visor nativo `ImageLightbox`) y **Download**
  (diálogo nativo con copia y feedback). Las filas de imagen no se pliegan con
  el trabajo del turno ni se ocultan en el panel de actividad del Bot. Detalle
  completo, CLI, límites y pruebas en [`IMAGES.md`](IMAGES.md).

## Búsqueda web y lectura de páginas

- `crates/native-code-core/src/web/` es el motor: `config.rs` (configuración
  versionada `<datos>/web.json` con proveedor de búsqueda y de lectura y una
  referencia `vault:<entrada>` por familia de API key, rechazando literales),
  `http.rs` (cliente `ureq` con política SSRF: bloquea loopback, redes
  privadas, link-local/metadata, CGNAT y rangos reservados; resuelve cada
  hostname con un resolver que rechaza direcciones no públicas antes de
  conectar; sigue redirecciones a mano revalidando cada salto, con máximo 8,
  sin proxies de entorno y sin reenviar credenciales entre orígenes; límites de
  8 s de conexión, 20 s por petición, 2 MiB en APIs y 4 MiB por página),
  `html.rs` (extracción HTML → Markdown con `html5ever` +
  `markup5ever_rcdom`: prefiere `<main>`/`<article>`, elimina scripts,
  estilos, formularios, navegación y embeds, resuelve enlaces solo a http(s) y
  no deja HTML crudo), `providers.rs` (adaptadores de búsqueda DuckDuckGo
  HTML/Lite con detección de challenge, Brave, Serper, Tavily, Exa REST, Exa
  MCP alojado sin clave con handshake `initialize`/`Mcp-Session-Id`/SSE,
  TinyFish y Firecrawl; lectores HTTP integrado, Firecrawl, Tavily Extract, Exa
  Contents, Exa MCP y Jina Reader; redacción de claves en todos los errores),
  `service.rs` (`WebService` global, resolución de Vault por id o nombre único
  en el momento de la tool en `Zeroizing<String>`, caché breve de 64 entradas
  y 5 minutos para `web_search` idénticas por proveedor/consulta/limit/offset/
  freshness que no guarda errores y se limpia al guardar Settings, probes de
  Settings para búsqueda y lectura), `tools.rs` (`web_search`, `web_fetch`;
  validación
  estricta de argumentos, override de proveedor por llamada sin repartir
  consultas, paginación por `offset`/`max_chars` y JSON compacto) y
  `tool_spec.rs` (schemas y guía `web_docs`).
- `crates/native-code-core/src/web_bridge.rs` expone por turno el servidor MCP
  stdio `web-mcp` (`native_code_web`) y el CLI `native-code web …` con el patrón
  de capability efímera (socket loopback, token SHA-256 por sesión, tramas
  acotadas); el entorno del hijo solo lleva endpoint/token/sesión/ejecutable,
  nunca API keys. `runtime.rs` lo arranca para hilos y Bots cuando
  `web::available()` y el turno no es `text_only`; `provider.rs`,
  `provider/acp.rs` y `provider/perf_probes.rs` lo añaden a Claude, Codex y ACP,
  y los transportes sin MCP reciben `cli_hint`. `tool/presentation.rs` reconoce
  `web_docs`/`web_search`/`web_fetch` bajo prefijos MCP y el CLI de respaldo
  `native-code web search|fetch`.
- `crates/native-code-gpui/src/settings/pages/web.rs` añade **Settings → Web**
  (sección `Web` del rail): proveedores de búsqueda y lectura con su modo de
  acceso y estado, referencia de Vault por proveedor, **Test** real en segundo
  plano, avisos con vuelta al proveedor gratuito y **Use free defaults**. El
  servicio global se inicializa en `shell.rs` junto a image/email/vault.
 - `crates/native-code-gpui/src/transcript/tools/web.rs` dibuja la tarjeta
   nativa de búsqueda y lectura en hilos y Bots: estados
   loading/error/cancelled/ok, chips de proveedor y recuento, resultados
   clicables que abren la URL en el navegador del sistema, vista previa de la
   página con `next_offset`, y sin plegarse con el trabajo del turno. Las
   búsquedas de un turno sin nada legible entre ellas se agrupan en una tarjeta
   plegada (`N web searches · M results`) con chips de consultas, dedupe de
   consultas iguales y estados running/failed/cancelled
   (`TranscriptView::web_search_groups`). Solo separa lo que se ve: prosa
   visible, una lectura de página, una imagen o un visual; jobs, razonamiento,
   otras herramientas y prosa plegada u oculta no. Repetir la misma consulta y
   página en el turno suma `×N` en la tarjeta que ya la tiene; al expandir conserva cada
   tarjeta con sus resultados y **Show N more results**. Detalle completo,
   proveedores, seguridad, CLI y pruebas en [`SEARCH.md`](SEARCH.md).

## Conectores (apps conectadas)

- `crates/native-code-core/src/connectors/` es el motor: `catalog.rs` (catálogo
  curado de apps con categoría, slug de Composio y soporte directo, más
  `RemoteApp` normalizado y mapeo de categorías de Composio), `catalog_cache.rs`
  (caché `catalog-cache.json` versionada con TTL 24 h, atómica y sin secretos),
  `types.rs` (vistas `AppView`/`AccountView`, preferencias de backend,
  `active_accounts`, acciones y descriptores MCP directos sin secretos),
  `direct.rs` (detección local testeable de GitHub `gh auth token`/entorno y
  Google Workspace OAuth/ADC/`uvx`), `http.rs` (transporte `ureq` acotado tras
  un trait mockeable), `composio.rs` (cliente REST v3.1 aislado: catálogo
  paginado `GET /toolkits?limit=1000&cursor`, connected_accounts, Connect Link
  por sesión de tool-router con `alias`, búsqueda y ejecución de tools),
  `service.rs` (`ConnectorsService` global con la API key de Composio en el
  Vault, catálogo combinado curados+remotos, snapshot con refresco cacheado,
  connect/disconnect/test/search/execute, selección/cambio de cuenta activa y
  fallback automático a Composio) y `tools.rs`/`tool_spec.rs` (tools
  `connectors_*` con `limit`, `account` y `alias`, y guía).
- `crates/native-code-core/src/connectors_bridge.rs` expone por turno el
  servidor MCP stdio `connectors-mcp` (`native_code_connectors`) y el CLI
  `native-code connectors ...` con el patrón de capability efímera; los schemas
  MCP y la ayuda CLI incluyen `account` (etiqueta o id de cuenta en
  `connectors_execute`) y `alias` (etiqueta al conectar otra cuenta). Además
  inyecta en el entorno del turno los descriptores de los servidores MCP
  directos detectados (`github` remoto oficial y `google_workspace` vía
  `uvx workspace-mcp`) y los expande a la configuración de Claude (`${VAR}` en
  `--mcp-config`), Codex (`-c mcp_servers.*` con `bearer_token_env_var` /
  `env_vars`) y ACP (`mcpServers` HTTP/stdio). Los transportes sin MCP por turno
  reciben `cli_hint`.
- `crates/native-code-core/src/capabilities.rs` suma `Connectors` al modelo
  único (override hilo → Bot → global; **opt-in**: `connectors_enabled=false`
  por defecto). El runtime arranca el bridge solo si la capacidad efectiva está
  activa y hay servicio global inicializado en `shell.rs` bajo
  `<data dir>/connectors`.
- `crates/native-code-gpui/src/marketplace/{mod,detail,skills,templates}.rs`
  (Marketplace) es un destino de primer nivel (`AppView::Marketplace`,
  `Shell::open_marketplace`): cabecera con pestañas **Apps / Skills /
  Templates**, búsqueda, filtros, orden y detalle con migas y acción principal.
  **Apps** conserva el catálogo combinado (curados por categoría, búsqueda en
  todo el catálogo remoto cacheado con curados primero y sección **Results**
  acotada a 60 tarjetas), orden Curated / A–Z / Connected first, chips y
  secciones con contador y See all, rejilla responsive 1–2 columnas con logos
  de marca embebidos (`crates/native-code-gpui/assets/connectors/*.svg`) o
  monograma determinista, CTA Connect/Connected, estados de
  carga/error/vacío, popover por app (cuentas, **Active**, Connect another,
  Test, Disconnect, backend) y página de detalle con conexión, cuentas,
  backend, metadatos, uso y apps relacionadas; el disclosure **Connection
  settings** mantiene el campo de API key de Composio en el Vault (Save/Test/
  Forget, estado validado) y la detección directa Auto/Direct MCP/Composio.
  **Skills** lee la biblioteca instalada y las skills descubiertas mediante
  `native-code-core/src/skills/catalog.rs` (búsqueda, colecciones, orden,
  secciones, preview de importación, Enable/Disable persistido en
  `disabled_skill_paths`, Uninstall con confirmación, instrucciones Markdown,
  recursos y Settings → Skills). **Templates** lee
  `native-code-core/src/automations/templates.rs` (búsqueda, categorías,
  popular, detalle con prompt/calendario y **Use template** que abre el editor
  precargado vía `open_template`/`use_template`). Selectores estables, foco de
  teclado visible, `role`/`aria` y rejillas 3/2/1 columnas en claro y oscuro.
  `settings/pages/computer.rs` conserva la capacidad global **Connector
  tools**, el enlace **Browse apps** y los overrides por hilo y Bot. La
  fila de la app en el chat muestra opcionalmente la etiqueta de cuenta
  pasada a `connectors_execute`. El detalle de APIs, fuentes, seguridad y
  límites está en [`CONNECTORS.md`](CONNECTORS.md); skills en
  [`SKILLS.md`](SKILLS.md) y plantillas en [`AUTOMATIONS.md`](AUTOMATIONS.md).
- En el chat, las ejecuciones de conectores no se muestran como tools genéricas:
  `tool/connectors.rs` resuelve app/marca y acción humana, y
  `transcript/connectors.rs` las dibuja como una fila siempre visible (logo de
  `brand_marks.rs`, frase, estado y detalle redactado al abrirla), igual en un
  hilo que en la respuesta de un Bot. `transcript/phases.rs` junta las llamadas
  seguidas a una app en un `ConnectorRun`; con el turno plegado, uno por app.

## Capa de control (MCP, skills e instrucciones)

- `crates/native-code-core/src/mcp_registry.rs`: registro propio
  `<datos>/mcp-servers.json` (CRUD, validación estricta, referencias
  `vault:<entry>`, importación desde configs de CLIs, handshake real MCP
  `initialize` + `tools/list` por stdio/HTTP con caché de salud). Los secretos
  literales se rechazan; la importación los mueve al Vault o omite el servidor.
- `crates/native-code-core/src/control.rs`: prepara `TurnControl` en cada turno
  (`runtime::run_turn` → `Settings.control`, `#[serde(skip)]`): servidores MCP
  efectivos (con `toolLoading` lazy/eager y el toggle global `lazyTools`),
  skills efectivas (biblioteca + proyecto/usuario/harness, deduplicadas, con
  `disabled_skills` del Bot), catálogo compacto con presupuesto total de
  16 KiB e instrucciones compuestas (global Settings + proyecto
  `AGENTS.md`/`CLAUDE.md`/`.cursorrules` deduplicadas + reglas del Bot). Los
  payloads y el staging content-addressed viven en `<datos>/control/` (nunca en
  el repo ni en configs de CLIs) y los valores resueltos viajan por variables
  de entorno efímeras.
- `crates/native-code-core/src/mcp_gateway.rs`: gateway MCP compacto
  (`native-code mcp-gateway --config <datos>/control/mcp/gateway-<hash>/config.json`)
  para harnesses sin carga nativa de tools (Pi, omp, ACP no custom, OpenCode
  v1). Sustituye los servidores lazy por `native_code_mcp` con dos meta-tools
  (`find_tools` / `call_tool`) y un catálogo upstream cacheado; la config solo
  guarda nombres de variables de binding, nunca secretos. Claude y Codex usan
  su ToolSearch/tool_search nativo; OpenCode v2 usa Code Mode (`codemode`
  explícito por servidor). `mcp_gateway::deliver` hace
  fallback a inyección directa si falta ejecutable, `data_dir` o falla el
  staging. Detalle en [`MCP.md`](MCP.md).
- Inyección por harness: Claude (`--strict-mcp-config` + `--mcp-config` +
  `--append-system-prompt`), Codex (`-c mcp_servers.*` + `developerInstructions`),
  ACP (`mcpServers` en `session/new|load|resume`; el bloque de control viaja una
  vez por sesión: en `systemPrompt {mode:"append"}` si el agente lo anuncia o
  antepuesto al primer prompt y solo se reenvía si cambia o tras compactar),
  OpenCode (`OPENCODE_CONFIG_CONTENT` inline con MCP, skills materializadas e
  instructions; `serve` propio por hilo cuando hay control), Pi
  (`pi.registerMcpServer` por extensión `-e`, `--no-skills` + `--skill`,
  `--no-context-files` + `--append-system-prompt`) y omp (plugin temporal con
  `.mcp.json`, `--no-skills` + `--skill`, `--no-rules --no-context-files`).
- `crates/native-code-core/src/context_audit.rs` + `native-code context audit`:
  auditoría headless de la composición de un turno (instrucciones, catálogo,
  MCP lazy/eager, modo de entrega, memoria/alma/diario de Bot y, con `probe`,
  esquemas MCP reales frente al coste del gateway) y del estimador
  `context::estimate_tokens` (ASCII ~4 chars/token, con recargo por Unicode y
  código denso).
- Los bridges internos por turno (`interact`, `browser`, `computer`, `sandbox`,
  `vault`, `email`, `image`, `connectors`) comparten `turn_hub::TurnHub`: un
  listener loopback por proceso y secreto/token estables por sesión con puerta
  de turno activo y hooks de cierre por generación. Así el entorno del turno es
  estable entre turnos de la misma sesión (la clave del pool `parked` deja de
  cambiar solo por puertos/tokens efímeros) sin servir llamadas sin turno.
- Turnos `text_only` no reciben tools ni control. La documentación de detalle,
  precedencia y limitaciones está en [`MCP.md`](MCP.md) y [`SKILLS.md`](SKILLS.md).
- `crates/native-code-gpui/src/settings/pages/mcp.rs` y
  `pages/instructions.rs`: Settings → MCP (registro, health, formulario,
  descubiertos compactos, toggle global «Load tools on demand» y selector por
  servidor «Tools: On demand / Always loaded») y Settings → Agent instructions
  (global, toggle de proyecto y vista previa).

## Settings

- `crates/native-code-gpui/src/settings/widgets.rs` es el único sistema visual
  de Settings: `page_header` (título y una línea), `group` (rótulo + tarjeta),
  `row`/`toggle_row`/`row_with`, `field`/`area`/`labelled`/`form`, `notice`,
  `confirm`, `empty`, `loading` y `disclosure` (`settings-disclosure-{id}`, con
  `aria-expanded`). Las páginas no pintan tarjetas ni botones propios.
- Reglas de contenido: una línea de ayuda por fila como mucho; el detalle va en
  el tooltip de `titled`/`help`. Las acciones secundarias o destructivas de una
  fila van en su menú **⋯** (`more_menu`), y lo técnico en un desplegable
  cerrado.
- `settings/model.rs` agrupa la navegación (`GROUPS`: general, Agents, Bots,
  Workspace, System) y mantiene el índice de búsqueda; `nav_scroll` conserva a
  la vista el grupo de la sección activa. El catálogo de apps y la API key de
  Composio viven en Marketplace → Apps.
- **Rendimiento:** `settings_context` (hilos, proyectos, red, dispositivos) se
  recalcula solo cuando cambia el Shell, no en cada frame; Settings es una vista
  cacheada (salvo con tecnología de asistencia activa, porque GPUI no publica
  los nodos de accesibilidad de una vista reutilizada); la
  E/S de las páginas va al executor de fondo y las listas largas
  (`windowed_rows`) solo construyen las filas visibles. `settings_perf.rs` y
  `scripts/perf/settings-run.ps1` miden todo el recorrido (ver
  `scripts/perf/README.md`).
- **Settings → Diagnostics** (`settings/pages/diagnostics.rs`, `app_log.rs`):
  logs persistentes en `<datos>/logs/native-code.log` con rotación por tamaño
  (5 MiB × 5 archivos), redacción de secretos y hook global de pánicos; la
  página abre la carpeta/último log, copia un resumen de diagnóstico redactado
  (versión, SO, estado y últimas 200 líneas) y la acción `app logs.path {}`
  expone `{path,file}` a Operator/MCP/CLI. Detalle en [`LOGS.md`](LOGS.md).
- **Settings → Privacy & feedback** (`settings/pages/privacy.rs`): interruptor
  **Voluntary reports** (persistido en `Preferences.voluntary_reports`,
  **off** por defecto), el install id anónimo completo y el botón **Send
  feedback…**. Ver la sección siguiente y [`PRIVACY.md`](PRIVACY.md).
- **Settings → Providers (instalación gestionada):** el grupo **Agents** lista
  cada CLI con su origen y versión, el interruptor del model picker e
  **Install/Update/Retry** con progreso o error legible; el detalle del CLI y
  los agentes no instalados quedan en desplegables, y **Check for updates**
  fuerza la comprobación upstream. Toda la E/S (descarga, SHA-256, extracción,
  descubrimiento y check) ocurre en workers; el render solo consume el estado.

## Feedback voluntario e informes de crash (opt-in)

- **Cero telemetría automática.** La app no envía nada por su cuenta; solo un
  clic explícito en **Send** / **Send report** hace un único `POST`.
- **Core** (`crates/native-code-core/src/feedback.rs`): constante única
  `ENDPOINT = https://hooks.zeryn.pro/nc-feedback/v1/feedback` (override por
  `NATIVE_CODE_FEEDBACK_URL`), esquema 1 `{schema, kind, install_id,
  app_version, os, arch, message, contact, occurred_at, details}` con
  `kind: "feedback" | "crash"`, validación (4000/200 caracteres, 256 KB de
  payload), `ensure_install_id(<datos>/install_id)` con UUID v4 aleatorio,
  `send_to` con `ureq` (~10 s, sin cookies, `User-Agent: NativeCode/<versión>`,
  sin reintentos ni redirecciones), redacción de secretos compartida
  (`redact_secrets`, usada por `app_log::redact`) y saneado/almacenamiento del
  marcador de crash (`build_crash_marker`, `write_crash_marker`,
  `read_crash_marker`, `clear_crash_marker`).
- **Marcador de crash** (`<datos>/crash/last-crash.json`): solo lo escribe el
  hook de pánico de `app_log.rs` cuando `app_log::set_crash_reports(true)`
  (el Shell lo sincroniza desde `Preferences.voluntary_reports` en
  `apply_preferences`). Incluye versión, SO/arquitectura, hora UTC, mensaje,
  ubicación, backtrace y cola del log, redactados y con el directorio del
  usuario y su nombre eliminados; truncación visible; ≤ 16 KB serializado. Con
  el opt-in OFF no se escribe nada y los marcadores obsoletos se borran.
- **UI** (`crates/native-code-gpui/src/report.rs`, `shell/feedback.rs`): un
  único diálogo `ReportDialog` sirve para feedback y para el aviso de crash del
  siguiente arranque (`prompt_pending_crash`). Muestra el payload exacto
  (install id completo, versión, SO/arq, timestamp), permite editar el mensaje,
  el contacto y los campos de crash (mensaje, ubicación, backtrace y cola de
  log completos y desplazables) y envía en segundo plano sin bloquear la UI.
  Entradas: pie del rail/project rail, menú **Help → Send Feedback…**, paleta
  de comandos y **Report a problem** en Diagnostics. Un marcador corrupto se
  borra sin mostrar aviso.
- **Privacidad**: [`PRIVACY.md`](PRIVACY.md).

## Onboarding, estados vacíos y foco

- **Onboarding de primer arranque** (`crates/native-code-gpui/src/onboarding.rs`,
  `shell/onboarding.rs`, `main.rs`): modal nativo GPUI centrado de tres pasos
  —elegir proveedor/modelo, conectar apps desde Marketplace → Apps y crear el
  primer hilo o Bot—. El paso de proveedor muestra el estado del CLI elegido
  (sistema, gestionado con versión o ausente), ofrece **Install/Update** cuando
  hay artefacto fijado en `runtime-lock.json` con progreso y errores legibles, y
  un botón **Check for updates** con caché diaria/offline. Además lista los
  motores `custom:*` de `engines.json` con su tipo/endpoint y etiqueta **Free
  tier**, detecta servidores locales gratuitos (Ollama/LM Studio) con acción
  **Use**, y ofrece **Set up free API** para crear un motor OpenAI-compatible
  sin CLI de pago (nombre, id, base URL, modelo, cabeceras `Name=value` y clave
  `vault:<entrada>` opcional) durante el primer arranque; funciona aunque no haya
  ningún CLI integrado instalado. Al elegir un motor custom, los modelos salen de
  `catalog::models_for_engine` en background y el panel muestra endpoint,
  cabeceras y estado de la clave. Se muestra una sola vez: `Shell::onboarding_if_first_run`
  comprueba el ajuste `onboarding-v1` del store y trata como uso previo el
  estado de UI guardado, preferencias no por defecto, hilos con mensajes o Bots
  existentes; al saltar, cerrar o completar una acción escribe
  `onboarding-v1=1`. El paso de proveedor/modelo actualiza
  `default_provider`/`default_models` (también para harness `custom:*`) y
  persiste; `NewChatChoice` usa el harness id como `String` para que los hilos
  nuevos respeten un motor custom por defecto. Respeta el tema activo
  (`theme::*`, `modal::surface`), reduced motion (sin scrim/entrada animados),
  foco inicial y restauración del foco previo; Escape, Saltar y Cerrar lo
  descartan.
- **Malibu free preset (first free option).** `crates/native-code-core/src/
  malibu.rs` owns the RFC 8628 device flow (`/auth/device/start` and `/poll`),
  the `/v1/models` parser with `free_access` metadata, tier-aware default
  selection (`gpt-6-luna-free`, `deepseek-v4.1-flash-1214-free` when
  unlocked; sign-in and console links add `ref=nativecode`), Vault-only key
  storage (`Malibu API key`) and the idempotent Pi
  `~/.pi/agent/models.json` merge (backup, other providers preserved,
  `apiKey` interpolating `$MALIBU_API_KEY`). `crates/native-code-gpui/src/malibu_ui.rs`
  renders the shared card in onboarding (first item of the free/provider
  section) and Settings → Providers, runs sign-in polling, catalog refresh and
  optional pinned Pi install on workers with generation guards, and persists
  non-secret metadata in `<data>/malibu.json`. `provider::launch_command`
  injects `MALIBU_API_KEY` from the Vault into Pi/omp child processes via
  `malibu::apply_harness_env`; no secret reaches argv or plaintext config.
  Pinned Pi downloads remain Windows x64 only in `runtime-lock.json`; other
  platforms show the manual install hint.
- **Estados vacíos accionables** (`primitives.rs` con `EmptyState` y
  `action_button`, más `shell/sidebar_list.rs`, `bots/mod.rs`,
  `artifacts/viewer.rs`, `email/ui.rs`, `marketplace/mod.rs`, `search.rs`,
  `quick_open.rs`, `project_search.rs` y `todos/ui.rs`): paneles monocromos con
  icono, copy accionable y CTA reales. Sin hilos: Nuevo hilo / limpiar filtros;
  sin Bots: Nuevo Bot y `Bots` emite `ClearSearch` para limpiar la búsqueda;
  sin To-dos: foco en el alta rápida / limpiar filtros; sin Artifacts: limpiar
  búsqueda, mostrar todos, cerrar visor o volver al chat; sin Emails: abrir
  Settings → Email, limpiar búsqueda o refrescar (`Email` emite
  `Event::OpenSettings`); sin Connectors: limpiar filtros, refrescar catálogo o
  abrir Settings → MCP; búsquedas sin resultados (global, rápida, sidebar,
  proyecto, email, artifacts y connectors) ofrecen limpiar la consulta.
- **Foco y teclado en modales** (`primitives::focus_ring`, `modal.rs`,
  `settings/*`, `conversation/interaction.rs`, `shell/new_thread.rs`,
  `bots/profile.rs`, `theme.rs`): anillo de
  foco visible en tema oscuro y claro (`focus_ring`). Settings guarda el foco
  previo en `settings_restore` y lo devuelve al cerrar; nav, botones, toggles,
  segmentados y selects son tab stops. Las confirmaciones (`Prompt`) tienen un
  tab stop por botón, Tab/Shift+Tab recorren los botones, Enter/Espacio activa
  el enfocado, Escape cancela y `PromptHandle` restaura el foco anterior. Vault
  request conserva su foco inicial/restauración; el selector New thread y las tarjetas de interacción
  declaran roles/aria, navegación por teclado y respetan `reduce-motion`;
  el perfil de Bot declara `Role::Dialog`, cierra con Escape o clic fuera y
  devuelve el foco al control que lo abrió (`profile_restore`). Los botones de
  `modal::*` son focusables y los menús mantienen su restauración en
  `Menu::finish`.
- **Atajos en Settings → Keybindings:** la tabla `BINDINGS` y `settings/keymap.rs`
  se alinean con los atajos reales (`Tab: New Claude`, `App: Find in Files`,
  `View: Toggle Layout`, `View: Toggle Workspace Style`,
  `View: Toggle Floating Browser`, `Terminal: Split Right`); Ctrl/Cmd+K sigue
  siendo Search y Ctrl/Cmd+Shift+P Command Palette; no se añade alias Ctrl+K
  porque Search ya ocupa ese atajo.

## Uso, cuotas y contabilidad local

- **Ledger local (`crates/native-code-core/src/usage_ledger/`,
  `store/usage_ledger.rs`):** al cerrar cada turno local,
  `runtime/persistence.rs` (`record_turn_usage`) captura los tokens reales que
  ya reportan los frames de proveedor (`Event::Metrics`: input, output,
  cache read y cache creation), el modelo resuelto (`Event::Model`), harness,
  proyecto, Bot/agente propietario (contexto `BotContext` o `Roster:
  owner_of_session`), día local y mensajes de usuario/asistente del turno. Se
  persiste en la tabla `usage_ledger` del SQLite sidecar nativo (nunca en el
  esquema compartido de escritorio) con clave idempotente
  `(session_id, turn_key)` y columnas `has_token_data` y `cost_usd`. Los turnos
  sin métricas se guardan con `has_token_data = false`, se excluyen de totales
  y alimentan la nota dinámica por proveedor. Los agregados del dashboard
  (`UsageSummary`, `UsageRange`) salen de consultas SQL agrupadas e indexadas
  por día/modelo/agente/harness; no se recalcula el transcript en cada render.
- **Precios (`usage_ledger/pricing.rs`):** tabla USD/MTok por modelo con
  fuentes oficiales documentadas (Anthropic, OpenAI, xAI, OpenCode Go, Google
  Gemini 4, OpenDesign Router y Malibu), tarifas estándar de contexto corto y
  `None` cuando el modelo o una categoría usada no tiene precio conocido (nunca
  coste cero inventado). `price_for` resuelve rutas `proveedor/modelo`, ids
  con punto, sufijos de snapshot (`-latest`, `YYYYMMDD`, `-MMDD` válido cuando
  la base existe) y alias cortos de harness (`opus`, `codex`). Se puede
  sobrescribir con JSON validado en el ajuste `usage-pricing`
  (`Store::save_usage_pricing_override`).
- **Suscripciones locales (`usage/subscriptions.rs`):** detecta planes/claves
  de Claude Code, Codex CLI, OpenCode Go, Devin y Pi leyendo solo archivos
  locales (`~/.claude*`, `CODEX_HOME`, `opencode.json`/`auth.json`, Devin y Pi
  `auth.json`); nunca hace peticiones de red ni muestra tokens. El dashboard
  pinta una tarjeta «Subscriptions» y se refresca al abrir/enfocar y cuando
  cambia la firma stat de esos archivos o el contador `usage_epoch` del ledger.
- **Presupuestos de gasto (`crates/native-code-core/src/usage_ledger/budget.rs`,
  `store/usage_budget.rs`, `crates/native-code-gpui/src/{budget_ui,shell/budgets,bots/budgets,settings/pages/usage}.rs`):**
  el ajuste nativo `usage-budgets` (JSON versionado `version: 1`) guarda un
  `BudgetRule` global opcional y overrides por `botId` (`period` diario/semanal
  con lunes como inicio/mensual en hora local, `amountUsd` positivo y
  `warningPercent` 1–100, 80 por defecto) más marcadores por ámbito
  (`warnedPeriod`, `pausedPeriod`, `resumedPeriod`) indexados por
  `periodo:fechaInicio`. El gasto se agrega desde `usage_ledger` con SQL:
  global sobre todas las filas con `has_token_data=1` y por Bot por `agent_id`
  (columna añadida con `ALTER TABLE` idempotente; las filas anteriores sin id
  se casan por el nombre `agent`). Los turnos sin métricas quedan fuera y los
  modelos/categorías sin precio se exponen en `unpricedTurns` sin inventar
  coste cero. `Store::evaluate_usage_budgets` emite como máximo un aviso de
  umbral y un aviso de pausa por periodo; `usage_budget_block` es la puerta de
  envío (`Budget exceeded: …`) y `resume_usage_budget` permite el resto del
  periodo actual; editar o quitar un tope limpia el `resumedPeriod`. La puerta
  se aplica en el chat (`conversation.rs`), dock/móvil, webhooks, delegaciones y
  salas de Bots, acciones de app/CLI de Operator y Bots (`sessions.start`,
  `sessions.send`, `bots.send`, `bots.send`), y en el planificador de hábitos,
  heartbeats y `launch_automation`. El Shell evalúa los presupuestos cada 30 s
  y al guardar Settings → Usage, actualiza la caché de Bots y muestra un toast
  discreto con «Open Usage»; el popover/dashboard de uso y el perfil del Bot
  pintan barra, restante y banner con la misma lógica (`budget_ui.rs`). La
  sección Settings → Usage edita topes globales y por Bot, con estados vacíos y
  controles accesibles. Operator dispone de `budgets.list` (solo lectura) y
  `budgets.set` (crear/editar/eliminar/reanudar). Límites: el ledger no captura
  turnos remotos ni trabajos internos; un turno ya iniciado termina aunque el
  tope se alcance a mitad; renombrar un Bot conserva la atribución de filas
  nuevas por `agent_id`, pero las filas antiguas sin id solo se casan por su
  nombre actual.
- **Popover y dashboard (`crates/native-code-gpui/src/usage_footer.rs`,
  `usage_dashboard.rs`):** el chip muestra porcentaje restante y cuenta atrás
  humanizada; el popover tiene cabecera con proveedor, refrescar y botón de
  dashboard, filas grandes `Session`/`Daily`/`Weekly`/`Monthly` con barra y
  `Resets in …`, estados de carga/conectado/sin conexión con CTA/error, y
  conserva cuentas, resets bancarizados y sugerencias. El dashboard es un modal
  global registrado por `Shell` (`usage_dashboard::install`) con rango
  Today/7d/30d, gráfico de coste diario, totales de tokens/caché/mensajes y
  desglose ordenable por Model/Agent/Day/Harness. Detalle y límites en
  [`USAGE.md`](USAGE.md).

## Proveedores y transporte

Los transportes viven en `crates/native-code-core/src/provider/` y reutilizan la
autenticación de cada CLI:

| Proveedor | Transporte |
| --- | --- |
| Claude Code | `stream-json` |
| Codex | app-server |
| OpenCode | HTTP/SSE (v1/v2) |
| Cursor, Grok Build, Antigravity, fx, Hermes Agent, Devin, Mistral Vibe | ACP |
| Pi, omp | RPC |

La lista de proveedores y su configuración de instalación está en
[`PROVIDERS.md`](PROVIDERS.md). El catálogo de modelos, permisos, modo plan,
preguntas, compactación, rewind, tasks y MCP se gestionan en el mismo módulo.
El mismo transporte ACP cubre las particularidades de cada servidor: Cursor y
Grok usan métodos propietarios de preguntas, Devin su propio adaptador de
modelos y Mistral Vibe su política de aprobación (`session/set_mode`), niveles
de pensamiento (`configOptions.thinking`), elicitación de formulario para
`ask_user_question` y reanudación con `mcpServers` en `session/resume`.

**CLIs gestionados (P1-12).** `crates/native-code-core/src/runtimes.rs` y
`runtime-lock.json` (compilado con `include_str!`) definen una versión fijada
por proveedor/plataforma con URL, SHA-256, tamaño, formato, entrada y feed de
releases. El instalador descarga en un worker con progreso y timeout, verifica
SHA-256 y tamaño, extrae zip/tar.gz de forma segura (sin path traversal,
symlinks, duplicados ni bombas de tamaño), publica en
`<datos>/runtimes/<kind>/<version>/` con marcador y borra versiones antiguas.
`provider.rs` resuelve con precedencia `binary_paths` > entorno > runtime
gestionado > PATH y expone origen/versión (`ResolvedRuntime`,
`ProviderRuntimeStatus`). La caché diaria `runtime-updates.json` guarda la
última comprobación upstream y los errores offline; `provider_runtimes.rs`
conecta descarga/progreso/check con GPUI en Settings → Providers y onboarding.
El updater legado de harness omite los proveedores gestionados. Detalle en
[`PROVIDERS.md`](PROVIDERS.md).

**Adjuntos de imagen.** `composer.rs` valida hasta 20 adjuntos / 20 MB y
normaliza las imágenes antes del transporte: `png/jpg/gif/webp` pasan tal cual
(base64 estándar sin prefijo `data:`); `bmp`, `tiff/tif` e `ico` —incluido el
DIB que el portapapeles de Windows entrega como `.bmp`— se decodifican y
recodifican como PNG (`image/png`). `provider/attachments.rs` traduce el mismo
`composer::image_payload`/`image_path` a cada protocolo: Codex
`localImage` (ruta original o PNG cacheado por hash para formatos
convertidos), Claude `image` base64, ACP `{type:"image", mimeType, data}`, Pi/omp
`images`, y OpenCode `file` parts (URL `file:` para formatos nativos, `data:`
PNG para convertidos). `prepare_prompt` conserva el bloque de texto
`Attached file: <ruta>` además del bloque nativo. La misma normalización aplica
a mensajes nuevos, follow-up/steer, reintentos, procesos `parked`, chats de Bot
y handoff de proveedor (`Handoff.attachments` reenvía imágenes de un mensaje
que el proveedor entrante no llegó a aceptar).

## Presentación del transcript

- **Acciones sociales y de conversación (P2-6)**:
  `crates/native-code-core/src/transcript/annotations.rs` define `ChatMeta`
  (`BTreeMap<usize, Vec<Reaction>>` por fila inicial de mensaje y `BTreeSet`
  de fijados), autores (`user` u otro), la paleta
  `REACTION_PALETTE` y `branch_title`; `transcript/export.rs` construye
  `ConversationExport` (metadatos de sesión/modelo/fechas, adjuntos por ruta,
  reacciones, fijados y `BranchOrigin`) y lo serializa a Markdown/JSON.
  `crates/native-code-core/src/store/chat.rs` persiste anotaciones y origen en
  el sidecar de settings (`chat-meta:<sesión>`, `branch-origin:<sesión>`), sin
  cambiar el esquema, y `Store::branch_session` crea un hilo con el mismo
  `provider`/`cwd`/modelo, ajustes saneados, `provider_id` nuevo y filas
  `rows[..through]` precedidas por una interjección `branch-origin`; las
  reacciones/fijados se copian desplazados por esa fila y las tools quedan
  como datos históricos, nunca se reejecutan. En GPUI,
  `crates/native-code-gpui/src/transcript/chat_actions.rs` añade chips,
  paleta, indicador de pin, menú contextual (reacción, copiar, pin,
  ramificar), salto resaltado y overlays; `Conversation` mantiene la barra
  de fijados, integra Export/Copy en Thread tools y en la command palette
  (`quick_open.rs`), y `Shell::branch_created` (reenviado desde `Bots` para
  chats de Bot) abre la nueva sesión. Los exports incluyen solo prosa de
  usuario/asistente y adjuntos; el payload de tools y metadatos internos no
  forma parte del Markdown/JSON. Ramificar conversaciones remotas queda
  rechazado explícitamente; un chat de Bot ramificado abre como hilo normal
  con el contexto sembrado y sin copiar outbox/efectos del Bot.
- **Avatares de Bots (Botijo)**: port nativo de Botijo 0.4.0 en dos capas.
  `native-code-core::botijo` no conoce ventanas, relojes ni hilos: `Identity`
  lee y escribe el `mascot` guardado, `Look` junta rasgos, acabado, estado e
  insignia, `Puppet` avanza la pose sobre muelles y cada `Shot` es un dibujo
  autónomo que se convierte en SVG. Los tests lo comparan con dibujos, rasgos y
  trazas de movimiento del original (`botijo/golden.json.gz`).
  `bots/avatar.rs` lo pinta en GPUI: el elemento `Avatar` guarda su `Puppet` en
  el estado del elemento, lo mueve con el reloj compartido `pulse` (15 fps en
  reposo, 30 en acción) y rasteriza con el `SvgRenderer` de GPUI en hilos de
  fondo. Solo vuelve a dibujar si algo se ha movido más de 0,25 píxeles reales,
  con un dibujo en curso por avatar, cuatro en total y un descanso de cuatro
  veces lo que tardó el anterior. Los avatares quietos, los de movimiento
  reducido y el primer fotograma comparten una caché por aspecto y tamaño; las
  texturas se devuelven al atlas al sustituirse o al salir de pantalla.
  `bots/look.rs` es el editor.
- **Fase P2 (UI OpenBot/MausBot-grade — delight visual)**:
  `crates/native-code-core/src/backdrop.rs` define los backdrops ambientales
  procedurales (`BackdropKind`: None/Grain/Starfield/Halftone/Topography/Mesh)
  con PRNG determinista por sesión, `BackdropOverride` por hilo y la
  composición de intensidad/velo; `crates/native-code-gpui/src/backdrops.rs`
  cachea la geometría cuantizada por tamaño (16 entradas thread-local) y la
  pinta con los tokens del tema (miniaturas incluidas). La escala de texto del
  chat (`chat_text_scale`, 90..130 % en pasos de 5) se normaliza en
  `Preferences` y la aplican `transcript/measurements.rs`, `markdown.rs` y
  `transcript/tasks.rs`. `crates/native-code-core/src/theme_file.rs` modela y
  valida el tema JSON versionado (incluye `ThemeBackground` y
  `chat_background_dim`); `settings/theme_file.rs` lo mapea a/desde
  `Preferences` y `shell/settings.rs` implementa Export/Import con diálogos
  nativos sin mutar en caso de rechazo. El override de backdrop por hilo se
  guarda en SQLite y se ofrece en Thread tools.
- **Fase P1 (UI OpenBot/MausBot-grade)**: el chat aplica la fundación de
  `tokens.rs`/`primitives.rs` sobre lo que ya existía (columna centrada de
  832 px —`theme::COLUMN`, compartida por transcript y composer vía
  `COMPOSER_COLUMN`—, burbuja de usuario a la derecha, tarjeta continua del
  asistente, tarjetas multimedia de adjuntos, composer en píldora con halo de
  foco monocromo y botón de envío circular en reposo). Lo que P1 añade:
  los transcripts clásicos marcan cada día nuevo con la píldora de
  `transcript/dates.rs` (antes solo Bot) sobre el primer prompt que lo abre;
  las cabeceras de fase (`Body::Phase`) llevan el conteo de pasos y muestran
  un chip «N steps» junto al resumen; las tarjetas de aprobación
  (`conversation/approvals.rs`) lideran cada decisión con su keycap (A/S/D),
  toman el teclado solo con el composer libre y lo devuelven al resolverse;
  el botón de envío (`send_morph.rs`) adopta `tokens::motion::PRESS_SCALE`
  sobre su superficie pintada (los divs del fork GPUI no tienen transform;
  la caja de layout no se mueve); la carga de historial antiguo respira como
  skeletons en el borde superior de la columna; y la cabecera de pane de un
  chat Bot (`Shell::split_header`) muestra la mascota plush + nombre en
  píldora vía `pane_mark`.
- `crates/native-code-core/src/transcript/notice.rs` interpreta los avisos
  inyectados por proveedores (`Event::Interjection`) sin modificar el texto
  persistido: desenvuelve `<system-notice>`/`<system-reminder>`, reconoce los
  mensajes `custom` de OMP (`async-result`, `async-notify`, `advisor`,
  `launch-completion`) y devuelve una `NoticeCard` con título legible, título
  humano derivado del comando (`Cargo check`, `npm run build`…), asunto,
  estado (`Running`/`Completed`/`Failed`/`Cancelled`), chip, código de salida,
  comando, detalle y `highlights()` (líneas clave del output para el preview
  colapsado). Cualquier texto no reconocido se devuelve verbatim, de modo que
  los transcripts antiguos y otros proveedores conservan su contenido.
- `crates/native-code-gpui/src/transcript/activity_row.rs` es la línea común de
  la actividad: marca, frase, estado y detalle plegable con teclado, foco y
  reduced-motion. `Seat` decide si se apoya en una superficie (las vecinas
  comparten una sola) o en el rail de una fase, un turno desplegado o el panel
  de un Bot. La usa `connectors.rs`.
- `crates/native-code-gpui/src/transcript/job_card.rs` dibuja cada background job
  como una tarjeta con la misma forma mientras corre y al terminar: icono del
  tipo de trabajo con su estado, título, resultado o comando legible
  (`readable_command`, `NoticeCard::outcome`), tiempo y estado; un fallo muestra
  su primer error y el código de salida. Al abrirla enseña inicio, duración,
  comando o código y salida (últimas 80 líneas, altura acotada). El aviso de un
  job solo trae su nombre, así que `JobLaunch` lee la llamada que lo mandó a
  segundo plano (`[backgrounded as …]`) para el título, el código y la hora de
  inicio; la duración va del lanzamiento al aviso y, si falta una de las dos
  horas, no se muestra. Si un aviso posterior del mismo job lo reemplaza
  (`Phases::superseded`), el anterior deja de alarmar. `notices.rs` pone los
  textos y dibuja las notas escritas por alguien (advisor, recordatorios).
- Las fases en marcha también son una línea hasta que se abren; el ajuste **Show
  steps while working** (`show_live_steps`) las abre mientras trabajan. El
  recibo de un turno plegado dice cuántos pasos fallaron.
- `crates/native-code-gpui/src/status.rs` centraliza el lenguaje de estado:
  `State` (Running, Waiting, Needs you, Completed, Failed, Cancelled, Idle),
  tonos AA claro/oscuro, `chip_labeled`, `dot`/`pulse_dot`, `state_ring`,
  `state_icon`, `clock` (`m:ss`/`h:mm:ss`), `duration`, `relative_time`,
  `bot_fill`/`bot_text` (tinte por Bot solo en paletas de color) y el mapeo
  desde `bot_state`, slugs de tarjeta/hilo y `NoticeStatus`. Lo consumen
  notices, cabecera del chat Bot, sidebar/hilos, `Activity`, delegaciones y
  lanzamientos, rooms, shelf de background tasks, dock/floating, To-dos y
  automatizaciones.
- **Workers / procesos** (`conversation/background_tasks.rs` + topbar Bot en
  `bots/panels.rs`): `Conversation::workers` combina `background.tasks`
  (tareas vivas con reloj desde `started_at`) y los notices recientes de
  jobs/procesos del transcript actual (estado, exit code y comando, sin
  inventar duraciones). El popover del botón Workers de la cabecera abre el
  detalle de un notice en el transcript (`TranscriptView::open_notice_detail`)
  o vuelve al shelf para una tarea activa.
- Los errores de herramientas usan el mismo `Disclosure` y un panel acotado con
  cabecera (`Error output`), y el estado de streaming ocupa la fila de acciones
  reservada con un spinner y una etiqueta que refleja la fase
  (`Thinking…`/`Streaming…`/`Working…`).
- **Actividad inline de Bots** (`crates/native-code-gpui/src/transcript/activity_panel.rs`):
  cada turno de un Bot guarda su propio estado abierto/cerrado (`activity_open`)
  y, cuando está abierto, inserta una fila `Body::Activity` con clave estable
  por turno al final del turno. La tarjeta tiene cabecera pulsable
  `Activity · N steps` (botón con foco, Enter/Espacio, `aria-expanded`) con
  estado general y por paso, contador y duración, y cuerpo de altura acotada
  (máx. 280 px) con scroll propio que hospeda una `TranscriptView::activity`
  hija: así las filas de tools, razonamiento, fases y tarjetas de conectores se
  reutilizan sin duplicar renderers ni romper la virtualización del transcript
  padre. El panel se refresca en vivo cuando llegan filas y se anima con
  `Motion`/`Disclosure` respetando `reduce_motion`; en el sidebar derecho ya no
  existe la pestaña Activity (`OverviewTab` conserva Overview, Sessions,
  Habits, Documents, Changes y Browser). La preferencia persistida
  `show_bot_activity` (Settings → Chat → «Bot activity», default `true`) se
  propaga a los chats de Bot: desactivada oculta botón y panel inline, pero el
  ticker de trabajo sigue indicando actividad.
- **Tools de conectores** (`crates/native-code-core/src/tool/connectors.rs`,
  `tool/presentation.rs`, `crates/native-code-gpui/src/transcript/tools/connector.rs`
  y `transcript/tools/brands.rs`): `ToolPresentation.connector` resuelve
  `connectors_execute` por `tool_slug` de Composio (prefijos Gmail, Slack,
  Google Drive/Calendar/Docs/Sheets, Notion, Linear, Jira, GitHub, Microsoft
  365/Teams, Outlook, Discord, Figma, Dropbox, Stripe, etc.) y tools MCP
  directas (`mcp__github__*`, `github__*`, `google_workspace_*`) a una app con
  nombre, monograma, acento y título humano en presente/participio según estado
  (`Running`, `Completed`, `Failed`, `Cancelled`), con fallback neutral para
  apps desconocidas. `transcript/tools.rs` pinta una tarjeta premium con logo
  existente o monograma, spinner/shimmer/check/error, duración y detalle
  colapsable acotado con slug, argumentos y salida resumidos y redactados
  (nunca JSON gigante ni secretos); `activity.rs` titula las fases como
  `Using/Used <app>`. La tabla de marcas del transcript es autocontenida y usa
  solo assets ya registrados, para no acoplarse a la página Marketplace →
  Apps.
- Los **artifacts** publicados desde un hilo se guardan en las tablas locales
  `artifacts`/`artifact_versions` y se referencian en el transcript con filas
  `artifact` (descriptor `ArtifactCardRef`). El chat dibuja una tarjeta nativa
  por artifact y turno con vista previa real (Markdown, código, Mermaid, visual
  QuickJS o imagen), versión y estado en vivo; el visor de Artifacts
  (`crates/native-code-gpui/src/artifacts/`) ofrece galería por hilo/proyecto,
  búsqueda, historial de versiones, fuente, copia, exportación, renombrado y
  borrado. La biblioteca es además un destino de app (`AppView::Artifacts`)
  accesible desde la entrada **Artifacts** del sidebar principal izquierdo y
  desde el riel clásico, con pestaña en el strip y botón `Back` para volver al
  hilo; el sidebar derecho de herramientas no incluye Artifacts. Ver
  [`ARTIFACTS.md`](ARTIFACTS.md).

## Interacción nativa agente↔humano (preguntas, secretos, plan y GenUI)

- **Preguntas nativas para todos los harnesses y Bots**
  (`crates/native-code-core/src/interact.rs`): `AskService` es un broker en
  proceso de solicitudes pendientes (cola ordenada, wait con timeout,
  cancelación/denegación limpias, respuesta que despierta al worker del tool).
  El bridge efímero por turno `native_code_interact` (MCP stdio
  `native-code interact-mcp` + CLI `native-code interact …`, mismo patrón
  loopback/token que Vault) expone `interact_docs`, `ask_user`, `update_plan`
  y `get_plan`. `ask_user` acepta confirmación sí/no, opción única/múltiple,
  texto libre y formularios de hasta 20 preguntas, con `allowOther` para
  «Otro»; una pregunta `type: "secret"` se enruta al Vault (`vault_request`)
  para que el secreto nunca viaje como texto de chat.
- **Cableado universal**: `runtime.rs` arranca el bridge de interacción y el
  visual en todos los turnos foreground (hilos normales y chats de Bot, no
  `text_only`/comandos nativos crudos). Claude y Codex reciben MCP + instrucciones
  de sistema/desarrollador; ACP recibe el servidor MCP (con `instructions` en
  `initialize`); Pi, omp, OpenCode, Grok y fx reciben `cli_hint` para el CLI.
  La guía indica preguntar solo ante ambigüedad real o decisión del usuario y
  no preguntar lo obvio; `bot::instructions` aplica la misma regla a Bots.
- **Tarjetas nativas**
  (`crates/native-code-gpui/src/conversation/interaction.rs`): `Conversation`
  sondea en background las solicitudes `pending_requests()` de `AskService` y
  del Vault filtrando por su `summary.id`, ordena por llegada y muestra una
  `InteractionCard` inline sobre el composer (cola `1 of N`). La tarjeta de
  pregunta soporta Confirm/Select/MultiSelect/Text, «Otro», foco inicial,
  teclado (flechas/Enter/Espacio/1-2/Esc/Ctrl+Enter), roles/aria y
  `reduce-motion`; la de Vault permite guardar un valor nuevo enmascarado o
  elegir una entrada existente y resuelve con `RequestDecision::{Approve,
  ApproveExisting,Deny}`. Al resolver, el worker bloqueado recibe la respuesta
  y la siguiente solicitud de la cola aparece sin bloquear la UI thread. Las
  preguntas nativas de proveedor (`questions.rs`) se mantienen para harnesses
  que las emiten; ambos caminos convergen en el mismo composer.
- **Plan de sesión encima del composer**
  (`crates/native-code-core/src/session_plan.rs`, `store/session_plan.rs`,
  `todos.rs`, `crates/native-code-gpui/src/conversation/plan.rs`): los pasos
  del plan son **To-dos reales** con `session_id` del hilo y tag
  `session-plan`; una tabla ligera `session_plans` guarda título, explicación,
  secciones y orden. `update_plan` reemplaza el snapshot (reutilizando ids,
  títulos o creando nuevos), `get_plan` lo lee y `clear`/lista vacía lo oculta.
  `Conversation` se suscribe a `todos::subscribe_changes()` (ping no bloqueante
  emitido por las mutaciones de `Store`), recarga el plan y lo dibuja en una
  tarjeta colapsable con progreso, paso actual, secciones colapsables y
  checkboxes que actualizan el mismo To-do. Así cualquier edición desde el
  tablero To-dos o desde un agente se refleja en vivo en el hilo y viceversa.
  El transcript no recibe filas de plan; la tarjeta desaparece cuando no hay
  plan. Los planes nativos del proveedor (Codex `turn/plan/updated`) siguen
  renderizándose en el transcript como hasta ahora.
  `project_scope.rs` encapsula el ámbito de proyectos y sus worktrees (registro
  Git, convención `<proyecto>-worktrees` y sesiones vinculadas por
  `worktree_cwd`/cwd); `todos_action` lo usa para leer y mutar To-dos,
  `session_plan::apply_update` guarda el proyecto raíz cuando el hilo ejecuta
  en un worktree, y `worktree_management::remove_and_detach` /
  `Store::detach_worktree` completan los To-dos `session-plan` abiertos de las
  sesiones cuyo worktree se elimina (sin tocar To-dos manuales ni worktrees
  vivos). `session_plan::load` refleja esos pasos como `done`.
- **GenUI por defecto**: el bridge visual (`visual_bridge.rs`) sigue activo en
  todos los turnos foreground; su guía de sistema/MCP y la introducción CLI
  declaran los visuales nativos como capa de explicación por defecto
  (arquitectura, comparativas, pasos, datos, planes, decisiones, estado de
  tareas, diagramas, tablas y widgets/formularios interactivos), no solo
  gráficos. `visual.send` y los controles devuelven la respuesta confirmada al
  agente como mensaje de seguimiento; `visual_update`/`visual_show` con `id`
  actualizan en vivo. Chat, Artifacts y Documents de Bot comparten
  `VisualView`/QuickJS. Detalle en [`VISUALS.md`](VISUALS.md) y
  [`ARTIFACTS.md`](ARTIFACTS.md).

## Needs you: lo que espera respuesta del usuario

Vista y API que agregan las peticiones pendientes de todos los hilos y Bots
([INBOX.md](INBOX.md)). `native_code_core::needs_you` define el elemento, el
tablero (`Board`: primera vez visto, revisión y deltas), las reglas de quién
puede tomar cada acción y la lectura de tarjetas `choices` pendientes. No
persiste nada: `shell/needs_you.rs` reconstruye el tablero desde sus fuentes
(conversaciones, brokers de `ask_user` y del Vault, chats de Bot) cada 500 ms y
resuelve cada elemento por el mismo camino que su tarjeta en la conversación.
`inbox.list` e `inbox.resolve` llegan desde la herramienta `app`, MCP y la CLI
a ese mismo punto; el host de Bots los difiere porque el tablero lee la
entidad `Bots`.

## Nuevo hilo: selector de proyecto y modo

- `crates/native-code-gpui/src/shell/new_thread.rs` implementa el diálogo modal
  `NewThreadDialog` (popover centrado, `Role::Dialog`, foco inicial,
  `↑/↓` selección, `←/→` modo, `Enter` crear, `Esc` cancelar, roles/aria y
  `reduce-motion`) y `NewThreadContext::{Default,Project(path),Bot(id)}`.
- El selector ofrece modo **Thread** (hilo de coding normal) o **Bot** (con
  lista de Bots no archivados), y para Thread la lista de proyectos de
  Native Code más la opción explícita **Sin proyecto**. Un Bot elegido abre su
  chat real con su workspace/modelo/proyectos asignados mediante `Bots::open`;
  no se crea un hilo de coding.
- **Sin proyecto** crea una sesión real con `cwd = "~"` y la agrupa bajo la
  etiqueta `Sin proyecto` (`Shell::project_label`); `runtime.rs` traduce `~` al
  directorio home del usuario solo para lanzar el proceso del proveedor, y los
  chequeos/explorador/Git ya tratan `~` como «sin carpeta de proyecto». El
  vault y el bridge de interacción usan el home para `vault_exec` y omiten
  proyecto en el plan.
- Entradas que abren el selector: botón New thread del sidebar unificado,
  sidebar clásico, `Ctrl/Cmd+N`/`Ctrl/Cmd+T` (`NewCodex`), menú New Tab, botón
  `+` de la titlebar, estado vacío del sidebar, onboarding, «New thread» del
  grupo de un proyecto (precarga `Project(path)`), «New thread» en el topbar de
  un Bot (precarga `Bot(id)`) y el botón de Projects & threads. Si hay un Bot
  activo o se abrió desde su grupo, el diálogo precarga modo Bot y ese Bot;
  desde un proyecto precarga ese proyecto; ambos quedan cambiables.
- `Preferences::{new_thread_project,new_thread_mode,new_thread_bot}` recuerda
  la última elección (`"~"` para Sin proyecto) y la siguiente apertura la
  precarga si sigue siendo válida. `ensure_project_session` y los tests usan
  `create_session` directamente; `Shell::new_chat` queda solo para tests.
  No se rompen los flujos de crear hilo dentro de un proyecto ni el workspace
  de los Bots.

## To-dos, Notes y Artifacts

- **To-dos** (`crates/native-code-core/src/todos.rs`, `store/todos.rs` y
  `crates/native-code-gpui/src/todos/`) son el trabajo accionable: tabla
  `todos` con estado (`backlog`/`todo`/`in_progress`/`done`), prioridad,
  proyecto, tags, posición, timestamps y vínculo a hilo (`session_id`/
  `session_provider`). El tablero nativo (`AppView::Todos`, entrada **To-dos**
  del sidebar izquierdo, icono `check-circle-2` y contador de abiertos) ofrece
  carriles con drag & drop, quick-add, drawer de detalle, filtros, búsqueda,
  sección de hilo y `Work on this`, que crea una conversación real con título
  derivado, prompt pre-cargado y enlace bidireccional. Las acciones `todos.*`
  están disponibles para hilos `/operator` y Bots; cualquier mutación refresca
  el tablero y el contador en vivo (`Shell::todos_changed`). Ver
  [`TODOS.md`](TODOS.md).
- **Notes** quedan como compatibilidad heredada: la tabla `notes` no se
  reescribe (`@note/slug`, `notes.*` y documentos de Bots siguen funcionando) y
  su contenido `content_kind='note'` se copia una vez a `todos` en Backlog
  mediante el marcador `todo_migrations` (`notes-to-todos-v1`). La antigua
  vista Notes se retiró; `Save as to-do` crea un To-do real.
- **Artifacts** (`crates/native-code-core/src/artifacts.rs`, `store/artifacts.rs`
  y `crates/native-code-gpui/src/artifacts/`) siguen siendo los documentos y
  visuales versionados de los hilos. Ver [`ARTIFACTS.md`](ARTIFACTS.md).
- Los prompts de agentes y Bots (`runtime.rs`, `bot.rs`, `bot/bridge.rs`)
  separan explícitamente ambos dominios: `todos.*` para trabajo accionable,
  Artifacts/`visual_show` para entregables y `notes.*` solo como legado. Las
  **notas por hilo** («Thread notes») se retiraron por completo: no hay UI,
  acciones `sessions.notes.*`, tools MCP `thread_notes_*`, CLI ni inyección
  `<thread_notes>` en el prompt. Los ajustes antiguos `thread-notes:<id>` que
  sigan en la base de datos no se leen, no se muestran y no se borran.

## Bots

- `crates/native-code-core/src/bot.rs` define `Bot` (identidad, proyectos,
  `archived`, `maxActiveSessions`, `subsessions`, `capabilities`, launches y
  outbox), el `Roster` persistido en el ajuste `bot-roster`, el prompt
  permanente (`instructions`) y el contexto por turno (`context`: alma,
  memoria con presupuesto, temas y diario). Los archivos por Bot viven en
  `<datos>/bots/<id>/` (`SOUL.md`, `MEMORY.md`, `DIARY.md`, `habits.json`,
  `heartbeat.json`, `memory/*.md`, `memory/revisions.sqlite3`) con escritura
  atómica y hash-check; `bot/diary.rs` mantiene el diario acotado y redactado,
  `bot/memory.rs` redacta secretos y archiva lo obsoleto, `bot/memory/revisions.rs`
  guarda el journal inmutable de cada escritura (snapshots before/after,
  acción, origen, tema, entrada; rotación a 200) y `bot/memory.rs` añade
  `memory.history/show_revision/diff/revert` con lock de escritura de proceso y
  revert atómico idempotente. `bot/habits.rs` programa y reclama hábitos y
  `bot/heartbeat.rs` decide chequeos de inactividad con backoff. La UI de
  Memoria (`bots/memory_ui.rs`) tiene pestañas Facts/History con diff y Revert
  con confirmación.
- `crates/native-code-core/src/bot/threads.rs` añade varios hilos de
  conversación por Bot (`BotThread`, `ThreadFolder`, `MAIN_THREAD`) agrupados en
  carpetas por Bot o globales. `Bot.threads`, `active_thread`,
  `threads_collapsed`/`collapsed_folders` y `Roster.thread_folders` se
  persisten dentro del roster (`bot-roster`); los rosters anteriores se
  normalizan a un único hilo `main` que conserva `sessionId`, `seenRows` y
  `pendingReports`. Cada hilo tiene su propia sesión, cursor de leídos, outbox
  y preview; la clave de chat es el id del Bot (`main`) o `bot/thread`
  (`chat_key`/`split_key`) y las sesiones de todos los hilos siguen ocultas y
  atribuidas al Bot (`thread_sessions`, `of_session`, `owner_of_session`).
  `Launch.thread` y `Delegation.bot_thread` dirigen los informes y tarjetas al
  hilo dueño; `apply_thread_work` reconcilia documentos y launches de todos los
  hilos.
- `crates/native-code-core/src/bot/api.rs` valida todas las acciones antes de
  mutar y `bot/bridge.rs` expone la tool MCP `app` / CLI `native-code app`
  (`models.list`, `sessions.*`, `worktrees.*`, `folders.*`,
  `todos.*`, `notes.*`, `artifacts.*`, `soul.*`, `memory.*` incluido
  `memory.history/show_revision/diff/revert`, `diary.*`, `habits.*`,
  `chat.card`, `cards.*`, `bots.*` incluidos `bots.threads.*` y
  `bots.send {..., botThread?}`). El puente del Bot
  (`crates/native-code-gpui/src/bots/host.rs`) revalida la capability de
  sesión, el alcance de proyectos, los límites de sub-agentes concurrentes y
  la idempotencia por `requestId` con recibos persistidos.
- `crates/native-code-gpui/src/bots/` contiene el runtime de UI: rail, chat
  del Bot, overview/dashboard, paneles de sesiones/documentos/hábitos,
  tarjetas (`cards.rs`), scheduler de hábitos y heartbeats
  (`scheduler.rs`, hasta tres runs en paralelo, uno por Bot, sin reclamar
  runs cuando la cuota del proveedor está agotada), notificaciones, gestión
  de archivos (alma, memoria, reset, borrado, archivo/restauración) y la
  sincronización móvil. La actividad de cada turno se abre ahora inline en el
  chat del Bot (`transcript/activity_panel.rs`), no en una pestaña del
  overview; `shell/bots.rs` conecta el manager con el shell (sesiones ocultas,
  grupos, lanzamientos de la app) y `settings/pages/bots.rs` expone bots
  activos y archivados. Los hilos de conversación viven en `bots/threads.rs`
  (claves de chat, acciones `bots.threads.*`, metadatos de lista sin cargar el
  chat, delegación por hilo y selección/archivado) y en `bots/thread_ui.rs`
  (selector de chat en la cabecera, lista de chats y carpetas plegables en el
  sidebar, sección Chats del perfil, menús de chat/carpeta y editor inline de
  nombres). El manager carga chats por `chat_key` (`ensure_chat`), calcula
  no leídos/estado por hilo y agrega el estado del Bot en rail/dock; las
  notificaciones abren el hilo de la sesión correspondiente
  (`bots/notifications.rs`).
- Con hilos, `Bot::refresh_work`/`apply_thread_work` reconcilian los
  documentos y launches de todas las sesiones de hilo y conservan el hilo que
  inició cada launch; `bots/scheduler.rs` cuenta la actividad de cualquier
  hilo para el intervalo de heartbeat y comprueba si cualquier chat del Bot
  está ocupado o en vuelo; `bots/delegation.rs` enruta `bots.send` con
  `botThread` y deduplica la cadena por hilo.
- La orquestación de sub-agentes agrupa `Launch`s por turno de origen y emite
  un único informe combinado cuando terminan todas las sesiones del grupo;
  `bots.archive`/`bots.restore` detienen y reanudan actividad sin perder
  archivos ni historial. Detalle operativo y catálogo de acciones en
  [`BOTS.md`](BOTS.md).

## Persistencia y datos

- SQLite con `rusqlite` (bundled). El esquema compartido está en
  `crates/native-code-core/src/store/shared_schema.sql` y las pruebas de
  compatibilidad usan fixtures de esquemas heredados en
  `crates/native-code-core/src/store/shared/fixtures/`.
- Los artifacts viven en tablas nativas (`artifacts` y `artifact_versions`) y
  los To-dos en `todos` + `todo_migrations`, creadas de forma idempotente al
  abrir una base escribible; las bases existentes conservan sus tablas y notas
  sin migraciones destructivas (las notas solo se copian a `todos`).
  `crates/native-code-core/src/artifacts.rs` concentra el modelo, la validación
  por tipo y los límites; `visual_bridge` generaliza la capacidad efímera de
  sesión para publicar visuales y artifacts desde el turno activo.
- `sessions.blocks_json` guarda la conversación entera en medio de la fila, así
  que leer cualquier columna posterior recorre todas sus páginas. Las consultas
  que no necesitan el transcript usan `Store::shared_metadata()`, que apunta al
  índice cubriente `sessions_metadata_idx` (todas las columnas menos
  `blocks_json`). Se crea al abrir una base escribible y se rehace si la tabla
  gana columnas; sin él, las consultas van a la tabla. `native_migrations`
  anota las migraciones que recorren todo el historial para no repetirlas.
- Los transcripts se guardan **por filas**: `bot_transcripts` (metadatos y
  revisión por sesión, mantenida por triggers) más `bot_blocks` (un bloque por
  fila, con `content_hash`). Los blobs heredados de `sessions.blocks_json`
  migran una sola vez al abrir, tras un respaldo `VACUUM INTO`
  (`<db>.pre-row-blocks.bak`); una sesión con un blob escrito por un lector
  antiguo vuelve al camino del blob hasta que se reabre. `shared_write_rows`
  cachea los bloques decodificados y el número de filas por bloque, ataja las
  actualizaciones de cola y escribe solo las filas del sufijo que cambió; las
  cargas siguen leyendo el historial completo. Medidas en
  [`PERFORMANCE.md`](PERFORMANCE.md). `PendingSave` espacia los guardados de
  streaming a 20 veces lo que costó el último, entre 650 ms y 5 s.
- Preferencias nativas de GPUI: archivo `*.gpui.sqlite3` junto a la base de
  datos (p. ej. `native-code.db.gpui.sqlite3`).
- Feedback/crash: `<datos>/install_id` (UUID v4 aleatorio) y
  `<datos>/crash/last-crash.json` (marcador pendiente, solo con *Voluntary
  reports* activado).
- Directorio de **desarrollo**:
  - macOS: `~/Library/Application Support/Native Code Development/`
  - Linux: `$XDG_DATA_HOME/Native Code Development/` o `~/.local/share/Native Code Development/`
  - Windows: `%LOCALAPPDATA%\Native Code Development\`
  - Sobrescribible con `NATIVE_CODE_DATA_DIR`; base `native-code.db`.
- Builds de release: base de datos de escritorio instalada
  `ai.esagra.nativecode/native-code.db` dentro del directorio de datos de la
  aplicación (`%APPDATA%` en Windows, `~/Library/Application Support` en macOS,
  `$XDG_DATA_HOME` o `~/.local/share` en Linux). El bundle de macOS indica el
  modo de datos en `Info.plist` (`NativeCodeDataMode`).
- **Compatibilidad heredada**: `--legacy-data` / `--legacy-db RUTA` abren de
  forma explícita `com.monocode.desktop/monocode.db`; solo en ese modo se leen
  las preferencias web originales. Native Code no lee ni modifica datos de
  Monocode automáticamente (corte limpio, ver ADR 0007).

## Single instance per data directory

- `crates/native-code-core/src/single_instance.rs` acquires an exclusive lock
  before the app opens the store, applies backup restores, builds the Shell or
  starts the external grant server. The key is the resolved data directory
  (`native-code.db`'s parent), so the installed desktop data, the development
  data and any `NATIVE_CODE_DATA_DIR` sandbox are independent: one instance
  per data directory, not one per user session.
- **Windows:** named mutex `Local\NativeCode.SingleInstance.<hash>`; a named
  auto-reset event `Local\NativeCode.Focus.<hash>` carries focus requests.
  **macOS/Linux:** `flock(LOCK_EX | LOCK_NB)` on
  `<data_dir>/native-code.instance.lock` (pid is written for diagnostics only)
  and a Unix socket in the system temp directory for focus requests. The
  kernel drops both on process death, so a crashed run never leaves a lock
  that blocks the next launch; stale lock/socket files are cleaned on acquire.
- A second launch (`Acquired::Secondary`) signals the primary and exits with
  code 0 before logging into the workspace, opening the database or writing
  `external-access.json`. The primary listens on the focus channel and runs
  `shell::focus_existing`, which restores a hidden/minimized window and
  activates the app.
- **Relaunch/update:** the updater (`app_update::schedule_relaunch`, NSIS
  `/UPDATEPID`) and the GPUI/Settings restart scripts (`cx.restart()`) wait
  for the old process to exit before starting the new one. The lock is
  therefore released by normal process exit; no bypass flag is needed and a
  relaunch cannot collide with its predecessor. There is no supported
  "new window" launch that starts a second process: chat pop-ups and the dock
  are windows of the same process.
- **Grant hardening:** `external_bridge::write_grant` writes a unique temp
  file next to the grant and renames it into place; `Server::start` refuses to
  replace an existing grant whose loopback endpoint still accepts connections.
  The `Drop` cleanup still removes the file only when the token is its own.
- `--check-data` and CLI bridge subcommands (`run`, `app`, `mcp serve`, etc.)
  never acquire the lock: they read the store read-only or talk to the
  running app through its grant file.

## Rendimiento y concurrencia

- El hilo de UI no debe bloquearse con E/S de proveedores, parseo, archivos o
  persistencia: esas tareas se lanzan en el executor de fondo.
- El composer no reconstruye el transcript: las filas tienen identidades
  estables, bloques acotados y layout virtualizado; las actualizaciones en
  streaming preservan la posición del lector. Los parches en streaming no
  re-escanean el historial: `TranscriptView::patch_view` mantiene
  `latest_visuals` solo cuando un parche toca filas `visual`,
  `rebuild_rows` reindexa únicamente desde el mensaje reconstruido
  (`index_messages_from`), omite los paneles de actividad fuera de chats de Bot
  y acota la búsqueda de tools `Agent` al turno actual. El parser Markdown es
  incremental y `mend_stream`/`mend_prose` devuelven `Cow` (prestan el texto
  sin reparar y hacen escaneo ASCII rápido), mientras `split_runs` y
  `word_count` evitan dobles pasadas y el conteo Unicode en texto ASCII.
- El almacén evita trabajo O(historial) en rutas calientes:
  `Store::session_provider_matches` responde con una consulta puntual lo que
  antes cargaba todas las sesiones/remotas en cada evento de proveedor o
  guardado de contexto; `session_sidebar_metadata` deriva `worktrees` del
  mismo recorrido de `mobile_session_metadata`; `blocks::merge` cuenta las
  filas del prefijo no afectado sin proyectarlo ni clonarlo y solo proyecta la
  cola que toca el delta; y `Store::session_capabilities_many` resuelve en una
  pasada los overrides de muchos hilos (antes: dos consultas y una carga de
  roster por fila). Los llamadores del Shell resuelven las capacidades con el
  roster vivo de `Bots` en vez de recargarlo del almacén en cada update.
- El candado del almacén no se retiene en trabajos largos: `needs_you` lee un
  chat guardado por guard, `bot_track_sessions` consulta una sesión a la vez,
  el roster de Bots se normaliza y serializa antes de tomar el candado, y el
  guardado de contexto suelta el candado tras escribir el historial. Las
  actualizaciones del Shell pedidas desde `Bots` se difieren al final del ciclo
  de efectos para que el Shell nunca lea `Bots` mientras éste sigue prestado.
  El Marketplace comparte su instantánea de conectores con `Arc`, cachea el
  catálogo de respaldo y filtra/agrupa Apps y Skills por referencias,
  clonando solo las tarjetas visibles.
- La CLI de bridges/MCP y el parseo de flags de escritorio viven en
  `crates/native-code-gpui/src/cli.rs` (tabla única de comandos, salida y
  códigos de error testeables); `main.rs` conserva solo el arranque de la app.
  Los micro-benchmarks acotados viven en `store::perf_probes` y
  `transcript::perf_probes` (core y GPUI), junto a `provider::perf_probes`.
- La medición de frames de la app vive en `scripts/perf/` (`.sh` en macOS y
  `frame-run.ps1` en Windows): el replay reproducible se activa con
  `NATIVE_CODE_CLAUDE_BINARY`/`NATIVE_CODE_PERF_PROMPT` y `frame_log` escribe
  fps, layout/paint/refresh, `draw`, CPU del hilo principal (Mach o
  `GetThreadTimes`), vistas renderizadas y contadores de renders raíz. El
  reloj compartido de animaciones (`pulse`) admite `pulse::ride`: los updates
  de contenido avanzan bucles y callbacks en su mismo frame y posponen el
  timer, en vez de dejar que el stream y las animaciones pinten frames
  separados. El dock cachea un snapshot plano de hilos/Bots refrescado
  fuera de `render` para no suscribir su ventana a cada `Conversation` o
  `TranscriptView`. El transcript retiene alturas de filas `Plain`, `Actions`
  y `WorkLine` clásico con firma de estado y calcula la prosa de acciones
  sobre el rango de `source` sin clonarlo (ver `docs/VERIFICATION.md`).
- El CLI headless de conveniencia (`native-code run|wait|status|stop|export|
  automations run|inbox`) vive en
  `crates/native-code-core/src/headless_cli.rs` y se despacha desde esa misma
  tabla. Es un cliente del grant server existente: reutiliza
  `external_bridge::Client`, la sesión externa 0 y las acciones
  `sessions.*`, `events.wait`, `bots.*` y
  `automations.read`/`automations.run` (estas dos añadidas al dispatch de
  `shell/external_commands.rs` reutilizando `automations::Service` y
  `launch_automation`), sin abrir listeners ni tocar la base de datos
  directamente. El token del grant nunca se imprime; la salida `--json` es
  estable y los códigos distinguen éxito, error, uso, timeout y app no
  disponible (ver [`CLI.md`](CLI.md)). Las notas por hilo se retiraron; sus
  ajustes heredados (`thread-notes:<sessionId>`) quedan inertes en disco.
- Los visuales interactivos se ejecutan en un intérprete QuickJS acotado
  (16 MiB de memoria y 60 ms por llamada, entre otros límites; ver
  [`VISUALS.md`](VISUALS.md)). Los artifacts aplican límites propios por tipo
  (256 KiB de cuerpo, 64 KiB y validación QuickJS para visuales, 2 MiB para
  imágenes, 100 versiones retenidas) y se persisten antes de confirmar la
  publicación al hilo.
- El análisis del editor usa tree-sitter en Rust y un bundle QuickJS
  (`native-editor.js` / `native-format.js`) para lenguajes sin gramática nativa;
  ambos se regeneran desde `scripts/editor-tools/` con `npm run editor:build` y
  exponen globals `nativeCode*`.
- Mermaid se renderiza en Rust con `mermaid-rs-renderer` y el rasterizador SVG
  de GPUI, fuera del hilo de UI (ver [`MERMAID.md`](MERMAID.md)).

## Empaquetado

- `npm run dev` → `scripts/dev-native.mjs`: compila el perfil `native-dev`,
  empaqueta en macOS (`scripts/bundle-native-macos.sh`) y relanza la app con
  base de datos de desarrollo. `r` + Enter reconstruye y reinicia.
- `npm run build` → `scripts/build-native.mjs`: compila en `release`; en macOS
  genera el bundle `.app` (firma local ad-hoc por defecto).
- `scripts/package-native.mjs`: empaqueta un binario ya compilado en `.dmg` /
  `.app.tar.gz` (macOS, con notarización opcional), `.deb` / `.AppImage` /
  `.tar.gz` (Linux), `.rpm` y `.exe` NSIS (Windows).
- `scripts/package-linux.sh` compila y empaqueta la app de Linux;
  `scripts/linux/Dockerfile` es el Ubuntu 20.04 que fija la glibc mínima.
- `scripts/bundle-native-macos.sh`: construye `Info.plist`, copia iconos
  (`assets/branding/`), licencias (`docs/licenses/`, `NOTICE`, `LICENSE` y
  licencias de assets) y firma.
- El updater (`crates/native-code-gpui/src/notifications/updater.rs`) solo se
  activa si el build define endpoint y clave pública; las builds locales quedan
  con actualizaciones automáticas desactivadas.

## Dock y bandeja

- **Dock** (`crates/native-code-gpui/src/shell/dock.rs` y `shell/dock/`):
  ventana `WindowKind::PopUp` transparente de tamaño fijo en el lado derecho de
  la pantalla, abierta y cerrada por `Shell::sync_dock` según `top_dock`.
  `DockView` lee un `Snapshot` plano del Shell fuera del dibujo y le envía las
  acciones (`dock_send`, `dock_stop`, `dock_open_seat`, `dock_open_window`,
  `dock_keep`, `dock_ask_screen`).
  - `motion.rs` (muelles) y `shape.rs` (geometría y fusión de contornos en la
    CPU) no dependen de GPUI y tienen sus propias pruebas; `paint.rs` los pinta.
  - `window.rs` coloca la ventana con `SetWindowPos` y la recorta con
    `SetWindowRgn` a lo que se ve, para que el resto deje pasar los clics.
  - La ventana es `WS_EX_NOACTIVATE` (`window_style::non_activating_popup` más
    `MA_NOACTIVATE` en el fork `gpui-pre-windows`): solo un chat o un menú piden
    el teclado, y al cerrarse lo devuelven a la ventana anterior.
  - Preferencias: `top_dock`, `top_dock_autohide`, `dock_bots` y `dock_offset`.
- **Popup de hilo** (`crates/native-code-gpui/src/shell/thread_popup.rs`):
  `Shell::thread_popups` mantiene una ventana flotante por sesión (reutiliza y
  enfoca la existente; `on_window_closed` limpia la entrada). `ThreadPopupView`
  renderiza la misma entidad `Conversation` del Shell —transcript, streaming,
  aprobaciones y composer— mientras el workspace muestra un placeholder con
  «Show here» para no dibujar la conversación en dos ventanas. Es
  redimensionable, movible desde la cabecera y ofrece stop, abrir en workspace y
  cerrar; `open_thread_popup(id, false, cx)` permite aperturas automáticas sin
  robar foco.
- **Chat flotante de Bot** (`crates/native-code-gpui/src/bots/floating.rs`):
  `Bots::open_floating(id, focus, cx)` abre o reutiliza la ventana del Bot
  (rail, estado, stop, abrir en Native Code y la misma `Conversation`). Desde
  el dock se abre con **Open in a window**; `Bots::mark_seen` limpia los no leídos cuando la ventana está activa. La ventana es
  redimensionable/movible y usa el mismo tratamiento DWM sin marco.
- **Atribución y no leídos**: `DockBot` expone `state` (`bot_state()` de la
  conversación, promocionado a `working` si una sesión lanzada por el Bot sigue
  viva) y `unread` (filas `assistant` posteriores a `seen_rows`). `Mood` elige
  un solo distintivo por asiento: espera, trabajo, sin leer, terminado.
- **Bandeja** (`crates/native-code-gpui/src/tray.rs` y
  `shell/tray_icon.rs`): ventana oculta Win32 `NativeCode::Tray` con
  `Shell_NotifyIconW`, menú contextual, clic izquierdo para alternar
  visible/oculta, restauración del foco y avisos `NIF_INFO`. El menú toma el
  foreground con `SetForegroundWindow` (y `AttachThreadInput` si otra app lo
  tenía), ignora el duplicado `WM_RBUTTONUP`/`WM_CONTEXTMENU`, restaura la
  ventana previa al cerrarse y el doble clic no alterna dos veces. Cerrar la
  ventana con `close_to_tray` la oculta (`ShowWindowAsync(SW_HIDE)`) sin
  terminar procesos; `tray::set_shown` sincroniza el estado del menú aunque no
  haya render del Shell. Ver [`DOCK_TRAY.md`](DOCK_TRAY.md).

## Capa de plataforma

`crates/native-code-gpui/src/platform.rs` responde qué permite el escritorio:
`dock()`, `tray(prefs)`, `ask_screen()`, `reads_screen()`, `wayland()`,
`chat_window()` y `focus_popup()`. Las vistas y Settings preguntan ahí en vez de
mirar el sistema operativo, así que un port rellena sus respuestas en un sitio.
Lo que cambia de verdad vive en un módulo por sistema, detrás de la misma API:

| Función | Windows | Linux | macOS |
| --- | --- | --- | --- |
| Ventanas (dock, foco, región, ocultar) | Win32 en `shell/dock/window.rs` y `window_style.rs` | `platform/x11.rs` (x11rb: RandR, SHAPE, EWMH) | `platform/macos.rs` (AppKit: `NSScreen`, `NSWindow` + `ignoresMouseEvents`, `NSRunningApplication`) y `traffic_lights.rs` |
| Bandeja | `tray.rs` | `tray/linux.rs` (StatusNotifierItem) | `tray/macos.rs` (`NSStatusItem`) |
| Atajo global | `global_hotkey.rs` | `global_hotkey/linux.rs` (XGrabKey) | `global_hotkey/macos.rs` (HIToolbox `RegisterEventHotKey`) |
| Captura | `ask_screen/capture.rs` | `ask_screen/capture_linux.rs` | `ask_screen/capture_macos.rs` (ScreenCaptureKit; `CGDisplayCreateImage` antes de macOS 14) |
| Notificaciones | `notifications/platform_windows.rs` | `notifications/platform_linux.rs` | `notifications/platform_macos.rs` (`UNUserNotificationCenter`) |
| Clave del vault | DPAPI, `vault/crypto.rs` | Llavero, `vault/system_key.rs` | Llavero de macOS (`keyring`), `vault/system_key.rs` |

En Linux, `main` llama a `hide_software_vulkan()` antes de crear GPUI: deja a wgpu solo
los controladores de Vulkan con hardware, y sin ninguno pinta por OpenGL. El Vulkan por
software de Mesa anterior a la 24 abre ventanas negras. `restore_vulkan()` quita esas
variables antes de lanzar ningún terminal o motor.

En macOS (`platform/macos.rs`, `tray/macos.rs`, `global_hotkey/macos.rs`,
`ask_screen/capture_macos.rs`, `scripts/bundle-native-macos.sh`):

- **AppKit** cubre la bandeja (`NSStatusItem`), el icono del Dock que recupera la
  ventana oculta (`Application::on_reopen` → `shell::reopen`), la barra de menús
  (`app_menu.rs` con Cmd+Q/W/M/H/C/V…), los semáforos nativos
  (`traffic_lights.rs`), los paneles flotantes y la colocación/región del dock.
- **HIToolbox** registra los atajos globales (Ask the screen y Quick Composer)
  sin permiso de Accesibilidad.
- **ScreenCaptureKit** captura cada monitor; la app pide el permiso de
  Grabación de pantalla (`CGPreflightScreenCaptureAccess` /
  `CGRequestScreenCaptureAccess`) y `Settings → General` muestra **Allow…** si
  falta. Sin permiso, Ask the screen no captura y lo explica.
- **Rutas**: datos en `~/Library/Application Support`; el bundle
  `Native Code.app` declara `LSMinimumSystemVersion` 12.3, `CFBundleIconFile`
  `icon.icns`, `NSAppleEventsUsageDescription` y
  `NSMicrophoneUsageDescription`.
- **Documentos HTML**: `bots/html.rs` aloja un `WKWebView` sin puente con la
  app, con almacén no persistente, CSP sin `connect-src`/`frame-src` y
  navegación externa abierta en el navegador del sistema; de ahí viene el
  enlace de `WebKit.framework`. La interfaz y Windows/Linux no usan webview.
- La app se empaqueta con `scripts/package-macos.sh` y `scripts/package-native.mjs
  macos` (`.dmg` y `.zip` ad-hoc, o `.app.tar.gz` firmado y notarizado con
  Developer ID); ver [`RELEASES.md`](RELEASES.md#app-de-macos). La firma con
  Developer ID usa endurecimiento de runtime con
  `assets/branding/Entitlements.plist` limitado a
  `com.apple.security.device.audio-input` (sin JIT ni memoria ejecutable sin
  firma).

## Ask the screen (Windows, Linux X11 y macOS)

- **Atajo global y overlay** (`crates/native-code-gpui/src/global_hotkey.rs`,
  `ask_screen/{mod,geometry,chooser,capture}.rs`, `shell/ask_screen.rs`):
  `Alt+Q` por defecto se registra con `RegisterHotKey`/`WM_HOTKEY` sobre una
  ventana oculta del hilo de UI en Windows, `XGrabKey` en Linux y
  `RegisterEventHotKey` en macOS (sin polling en Windows; `MOD_NOREPEAT`),
  configurable en
  `Preferences::keybindings["App: Ask the Screen"]` y con preferencia
  `ask_screen`. Un conflicto de registro muestra aviso no bloqueante y nota en
  Settings → General con `Retry` y acceso a Keybindings. Al dispararse captura
  el escritorio virtual completo en memoria (GDI `BitBlt`, Per-Monitor-V2) y
  abre una ventana `PopUp` topmost por monitor; la de control recibe foco y las
  demás son `WS_EX_NOACTIVATE`. La geometría vive en píxeles físicos y se
  convierte por monitor con su escala DPI para seleccionar, mover,
  redimensionar y rehacer la región; solo la región recortada se codifica como
  PNG temporal al confirmar con `Enter` (`Esc` cancela sin enviar).
- **Envío reutilizando adjuntos** (`conversation.rs`,
  `bots/mod.rs`): `Conversation::ask_screen_submit` y `Bots::ask_screen_send`
  adoptan el PNG temporal con `Store::adopt_attachments` (o el directorio de
  adjuntos del Bot) y lo entregan al pipeline de imágenes existente. El
  chooser ofrece el Bot/hilo activo o los recientes (máx. 6+6, excluyendo
  archivados, chats de Bot, ocultos y remotos); `dock_open_thread` /
  `dock_land_bot` abren y enfocan el destino, o `dock_show` abre su chat en el
  dock si la captura salió de un asiento. El staging temporal se limpia al
  enviar, cancelar o cerrar y se poda a las 24 h. Detalle y verificación manual
  en [`ASK_SCREEN.md`](ASK_SCREEN.md).

## Webhooks entrantes

- **Motor** (`crates/native-code-core/src/webhooks/`): registro SQLite en
  `<datos>/webhooks/webhooks.db` con `public_id` opaco (`whk_…`), destino
  Bot/automation, plantilla opcional, timestamps y última entrega; el secreto
  (`whsec_…`) es una entrada del Vault (`Webhook "<nombre>" (<id>)`) y nunca se
  guarda en SQLite, logs, transcripts, listados ni respuestas de tools.
  `crypto.rs` implementa HMAC-SHA256 y comparación en tiempo constante sobre
  `X-Hub-Signature-256`, `X-Webhook-Signature` y `X-Webhook-Token`;
  `service.rs` añade validación, preview redactado (claves sensibles +
  secreto), idempotencia (`X-GitHub-Delivery`/`Idempotency-Key` 24 h o hash
  del cuerpo 10 min), rate limit (60/min por webhook) y claims de automations.
- **Receptor local** (`webhooks/server.rs`): `POST /webhooks/<public_id>` en
  `127.0.0.1:38471` por defecto (puerto configurable con fallback efímero si
  está ocupado; opción explícita `0.0.0.0` con aviso en UI). Límites: cuerpo
  256 KiB, cabeceras 16 KiB, timeouts 5 s, 16 conexiones, JSON/texto. Path
  desconocido, webhook desactivado y firma inválida comparten `401` para no
  filtrar existencia. Las respuestas son `202` aceptado, `200` duplicado,
  `400/401/411/413/415/429/503` según el caso; el self-test firmado usa el
  receptor real.
- **Entrega**: al Bot (`Bots::deliver_webhook`, `bots/mod.rs`) se encola un
  turno interno con envoltorio de datos no confiables, tarjeta `webhook` en el
  chat (`bots/cards.rs`) y notificación de finalización, con los permisos ya
  configurados en su chat; a las automations se reclama una ejecución por
  automation con trigger `{kind:"webhook", event}`
  (`automations::claim_event` + `automation_event_claims`) y el payload
  acotado entra en el prompt del run. El registro del Bot muestra sus webhooks
  en el perfil.
- **Ciclo de vida** (`crates/native-code-gpui/src/shell/webhooks.rs`): el
  receptor arranca con el primer webhook activo, se reinicia al cambiar
  puerto/LAN/estado y se detiene al desactivar el último o al salir; los
  errores de enlace se exponen en `ServerStatus` y en Settings → Webhooks.
- **UI y agentes**: `settings/pages/webhooks.rs` (lista, URL con copiar,
  secreto enmascarado/copiar/rotar, modal crear/editar, borrar con
  confirmación, «Send test», entregas redactadas, puerto/LAN), tipo «Webhook»
  en el editor de triggers (`automations/{trigger_menu,editor}.rs`), acciones
  `webhooks.*` con scoping en app access/CLI (`bot/api.rs`,
  `app_access.rs`, `shell/app_commands.rs`, `bots/host.rs`) y guía
  `native-code webhooks docs` (`webhooks/docs.rs`, `webhooks_bridge.rs`).
  Detalle y límites en [`WEBHOOKS.md`](WEBHOOKS.md).

## Telegram por Bot

- **Motor** (`crates/native-code-core/src/telegram/`): `types.rs` (conexión,
  vistas sin token, chats, `TelegramOrigin` en `Message`, envoltorio no
  confiable y troceado a 4096), `api.rs` (Bot API sobre `ureq` con `getMe`,
  `getWebhookInfo`, `deleteWebhook`, `getUpdates` y `sendMessage`; mapea
  401/409/429/red y redacta el token de cualquier error), `service.rs`
  (SQLite `<datos>/telegram/telegram.db` con conexiones, chats y
  `telegram_updates` para offset/dedupe; token solo en el Vault con tag
  `telegram`; emparejamiento de un solo uso y autorización en backend),
  `runner.rs` (un worker de long polling por conexión habilitada con backoff,
  `retry_after` en 429, parada limpia y errores claros en 401/409) y
  `tools.rs` (`telegram.*` con scoping Bot/Operator).
- **App** (`crates/native-code-gpui/src/shell/telegram.rs`): arranca los
  runners con las conexiones activas de Bots no archivados, los reconcilia al
  cambiar conexiones o archivar Bots y los para al salir. Despacha mensajes
  autorizados a `Bots::deliver_telegram` (tarjeta `telegram` en el transcript y
  turno interno con envoltorio no confiable), resuelve `/start`, `/help`,
  `/new`, `/status` y `/stop`, y reenvía solo las respuestas de turnos con
  `Message.telegram` (`TelegramOutbound`) al chat de origen.
- **UI y agentes**: `settings/pages/telegram.rs` (asistente BotFather, token
  enmascarado en Vault, estado del runner, código/deep link con copiar y
  regenerar, chats vinculados con desvincular y desconexión con confirmación),
  chip de estado en el perfil del Bot (`bots/profile.rs`), acciones
  `telegram.*` en app access/CLI (`bot/api.rs`, `app_access.rs`,
  `shell/app_commands.rs`, `bots/host.rs`) y `native-code telegram docs`
  (`telegram/docs.rs`, `telegram_bridge.rs`). Detalle en
  [`TELEGRAM.md`](TELEGRAM.md).

## Disparadores de eventos de apps conectadas (Composio Triggers)

- **Modelo** (`crates/native-code-core/src/automations.rs`): `trigger_kind:
  "app_event"` en `AutomationTrigger` con `app`, `event` (slug del trigger
  type), `triggerConfig` (objeto JSON ≤ 16 KiB), `account` (etiqueta/id de
  cuenta multi-cuenta), `filter` (≤ 400), `notifyBot` y `subscription`
  (`AppEventSubscription`: estado `subscribed`/`paused`/`error`, `triggerId`
  `ti_…`, tipo `webhook`/`poll`, cuenta resuelta, huella de configuración,
  error, intentos, `lastPollAt`). Validación y normalización retrocompatibles;
  `claim_event` acepta `event_kind: "app_event"` y exige coincidencia de app,
  slug, instancia y cuenta; la deduplicación durable sigue en
  `automation_event_claims` con clave `app_event:<instancia>:<deliveryId>`.
  Tablas nuevas `app_event_deliveries` (últimas 50 por trigger, preview
  redactado) y `app_event_cleanup` (borrados pendientes en Composio que
  sobreviven al borrado de la automation).
- **Reconciliación y entrega** (`crates/native-code-core/src/app_events.rs`):
  `plan_sync`/`execute_sync`/`apply_sync` crean/re-habilitan la instancia con
  `POST /trigger_instances/{slug}/upsert`, la pausan/reactivan con
  `PATCH /trigger_instances/manage/{id}` y la borran con `DELETE` (idempotente
  ante 404/409/410), con backoff y errores persistidos. `poll_targets`/
  `execute_poll`/`apply_poll_results` consultan
  `POST /internal/trigger/logs` (fallback porque el receptor loopback no es
  público para el webhook de Composio), solapan 120 s, filtran el payload
  (`ruta=valor`, `!=`, `&&` o texto), registran entregas y reclaman runs con
  prompt envuelto en datos no confiables. `claim_test_event` genera un evento
  sintético local sin tocar Composio.
- **Conectores** (`crates/native-code-core/src/connectors/`): `ComposioClient`
  añade `list_trigger_types` (paginado ≤ 50), `upsert_trigger`,
  `set_trigger_status`, `delete_trigger` y `list_trigger_logs`; `service.rs`
  resuelve la cuenta conectada (`app_event_upsert`), expone `catalog_apps`,
  `app_accounts` y `trigger_types` con caché por toolkit en
  `trigger-cache.json` (TTL 24 h) y `AppEventBackend`. Endpoints y fuentes en
  [`CONNECTORS.md`](CONNECTORS.md#triggers-de-apps-conectadas-composio-v31) y
  detalle funcional en [`AUTOMATIONS.md`](AUTOMATIONS.md).
- **GPUI**: `shell/automation_runs.rs` añade `poll_app_events` (tick de 30 s
  con secciones cortas de mutex: sincroniza, hace polling, lanza runs y entrega
  tarjetas), `bots/mod.rs` + `bots/cards.rs` publican la tarjeta `app_event`
  en el chat del Bot sin iniciar otro turno y `bots/host.rs` sincroniza tras
  acciones `automations.*` de Bots; el editor
  (`automations/{editor,trigger_menu}.rs`) añade el trigger «App event» con
  selector de app/tipo/cuenta desde el catálogo cacheado, config/filtro, estado
  de suscripción, «Test», «Retry» y últimas entregas.

## Dictado de voz (STT)

- **Núcleo** (`crates/native-code-core/src/stt/`): TinyASR 0.1.0 (Apache-2.0,
  Zipformer INT4, streaming + segunda pasada, Silero VAD, end-of-turn),
  catálogo de packs fijados en `catalog.rs` con revisión de Hugging Face y
  SHA-256, descarga/progreso/reintento/borrado en `<datos>/stt/models`,
  captura multiplataforma con cpal (WASAPI/CoreAudio/ALSA), resampler a
  16 kHz mono (sinc con ventana Blackman) y decodificador WAV. Sin GPUI.
- **UI** (`dictation.rs`, `conversation.rs`, `settings/pages/voice.rs`):
  botón de micro en el composer con estados (grabando/transcribiendo/parcial/
  descarga/error), parada por clic o VAD, cancelación con Esc, inserción del
  texto en el cursor sin enviar, atajo reasignable (`Chat: Toggle Dictation`,
  por defecto Ctrl/⌘+Alt+V) y Ajustes → Voice con idioma, pack, descarga,
  tamaño en disco y borrado. Detalle en [`VOICE.md`](VOICE.md).

## Deuda técnica conocida (ver ROADMAP)

- El icono Liquid Glass `Assets.car` de macOS 26 queda pendiente; el bundle de
  macOS usa el `icon.icns` propio y la plantilla monocroma en la barra de menús.
- La app móvil heredada (`mobile/`) no forma parte de este repositorio público
  (excluida en `.gitignore`) y queda pendiente de adaptar (F4).
- Los identificadores heredados permitidos tras F0 están acotados en la
  allowlist del [`ADR 0007`](adr/0007-nomenclatura-y-datos-native-code.md).
- Los bundles del editor y de ajustes se regeneran desde el proyecto Node
  separado `scripts/editor-tools/` (F2); no forman parte del build de la app y
  requieren `npm ci --prefix scripts/editor-tools` solo para regenerarlos.
- El feed de actualizaciones y el proceso de releases propios existen desde F5
  ([`RELEASES.md`](RELEASES.md)): `latest.json` firmado con clave Ed25519 propia,
  updater nativo y `npm run release`. Siguen pendientes la firma Authenticode
  real de Windows, la firma Developer ID con notarización de macOS (hoy ad-hoc)
  y la firma GPG de los paquetes de Linux.
- El objetivo principal es Windows 10/11 x64, con versión de escritorio para Linux
  x86_64 y macOS (Intel y Apple Silicon). La verificación de plataforma es desigual (ver
  [`LIMITATIONS.md`](LIMITATIONS.md) y [`VERIFICATION.md`](VERIFICATION.md)).
