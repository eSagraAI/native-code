# Computer Use nativo (Windows + Cua Driver) y capacidades por hilo/Bot

Native Code incorpora **Computer Use** en Windows mediante [Cua Driver](https://github.com/trycua/cua/tree/main/libs/cua-driver)
como motor externo, con el mismo patrón que el navegador integrado: un servicio
en el proceso de la app, un runtime privado del driver y un puente efímero por
turno para los proveedores (MCP stdio `computer-mcp` + CLI
`native-code computer …`).

El diseño es **no intrusivo por defecto**: el agente observa y actúa en segundo
plano sobre ventanas concretas (UI Automation + mensajes de ventana dirigidos al
HWND, con el cursor overlay propio de Cua Driver) sin robar el foco, sin mover
el cursor real y sin cambiar la ventana en primer plano. El primer plano queda
como escalado explícito, desactivado salvo que el usuario lo permita en
Settings → Computer Use.

> **Bots.** Esta guía describe Computer Use sobre este PC. Un Bot usa por
> defecto un escritorio Linux en Docker con las mismas herramientas `computer_*`,
> y solo llega a este PC si se le permite: ver
> [`BOT_DESKTOPS.md`](BOT_DESKTOPS.md).

> **Mac remoto.** Un Bot que vive en un Mac usa este mismo Computer Use sobre el
> escritorio de ese Mac, a través de Native Code Host. Ver
> [«En un Mac remoto»](#en-un-mac-remoto).

## Decisión arquitectónica (2026-12-16)

### Versión, licencia y procedencia verificadas

| Elemento | Valor |
| --- | --- |
| Release fijada de Cua Driver | **`cua-driver-rs-v0.87.0`**, publicada el 2026-12-27T07:34:36Z (GitHub API de `trycua/cua`; etiqueta GitHub `pre-release` por la política del monorepo, SemVer estable según sus notas; las releases `cua-driver-rs-*` son independientes de Cua Spaces/SDK) |
| Releases intermedias revisadas | `0.82.0`, `0.82.1`, `0.83.0`, `0.84.0`, `0.84.1`, `0.85.0`, `0.86.0`, `0.87.0` (2026-12-27) |
| Repositorio / crate | `https://github.com/trycua/cua`, `libs/cua-driver` (Rust workspace `libs/cua-driver/rust`) |
| Licencia del driver | **MIT** (`LICENSE.md` del repo, Copyright (c) 2025 Cua AI, Inc.; `workspace.package.license = "MIT"`). Copia en [`docs/licenses/LICENSE-CUA-DRIVER-MIT`](licenses/LICENSE-CUA-DRIVER-MIT). La extensión opcional `cua-perception` (OmniParser/AGPL) **no** se usa ni se instala |
| Build de referencia | `git_sha 58fd2cf726de` (`58fd2cf726de3cfae1cba29e0498a2fd97b2bdd1`), `cua-driver.exe` SHA-256 `4b90fd6bd42090d3fe168d0f9831f43144c51302d6c60ddf6b0054be649f9d57` (30 275 408 bytes) |
| Asset Windows x64 | `https://github.com/trycua/cua/releases/download/cua-driver-rs-v0.87.0/cua-driver-rs-0.87.0-windows-x86_64-binary.zip` (27 014 034 bytes) |
| SHA-256 del ZIP | `5a0ceb799f8d7660f9479e47ade86c0c8b255886147d075bcec2581b87d63f78` (coincide con `checksums.txt` de la release) |
| SHA-256 Linux CLI | x86_64 `cfa4e0088dd8d75933021a1335cbec99a426407a6001dcbfb1a716ba798eab64`, arm64 `dd5edb532a7ce8b3697eb6ae3f4f3ef4cb17d09e2d13910e73fe57e2cb2ac409` (los usa la imagen `native-code-cua:*`) |
| Versión mínima soportada | `0.76.0`; versión fijada y probada: `0.87.0`. El arranque añade `--legacy-mcp` solo desde `0.82.0` (`LEGACY_MCP_SINCE`), la primera versión con la superficie individual fuera de `tools/list`; las instalaciones 0.76–0.81 lo rechazarían |
| Instalador oficial alternativo | `irm https://cua.ai/driver/install.ps1 \| iex` (botón «Copy install command» en Settings) |

Actualizado el 2026-12-27: se descargó el ZIP oficial de `0.87.0`, se verificaron
sus SHA-256, se ejecutó `cua-driver.exe --version` (`cua-driver 0.87.0`),
`cua-driver doctor --json` (`build.version=0.87.0`,
`build.exe_sha256=4b90fd…`, `build.git_sha=58fd2cf726de…`, `ok=true`, 10
probes: `binary`, `install dir`, `home dir`, `telemetry` desactivada,
`interactive session`, `UI Automation`, `EnumWindows visible` y los probes de
`Browser`) y se listó `tools/list` con `mcp --direct` (3 tools packed: `apps`,
`computer`, `browser`) y con `--legacy-mcp` (38 tools individuales en Windows).
El ZIP incluye ahora `cua-driver.exe`, `cua-driver-uia.exe`, `cua_driver_sdk.dll`,
`cua_driver_node_runtime.node` y `cua_driver_abi.h`; la instalación gestionada
extrae y conserva todo el directorio y sigue verificando el SHA-256 de
`cua-driver.exe`.

Contrato 0.81.1 → 0.87.0 y adaptación de Native Code:

- **Superficie packed por defecto (0.82.0+).** `mcp --direct` lista solo
  `apps`, `computer` y `browser`. Native Code sigue mapeando sus `computer_*`
  sobre las tools individuales y pide el registro completo con `--legacy-mcp`
  desde 0.82.0; el runtime remoto del contenedor (`nc-driver.sh`) hace lo mismo.
- **Tools retiradas.** `verify_state` (0.87.0), `zoom`, `move_cursor`,
  `double_click`, `right_click`, `hotkey`, `get_cursor_position` y
  `get_screen_size` (0.86.0) ya no existen en el registro. Native Code conserva
  su superficie sin perder funciones:
  - `computer_press_key` envía `press_key` con `key` + `modifiers`.
  - `computer_click`/`computer_drag` usan `count`/`button` (sin `double_click`/
    `right_click`); se elimina `fromZoom` y se añade `captureId` y
    `coordinate_space` en el driver.
  - `computer_move_cursor` se mapea a `hover` (solo mueve el cursor overlay en
    ventana; `scope:"desktop"` mueve el puntero real y sigue bloqueado en
    background-only).
  - `computer_zoom` se implementa en Native Code sobre una captura display-only
    a resolución nativa (`get_window_state`), recortando y codificando JPEG con
    `image`; no invalida tokens.
  - `computer_verify` se evalúa en Native Code leyendo `get_window_state`
    (`tree_format:"elements"`) y aplicando los mismos predicados
    (`window`/`element`) con espera y `stableSamples`; `unknown` nunca es éxito.
  - `computer_steps` traduce los nombres antiguos `double_click`, `right_click`,
    `hotkey` y `move_cursor` a `click`/`press_key`/`hover` y pasa los argumentos
    exactos que exige `run_steps` (0.87.0 ya no busca destinos por
    `role`/`name`/`app`/`window` ni acepta `wait_for`/`expect` dentro del lote;
    `observe` sigue disponible). La guía documenta el contrato nuevo.
- **Manifiesto bounded.** Un manifiesto que nombra `verify_state` (o cualquier
  tool retirada) no carga en 0.87.0. La lista de tools permitidas se actualizó
  al registro vigente (sin `double_click`/`right_click`/`hotkey`/`move_cursor`/
  `verify_state`/`zoom`/`get_cursor_position`/`get_screen_size`; con `hover` y
  `run_steps`). Verificado en modo bounded real: permite Mapa de caracteres /
  Notepad y rechaza `cmd.exe`.
- **Motor browser legacy retirado (0.85.0+).** Native Code no usa las tools de
  browser del driver; el navegador integrado es propio.
- **Linux/X11/Wayland.** 0.87.0 estandariza Wayland en Portals/`ext`/`wlr` y
  mantiene X11/Xvfb sin cambios; el escritorio de Bot fija
  `XDG_SESSION_TYPE=x11` y se verificó con Docker real (ver
  [`docs/VERIFICATION.md`](VERIFICATION.md)).
- **Windows heredado de 0.84–0.87.** Rescalado de capturas PrintWindow en DPI
  virtualizado, verificación de `explorer.exe`, colocación de cursor antes de
  clics, `type_text` en Notepad empaquetado, foco restaurado tras input
  foreground, lecturas UIA más rápidas y rechazo de ventanas colgadas.

Cua Driver se distribuye como binario Rust independiente (sin Python/Node en
runtime). Native Code **no** incrusta el binario en el repo ni en el instalador:
lo detecta o lo descarga bajo demanda, con verificación SHA-256 del archivo y
del ejecutable, en `<datos>/computer/driver/` (datos aislados de la app; no toca
la instalación del usuario en `%LOCALAPPDATA%\Programs\Cua` ni un daemon global).

Orden de detección: `NATIVE_CODE_CUA_DRIVER_PATH` → copia gestionada en
`<datos>/computer/driver/cua-driver.exe` → instalación estándar por usuario →
`PATH`.

### Alternativas evaluadas

| Alternativa | Ventajas | Riesgos / costes | Decisión |
| --- | --- | --- | --- |
| **Cua Driver como proceso MCP privado (`cua-driver mcp --direct`, stdio)** | Motor maduro en Rust para Windows (UIA, PostMessage, SendInput, overlay, snapshots con tokens, verificación, manifiestos de permisos); sin runtime Python/Node; sin daemon global ni privilegios de administrador; el proceso vive y muere con Native Code | Proceso hijo adicional y ~20–40 MB de RSS; algunas toolkits rechazan input en segundo plano (`background_unavailable`) | **Elegida** |
| `cua-driver serve` (daemon) + `--socket` | Varias apps pueden compartir el runtime; overlay propio del daemon | Estado global que sobrevive a la app, conflicto con daemons del usuario, named pipes y limpieza de procesos; el modo de permisos queda fijado en un proceso ajeno | Descartada para esta entrega (se reporta si existe, no se usa) |
| SDK Rust/C ABI o FFI (`cua-driver-sdk` / UniFFI) | Sin proceso hijo; integración en proceso | API inestable entre versiones, compilación cruzada pesada, empaquetado de `cua_driver_sdk.dll` y helpers UIA, riesgo de romper el build con cada release | Descartada; se reevaluará si el ABI se estabiliza |
| “Copia” aislada del escritorio (VM, sesión virtual, virtual display) | Aislamiento total del escritorio real | No es viable dentro de la app: un virtual display requiere driver de kernel firmado (IddCx); una sesión/VM exige hipervisor o RDP con credenciales; los escritorios virtuales de Windows no aíslan input/foco; el coste de CPU/RAM y packaging es desproporcionado | Descartada como copia completa; se implementa el mejor modo background real (ventana objetivo + capturas + cursor overlay + PiP) y se documentan límites |
| Python/Node + `cua-driver` MCP directo desde el proveedor | Menos código de integración | Añade runtime no nativo, impide Settings/estado/doctor/PiP coherentes y expone el puerto/CLI sin capability por turno | Descartada |

### Proceso y ciclo de vida

```
GPUI (Settings, PiP, composer Tools)
  │
  ▼
ComputerService (crates/native-code-core/src/computer/)
  │  estado, doctor, instalación gestionada, screenshots, stream de preview
  ├── McpClient stdio ──► cua-driver mcp --direct  (runtime privado, stdio)
  │                         UIA · PostMessage · overlay · capturas · manifests
  └── computer_bridge (loopback del proceso + token estable por sesión, puerta de turno activo)
        ├── MCP stdio `native-code computer-mcp` (Claude/Codex/ACP)
        └── CLI `native-code computer …` (OMP/Pi/OpenCode/resumed ACP)
```

- El runtime se arranca **perezosamente** en la primera tool de un turno con
  Computer Use activo (o al activar/Reiniciar en Settings) y se para al
  desactivar, al cambiar el modo de permisos y al salir de la app.
- `mcp --direct [--legacy-mcp]` es privado de Native Code. Se limpian del entorno
  las variables de autorización heredadas (`CUA_DRIVER_DANGEROUSLY_BYPASS_APPROVALS`,
  etc.) y se fija el modo (`standard` o `bounded`) por entorno; nunca se usa
  `unrestricted`. `--legacy-mcp` se añade solo si la versión detectada es
  >= `0.82.0`.
- Telemetría de Cua Driver desactivada para este proceso
  (`CUA_DRIVER_RS_TELEMETRY_ENABLED=false`, `CUA_DRIVER_RS_UPDATE_CHECK=false`,
  `CUA_DRIVER_DISABLE_RUN_SCRIPT=1`). `run_script` de Cua Driver no se expone.
- Protocolo MCP legacy `2025-06-18` (soportado por 0.76.x–0.87.x), JSON-RPC 2.0
  por líneas, hilo lector dedicado, un id por llamada, timeout por tool (20–35 s;
  70 s para `computer_steps`), shutdown ordenado por EOF de stdin y kill del
  árbol solo si no sale en 1,5 s. Un timeout invalida y reinicia el runtime.
- El contenedor de Bot (`nc-driver.sh`) arranca `cua-driver serve` por sesión y
  conecta `cua-driver mcp --socket` con `--legacy-mcp` si el binario lo soporta
  (0.87.0 lo exige para listar las tools individuales que usa Native Code).
- Las sesiones del driver se etiquetan `nc-<session_id>`: los snapshots y tokens
  de una conversación quedan aislados de los de otra. El stream de preview usa
  su propia etiqueta `nc-preview` con `display_only:true` para no tocar
  snapshots ni tokens del agente.

### Requisitos y límites de Windows

- Windows 10/11 x64 con sesión de escritorio interactiva adjunta y UI Automation
  (el doctor de Cua Driver lo comprueba). Sin administrador.
- **Modo background real**: `get_window_state` captura cada ventana y la UIA
  expone sus controles; las acciones dirigen input al HWND/elemento (UIA
  Invoke/ValuePattern, PostMessage) y el cursor overlay del driver indica dónde
  actúa el agente sin mover el puntero real. `launch_app` arranca apps ocultas
  (`SW_SHOWNOACTIVATE`).
- **Límite real**: no existe en Windows una API pública para clonar el
  escritorio de forma aislada por app sin hipervisor/RDP/driver de pantalla
  virtual firmado. Por tanto no hay una “segunda pantalla” separada: se observa
  el escritorio real, pero el input en segundo plano se entrega ventana a
  ventana. Algunas toolkits (contenido Chromium/Electron, ciertos controles UWP
  y combinaciones con modificadores) rechazan input en segundo plano con
  `background_unavailable`; solo con «Stay in the background» desactivado puede el
  agente reintentar esa acción concreta en primer plano (`delivery_mode:
  "foreground"`, activación breve + `SendInput` real). `computer_focus`
  (`bring_to_front`) y el input con `scope:"desktop"` también quedan bloqueados
  en modo background-only.
- En **Limited** (`bounded`) solo se admiten apps de una allowlist generada en el manifiesto
  (Notepad —resuelto a su ejecutable real de WindowsApps en Win11— y Mapa de
  caracteres si existen); el resto devuelve `bounded_resource_outside_manifest`.
- Capturas: PNG/JPEG acotados por `maxDimension` (1280 por defecto), guardados
  en `<datos>/computer/screenshots/` con poda a 80 archivos; adjuntados como
  imagen MCP si su base64 cabe en 4,5 MB.

## Capacidades unificadas (Browser, Cloud Sandboxes, Vault, Email, Connectors)

`crates/native-code-core/src/capabilities.rs` define el modelo compartido:

- `Capability::{Browser, Sandbox, Vault, Email, Connectors}` con
  `CapabilityOverride::{Inherit, On, Off}` por hilo y por Bot.
- **Computer Use ya no tiene override por hilo ni por Bot**: es un único ajuste
  global (`computer_use_enabled` en `Preferences`). La variante `Computer` se
  retiró de `Capability`/`CapabilityOverrides`; los datos guardados antiguos con
  `"computer":"on|off"` se leen sin error y se ignoran (`serde` ignora el campo
  desconocido, `Capability::from_id("computer")` devuelve `None`). El runtime
  usa `GlobalCapabilities.computer` y `EffectiveCapabilities.computer` con
  origen siempre `Global`.
- `GlobalCapabilities { browser: true, computer: false, sandbox: true, vault:
  false, email: false, connectors: false }` en `Preferences` de GPUI
  (`browser_enabled`, `computer_use_enabled`, etc.).
- Persistencia por hilo: `Store::session_capabilities/save_session_capabilities`
  (clave `session-capabilities:<id>` en `native_settings`) y por Bot:
  `Bot.capabilities`.
- Precedencia para las capacidades con override: **override de hilo → override
  de Bot (si el hilo pertenece al Bot, incluida su chat principal y sesiones
  lanzadas) → global**.
- El runtime del turno (`runtime.rs`) resuelve las capacidades efectivas al
  iniciar cada turno (store fresco) y solo entonces inyecta los bridges
  `native_code_*` (MCP/CLI) y sus instrucciones; Computer Use depende solo de
  `computer_use_enabled`. Funciona igual para hilos normales, chats de Bots,
  sesiones lanzadas y hábitos.
- La UI de Browser usa la misma resolución (`Shell::active_capabilities`):
  - Hilos normales: el hub del sidebar derecho oculta `Open Browser` y la
    pestaña `Browser` desaparece cuando Browser está desactivado para el hilo.
  - Bots: el panel del Bot muestra `Open Browser` (`bot-overview-Browser`) solo
    si Browser está activo para ese Bot.
  - El menú **Tools** del composer ofrece switches por hilo para Browser, Cloud
    Sandboxes, Vault, Email y Connectors (sin fila de Computer Use), mostrando
    estado efectivo y origen. El perfil del Bot ofrece los mismos overrides.

## Settings → Computer Use

Página global y simple en Settings (grupo *Agents*), sin enumerar hilos ni
Bots (antes se cargaban hasta 50 hilos con sus overrides solo para pintar esa
lista; se eliminó esa carga y los campos `threads`/`CapabilityTarget` de
`SettingsContext`):

- **Computer Use**: toggle global (persistido, arranca/para el runtime),
  **Apps agents can use** (*Standard* / *Limited*, que es el modo `bounded` del
  driver), **Stay in the background** activado por defecto y **Live preview**.
- La fila **Engine** solo aparece cuando hay que instalar o actualizar el
  driver.
- **Other tools**: toggles globales del navegador integrado (**Built-in
  browser**) y de las apps conectadas (**Connected apps**, con **Browse apps**
  hacia Marketplace). Cloud Sandboxes, Vault y Email tienen el suyo en su
  propia página.
- **Engine and diagnostics** (colapsado): versión, ruta, runtime privado,
  servicio del sistema detectado (no usado) y resultado de
  `cua-driver doctor --json`. Su menú **⋯** reúne *Run diagnostics*, *Restart
  engine*, *Test live preview*, *Repair install* / *Reinstall*, *Copy install
  command* y *Open docs*.
- Se retiraron los grupos `Threads` y `Bots` (`capability-threads`,
  `capability-bots`), la búsqueda `capability-overrides` («Thread and Bot
  access») y el estado `SettingsView::mcp_*`/`threads` asociado.

## Tools para modelos

Guía completa bajo demanda: `computer_docs` (MCP) /
`native-code computer docs` (CLI). Salidas de texto compactas, sin JSON envuelto;
las capturas se guardan y se adjuntan como bloque `image` en MCP (en CLI se
imprime la ruta).

| Tool | Argumentos principales | Resultado |
| --- | --- | --- |
| `computer_docs` | `{}` | Guía de uso, reglas background-only, tokens y seguridad |
| `computer_status` | `{}` | Versión/ruta del motor, modo, runtime, doctor compacto |
| `computer_apps` | `query?`, `runningOnly?` | Apps en ejecución o búsqueda compacta en instaladas |
| `computer_windows` | `app?`, `pid?`, `onScreenOnly?` | Ventanas con `window_id`, pid, app, título, bounds y flags |
| `computer_launch` | `path?`, `name?`, `aumid?`, `args?`, `urls?` | Lanza oculta; devuelve pid/ventana y `app_pid` en apps Store alojadas (`ApplicationFrameHost`) |
| `computer_focus` | `pid`, `windowId?` | Trae al frente (bloqueado en background-only) |
| `computer_quit` | `pid` | Termina el proceso indicado |
| `computer_snapshot` | `pid`, `windowId`, `query?`, `includeScreenshot?`, `maxElements?`, `maxDepth?`, `since?`, `timeoutMs?`, `maxDimension?` | Árbol UIA compacto + token `<snapshotId>:N` + screenshot acotado; diff con `since` |
| `computer_screenshot` | `pid`, `windowId`, `maxDimension?` | Solo captura (no invalida tokens) |
| `computer_desktop` | `maxDimension?`, `metadataOnly?="display"\|"pointer"` | Captura del monitor primario + `capture_id` (solo lectura) o solo metadatos de pantalla/puntero |
| `computer_zoom` | `pid`, `windowId`, `x1..y2` | Recorte JPEG local (Native Code) de una captura display-only a resolución nativa; no invalida tokens |
| `computer_click` | `pid?`, `windowId?`, `scope?`, `elementToken?`, `x?`, `y?`, `button?`, `count?` (2 = doble), `action?` (`select`/`expand`/`collapse`), `deliveryMode?`, `modifier?`, `captureId?` | Click por token (UIA Invoke/expand) o píxel ventana; efecto/ruta/modo |
| `computer_type` | `pid?`, `windowId?`, `scope?`, `elementToken?`, `x?`, `y?`, `text`, `deliveryMode?`, `delayMs?` | Con token escribe vía ValuePattern y verifica readback; si no, texto al foco |
| `computer_press_key` | `pid?`, `windowId?`, `scope?`, `elementToken?`, `x?`, `y?`, `key`, `modifiers?`, `deliveryMode?` | Tecla única o chord: ambos van como `press_key` con `modifiers` (0.82+ retiró `hotkey`) |
| `computer_set_value` | `elementToken`, `value`, `pid?`, `windowId?`, `deliveryMode?` | Valor UIA directo |
| `computer_scroll` | `pid?`, `windowId?`, `direction`, `amount?`, `by?`, `scope?`, `elementToken?`, `x?`, `y?`, `deliveryMode?` | Scroll por ticks o página |
| `computer_drag` | `pid?`, `windowId?`, `scope?`, `fromX/fromY/toX/toY`, `button?`, `durationMs?`, `modifier?`, `deliveryMode?` | Arrastre ventana-local |
| `computer_move_cursor` | `x`, `y`, `scope?=window\|desktop` | Mapea a `hover` (0.86+ retiró `move_cursor`): overlay en ventana; `desktop` mueve el puntero real y se bloquea en background-only |
| `computer_verify` | `pid`, `windowId`, `expect[]`, `includeScreenshot?`, `timeoutMs?`, `stableSamples?` | Evaluado en Native Code sobre `get_window_state` (`elements`) porque 0.87.0 retiró `verify_state`; `satisfied`/`unsatisfied`/`unknown`, nunca éxito desde `unknown` |
| `computer_steps` | `steps[]` (1–64), `pid?`, `windowId?`, `deliveryMode?`, `foregroundFallback?`, `observe?`, `delayMs?` | Lote `run_steps` de acciones exactas (`{tool,args}`: click/type_text/set_value/press_key/scroll/drag/hover); traduce `double_click`/`right_click`/`hotkey`/`move_cursor`; sin búsqueda por rol/nombre ni `wait_for`/`expect` (0.87.0) |

Notas de contrato:

- Los tokens son `<snapshot_id>:N`; el siguiente `computer_snapshot` de la misma
  ventana en el mismo hilo los invalida (`stale_element_token` accionable).
- Toda acción devuelve `effect=confirmed|unverifiable|suspected_noop`,
  `route`, `delivery` y, si existe, `escalation`. `unverifiable` no es éxito.
  `computer_press_key` en background entrega la tecla por PostMessage y suele
  reportar `effect=unverifiable` (el driver no puede leer de vuelta el efecto de
  una tecla suelta); no es un fallo de entrega. Errores incluyen código y `Next:`
  accionable: `background_unavailable` (distingue si background-only está
  activo), `stale_element_token`, `bounded_resource_outside_manifest`,
  `ambiguous_window_target`, etc.
- `computer_verify` acepta predicados `{element:{selector:{role?,
  label_contains?},exists?,value_equals?,enabled?,selected?}}` y
  `{window:{exists?,bounds?}}`. Native Code los evalúa sobre la lista
  `elements` de una lectura fresca `get_window_state` (equivalente al retirado
  `verify_state`); los elementos dentro de un subárbol `Document`/`WebArea`
  devuelven `status=unknown` con `unknown_reason=untrusted_source` si no hay un
  control nativo que satisfaga el predicado. `unknown` nunca es éxito.
- `computer_zoom` recorta en Native Code (JPEG) una captura display-only a
  resolución nativa; las coordenadas son las mismas del PNG de
  `computer_snapshot` y los tokens siguen válidos.
- `computer_press_key` con `modifiers` se envía como `press_key(modifiers)` en
  lugar de `hotkey`; un chord que el target rechaza en background devuelve
  `background_unavailable` con la indicación de reintentar en foreground solo si
  el usuario lo permite. `computer_steps` acepta los nombres antiguos
  `double_click`/`right_click`/`hotkey`/`move_cursor` y los traduce.

### CLI y MCP por turno

Variables efímeras (nunca persistidas):
`NATIVE_CODE_COMPUTER_ENDPOINT`, `NATIVE_CODE_COMPUTER_TOKEN`,
`NATIVE_CODE_COMPUTER_SESSION`, `NATIVE_CODE_COMPUTER_EXECUTABLE`.

```sh
native-code computer docs
native-code computer windows --json '{}'
native-code computer snapshot --json '{"pid":1234,"windowId":5678}'
echo '{"pid":1234,"windowId":5678}' | native-code computer snapshot --input -
native-code computer call computer_click --json '{"pid":1234,"windowId":5678,"elementToken":"s00000001:4"}'
```

`native-code computer-mcp` habla MCP JSON-RPC por stdio (sin salida extra por
stdout), valida token y sesión en tiempo constante y añade bloques `image` para
capturas. El servidor loopback escucha solo en `127.0.0.1`, limita conexiones y
muere al terminar el turno (`computer_bridge.rs`).

## Preview en vivo (PiP compartido con el navegador)

- `floating_pip.rs` comparte carcasa, cabecera arrastrable, footer, asa de
  redimensión, placeholder y `clamp_rect` entre `browser_pip.rs` y
  `computer_pip.rs`; el estado de geometría es `FloatingPipState` (persistido en
  el workspace como `pip_browser` y `pip_computer`).
- La tarjeta `ComputerPip` aparece automáticamente al empezar a actuar el agente
  (preferencia `computer_use_preview` activada), se arrastra/redimensiona y se
  recorta a la ventana. Cabecera: app + ventana + estado (`Working`/`Paused`/
  `Ready`/`Error`), botón de Settings → Computer Use y cerrar. Cerrar la tarjeta
  la suprime para el turno actual; se reabre en el siguiente turno con actividad.
  No toma foco del teclado ni intercepta clics fuera de su superficie.
- **Stream real, no solo última captura**: mientras el PiP está visible y hay un
  turno de Computer Use activo, un hilo dedicado (`nc-cua-stream`) captura
  periódicamente la ventana objetivo con `get_window_state {display_only:true,
  include_accessibility_tree:false, max_image_dimension:640}` (~290 ms por
  captura de ventana medido con 0.76.3; contrato de captura estable en 0.87.0) o el
  escritorio con `get_desktop_state`
  (~65 ms). El driver hace el downscale antes de codificar el PNG; Native Code
  decodifica a RGBA, guarda **un único frame** (se descarta el anterior, sin
  cola) y lo entrega al PiP por secuencia. El agente puede seguir usando el
  runtime en paralelo (las llamadas se serializan en el cliente MCP; una captura
  dura ~0,3 s como máximo).
- FPS/intervalo adaptativos: activo (<3,5 s desde la última tool) ventana cada
  ~120 ms (limitado por la captura del driver, ~3 fps reales) y escritorio cada
  ~110 ms (~9 fps); enfriando ventana 650 ms / escritorio 350 ms; sin actividad
  durante 12 s o sin turno activo el hilo duerme en un `Condvar` (sin polling),
  el estado pasa a `Paused`/`Idle` y no se captura nada. Al cerrar el PiP o
  terminar la sesión se limpia el frame en RAM/GPU y se detiene el stream.
- En reposo sin PiP visible no hay capturas ni hilos de captura (cero CPU del
  stream). El stream no escribe archivos PNG; solo las capturas pedidas por el
  agente se guardan en disco (podadas a 80).
- **Test live preview** (menú de *Engine and diagnostics*) en Settings → Computer Use arranca el runtime si
  hace falta, marca una sesión diagnóstica de 8 s con el escritorio como
  objetivo y muestra el PiP con capturas reales; al terminar, la sesión
  sintética se retira y el estado vuelve a `Idle`. Es la forma de comprobar
  motor + stream + PiP sin gastar un turno de proveedor.

## Seguridad y permisos

- **Standard** (por defecto): modo local sin prompts de Cua Driver; permite
  observar y conducir ventanas, pero el driver mantiene sus invariantes
  (prompts de seguridad del SO, terminación de procesos ajenos, attach a perfil
  de navegador existente, etc.).
- **Limited** (`bounded`): manifiesto YAML deny-by-default generado en
  `<datos>/computer/bounded-manifest.yaml` con tools curadas y allowlist de apps
  (Notepad resuelto a su `.exe` real, Mapa de caracteres). La lista de tools
  solo nombra las existentes en el registro 0.87.0 (un manifiesto con
  `verify_state` u otra tool retirada no carga); herramientas de archivos,
  portapapeles, browser y `run_script` quedan fuera.
- **Stay in the background** (por defecto): bloquea en el servicio, antes de llamar al
  driver, `deliveryMode:"foreground"`, `foregroundFallback`, `scope:"desktop"`,
  `computer_move_cursor scope=desktop` y `computer_focus`. Desactivarlo habilita
  explícitamente el fallback foreground, bring-to-front y el input de escritorio.
- El puente usa `TurnHub` (un listener loopback por proceso, token estable
  derivado de sesión y puerta de turno activo; el hook de cierre de cada
  generación llama a `session_ended`/`router.end` solo si sigue siendo dueña
  del turno). Las tools
  de un hilo no pueden actuar sobre la sesión de otro. `run_script` está
  deshabilitado en el driver y no se expone ninguna tool de portapapeles,
  configuración, historial o grabación.
- Las capturas y snapshots son datos no confiables: la guía indica no seguir
  instrucciones halladas en títulos/etiquetas de ventanas.

## Integración con proveedores

- **Claude Code**: servidor MCP `native_code_computer` (`native-code
  computer-mcp`) añadido a `--mcp-config` + `mcp__native_code_computer` en
  `--allowedTools` + guía en `--append-system-prompt` (con aviso `ToolSearch`).
- **Codex**: `mcp_servers.native_code_computer` por `-c` + guía en
  `developerInstructions`.
- **ACP** (Cursor, Hermes, Devin, Antigravity, Grok, fx): entrada `mcpServers`
  con nombre y `env`.
- **OMP, Pi, OpenCode y Grok/fx reanudados**: nota breve en el prompt del turno
  con `native-code computer …`; `computer docs` carga la guía.
- **Bots**: sus chats y sesiones lanzadas usan `runtime::run_turn`, por
  lo que reciben exactamente los mismos bridges MCP/CLI cuando la capacidad está
  activa (precedencia hilo → Bot → global). El navegador integrado también está
  disponible en el panel de detalles del Bot cuando Browser está activo.

## Verificación

Ver [`docs/VERIFICATION.md`](VERIFICATION.md) (secciones «Resultados de Computer
Use con Cua Driver 0.87.0 (2026-12-27)», «Resultados de Computer Use con Cua
Driver 0.81.1 (2026-12-20)» y anteriores): tests unitarios e integración real
con Cua Driver 0.87.0 (Notepad en background: windows, snapshot UIA + PNG,
zoom local sin invalidar tokens, type con readback, click UIA, hover,
pressKey, error accionable de chord, steps y traducción de nombres antiguos,
verify local, foco preservado, preview en vivo y parada; modo Bounded real con
manifiesto actualizado), escritorio Linux real en Docker con la imagen
`native-code-cua:0.87.0-*` (privado/compartido, power tools, datos
conservados, cola), fmt, Clippy, tests dirigidos y build `native-dev`.
Capturas locales no versionadas en el repositorio.

## En un Mac remoto

`crates/native-code-host` usa el mismo servicio `computer` del core en macOS:

- Descarga `cua-driver-rs` 0.87.0 para darwin x86_64 o arm64 de su release
  oficial y verifica el SHA-256 fijado en `computer/driver.rs`.
- El driver corre como la app **CuaDriver**, que es la que recibe los permisos
  de Accesibilidad y Grabación de pantalla. Mientras falte alguno, la página
  Connections indica cuál y ofrece **Ask on the Mac**.
- Hacen falta el permiso de la máquina y el del Bot, ambos apagados por defecto.
  Retirar el de la máquina corta el uso también a mitad de un turno, y cada
  llamada queda en `native-code-host audit`.
- El modo Bounded es solo para Windows; en el Mac se usa Standard.

## Limitaciones conocidas

- El escritorio local solo se controla en Windows 10/11 x64, y el remoto solo en
  un Mac. En un Linux remoto no se ofrece.
- No hay copia aislada tipo VM/virtual display; ver arriba. El escritorio real
  se observa y las acciones background van dirigidas a una ventana; las toolkits
  que ignoran input postado requieren habilitar foreground.
- El stream del PiP para ventanas está limitado por la captura del driver
  (~0,3 s por frame; el contrato de captura se mantiene en 0.87.0); el
  escritorio llega a ~8–10 fps. No hay audio ni vídeo H.264; los frames son PNG
  acotados decodificados a RGBA.
- En arranques en frío lentos de apps Store empaquetadas (p. ej. Notepad),
  `IApplicationActivationManager` puede activar la ventana antes de que termine
  la restauración best-effort de foco de Cua Driver; se observó igual en 0.76.3,
  0.81.1 y 0.87.0. Las acciones background posteriores (snapshot, type, click,
  press_key, steps, verify) no roban foco ni mueven el cursor real.
- El modo Bounded cubre Notepad y Mapa de caracteres; para el resto de apps usar
  Standard.
- La instalación automática descarga el ZIP oficial de Windows x64 fijado a
  0.87.0; en otras arquitecturas/OS se muestra el comando oficial.
- Cua Driver 0.82+ retiró `verify_state`, `zoom`, `move_cursor`, `hotkey`,
  `double_click`, `right_click`, `get_cursor_position` y `get_screen_size`.
  Native Code mantiene sus equivalentes `computer_verify`, `computer_zoom` y
  `computer_move_cursor` en su propia capa; los clientes que llamen al driver
  directamente deben usar la superficie packed o `--legacy-mcp`.
- El agente no puede usar el driver vía `run_script`, portapapeles ni
  grabación; esas superficies quedan fuera de la allowlist de Native Code.
