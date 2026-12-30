# Limitaciones conocidas

Native Code parte de una base experimental (el antiguo proyecto original). Que
una función exista en el código **no** implica que esté verificada
en todas las plataformas ni en vivo contra todos los proveedores. Este documento
resume el estado real; el registro de verificaciones está en
[`VERIFICATION.md`](VERIFICATION.md) y el plan de cierre en
[`ROADMAP.md`](ROADMAP.md).

## Estado de esta base

- **Plataforma principal: Windows 10/11 x64**. La verificación de la base se
  realiza en Windows. Hay versión de escritorio para Linux x86_64 y para macOS
  12.3 o posterior (Intel y Apple Silicon), con los límites de más abajo. Los
  resultados concretos de la última pasada están en
  [`VERIFICATION.md`](VERIFICATION.md).
- **Identificadores tras F0**: el rebranding interno está completado; las
  únicas coincidencias heredadas están en la allowlist del
  [`ADR 0007`](adr/0007-nomenclatura-y-datos-native-code.md) (atribución,
  compatibilidad explícita de datos, móvil/host F4, comentarios del fork GPUI
  F3 y comentarios de atribución en `scripts/editor-tools`).
- **Identidad visual (F1)**: logotipo, iconos de Windows y tema por defecto son
  propios (ver [`BRANDING.md`](BRANDING.md)). El `Assets.car` Liquid Glass de
  macOS 26 se generará al verificar ese port; el bundle usa `icon.icns`.
- **Fork GPUI (F3)**: parches locales documentados y verificados contra la
  instantánea `gpui-pre*` 0.3.9 fijada (ver [`GPUI_FORK.md`](GPUI_FORK.md)). Los
  parches de macOS y Linux se compilan y ejecutan en sus plataformas; en Windows
  no se ejecutan.
- **CI local**: la verificación es `npm run check`; no hay GitHub Actions. Los
  paquetes del host de máquinas remotas (macOS y Linux) se compilan con
  `scripts/package-host.sh` en equipos propios y `npm run release` los exige en
  `dist/host` con su SHA-256 verificado. El proceso de release es local y
  reproducible (`npm run release`, con `--dry-run`), con feed `latest.json`
  firmado con clave propia y updater nativo. La primera release firmada real
  (con clave privada y, si procede, certificado Authenticode del mantenedor)
  queda pendiente de ejecutar el proceso; ver [`RELEASES.md`](RELEASES.md).
- **Regeneración de bundles del editor**: `native-editor.js`, `native-format.js`,
  `editor-palettes.json`, `settings-arcade.js` y su licencia se regeneran con
  `npm run editor:build` desde `scripts/editor-tools/` (F2). Para regenerarlos
  hace falta instalar una vez sus dependencias con
  `npm ci --prefix scripts/editor-tools`; compilar y ejecutar la app no requiere
  npm ni Node en runtime.
- **App móvil heredada, sin verificar**: `mobile/` recupera la app
  Expo/React Native original y `crates/mobile-link` conserva su transporte
  TLS/QUIC, pero la app no se compila ni se prueba en `npm run check` y tiene
  identificadores y pruebas heredados pendientes de F4. Ver
  [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md).
- **Máquinas remotas**: solo Mac y Linux, con los límites de
  [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md#límites-conocidos). Instalar por SSH
  exige una release publicada que incluya los paquetes del host.

## Computer Use y capacidades (Windows)

- **Motor externo**: Computer Use usa Cua Driver 0.87.0 (MIT) como proceso
  privado `cua-driver mcp --direct`; requiere Windows 10/11 x64 con sesión
  interactiva y UI Automation. Se instala/actualiza bajo demanda en
  `<datos>/computer/driver` con verificación SHA-256 (o se usa una instalación
  existente ≥ 0.76.0). No hay Python/Node en runtime y no se usa el daemon global.
- **Sin copia aislada del escritorio**: Windows no ofrece un compositor público
  para clonar el escritorio por app sin hipervisor, sesión RDP o driver de
  pantalla virtual firmado. El modo por defecto es background real (UIA +
  PostMessage dirigido al HWND + cursor overlay propio + capturas por ventana),
  sin robar foco ni mover el cursor real; el input desktop-scope, `bring_to_front`
  y el fallback foreground quedan bloqueados salvo que el usuario desactive
  «Stay in the background» en Settings → Computer Use. Toolkits como Electron/Chromium,
  ciertos controles UWP y algunos chords rechazan input background
  (`background_unavailable`).
- **Limited** (`bounded`) solo permite Notepad (ejecutable real de WindowsApps en Win11) y
  Mapa de caracteres; para el resto de apps usar Standard.
- **Preview PiP**: el stream de ventana está limitado por la captura del driver
  (~0,3 s/frame medido con 0.76.3 y contrato de captura estable en 0.87.0; escritorio
  ~8–10 fps), usa PNG acotado decodificado a RGBA y un único frame en memoria; se
  detiene al cerrar el PiP, sin turno activo o tras 12 s sin actividad. No hay
  audio.
- **Lanzamiento de apps Store**: en arranques en frío lentos, la activación
  empaquetada (`IApplicationActivationManager`) puede adelantarse a la
  restauración best-effort de foco de Cua Driver (observado en 0.76.3, 0.81.1 y 0.87.0);
  las acciones background posteriores no roban foco.
- **Escritorios de Bots**: el compartido no aísla a unos Bots de otros, los
  contenedores tienen red y las teclas o el desplazamiento necesitan **Full
  input**. Lista completa en [`BOT_DESKTOPS.md`](BOT_DESKTOPS.md#límites-conocidos).
- **Capacidades**: Browser y Computer Use comparten overrides por hilo y Bot
  (`Inherit/On/Off`) con precedencia hilo → Bot → global. Los overrides se
  aplican al siguiente turno (no en caliente a un proveedor ya lanzado) y las
  sesiones remotas (`remote://`) los reciben por el
  [puente](REMOTE_ACCESS.md#qué-puede-usar-un-bot-en-una-máquina), con la app
  abierta.

## Proveedores

Los doce proveedores tienen descubrimiento, selección de modelo y transporte
nativo. La cobertura en vivo que se registró en el proyecto original (octubre de
2026) fue:

| Proveedor | Transporte | Última cobertura en vivo registrada (histórica) |
| --- | --- | --- |
| Claude Code | `stream-json` | Streaming, reanudación y cancelación durante el primer corte nativo. |
| Codex | app-server | Streaming, persistencia tras relanzar, contexto reanudado y cancelación (22 oct). |
| Cursor | ACP | Catálogo, streaming, reanudación en dos turnos y modo Plan de solo lectura (19 oct). |
| Grok Build | ACP | Catálogo, streaming y reanudación en dos turnos (19 oct). |
| OpenCode | HTTP/SSE v1/v2 | El transporte actual solo tiene revisión de código; las comprobaciones ACP anteriores no lo cubren. |
| Pi | RPC | Catálogo, streaming y reanudación en dos turnos (19 oct). |
| omp | RPC | Catálogo, streaming y reanudación en dos turnos (19 oct). |
| fx | ACP | Catálogo, streaming y reanudación en dos turnos (19 oct). |
| Hermes Agent | ACP | Catálogo; el envío de prompt quedó bloqueado por crédito de la cuenta upstream (19 oct). |
| Antigravity | ACP | Solo fixtures de protocolo; no había servidor instalado para prueba en vivo. |
| Devin | ACP | Catálogo, streaming, reanudación en dos turnos y aprobación de escritura supervisada (19 oct). |
| Mistral Vibe | ACP | Catálogo real (`vibe-acp` 3.2.4 en Windows), `initialize`, `session/new`, modelo/nivel de pensamiento/modo y turno local `/help` por el transporte nativo (16 dic). Sin turno LLM real para no consumir cuota. |

Advertencias:

- Los cambios de ciclo de vida de proveedores posteriores (21 oct: steering,
  compactación, rewind, reanudación en caliente, preguntas y confirmaciones MCP)
  necesitan comprobaciones en vivo.
- El descubrimiento de comandos antes del primer turno está incompleto fuera de
  Pi/omp.
- Los permisos dependen del CLI: la política por defecto de Cursor no pedía
  aprobación para cada edición y el modo Supervisado nativo no añade esa garantía.
- Las pruebas en vivo son comprobaciones puntuales, no certificación de todas las
  funciones de cada proveedor ni de la revisión actual.
- **Mistral Vibe**: envía `vibe-acp` sin argumentos y reutiliza la sesión y
  credenciales del CLI (`vibe --setup`, llavero, `MISTRAL_API_KEY` o
  `~/.vibe/.env`). Vibe no tiene un modo Plan en ACP: Plan y Solo lectura se
  aplican con la política `ask` más la denegación en cliente de permisos que no
  sean de lectura. Los archivos de sesión/resume a largo plazo con un turno LLM
  real, los permisos interactivos y las preguntas de elicitación no se
  probaron contra el servidor real en esta máquina (sin gastar cuota); están
  cubiertos por pruebas unitarias del protocolo ACP y fixtures.

## Aplicación

| Área | Verificación o trabajo pendiente |
| --- | --- |
| Chat | Adjuntos, steering y rewind en vivo; selección completa por teclado y navegación con lector de pantalla; artefactos de tareas anidados más ricos y controles de tareas específicos por proveedor. |
| Historial y espacio de trabajo | Paginación de transcripts/base de datos, comprobaciones en tiempo de ejecución de caché, consumidores restantes del layout de escritorio, importación/exportación explícita. |
| Archivos y Git | Comprobaciones visuales de plataforma e IME; alojamiento de medios en Linux/Windows; checkpoints fuera de Git; Undo/Keep por archivo en checkpoints e integración con checkpoints de orquestación. |
| Cuentas y ajustes | Comprobaciones en vivo de autenticación OAuth/MCP y comportamiento restante de ajustes por plataforma. |
| Inbox | Comprobaciones de ejecución/visuales, vídeo en línea, avisos de actualizaciones vinculadas y evidencia/reparación de CI más rica. |
| To-dos | Comprobaciones visuales de plataforma/IME, fechas de vencimiento o recordatorios propios (no incluidos) y sincronización móvil. La tabla y las herramientas `notes.*` heredadas siguen disponibles sin pérdida; las notas creadas después de la migración no se copian solas a To-dos. |
| Automatizaciones | Comprobaciones de planificador, proveedor y recuperación; la implementación actual solo tiene revisión de código. |
| Bots | Comprobaciones con datos existentes, heartbeat y delegación en segundo plano en vivo, accesibilidad de visuales/documentos nativos, interacciones de documentos flotantes y recuperación duradera de orquestación. |
| Conexiones remotas | Turnos con proveedores reales y navegador en un Mac, Computer Use con los permisos de macOS concedidos y máquinas arm64 reales. Ver la lista de [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md#4-lista-de-comprobación-en-tu-macbook). |
| Integraciones | Notificaciones de finalización/aprobación, sonidos y badges del Dock; adjuntos y atajos de Quick Composer; MCP/skills y endpoints restantes de control de la app. La entrega de recordatorios de macOS y el enrutado al hacer clic pasaron el 22 oct. |
| Datos compartidos | El uso concurrente con la app original (Tauri) y tareas programadas o conexiones de teléfono activas sigue sin verificar; además, la app original ya no está en este repositorio. |

## Plataforma y distribución

- **Windows 10/11 x64** es el objetivo activo de desarrollo y verificación.
  Estado actual de la suite, Clippy y formateo en [`VERIFICATION.md`](VERIFICATION.md).
  Se sigue pendiente: firma Authenticode con un certificado real del mantenedor
  (el flujo está implementado y probado con herramientas simuladas), primera
  publicación real del feed firmado (no se publican releases desde el repo de
  desarrollo) y prueba interactiva con datos reales; la instalación,
  actualización y desinstalación silenciosa del instalador NSIS sí se prueba
  localmente. Quedan pendientes la lectura de preferencias WebView2 con un
  perfil real de Windows (solo hay cobertura con fixtures sintéticos), el cierre
  a la bandeja (close-to-tray) y pruebas manuales de la UI más allá de las
  cubiertas por la suite. En Windows los paneles HTML usan un fallback de texto
  y el alojamiento de medios necesita soporte de plataforma. Las notificaciones
  son toasts: el nombre de la app sale del AppUserModelID y la imagen propia
  (avatar de un Bot) es un PNG local; macOS no muestra esa imagen.
- **macOS 12.3 o posterior** (desde el 29 de diciembre de 2026):
  - Probado en un MacBook Pro Intel (`x86_64`, macOS 15.8.5) con datos
    aislados; no se ha ejecutado en Apple Silicon (el cruce a `arm64` compila y
    empaqueta, pero no se ha abierto en un Mac arm64).
  - Firma **ad-hoc** por defecto: el usuario debe abrirla una vez con «Abrir
    igualmente» en Ajustes del Sistema → Privacidad y seguridad. La firma con
    Developer ID y la notarización están implementadas y probadas con
    herramientas simuladas, no con un certificado real. Un `.app` ad-hoc avisa
    de la versión nueva y enlaza a la descarga; la actualización real de un
    `.app` notarizado contra un feed publicado no se ha probado.
  - **Ask the screen** exige el permiso de Grabación de pantalla: sin él la app
    lo explica y ofrece **Allow…**, pero la captura real con ScreenCaptureKit y
    la selección de región no se ejercitaron en el Mac de pruebas (no se
    concedió el permiso).
  - **Atajo global** (Ask the screen y Quick Composer): registrado con
    HIToolbox sin permiso de Accesibilidad; Settings muestra el atajo sin error,
    pero no se sintetizó una pulsación global para dispararlo.
  - **Notificaciones**: el permiso lo pide macOS al arrancar; la entrega real por
    Notification Center no se ejercitó.
  - Los documentos HTML generados por los Bots se renderizan en un `WKWebView`
    aislado (almacén no persistente, sin puente con la app); es el único uso de
    `WebKit.framework`. En Windows y Linux usan el fallback de texto; el
    alojamiento de medios necesita soporte de plataforma (igual que Linux).
  - El icono `Assets.car` Liquid Glass de macOS 26 queda pendiente; el bundle
    usa `icon.icns`.
  - Un vault de Windows (DPAPI) o de Linux (Secret Service) no se abre en
    macOS, ni al revés: se lleva con un export cifrado con passphrase.
  - Con firma **ad-hoc**, cada compilación tiene un CDHash distinto: macOS
    vuelve a pedir los permisos de Grabación de pantalla, AppleEvents y Llavero
    tras actualizar. Al abrir con una build nueva un vault del Llavero creado
    por otra build, macOS pide permiso para acceder a la llave; en la prueba,
    tras permitirlo la entrada dejó de encontrarse y el vault quedó
    `Unavailable`. Con Developer ID la identidad es estable (y los permisos se
    conservan); queda pendiente verificarlo con un certificado real.
  - No hay paquetes `.pkg` ni repositorio; la distribución es `.dmg`/`.zip` o
    `.app.tar.gz` firmado.
  - Quedan pendientes: accesibilidad, IME, perfilado de scroll, pruebas de fallo
    y recuperación y la ejecución en arm64 real.
- **Linux x86_64** (desde el 29 de diciembre de 2026):
  - Verificado en contenedores con Xvfb y GPU por software, no en un PC con
    escritorio y GPU reales. Qué se probó está en
    [`VERIFICATION.md`](VERIFICATION.md).
  - Sin GPU, una animación a la vista ocupa entre uno y dos núcleos; minimizada, casi
    nada. En Ubuntu 20.04 y Debian 11 sin GPU la ventana no se abre.
  - **Wayland**: sin dock, sin Ask the screen y sin atajo global; ocultar en la
    bandeja minimiza la ventana. En X11 sí están.
  - Bandeja, llavero y notificaciones dependen del escritorio; sin ellos la app
    funciona y lo dice (ver [`INSTALL.md`](INSTALL.md#linux)).
  - Los paneles HTML usan un fallback de texto y el alojamiento de medios necesita
    soporte de plataforma.
  - El navegador integrado usa el Chrome, Chromium, Edge o Brave del equipo.
    Computer Use sobre este PC pide X11 y accesibilidad (AT-SPI), y no se ha
    probado aquí.
  - Un vault DPAPI de Windows no se abre en Linux: se lleva con un export cifrado.
  - Los paquetes no van firmados con GPG ni hay repositorio apt o rpm. El `.rpm` se
    puede generar, pero no se ha instalado en una distribución real.
  - ARM64 comparte el código y los scripts; no se ha compilado en esta versión.
- **Preferencias de escritorio heredadas**: solo se leen en modo de
  compatibilidad cuando se abre la base heredada con `--legacy-data` o
  `--legacy-db RUTA`. El lector de localStorage de WebView2 abre una copia
  temporal; copiar mientras la app original escribe es _best-effort_ y puede
  dejar preferencias incompletas. En macOS/Linux se lee el almacén del
  escritorio original. Las bases nuevas (`native-code.db`) no leen esas
  preferencias; las preferencias nativas editadas se guardan en su sidecar
  `*.gpui.sqlite3`.
- **Distribución**: la release pública existente es `v0.1.0` (portable sin
  firma). El empaquetado propio (instalador NSIS por usuario, portable,
  checksums y feed `latest.json` firmado con clave Ed25519 propia) y el proceso
  local `npm run release` están implementados; la primera release firmada real
  queda pendiente de ejecutarse con las claves/certificado del mantenedor. Las
  builds locales sin `NATIVE_CODE_UPDATER_PUBKEY` quedan con el updater
  desactivado; las que la incrustan usan `NATIVE_CODE_UPDATER_ENDPOINT` (por
  defecto el feed de la última release de GitHub). Ver
  [`RELEASES.md`](RELEASES.md).

## Limitaciones de funciones integradas

- **Visuales interactivos**: sin sistema de archivos, red, procesos, DOM, módulos
  ni temporizadores; presupuesto de 16 MiB y 60 ms por llamada, 64 KiB de código,
  512 componentes y 16 niveles de anidamiento. Solo escritorio; la app móvil
  heredada (`mobile/`, pendiente de F4) mostraba el título. Detalle en
  [`VISUALS.md`](VISUALS.md).
- **Mermaid**: implementación nativa con cobertura distinta a Mermaid.js; sin
  directivas de configuración de Mermaid.js, CSS personalizado ni enlaces
  interactivos. Límites de 32 KiB, 512 líneas y 256 nodos/aristas combinados.
  Detalle en [`MERMAID.md`](MERMAID.md).
- **Fragmentos de código y bundles**: el análisis del editor usa tree-sitter en
  Rust y QuickJS para lenguajes sin gramática nativa; si un bundle embebido falla
  o no cubre un lenguaje, el editor recurre a resaltado básico.
- **Dependencias de terceros**: `cargo` muestra un aviso de compatibilidad futura
  para `block 0.1.6` (heredado de la instantánea de GPUI).
- **Tests ignorados**: algunas pruebas requieren fixtures SSH/host (ya no
  disponibles), un dispositivo Metal real o medición manual de frames.
