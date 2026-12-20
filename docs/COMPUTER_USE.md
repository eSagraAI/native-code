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

## Decisión arquitectónica (2026-12-16)

### Versión, licencia y procedencia verificadas

| Elemento | Valor |
| --- | --- |
| Release fijada de Cua Driver | **`cua-driver-rs-v0.81.1`**, publicada el 2026-12-20 (GitHub API de `trycua/cua`; etiqueta GitHub `pre-release` por la política del monorepo, SemVer estable según sus notas; las releases `cua-driver-rs-*` son independientes de Cua Spaces/SDK) |
| Releases intermedias revisadas | `0.76.6`, `0.76.7`, `0.76.8`, `0.77.0`, `0.77.1`, `0.78.0`, `0.79.0`, `0.79.3` (2026-12-17 a 2026-12-20; no hay assets publicados de `0.76.4`/`0.76.5`) |
| Repositorio / crate | `https://github.com/trycua/cua`, `libs/cua-driver` (Rust workspace `libs/cua-driver/rust`) |
| Licencia del driver | **MIT** (`LICENSE.md` del repo, Copyright (c) 2025 Cua AI, Inc.; `workspace.package.license = "MIT"`). Copia en [`docs/licenses/LICENSE-CUA-DRIVER-MIT`](licenses/LICENSE-CUA-DRIVER-MIT). La extensión opcional `cua-perception` (OmniParser/AGPL) **no** se usa ni se instala |
| Build de referencia | `git_sha feb50f0db820` (`feb50f0db82006a4253d083696acafbe4ed3af5b`), `cua-driver.exe` SHA-256 `97e38f1f2b24452b6949c0590685e60e3fc27a71fb306e5683abab89a1efd481` (36 015 440 bytes) |
| Asset Windows x64 | `https://github.com/trycua/cua/releases/download/cua-driver-rs-v0.81.1/cua-driver-rs-0.81.1-windows-x86_64-binary.zip` (34 385 760 bytes) |
| SHA-256 del ZIP | `32e385fdd8c4ec0af95bb87bf5f1a4552f5d0d98214fb6f6663124b466641471` (coincide con `checksums.txt` y `SHA256SUMS` de la release) |
| Versión mínima soportada | `0.76.0`; versión fijada y probada: `0.81.1` |
| Instalador oficial alternativo | `irm https://cua.ai/driver/install.ps1 \| iex` (botón «Copy install command» en Settings) |

Actualizado el 2026-12-20: se descargó el ZIP oficial de `0.81.1`, se verificaron
sus SHA-256, se ejecutó `cua-driver.exe --version` (`cua-driver 0.81.1`) y
`cua-driver doctor --json` (`build.version=0.81.1`,
`build.exe_sha256=97e38f…`, `build.git_sha=feb50f0db820…`, `ok=true`, probes
`binary`, `install dir`, `home dir`, `telemetry`, `interactive session`,
`UI Automation` y `EnumWindows`). El contrato que usa Native Code no cambió:
`doctor --json` mantiene la misma forma, los `input_schema` de las tools legacy
son idénticos entre 0.76.3 y 0.81.1 y `launch_app` añade `app_pid` para apps
Store alojadas en `ApplicationFrameHost` (se muestra en `computer_launch`).
Desde 0.77.0 el runtime directo de `mcp` en Windows/Linux anuncia la superficie
packed (`apps`, `computer`, `browser`, `recording`) en `tools/list`, pero los
nombres legacy siguen invocables sin `--legacy-mcp` (verificado con todas las
tools de Native Code); no se pasa `--legacy-mcp` para seguir siendo compatible
con instalaciones 0.76.x. Fixes de 0.81.1: double-click background cuando
`WS_EX_NOACTIVATE` mantiene el foreground anterior y pid propio (`app_pid`) de
apps Store alojadas desde `launch_app`.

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
  └── computer_bridge (loopback + token efímero por turno)
        ├── MCP stdio `native-code computer-mcp` (Claude/Codex/ACP)
        └── CLI `native-code computer …` (OMP/Pi/OpenCode/resumed ACP)
```

- El runtime se arranca **perezosamente** en la primera tool de un turno con
  Computer Use activo (o al activar/Reiniciar en Settings) y se para al
  desactivar, al cambiar el modo de permisos y al salir de la app.
- `mcp --direct` es privado de Native Code. Se limpian del entorno las variables
  de autorización heredadas (`CUA_DRIVER_DANGEROUSLY_BYPASS_APPROVALS`, etc.) y
  se fija el modo (`standard` o `bounded`) por entorno; nunca se usa
  `unrestricted`.
- Telemetría de Cua Driver desactivada para este proceso
  (`CUA_DRIVER_RS_TELEMETRY_ENABLED=false`, `CUA_DRIVER_RS_UPDATE_CHECK=false`,
  `CUA_DRIVER_DISABLE_RUN_SCRIPT=1`). `run_script` de Cua Driver no se expone.
- Protocolo MCP legacy `2025-06-18` (soportado por 0.76.x), JSON-RPC 2.0 por
  líneas, hilo lector dedicado, un id por llamada, timeout por tool (20–35 s;
  70 s para `computer_steps`), shutsown ordenado por EOF de stdin y kill del
  árbol solo si no sale en 1,5 s. Un timeout invalida y reinicia el runtime.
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
  `background_unavailable`; solo con «Background only» desactivado puede el
  agente reintentar esa acción concreta en primer plano (`delivery_mode:
  "foreground"`, activación breve + `SendInput` real). `computer_focus`
  (`bring_to_front`) y el input con `scope:"desktop"` también quedan bloqueados
  en modo background-only.
- En **Bounded** solo se admiten apps de una allowlist generada en el manifiesto
  (Notepad —resuelto a su ejecutable real de WindowsApps en Win11— y Mapa de
  caracteres si existen); el resto devuelve `bounded_resource_outside_manifest`.
- Capturas: PNG/JPEG acotados por `maxDimension` (1280 por defecto), guardados
  en `<datos>/computer/screenshots/` con poda a 80 archivos; adjuntados como
  imagen MCP si su base64 cabe en 4,5 MB.

## Capacidades unificadas (Browser + Computer Use)

Un único modelo (`crates/native-code-core/src/capabilities.rs`) gobierna ambas
capacidades:

- `Capability::{Browser, Computer}`.
- `CapabilityOverride::{Inherit, On, Off}` por hilo y por Bot.
- `GlobalCapabilities { browser: true por defecto, computer: false por defecto }`
  en `Preferences` de GPUI (`browser_enabled`, `computer_use_enabled`,
  `computer_permission_mode`, `computer_background_only`,
  `computer_use_preview`).
- Persistencia por hilo: `Store::session_capabilities/save_session_capabilities`
  (clave `session-capabilities:<id>` en `native_settings`).
- Persistencia por Bot: `Mono.capabilities` en el roster de Bots.
- Precedencia: **override de hilo → override de Bot (si el hilo pertenece al Bot,
  incluida su chat principal y sesiones lanzadas) → global**. `On`/`Off` fuerzan
  aunque el global sea lo contrario; `Inherit` delega al siguiente nivel.
- El runtime del turno (`crates/native-code-gpui/src/runtime.rs`) resuelve las
  capacidades efectivas al iniciar cada turno (leyendo el store fresco) y solo
  entonces:
  - inyecta `native_code_browser` y/o `native_code_computer` (MCP stdio por
    turno para Claude/Codex/ACP) con variables de entorno efímeras;
  - añade la referencia CLI (`native-code browser …` / `native-code computer …`)
    para OMP, Pi, OpenCode y Grok/fx reanudados;
  - si la capacidad está desactivada, las tools y la instrucción **no** se
    inyectan. Funciona igual para hilos normales, chats de Bots, sesiones
    lanzadas y hábitos porque todos pasan por `runtime::run_turn`.
- La UI se gobierna con la misma resolución (`Shell::active_capabilities`):
  - Hilos normales: el hub del sidebar derecho oculta `Open Browser` y la
    pestaña `Browser` desaparece cuando Browser está desactivado para ese hilo;
    al reactivarlo vuelven a aparecer sin reiniciar.
  - Bots: el panel de detalles del Bot muestra el botón `Open Browser` (icono
    globo, `mono-overview-Browser`) que abre la misma superficie `BrowserView`
    compartida en el panel; si Browser está desactivado para ese Bot no se
    muestra.
  - El menú **Tools** del composer (hilos normales y chats de Bots) permite
    cambiar `Inherit/On/Off` del hilo y, en Bots, del Bot, mostrando el estado
    efectivo y su origen.
  - Settings → Computer Use incluye controles por hilo y por Bot con el mismo
    modelo y persistencia.

## Settings → Computer Use

Página nueva en Settings (grupo *Agents*):

- **Computer Use (Windows)**: toggle global real (persistido, arranca/para el
  runtime), modo de permisos *Standard* / *Bounded*, toggle **Background only
  (non-intrusive)** activado por defecto, toggle de **preview en vivo**.
- **Engine and diagnostics**: versión, ruta, origen, runtime privado
  (estado/pid/error), daemon global detectado (no usado), versión fijada y
  mínima, probes reales de `cua-driver doctor --json` (sesión interactiva, UI
  Automation, EnumWindows, telemetría…), allowlist de Bounded, botones
  *Refresh diagnostics*, *Install/Update/Repair 0.81.1* (descarga verificada),
  *Restart engine*, *Test live preview (8 s)* (inicia el runtime y muestra una
  captura real del escritorio en el PiP durante 8 s, sin tocar el foco),
  *Copy install command*, *Open Cua Driver docs*. Sin controles muertos: cada
  botón ejecuta una acción real o queda deshabilitado con motivo visible.
- **Integrated browser**: toggle global (`browser_enabled`, activado por
  defecto para no romper el comportamiento existente) y explicación del hub/
  pestaña.
- **Threads** y **Bots**: listas con `Inherit/On/Off` para Browser y Computer
  Use, estado efectivo y origen; persistencia inmediata.
- **Requirements, limits and provenance**: explicación honesta de la “copia”,
  límites de background/foreground, preview, privacidad, licencia MIT y
  checksums.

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
| `computer_desktop` | `maxDimension?` | Captura del monitor primario + `capture_id` (solo lectura) |
| `computer_zoom` | `pid`, `windowId`, `x1..y2` | Recorte JPEG a resolución nativa |
| `computer_click` | `pid?`, `windowId?`, `scope?`, `elementToken?`, `x?`, `y?`, `button?`, `count?`, `action?`, `deliveryMode?`, `modifier?`, `fromZoom?`, `captureId?` | Click por token (UIA Invoke/expand) o píxel ventana; efecto/ruta/modo |
| `computer_type` | `pid?`, `windowId?`, `scope?`, `elementToken?`, `x?`, `y?`, `text`, `deliveryMode?`, `delayMs?` | Con token escribe vía ValuePattern y verifica readback; si no, texto al foco |
| `computer_press_key` | `pid?`, `windowId?`, `scope?`, `elementToken?`, `x?`, `y?`, `key`, `modifiers?`, `deliveryMode?` | Tecla única (`press_key`) o chord (`hotkey`) |
| `computer_set_value` | `elementToken`, `value`, `pid?`, `windowId?`, `deliveryMode?` | Valor UIA directo |
| `computer_scroll` | `pid?`, `windowId?`, `direction`, `amount?`, `by?`, `scope?`, `elementToken?`, `x?`, `y?`, `deliveryMode?` | Scroll por ticks o página |
| `computer_drag` | `pid?`, `windowId?`, `scope?`, `fromX/fromY/toX/toY`, `button?`, `durationMs?`, `modifier?`, `fromZoom?`, `deliveryMode?` | Arrastre ventana-local |
| `computer_move_cursor` | `x`, `y`, `scope?=window`, `cursorId?` | Mueve el cursor overlay del agente (no el puntero real); `desktop` bloqueado en background-only |
| `computer_verify` | `pid`, `windowId`, `expect[]`, `includeScreenshot?`, `timeoutMs?`, `stableSamples?` | `satisfied`/`unsatisfied`/`unknown`; `unknown` nunca cuenta como éxito |
| `computer_steps` | `steps[]` (1–64), `pid?`, `windowId?`, `app?`, `window?`, `deliveryMode?`, `foregroundFallback?`, `observe?`, `delayMs?` | Lote de acciones con `wait_for`/`expect` y observación final |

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
  `{window:{exists?,bounds?}}`. Los rows dentro de `Document`/`WebArea` o
  `embedded` se consideran superficie web no confiable y devuelven
  `status=unknown` con `unknown_reason=untrusted_source`; usar predicados de
  ventana o controles nativos (p. ej. `role:"Button"`) para verificar en
  background.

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
  captura de ventana medido con 0.76.3; contrato sin cambios en 0.81.1) o el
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
- **Test live preview (8 s)** en Settings → Computer Use arranca el runtime si
  hace falta, marca una sesión diagnóstica de 8 s con el escritorio como
  objetivo y muestra el PiP con capturas reales; al terminar, la sesión
  sintética se retira y el estado vuelve a `Idle`. Es la forma de comprobar
  motor + stream + PiP sin gastar un turno de proveedor.

## Seguridad y permisos

- **Standard** (por defecto): modo local sin prompts de Cua Driver; permite
  observar y conducir ventanas, pero el driver mantiene sus invariantes
  (prompts de seguridad del SO, terminación de procesos ajenos, attach a perfil
  de navegador existente, etc.).
- **Bounded**: manifiesto YAML deny-by-default generado en
  `<datos>/computer/bounded-manifest.yaml` con tools curadas y allowlist de apps
  (Notepad resuelto a su `.exe` real, Mapa de caracteres). Herramientas de
  archivos, portapapeles, browser y `run_script` quedan fuera.
- **Background only** (por defecto): bloquea en el servicio, antes de llamar al
  driver, `deliveryMode:"foreground"`, `foregroundFallback`, `scope:"desktop"`,
  `computer_move_cursor scope=desktop` y `computer_focus`. Desactivarlo habilita
  explícitamente el fallback foreground, bring-to-front y el input de escritorio.
- El puente por turno usa token derivado de sesión y socket loopback; las tools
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
Use y capacidades (2026-12-16)» y «Resultados de Computer Use con Cua Driver
0.81.1 (2026-12-20)»): tests unitarios e integración real con Cua Driver
0.81.1 (Notepad en background: windows, snapshot UIA + PNG, type con readback,
click UIA, pressKey, steps, verify, foco preservado, preview en vivo y parada;
modo Bounded), flujo de actualización real desde 0.76.3 instalado (detección
outdated, descarga verificada, extracción, SHA, doctor y estado 0.81.1),
fmt, Clippy, tests dirigidos y build `native-dev`. Capturas locales no
versionadas en el repositorio.

## Limitaciones conocidas

- Solo Windows 10/11 x64 en esta entrega; el toggle queda deshabilitado en otras
  plataformas y el puente no se inyecta.
- No hay copia aislada tipo VM/virtual display; ver arriba. El escritorio real
  se observa y las acciones background van dirigidas a una ventana; las toolkits
  que ignoran input postado requieren habilitar foreground.
- El stream del PiP para ventanas está limitado por la captura del driver
  (~0,3 s por frame medido con 0.76.3; sin cambios de contrato en 0.81.1); el
  escritorio llega a ~8–10 fps. No hay audio ni vídeo H.264; los frames son PNG
  acotados decodificados a RGBA.
- En arranques en frío lentos de apps Store empaquetadas (p. ej. Notepad),
  `IApplicationActivationManager` puede activar la ventana antes de que termine
  la restauración best-effort de foco de Cua Driver; se observó igual en 0.76.3
  y 0.81.1. Las acciones background posteriores (snapshot, type, click,
  press_key, steps, verify) no roban foco ni mueven el cursor real.
- El modo Bounded cubre Notepad y Mapa de caracteres; para el resto de apps usar
  Standard.
- La instalación automática descarga el ZIP oficial de Windows x64 fijado a
  0.81.1; en otras arquitecturas/OS se muestra el comando oficial.
- El agente no puede usar el driver vía `run_script`, portapapeles ni
  grabación; esas superficies quedan fuera de la allowlist de Native Code.
