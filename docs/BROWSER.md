# Navegador integrado y tools de navegador

Native Code incorpora un navegador real dentro del sidebar derecho del hilo,
accesible desde el hub de herramientas (`Open Browser`) y desde la pestaña
`Browser`. El usuario y los agentes comparten las mismas pestañas, páginas,
descargas y perfil aislado; las anotaciones que el usuario dibuja sobre la
página llegan al composer del hilo activo como captura recortada + contexto.

No hay Node, Tauri, React ni Playwright en tiempo de ejecución. La interfaz se
dibuja con GPUI y el motor es Rust.

## Comparativa de alternativas

Se evaluaron cuatro vías antes de escribir código, incluida la implementación de
browser-use del Hermes Agent instalado en esta máquina
(`%LOCALAPPDATA%\hermes\hermes-agent`).

| Alternativa | Ventajas | Costes / riesgos en este repo | Decisión |
| --- | --- | --- | --- |
| **WebView2 embebido** (control COM sobre HWND hijo) | Render nativo a 60 fps sin streaming, APIs de navegador completas en Windows | Dependencia de `WebView2Loader` y COM; ventana hija Win32 con z-order, foco, DPI y recortes manuales sobre GPUI; solo Windows; `CallDevToolsProtocolMethod` limita el acceso a sesiones planas y downloads/uploads requieren eventos y diálogos propios; empaquetado más pesado | Descartado para esta iteración |
| **CDP + screencast JPEG en GPUI** (Edge/Chrome/Brave headless, elegida) | Motor Blink real; funciona con el Edge ya presente en Windows 11 (y Chrome/Brave/Chromium); perfil 100 % aislado; una sola pila CDP para UI y tools; descargas/uploads/anotaciones/diálogos/inspector con las mismas primitivas; sin dependencias nuevas de runtime; multiplataforma a nivel de código | El render llega como frames JPEG por WebSocket loopback y se decodifica a BGRA; latencia de un frame y consumo CPU en páginas muy animadas; sin audio; el `<input type=file>` necesita puente al picker nativo | **Elegida** |
| **Edge/Chrome visible controlado por CDP** | Render nativo y DevTools reales | Ventana externa ajena al layout; el usuario pierde la superficie integrada; peor experiencia para anotar y para mantener el hilo al lado; más difícil aislar ventanas | Descartado |
| **Playwright / Puppeteer / Chrome DevTools MCP** | Ecosistema maduro y muchas utilidades | Runtime Node adicional, proceso extra y glue para pintar en GPUI y adjuntar anotaciones; contradice «nativo primero»; los modelos ya tienen un protocolo MCP/CLI propio más ligero | Descartado como runtime; se tomaron ideas de snapshot con refs |

### Hermes Agent instalado (solo lectura)

Hermes (`%LOCALAPPDATA%\hermes\hermes-agent`) sustituyó sus antiguos
`browser_*` por un único `browser_exec` que ejecuta Python escrito por el modelo
contra `browser-harness` (daemon CDP), acompañado de `browser_cdp`,
`browser_dialog` y `browser_vault`:

- Lanza Chromium/Chrome for Testing headless por sesión o usa proveedores cloud
  (Browser Use, Browserbase, Firecrawl), Lightpanda o `/browser connect`.
- El perfil es efímero por defecto; el «perfil real» es una copia opt-in del
  perfil activo del usuario (incluye logins), nunca el perfil en vivo.
- Observa con `page_info()`, `js()` y `Accessibility.getFullAXTree`; las capturas
  se guardan como archivos que se adjuntan al resultado cuando el modelo tiene
  visión.
- Un `CDPSupervisor` persistente detecta diálogos JS y frames OOPIF, con políticas
  `must_respond` / `auto_dismiss` / `auto_accept`.

Ideas adoptadas: CDP directo sobre un navegador propio, supervisor de diálogos
en vez de dejar la página colgada, sesión persistente entre llamadas y
`Page.captureScreenshot` para visión. Lo que se mejora aquí: tools tipadas y
compactas en vez de ejecutar Python arbitrario, snapshot determinista con refs
estables (`e1`, `e2`…), superficie nativa compartida con el usuario, UI de
descargas/uploads, anotaciones que entran al composer del hilo, aislamiento
estricto sin copiar credenciales del navegador del usuario y cero Python/Node en
runtime.

## Arquitectura

```
GPUI BrowserView (crates/native-code-gpui/src/browser.rs)
  │  eventos de ratón/teclado, URL, zoom, find, overlays, anotación
  ▼
BrowserService (crates/native-code-core/src/browser/service/)
  │  pestañas, viewport, screencast, descargas, diálogos, historial, marcadores
  ▼
CdpConnection  ── WebSocket RFC 6455 loopback escrito en Rust (ws.rs)
  ▼
Edge/Chrome headless  ── perfil aislado en <datos>/browser/profile
  ▲
  │  browser_bridge (MCP stdio `browser-mcp` y CLI `native-code browser …`)
Modelos (OMP, Claude, Codex, Cursor, Pi, OpenCode…)
```

### Motor (`crates/native-code-core/src/browser/`)

| Archivo | Responsabilidad |
| --- | --- |
| `ws.rs` | Cliente WebSocket mínimo (máscara, fragmentación, ping/pong, cierre) solo para `ws://127.0.0.1`. Sin dependencia TLS. |
| `cdp.rs` | Conexión CDP con hilo lector, respuestas por `id`, eventos al pump y timeouts por comando. |
| `launch.rs` | Descubre Edge/Chrome/Brave/Chromium (o `NATIVE_CODE_CHROMIUM_PATH`), arranca `--headless=new --remote-debugging-port=0 --user-data-dir=<perfil aislado>`, espera `DevToolsActivePort`, mata el árbol de procesos al salir y abre archivos/carpetas con el SO. |
| `service/mod.rs` | `BrowserService`: arranque perezoso, pestañas, activación, viewport/zoom con `Emulation.setDeviceMetricsOverride`, cola FIFO de entrada UI, historial/marcadores, descargas, foco y señales a la UI. |
| `service/events.rs` | Pump de eventos CDP: `Page.frameNavigated`, `loadEventFired`, `screencastFrame` (ack + JPEG→BGRA), diálogos, consola, `Target.*`, `Browser.download*`; cierra páginas internas como `edge://downloads-hub` que Edge abre tras descargar. |
| `service/tools.rs` | Implementación de todas las tools, resolución de refs, teclado/ratón CDP, uploads (`DOM.setFileInputFiles`), capturas, anotaciones y formato de salidas. |
| `snapshot.rs` | Script de snapshot (viewport o página completa), refs estables con `WeakMap`, formato de texto compacto, extractores y helpers JS. |
| `store.rs` | Historial y marcadores persistentes en JSON junto al perfil. |
| `util.rs` | Normalización de URL/búsqueda, validación estricta para tools, redacción de secretos y guarda de `browser_eval`. |
| `tool_spec.rs` | Esquemas MCP y guía `browser_docs`. |
| `integration_tests.rs` | Pruebas reales contra Edge/Chrome con servidor HTTP local. |

El perfil, descargas, capturas e historial viven bajo `<directorio de datos de
la app>/browser/`:

- `profile/` — perfil Chromium aislado y persistente de Native Code. Nunca se
  abre el perfil del navegador del usuario.
- `downloads/` — descargas. `Browser.setDownloadBehavior` usa `allowAndName`;
  al completarse, el archivo se renombra al nombre sugerido (con sufijo ` (n)`
  si colisiona).
- `screenshots/` y `annotations/` — PNG de `browser_screenshot` y de anotaciones;
  cada anotación guarda también un `.json` con URL, título, nota, rectángulo y
  datos del elemento.
- `history.json`, `bookmarks.json` — hasta 600 entradas y 300 marcadores.

Al cerrar la app se llama a `browser::shutdown_global()`, que cierra CDP y mata
el árbol de procesos del navegador.

### Superficie de navegador (`crates/native-code-gpui/src/browser.rs`)

- **Ubicación**: sidebar derecho del hilo. `hub.rs` registra `Open Browser`; el
  hub emite `HubToolId::Browser`, el shell abre/ensancha el sidebar y
  `RightPanel` selecciona `RightTab::Browser`. La pestaña `Browser` (icono
  globo) queda también en la tira del panel.
- **Pestañas**: tira con título, estado de carga y cierre; `+` nueva pestaña;
  `Ctrl+Tab` / `Ctrl+Shift+Tab`; reapertura de pestañas cerradas con
  `Ctrl+Shift+T`.
- **Barra de navegación**: atrás, adelante, recargar/parar, barra de dirección
  con búsqueda (DuckDuckGo si no es URL), estrella de marcador y búsqueda en
  página (`Ctrl+F`) con «Next» y aviso de «No matches».
- **Zoom**: `Emulation.setDeviceMetricsOverride` reflowea la página (viewport CSS
  = superficie / zoom, `deviceScaleFactor = zoom`) y mantiene nítido el frame.
  Controles `−`, porcentaje (reset) y `+`; rango 50–250 % en pasos del 10 %.
- **Historial / marcadores / descargas**: overlays anclados bajo la barra.
  Historial con borrado; marcadores con eliminación; descargas con progreso,
  estado, tamaño, «Open», «Folder», «Cancel» y apertura de la carpeta.
- **Subidas**: al pulsar un `<input type=file>` real, el chrome detecta el input
  bajo el puntero, abre el picker nativo (`prompt_for_paths`) e inyecta los
  archivos con `DOM.setFileInputFiles`, disparando el evento `change` de la
  página.
- **Diálogos JS**: `alert`/`confirm`/`prompt`/`beforeunload` se muestran en una
  barra con Aceptar/Rechazar (y campo de texto para `prompt`). La página queda
  pausada hasta responder; un temporizador de seguridad los descarta a los
  300 s.
- **Inspector**: modo de selección por clic que muestra etiqueta, selector,
  rol, nombre, valor, texto, caja y HTML exterior. Consola disponible vía
  `browser_console`.
- **Atajos** (con foco en la página): `Ctrl+L` dirección, `Ctrl+T` nueva
  pestaña, `Ctrl+W` cerrar, `Ctrl+Shift+T` reabrir, `Ctrl+R`/`F5` recargar,
  `Alt+←/→` atrás/adelante, `Ctrl+D` marcador, `Ctrl+F` buscar,
  `Ctrl+Shift+A` anotar, `F12`/`Ctrl+Shift+I` inspeccionar, `Ctrl+J` descargas,
  `Ctrl+Shift+H` historial, `Ctrl+Shift+O` marcadores, `Ctrl+±`/`Ctrl+0` zoom,
  `Esc` cancela anotación/inspector/overlay/búsqueda o se envía a la página.
  En macOS se usa `Cmd` y `Cmd+[`/`Cmd+]` para atrás/adelante.
- **Vista flotante en vivo (picture-in-picture)**: el botón `browser-pip` de la
  tira de pestañas (o `Ctrl+Alt+P`) abre una tarjeta flotante redondeada sobre
  el chat con el screencast del mismo navegador compartido. Por defecto se
  coloca encima del composer activo, alineada al borde derecho de la columna de
  chat; si aún no hay composer pintado usa la zona inferior derecha del chat.
  - Se mueve arrastrando la cabecera y se redimensiona con la esquina inferior
    derecha (260×170 mínimo; 900×700 máximo). La posición y el tamaño se
    guardan en el workspace (`pip_browser_open`, `pip_browser`) y se recortan a
    la ventana en cada frame, de modo que reducir la ventana nunca deja la
    tarjeta fuera de pantalla.
  - La cabecera muestra título, estado de carga y botones para abrir el mismo
    navegador en el sidebar (también pulsando sobre la vista) o cerrar la
    tarjeta. El pie muestra `LIVE`, la URL o el diálogo pendiente.
  - El motor cuenta visores independientes (`BrowserViewer::Sidebar`,
    `BrowserViewer::Pip`, `Manual`): el screencast sigue activo mientras
    cualquiera esté visible. Cerrar el panel del sidebar con la tarjeta abierta
    no corta el directo, y cerrar la tarjeta con el sidebar abierto mantiene el
    navegador en el sidebar; ambos comparten pestañas, página y descargas.
  - `Ctrl+Alt+P` (o `Cmd+Alt+P` en macOS) alterna la tarjeta desde cualquier
    hilo, por lo que se puede volver a abrir sin pasar por el hub.
- **Tema**: el chrome usa los tokens de `theme.rs` (claro/oscuro, acento activo,
  `floating_fill`, `pane_fill`, contenido con alfa) y texto con contraste AA;
  la página conserva sus propios colores.
- **Foco y scroll**: la raíz del chrome y la superficie de la página tienen
  handles de foco distintos; las teclas llegan a la superficie, se traducen a
  eventos CDP y la rueda invierte la convención GPUI (positivo = hacia arriba)
  a la de CDP (positivo = hacia abajo).

### Anotaciones al hilo actual

1. El usuario pulsa el botón de recorte de la tira de pestañas (o
   `Ctrl+Shift+A`).
2. La superficie se atenúa con una capa de selección. Arrastrar dibuja un
   rectángulo; un clic sin arrastre selecciona el elemento bajo el puntero
   (ajusta el marco a su caja).
3. El panel inferior permite escribir una nota opcional y pulsar **Send to
   chat**.
4. `BrowserService::annotate_region` captura un PNG recortado con
   `Page.captureScreenshot` + `clip` (coordenadas de página = viewport + scroll),
   guarda el PNG y un `.json` sidecar, y devuelve el resultado.
5. `BrowserView` emite `BrowserEvent::SendAnnotation`; `RightPanel` lo reenvía
   como `PanelEvent::Annotation` y `Shell::add_browser_annotation`:
   - usa el hilo activo (no abre otro; si no hay hilo activo crea/recupera el
     del proyecto),
   - llama a `Conversation::attach_browser_annotation`, que añade el PNG al
     sistema de adjuntos existente (chip con miniatura en el composer) y
     escribe en el borrador el contexto: título, URL, elemento/selector, texto,
     tamaño de región y nota,
   - enfoca el composer para que el usuario revise y envíe.
6. El modelo recibe la imagen y el texto como un mensaje normal del hilo.

## Tools para modelos

Las tools se exponen por tres caminos con la misma implementación:

1. **MCP stdio** `native_code_browser` (`native-code browser-mcp`): Claude Code,
   Codex y proveedores ACP la reciben por turno con variables de entorno
   efímeras; `browser-mcp` reenvía cada `tools/call` al proceso de la app por un
   socket loopback con token derivado de la sesión.
2. **CLI** `native-code browser …`: para proveedores cuyo RPC no admite refrescar
   servidores MCP por turno (OMP, Pi, OpenCode y Grok/fx reanudados). El prompt
   del turno incluye una referencia breve al CLI; `browser docs` carga la guía
   completa.
3. **`browser_docs`**: guía de uso bajo demanda, también disponible en MCP y
   CLI.

Variables de entorno por turno (nunca se guardan en ajustes persistidos):
`NATIVE_CODE_BROWSER_ENDPOINT`, `NATIVE_CODE_BROWSER_TOKEN`,
`NATIVE_CODE_BROWSER_SESSION`, `NATIVE_CODE_BROWSER_EXECUTABLE`.

### Esquema de tools

Todas las tools devuelven texto compacto (no JSON envuelto) y los errores son
accionables (`stale ref`, timeout con URL actual, input que no es file, etc.).

| Tool | Argumentos | Resultado |
| --- | --- | --- |
| `browser_docs` | `{}` | Guía completa de uso, reglas y CLI. |
| `browser_navigate` | `url`, `waitUntil?` (`domcontentloaded`\|`load`\|`networkidle`), `timeoutMs?`, `newTab?`, `snapshot?` | Snapshot compacto tras esperar la carga (o estado si `snapshot=false`). URLs `http/https/localhost/LAN/about:blank`; `file:`, `javascript:`, `data:` rechazadas. |
| `browser_snapshot` | `full?`, `maxElements?` (5–200, 80), `tabId?` | `URL`, `Title`, `Viewport`, `Scroll`, `Elements: n/total`, y una línea por heading o control: `e12 link "Docs" [-> https://…]`, `e4 textbox "Email" [value="…"]`, `[checked]`, `[disabled]`, `[value=<hidden>]`… |
| `browser_click` | `ref`, `button?`, `clickCount?`, `tabId?` | Clic real (mover/pulsar/soltar), espera navegación si empieza y devuelve snapshot nuevo. |
| `browser_type` | `ref`, `text`, `clear?=true`, `submit?`, `tabId?` | Enfoca el textbox, selecciona o coloca el caret, inserta texto con `Input.insertText` (Unicode incluido), opcionalmente pulsa Enter; devuelve valor (nunca passwords). |
| `browser_press_key` | `key`, `modifiers?` (`ctrl`, `shift`, `alt`, `meta`), `tabId?` | Tecla real con keydown/keyup; Enter, Tab, Escape, flechas, F5/F12, caracteres. |
| `browser_scroll` | `direction?`, `amount?`, `ref?`, `dx?`, `dy?`, `tabId?` | Rueda real en el centro del viewport o del elemento, o salto `top`/`bottom`; devuelve posición y altura. |
| `browser_wait` | `condition` (`load`\|`domcontentloaded`\|`networkidle`\|`selector`\|`text`\|`url`), `selector?`, `text?`, `urlContains?`, `timeoutMs?`, `tabId?` | Espera fiable con estado final o error de timeout con URL actual. |
| `browser_navigation` | `action` (`back`\|`forward`\|`reload`\|`stop`), `tabId?` | Historial real del tab; snapshot nuevo salvo `stop`. |
| `browser_tabs` | `action` (`list`\|`new`\|`select`\|`close`), `tabId?`, `url?` | Lista de pestañas con `*` activa, estado, título, URL y zoom. |
| `browser_history` | `action` (`list`\|`search`\|`clear`), `query?`, `limit?` | Historial persistente o borrado. |
| `browser_bookmarks` | `action` (`list`\|`add`\|`remove`), `url?`, `title?` | Marcadores persistentes. |
| `browser_extract` | `mode` (`text`\|`links`\|`forms`\|`html`), `ref?`, `maxChars?`, `tabId?` | Texto visible (main/article preferido), enlaces visibles, campos de formulario con refs/tipos/valores (password oculto) o HTML acotado. |
| `browser_screenshot` | `fullPage?`, `ref?`, `tabId?` | Guarda PNG (viewport, página completa hasta 8000 px o elemento) y devuelve ruta y metadatos. |
| `browser_upload` | `ref`, `paths` (1–20 rutas absolutas existentes), `tabId?` | Adjunta archivos reales al `<input type=file>` y devuelve los nombres que contiene. |
| `browser_downloads` | `action` (`list`\|`read`), `id?`, `maxChars?` | Descargas con estado, bytes, ruta final y URL; `read` devuelve texto de una descarga completada. |
| `browser_annotate` | `ref?` \| `rect? {x,y,width,height}`, `note?`, `tabId?` | PNG recortado + sidecar JSON con contexto del elemento; devuelve ruta, tamaño, objetivo y nota. |
| `browser_dialog` | `action` (`accept`\|`dismiss`), `promptText?`, `tabId?` | Responde al diálogo pendiente y devuelve snapshot tras reanudar la página. |
| `browser_eval` | `expression`, `awaitPromise?=true`, `tabId?` | Evalúa JS en la página; salida redactada y limitada a 8000 caracteres. |
| `browser_console` | `level?` (`all`\|`error`\|`warning`), `limit?`, `tabId?` | Mensajes de consola y excepciones recientes (secretos redactados). |

### Refs estables y observación

El script de snapshot (`snapshot.rs`) asigna `eN` con un `WeakMap` por nodo DOM:
el mismo elemento conserva su ref entre snapshots. `window.__ncRefs` contiene
solo los refs del último snapshot; tras navegar o eliminar un nodo, usarlo
devuelve un error que pide llamar a `browser_snapshot`. Los valores de
`input[type=password]` nunca salen de la página (`value=<hidden>`). El snapshot
por defecto cubre el viewport; `full=true` recorre la página entera y
`browser_extract` cubre texto/enlaces/formularios.

### Seguridad

- Las tools solo abren `http`, `https`, `about:blank` y hosts loopback/LAN
  (`localhost`, `127.0.0.1`, etc.) para fixtures y desarrollo local. La barra de
  direcciones sí admite `file://` y búsquedas, pero no `javascript:`, `data:`,
  `blob:` ni esquemas internos.
- `browser_eval` bloquea accesos a `document.cookie`, `localStorage`,
  `sessionStorage`, `indexedDB`, `navigator.credentials`, Cache Storage y
  campos password; las salidas y la consola pasan por `redact_sensitive`
  (tokens Bearer y asignaciones de password/secret/api-key).
- No se copian ni leen cookies, perfiles, extensiones ni credenciales del
  navegador personal del usuario. El perfil es propio de Native Code.
- Las acciones sensibles de la página siguen requiriendo intención del usuario;
  la guía lo indica explícitamente. No hay acciones de pago ni envío de datos
  automáticas en la capa de tools.
- El bridge por turno valida token y sesión en tiempo constante y muere al
  terminar el turno.

### CLI y MCP

```sh
native-code browser docs
native-code browser navigate --json '{"url":"https://example.com"}'
native-code browser snapshot --json '{}'
native-code browser call browser_click --json '{"ref":"e12"}'
echo '{"expression":"document.title"}' | native-code browser eval --input -
```

El prefijo `browser_` es opcional en el CLI. `browser-mcp` habla JSON-RPC MCP
por stdio (`initialize`, `tools/list`, `tools/call`) y no imprime nada más por
stdout.

## Integración con proveedores

- **Claude Code**: servidor MCP `native_code_browser` +
  `mcp__native_code_browser` en `--allowedTools` + guía en
  `--append-system-prompt` (con aviso de `ToolSearch`).
- **Codex**: `mcp_servers.native_code_browser` por `-c` y guía en
  `developerInstructions`.
- **ACP** (Cursor, Hermes, Devin, Antigravity, Grok, fx): entrada `mcpServers`
  con nombre y `env`.
- **OMP / Pi / OpenCode** y ACP reanudados sin refresco de MCP: nota breve de
  CLI en el prompt del turno; OMP es el proveedor principal de esta ruta.
- El servidor del turno se crea solo si el turno no es `text_only` ni un
  comando nativo y la capacidad efectiva **Browser** está activa; la capacidad
  no entra en ajustes persistidos.

### Capacidades por hilo y por Bot

El navegador comparte con Computer Use el modelo de
`crates/native-code-core/src/capabilities.rs`: override por hilo y por Bot
(`Inherit`/`On`/`Off`) sobre un default global (`browser_enabled=true` en
Settings → Computer Use). Precedencia: hilo → Bot → global. El runtime solo
inyecta el bridge MCP/CLI del navegador cuando la capacidad efectiva está
activa (hilos normales y chats/sesiones de Bots por igual). En la UI, el hub del
sidebar derecho oculta `Open Browser` y la pestaña `Browser` cuando la capacidad
está desactivada para el hilo activo; en Bots, el panel de detalles muestra el
botón `Open Browser` (icono globo) que abre la misma superficie `BrowserView`
compartida, y lo oculta si Browser está desactivado para ese Bot. El menú
**Tools** del composer y Settings → Computer Use permiten cambiar los overrides
con persistencia inmediata.

## Verificación

Ver `docs/VERIFICATION.md` (sección «Resultados del navegador integrado»,
2026-12-16): pruebas unitarias de snapshot/refs/URLs/redacción/teclado/almacenes,
prueba de integración real contra Edge con fixture HTTP local (navegar, snapshot,
click, type, upload, download, diálogo, historial, pestañas, zoom/viewport,
screenshot, anotación, consola, errores y frame de screencast), prueba del
CLI+puente contra el motor real, capturas de UI en
`docs/screenshots/browser-*.png` y checks de formato, clippy y
`npm run check:fast`.

## Limitaciones y trabajo futuro

- El render es un screencast JPEG: páginas con animaciones muy intensas, vídeo
  o WebGL pesado pueden consumir CPU o mostrar algún frame de latencia. No hay
  audio.
- Edge/Chrome headless no muestra el picker nativo de `<input type=file>`; por
  eso el chrome lo intercepta y abre el diálogo de archivos de Native Code.
- No se cubren iframes OOPIF ni shadow DOM complejo en los refs del snapshot
  (el DOM del frame principal es el observado); `browser_eval` puede operar
  sobre el contexto principal.
- El inspector nativo muestra datos del elemento y consola reciente, no un
  panel DevTools completo con red/estilos/breakpoints.
- No hay panel de permisos por origen (cámara, micrófono, notificaciones,
  geolocalización, portapapeles): el motor aplica las políticas por defecto de
  Chromium headless y las páginas que exigen permisos interactivos deben
  gestionarse desde la propia página o quedarán fuera de esta entrega.
- `browser_wait` con `text` busca en el texto visible del body; no espera texto
  dentro de shadow roots.
- La búsqueda en página avanza con `window.find` (siguiente) desde la UI; no hay
  contador de coincidencias ni botón «anterior» todavía.
- Las descargas y el zoom no se restauran entre reinicios; historial y
  marcadores sí. El historial de descargas es de la sesión actual.
- El zoom se redondea al 10 % y el viewport de herramientas refleja el último
  tamaño visible de la superficie; con el panel oculto se usa el último viewport
  conocido.
- Perfil real, sincronización de sesiones, extensiones, impresión/PDF y
  proveedores cloud de navegador quedan fuera de esta entrega.
- La verificación visual y de integración se ejecutó en Windows 11 con Edge; el
  código de descubrimiento soporta macOS/Linux pero no se validó en esas
  plataformas en esta máquina.
