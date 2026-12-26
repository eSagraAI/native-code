<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/branding/native-code-wordmark-inverse.svg">
    <img src="assets/branding/native-code-wordmark.svg" alt="Native Code" width="380">
  </picture>
</p>

<div align="center">
  <a href="https://cdn.jsdelivr.net/gh/eSagraAI/native-code@main/assets/video/native-code-launch.mp4">
    <img src="assets/video/native-code-launch-poster.jpg" alt="Vídeo de lanzamiento de Native Code (43 s)" width="800">
  </a>
  <br>
  <a href="https://cdn.jsdelivr.net/gh/eSagraAI/native-code@main/assets/video/native-code-launch.mp4"><strong>▶ Ver el vídeo de lanzamiento (43 s)</strong></a>
</div>

**Español** · [English](README.en.md) · [Português (Brasil)](README.pt-BR.md) · [简体中文](README.zh-CN.md)

# Native Code

**Native Code** es un entorno de desarrollo para agentes (ADE, _Agent Development
Environment_) completamente nativo: la interfaz se dibuja con **GPUI** y toda la
lógica vive en **Rust**. No hay webview, React, Tauri ni Node.js en tiempo de
ejecución. Desde la 0.2.0 es un ADE **enfocado en bots**: agentes residentes
con identidad, historial y memoria son los protagonistas, con cliente de
correo y vault cifrado integrados; todo lo que necesitas en una sola app
nativa.

Native Code parte del motor nativo (Rust + GPUI) de Monocode como base
independiente y evoluciona en su propio repositorio. La aplicación web, el shell
Tauri y los componentes heredados aún sin adaptar (app móvil y host remoto) **no**
forman parte de este repositorio público; se abordarán en la fase F4. La
procedencia y las obligaciones de licencia están documentadas en
[`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md).

> **Estado y plataforma objetivo**
>
> El **objetivo activo es Windows 10/11 x64**; macOS y Linux se conservan como
> **puertos futuros** para cuando la app esté lista. El rebranding interno (F0)
> ya está aplicado: crates `native-code-*`, binario `native-code`, app id
> `ai.esagra.nativecode`, rutas `ai.esagra.nativecode/native-code.db` y textos
> «Native Code». La identidad visual (F1) es propia: icono `N_`, logotipo,
> tema por defecto azul grafito y recursos de Windows documentados en
> [`docs/BRANDING.md`](docs/BRANDING.md). Los bundles JS del editor y de ajustes
> se regeneran de forma determinista con `npm run editor:build` desde
> [`scripts/editor-tools`](scripts/editor-tools/README.md) (F2). El fork GPUI
> está fijado a upstream y sus parches se materializan desde
> [`scripts/gpui-fork`](docs/GPUI_FORK.md) (F3). Los componentes pendientes de
> F4 conservan la allowlist de
> [`docs/adr/0007-nomenclatura-y-datos-native-code.md`](docs/adr/0007-nomenclatura-y-datos-native-code.md).
> Consulta [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md) y
> [`docs/VERIFICATION.md`](docs/VERIFICATION.md) para el estado real de
> verificación.

## Índice

- [Qué incluye](#qué-incluye)
- [Requisitos](#requisitos)
- [Inicio rápido](#inicio-rápido)
- [Comandos](#comandos)
- [Uso básico](#uso-básico)
- [Proveedores de agentes](#proveedores-de-agentes)
- [Datos y configuración](#datos-y-configuración)
- [Estructura del repositorio](#estructura-del-repositorio)
- [Flujo de trabajo y CI local](#flujo-de-trabajo-y-ci-local)
- [Documentación](#documentación)
- [Marca e identidad](#marca-e-identidad)
- [Atribución y licencia](#atribución-y-licencia)

## Qué incluye

- **Sesiones por pestañas y paneles**: cada pestaña es una conversación con un
  agente; puedes dividir el área de trabajo para ver varias sesiones a la vez.
- **12 proveedores de agentes**: Claude Code, Codex, Cursor, Grok Build,
  OpenCode, Antigravity, Pi, omp, fx, Hermes Agent, Devin y Mistral Vibe. Native
  Code reutiliza los CLIs instalados y sus sesiones iniciadas; no vende tokens ni
  requiere claves propias.
- **Proyectos, Git y worktrees**: conversaciones organizadas por proyecto, árbol
  de archivos, editor con resaltado y diffs, cambios de Git, commits y worktrees
  para tareas en paralelo.
- **Terminal integrado** y buscador de archivos.
- **Markdown, Mermaid y visuales interactivos**: los diagramas `mermaid` se
  renderizan en Rust y los agentes pueden publicar visuales interactivos (GenUI nativa: charts,
  tablas ordenables, controles, diagramas, escenas 3D) dentro de la conversación.
- **Computer Use (Windows) y navegador integrado con capacidades por hilo y
  Bot**: Computer Use nativo sobre Cua Driver 0.81.1 (MIT) con modo background
  no intrusivo por defecto, settings con estado/doctor/instalación verificada,
  tools `computer_*` por MCP/CLI, PiP de stream en vivo y controles
  `Inherit/On/Off` por hilo y por Bot; el navegador integrado comparte el mismo
  modelo de capacidades y superficie (hub/pestaña y panel de Bot). Ver
  [`docs/COMPUTER_USE.md`](docs/COMPUTER_USE.md) y
  [`docs/BROWSER.md`](docs/BROWSER.md).
- **Bots protagonistas**: agentes residentes con identidad propia que
  trabajan entre proyectos. Su chat es una conversación de primera clase, con
  historial completo tras reiniciar, perfil editable (nombre, rol, proyectos,
  modelo y harness), memoria persistente con índice FTS5, avatares animados
  con estados (Idle, Thinking, Working, Waiting, Blocked y Done), hábitos
  programados y delegación en segundo plano. Ver
  [`docs/BOTS.md`](docs/BOTS.md).
- **Correo nativo (Email)**: cliente IMAP/SMTP real en Rust, sin depender de
  MCP ni conectores: cuentas múltiples con TLS, caché local SQLite, lectura
  HTML sanitizada y tools para que los bots lean y redacten correo, sin enviar
  nunca sin tu confirmación explícita. Las credenciales viven en el vault.
  Ver [`docs/EMAIL.md`](docs/EMAIL.md).
- **Vault cifrado interno**: secretos cifrados en reposo con AES-256-GCM y
  clave maestra protegida con DPAPI de Windows o passphrase. Los agentes
  pueden usar un secreto con tu aprobación explícita sin ver nunca su valor.
  Ver [`docs/VAULT.md`](docs/VAULT.md).
- **Marketplace y Composio**: catálogo de 34 apps en el rail; la clave de
  Composio vive en el Vault y cada app elige ruta (Auto, Direct MCP o
  Composio). Gmail por Composio funciona de extremo a extremo.
- **Uso y coste local**: ledger por turno de tokens y coste estimado,
  dashboard con rangos hoy/7d/30d y desglose por modelo, agente, día y
  harness, y popover de cuotas rediseñado. Todo local, sin telemetría.
- **Nueva cara estilo Dot**: superficies planas, sidebar de Bots con
  búsqueda, filtros, tarjeta hero del Bot fijado y filas densas, chat con
  topbar minimalista, línea meta por turno, separador NEW y composer en
  píldora. Los avatares Bloub están vivos: respiran, parpadean, siguen el
  cursor y respetan `reduce-motion`.
- **Bots organizados y proyectos a la vista**: Bots fijados y categorías
  colapsables persistentes, destino de primer nivel **Projects & threads**
  con búsqueda, filtros y tarjetas por proyecto, y tarjeta viva de hilo
  lanzado con estado, duración y acceso directo al hilo.
- **Pulido y rendimiento**: onboarding de primer arranque en tres pasos,
  estados vacíos accionables en toda la app, foco y teclado consistentes
  en modales y overlays, y refactor de rendimiento medido con probes
  antes/después en sidebar, Markdown, transcript y consultas del almacén.
- **Capa de control MCP, skills e instrucciones**: Native Code registra
  sus propios servidores MCP (stdio/HTTP, secretos solo como referencias
  `vault:`) y los inyecta por turno en Claude Code, Codex, OpenCode, Pi,
  omp y ACP sin escribir en la config de ningún CLI; skills e
  instrucciones se unifican y deduplican entre biblioteca, proyecto y
  harness. Settings → MCP se rediseña con filas limpias, salud y
  latencia por servidor y descubrimiento agrupado de CLIs.
- **CLIs gestionados y motores personalizados**: Claude Code, Codex,
  OpenCode, Pi y omp se descargan fijados a versión conocida y
  verificados por SHA-256, sin tocar tu PATH; y puedes añadir cualquier
  motor ACP u OpenAI-compatible sin tocar código, con detección local de
  Ollama y LM Studio y secretos solo como referencias al vault.
- **Conectores completos, fallback de cuota y CLI headless**: el
  catálogo entero de Composio se cachea y se busca desde el Marketplace
  con varias cuentas por app; si un modelo agota su cuota, el turno
  reintenta una vez con el harness y modelo de respaldo que elijas (y
  las automatizaciones ganan la política `onLimit`); y la nueva CLI
  headless (`run`, `wait`, `status`, `stop`, `export`,
  `automations run`) deja que scripts y otros agentes conduzcan Native
  Code con JSON estable.
- **Instalador y auto-update**: instalador NSIS por usuario, sin administrador,
  y actualización automática con feed firmado (Ed25519/Minisign) y verificación
  de hash y firma antes de instalar. Ver
  [`docs/RELEASES.md`](docs/RELEASES.md).
- **Inbox, notas, automatizaciones y conexiones remotas**: el cliente SSH está
  en el motor, pero el host remoto heredado no se incluye en este repositorio y
  las conexiones no están operativas; ver
  [`docs/REMOTE_ACCESS.md`](docs/REMOTE_ACCESS.md) y la fase F4.
- **Enlace móvil**: el protocolo y el transporte TLS viven en
  `crates/mobile-link`; la app Expo/React Native no se incluye en este
  repositorio hasta adaptarla y verificarla en F4.

La arquitectura detallada está en [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

- **Rooms y chat social**: salas de hasta 8 Bots con líder opcional,
  instrucciones compartidas y menciones con `@` que enrutan a los Bots
  que nombres, con anti-bucle; y en el chat, reacciones, mensajes
  fijados, exportar a Markdown/JSON y ramificar la conversación desde
  cualquier mensaje.
- **Memoria de Bots versionada y notas por hilo**: cada escritura de
  memoria deja una revisión inmutable con snapshots, historial con diff
  y revert con confirmación; y cada hilo puede llevar notas propias que
  viajan como contexto al ejecutar o retomarlo.
- **Triggers de apps conectadas e imágenes nativas**: las
  automatizaciones se despiertan con eventos de apps vía Composio
  (correo nuevo, issue, pago), con dedupe y payload tratado como no
  confiable, sondeando solo con una automatización `app_event` activa y
  la app abierta; y agentes y Bots generan y editan imágenes con tools
  nativas (OpenAI, OpenRouter, Gemini), claves solo como referencias
  `vault:`.
- **Inbox «Needs you» e hilos por Bot**: todo lo que espera tu
  respuesta —aprobaciones, preguntas, peticiones del Vault y tarjetas
  de Bots— en un solo sitio, contestable sin abrir cada chat; los
  agentes no conceden permisos ni resuelven lo suyo por defecto y un
  secreto solo lo introduces tú. Y cada Bot puede tener varios hilos
  de conversación en carpetas, cada uno con su sesión.
- **Bots conversacionales y proactivos**: notas de progreso en vivo,
  tarjeta del paso actual, política de proactividad por Bot con horas
  de silencio y límite de notas, y toasts de Windows con el nombre y el
  avatar actuales del Bot.
- **Presupuestos, backup cifrado y logs seguros**: topes de gasto
  globales y por Bot con aviso y pausa automática al 100 %; copia
  `.ncbak` cifrada con AES-256-GCM de hilos, Bots, memoria, skills y
  ajustes, con restauración con rollback; API keys de sandbox en el
  Vault cifrado; y logs de diagnóstico persistentes con secretos
  redactados antes de tocar disco.
- **Lenguaje de estado y rendimiento medido**: un vocabulario visual
  único (Running/Waiting/Needs you/Failed…) y tarjetas premium de
  procesos en toda la app; scroll de un hilo de 10.000 filas de
  6,41 ms a 1,92 ms por frame y CPU de ventana un 66 % menos.

- **Escritorios por Bot**: cada Bot elige dónde trabaja —Automatic,
  escritorio Linux privado o compartido en Docker, este PC, sandbox en
  la nube, solo navegador o nada— con imagen fijada por digest y
  SHA-256, límites de CPU/memoria, parada por inactividad y nada que se
  descargue sin pulsar Download. Los Bots ya no usan este PC solo
  porque Computer Use esté activado: cada uno necesita su permiso, y
  otro aparte para turnos sin nadie delante.

## Requisitos

| Herramienta | Versión | Notas |
| --- | --- | --- |
| **Node.js** | 22+ (recomendado 24) | Solo para los scripts de desarrollo, empaquetado y comprobaciones. **No** hace falta `npm install` en la raíz: no tiene dependencias npm. |
| **Rust** | Stable reciente (`rustup`) | Imprescindible para compilar y ejecutar la app. Se necesita `cargo`, `rustc`, `rustfmt` y `clippy`. Si `cargo` está en `%USERPROFILE%\.cargo\bin` pero no en `PATH`, los scripts lo detectan; para usarlo a mano, añádelo al `PATH`. |
| **Al menos un agente** | — | Instala e inicia sesión en un CLI soportado (ver [`docs/PROVIDERS.md`](docs/PROVIDERS.md)). |

Dependencias por sistema operativo (detalle en [`docs/INSTALL.md`](docs/INSTALL.md)):

- **Windows 10/11 x64 (objetivo activo)**: toolchain MSVC de Rust y Visual
  Studio Build Tools con la carga de trabajo «Desarrollo para escritorio con
  C++» (enlazador `link.exe` y compilador de recursos `rc.exe` para el icono).
- **macOS y Linux (puertos futuros)**: el código y los scripts se conservan,
  pero no son objetivo de trabajo ni de verificación hasta que la app esté
  lista. Las instrucciones heredadas (Xcode, librerías X11/Wayland/D-Bus, etc.)
  quedan como referencia en [`docs/INSTALL.md`](docs/INSTALL.md).

## Inicio rápido

**Windows 10/11 x64**: descarga el instalador desde
[GitHub Releases](https://github.com/eSagraAI/native-code/releases/latest)
(`NativeCode_0.2.0_x64-setup.exe`, NSIS por usuario, sin administrador). La app
se actualiza sola con un feed firmado. El instalador aún no lleva firma
Authenticode, así que Windows puede mostrar un aviso de SmartScreen.

También puedes compilarlo desde la raíz del repositorio:

```bash
# Compila en perfil native-dev, empaqueta (en macOS) y abre la app con una base
# de datos de desarrollo aislada. Escribe "r" + Enter para reconstruir y reiniciar.
npm run dev

# Compila en release. En macOS genera "Native Code.app"; no abre la app.
npm run build

# Pruebas de los scripts Node.js (no requieren Rust; las que necesitan cargo o
# rustc se marcan como omitidas si no están instalados).
npm test
```

Para abrir un proyecto concreto en desarrollo:

```bash
npm run dev -- --cwd /ruta/al/proyecto
```

> **Datos separados**: desarrollo usa `Native Code Development/native-code.db`;
> release usa `ai.esagra.nativecode/native-code.db`. Native Code no lee ni
> modifica automáticamente los datos de Monocode: si quieres abrir la base
> heredada, hazlo explícitamente con `--legacy-data` o `--legacy-db RUTA`. Más
> detalles en [Datos y configuración](#datos-y-configuración).

## Comandos

| Comando | Qué hace |
| --- | --- |
| `npm run dev` | Compila el binario con el perfil `native-dev`, lo empaqueta en macOS y lo ejecuta con datos de desarrollo. Acepta argumentos tras `--` (`--cwd RUTA`, `--fixture`, `--chat-fixture`, `--visual-fixture`, `--native-code-data`…). |
| `npm run build` | Compila en perfil `release`; en macOS construye el bundle `.app` con firma local ad-hoc. No lanza la app. |
| `npm test` | Ejecuta las pruebas de los scripts (`scripts/*.test.mjs`) con `node --test`. |
| `npm run branding` | Regenera `icon.png`, `icon.ico`, `icon.icns`, la plantilla de barra de menú y el icono embebido desde los SVG de `assets/branding/` (requiere Edge/Chrome). |
| `npm run editor:build` | Regenera `native-editor.js`, `native-format.js`, `editor-palettes.json`, `settings-arcade.js` y `native-editor.LICENSE.txt` desde `scripts/editor-tools` (requiere `npm ci --prefix scripts/editor-tools` una vez). |
| `npm run editor:check` | Comprueba sin dependencias npm que las fuentes del editor y los bundles versionados coinciden con `sources.lock.json` y que la licencia está presente. `npm run check` ya lo ejecuta. |
| `npm run gpui:check` | Verifica sin red que `vendor/gpui-pre*` y los parches coinciden con `scripts/gpui-fork/local.lock.json`; integrado en `npm run check`. |
| `npm run gpui:sync` | Materializador del fork GPUI (`node scripts/gpui-fork/sync.mjs verify` reconstruye y compara con el vendor; ver [`docs/GPUI_FORK.md`](docs/GPUI_FORK.md)). |
| `npm run check` | Comprobación completa local: higiene del repositorio, deriva de bundles del editor y del fork GPUI, pruebas de scripts y Rust (`cargo fmt`, `clippy` estricto y tests de `native-code-core` y `native-code-gpui`). Requiere Rust. |
| `npm run check:fast` | Higiene del repositorio + deriva de bundles del editor + fork GPUI + pruebas de scripts, sin Rust. Útil en iteraciones rápidas o máquinas sin toolchain. |
| `npm run check:scripts` | Solo las pruebas de scripts Node.js. |
| `npm run check:repo` | Solo higiene: archivos obligatorios, sin workflows, includes de Rust y enlaces Markdown. |
| `npm run hooks:install` | Configura Git para usar los hooks versionados en `.githooks/` (`pre-push`). |

Scripts de empaquetado y rendimiento:

- `node scripts/package-native.mjs <macos|linux|windows> <binario> <salida> [arch]`
  empaqueta un binario ya compilado (en Windows requiere `makensis`; la versión
  sale de `package.json` o de `NATIVE_CODE_VERSION`). El flujo de release
  propio, la firma y el updater están en [`docs/RELEASES.md`](docs/RELEASES.md).
- `npm run release -- --dry-run` genera y verifica portable, instalador NSIS,
  checksums y feed firmado sin publicar; `npm run release` publica con
  `gh release create`.
- `scripts/perf/` contiene utilidades para medir frames y CPU durante streaming
  (ver [`scripts/perf/README.md`](scripts/perf/README.md)).

Opciones útiles del binario (`native-code`):

```text
native-code [--cwd RUTA] [--dev-data | --native-code-data | --native-code-db RUTA]
            [--legacy-data | --legacy-db RUTA]
            [--fixture | --chat-fixture | --visual-fixture]
            [--check-data]
native-code --version
native-code visual docs
native-code visual check --input archivo.js
native-code visual show --input archivo.js --title "Título"
```

- `--dev-data` abre la base de datos de desarrollo aislada.
- `--native-code-data` abre la base de datos de escritorio instalada.
- `--native-code-db RUTA` abre una base de datos concreta.
- `--legacy-data` / `--legacy-db RUTA` abren explícitamente la base heredada
  de Monocode (`com.monocode.desktop/monocode.db`) o una ruta indicada.
- `--check-data` valida y lista la base de datos en modo solo lectura y sale.
- `--fixture`, `--chat-fixture` y `--visual-fixture` añaden datos de ejemplo
  **solo** con `--dev-data`.

## Uso básico

1. Instala e inicia sesión en al menos un agente CLI
   ([`docs/PROVIDERS.md`](docs/PROVIDERS.md)).
2. Abre una carpeta de proyecto.
3. Elige un agente y envía un mensaje. Cada pestaña es una sesión; usa los
   controles de panel para dividir el espacio y trabajar en paralelo.
4. Los proveedores no instalados aparecen deshabilitados con una pista de
   instalación; uno ausente no bloquea a los demás.

Comandos y funciones destacadas:

- `/operator`: habilita el acceso controlado de la app para que el agente pueda
  crear sesiones, moverlas a carpetas, leer y escribir notas o gestionar
  worktrees. La verificación y el detalle están en el código
  (`crates/native-code-core/src/app_access/`).
- `/visualize`: pide un visual interactivo en una conversación local inactiva
  (ver [`docs/VISUALS.md`](docs/VISUALS.md)).
- **Bots**: chats con memoria persistente por proyecto, pestaña de resumen con
  calendario de contribución, subagentes, documentos y *heartbeat* opcional para
  revisar actividad cuando la app está abierta.
- **Mermaid**: los bloques cercados `mermaid` en Markdown se previsualizan de
  forma nativa, con vista de código fuente y copia
  ([`docs/MERMAID.md`](docs/MERMAID.md)).
- **Ajustes**: proveedores (rutas de binarios), apariencia, notificaciones,
  conexiones y preferencias de la app.

## Proveedores de agentes

Native Code orquesta los CLIs que ya usas y respeta su autenticación. La tabla de
transportes y las instrucciones de instalación/inicio de sesión de los 12
proveedores están en [`docs/PROVIDERS.md`](docs/PROVIDERS.md). En resumen:

- Transportes propios por proveedor: `stream-json` (Claude Code), app-server
  (Codex), HTTP/SSE (OpenCode), ACP (Cursor, Grok Build, Antigravity, fx, Hermes
  Agent, Devin, Mistral Vibe) y RPC (Pi, omp).
- El catálogo de modelos, permisos, modo plan, preguntas, compactación, rewind y
  MCP se gestionan desde el motor (`crates/native-code-core/src/provider/`).
- Las builds locales no requieren claves ni servicios de Native Code.

## Datos y configuración

**Desarrollo** (`npm run dev`, `--dev-data`) en Windows (objetivo activo):

| Plataforma | Directorio |
| --- | --- |
| Windows | `%LOCALAPPDATA%\Native Code Development\` |
| macOS (puerto futuro) | `~/Library/Application Support/Native Code Development/` |
| Linux (puerto futuro) | `$XDG_DATA_HOME/Native Code Development/` o `~/.local/share/Native Code Development/` |

La base de datos es `native-code.db` dentro de ese directorio. La variable de
entorno `NATIVE_CODE_DATA_DIR` sobrescribe el directorio de desarrollo.

**Release** (binario compilado en release; en macOS el bundle `Native Code.app`):

- Abre `ai.esagra.nativecode/native-code.db` dentro del directorio de datos de
  aplicación del usuario (en Windows `%APPDATA%`; en macOS
  `~/Library/Application Support/`; en Linux `$XDG_DATA_HOME` o
  `~/.local/share`).
- En macOS, el bundle indica el modo de datos en `Info.plist` con la clave
  `NativeCodeDataMode` (`native-code-data` o `dev-data`).

**Migración de datos**: F0 adopta un corte limpio. Native Code no lee, mueve ni
sobrescribe `Monocode Development` ni `com.monocode.desktop/monocode.db`. Para
consultar o reutilizar datos anteriores se abre la base heredada de forma
explícita con `--legacy-data` o `--legacy-db RUTA`; las preferencias web de la
app original solo se leen en ese modo de compatibilidad. La decisión y su
allowlist están en
[`docs/adr/0007-nomenclatura-y-datos-native-code.md`](docs/adr/0007-nomenclatura-y-datos-native-code.md).

**Preferencias nativas**: se guardan junto a la base de datos en un archivo
`*.gpui.sqlite3` (por ejemplo `native-code.db.gpui.sqlite3`). Las claves
`monocode.*` del almacenamiento web original solo se leen como compatibilidad al
abrir la base heredada.

**Otras rutas**: sesiones y estado de Bots, notas, hábitos y automatizaciones
viven en la misma base de datos SQLite; los archivos auxiliares (por ejemplo
`heartbeat.json` o `remote-machines.json`) se guardan en el directorio de datos
de la app.

## Estructura del repositorio

```text
.
├── crates/
│   ├── native-code-core/     Motor Rust sin dependencia de UI (proveedores, SQLite,
│   │                      Git, archivos, cuentas, remoto, inbox, orquestación…)
│   ├── native-code-gpui/     Shell GPUI + workspace Cargo raíz (Cargo.toml/lock)
│   └── mobile-link/       Transporte TLS/QUIC del enlace móvil
├── vendor/
│   ├── gpui-pre/          GPUI 0.3.9 (instantánea de Zed) con parches locales
│   └── gpui-pre-*/        Backends de plataforma (apple, linux, macos, windows)
├── assets/branding/       Logotipo SVG, iconos ICO/ICNS/PNG y entitlements
├── crates/native-code-gpui/assets/
│                          Iconos, paletas, bundles JS embebidos y licencias
├── scripts/               dev/build-native, check*, hooks, empaquetado, perf
│   ├── editor-tools/      Proyecto Node separado para regenerar bundles del editor (npm ci propio)
│   └── gpui-fork/         Upstream fijado, parches y materializador del fork GPUI
├── docs/                  Documentación, ADR, guías y licencias de terceros
├── .github/               Plantillas de PR e issues (sin workflows)
├── .githooks/             Hook pre-push opcional (CI local)
├── package.json           Scripts Node.js de raíz (el proyecto de herramientas tiene su propio package.json)
├── LICENSE / NOTICE       Licencia MIT y avisos de terceros
└── CHANGELOG.md           Historial de cambios
```

Consulta [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) para la responsabilidad
de cada crate y [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) para el flujo de
trabajo.

## Flujo de trabajo y CI local

- `main` es la rama estable e integrada. `dev` es la rama de desarrollo diaria.
- Los cambios pequeños van directos a `dev`; las funcionalidades grandes usan
  ramas cortas `feat/<scope>` que se integran en `dev` mediante PR.
- Las integraciones y estabilizaciones se llevan de `dev` a `main` con un PR que
  usa la plantilla de integración (`.github/PULL_REQUEST_TEMPLATE/integration.md`).
- **No hay GitHub Actions**: las _Actions_ están desactivadas y no existe
  `.github/workflows/`. Todo el CI es local con `npm run check` (o
  `npm run check:fast` si no hay Rust) y, opcionalmente, el hook
  `npm run hooks:install`.

Las reglas completas, plantillas y convenciones están en
[`CONTRIBUTING.md`](CONTRIBUTING.md) y
[`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md).

## Documentación

| Documento | Contenido |
| --- | --- |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | Crates, workspace Cargo, proveedores, persistencia, empaquetado y deuda técnica. |
| [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) | Entorno, comandos, flujo de ramas, CI local, pruebas y convenciones. |
| [`docs/ROADMAP.md`](docs/ROADMAP.md) | Plan por fases F0–F6 con alcance, criterios de aceptación y estrategia de PRs. |
| [`docs/VERIFICATION.md`](docs/VERIFICATION.md) | Registro honesto de lo verificado y lo pendiente, con los resultados reales de la última ejecución. |
| [`docs/PROVIDERS.md`](docs/PROVIDERS.md) | Instalación y acceso de los 12 proveedores de agentes. |
| [`docs/BOTS.md`](docs/BOTS.md) | Bots: identidad, memoria, hábitos, heartbeat y delegación. |
| [`docs/EMAIL.md`](docs/EMAIL.md) | Cliente de correo IMAP/SMTP nativo y tools de agente. |
| [`docs/VAULT.md`](docs/VAULT.md) | Vault cifrado: secretos que los agentes usan sin ver. |
| [`docs/RELEASES.md`](docs/RELEASES.md) | Instalador NSIS, feed firmado y auto-update. |
| [`docs/INSTALL.md`](docs/INSTALL.md) | Compilación e instalación desde código fuente por sistema operativo. |
| [`docs/INBOX.md`](docs/INBOX.md) | Needs you: todo lo que espera respuesta del usuario, acciones `inbox.*`, permisos de agentes y atajos. |
| [`docs/TODOS.md`](docs/TODOS.md) | To-dos nativos: modelo, tablero, acciones `todos.*`, hilos vinculados, migración de Notes y capturas. |
| [`docs/ARTIFACTS.md`](docs/ARTIFACTS.md) | Artifacts nativos: tipos, publicación desde hilos, tarjetas, visor, versiones y límites. |
| [`docs/BROWSER.md`](docs/BROWSER.md) | Navegador integrado, tools CDP, PiP, anotaciones y seguridad. |
| [`docs/BOT_DESKTOPS.md`](docs/BOT_DESKTOPS.md) | Dónde trabaja cada Bot: escritorios Linux en Docker, este PC, sandbox o navegador; permisos, CLI y límites. |
| [`docs/SANDBOXES.md`](docs/SANDBOXES.md) | Sandboxes en la nube: proveedores, conexión, tools, CLI/MCP y límites. |
| [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md) | Limitaciones conocidas de la base importada. |
| [`docs/REMOTE_ACCESS.md`](docs/REMOTE_ACCESS.md) | Estado de las conexiones SSH/host y del enlace móvil; deuda y plan F4. |
| [`docs/VISUALS.md`](docs/VISUALS.md) | API de visuales interactivos para agentes y límites del intérprete. |
| [`docs/MERMAID.md`](docs/MERMAID.md) | Renderizado nativo de diagramas Mermaid y sus límites. |
| [`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md) | Origen del código, qué se conserva y compromisos de licencia. |
| [`docs/adr/`](docs/adr/) | Registros de decisiones de arquitectura (ADR 0001–0007). |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Cómo contribuir, ramas, PRs y revisiones. |
| [`SECURITY.md`](SECURITY.md) | Cómo reportar vulnerabilidades. |
| [`CHANGELOG.md`](CHANGELOG.md) | Cambios por versión. |
| [`NOTICE`](NOTICE) | Avisos de componentes y marcas de terceros. |
| [`docs/licenses/`](docs/licenses/) | Textos de licencias de terceros (GPUI Apache-2.0, Mermaid MIT). |
| [`docs/BRANDING.md`](docs/BRANDING.md) | Identidad visual, paleta, recursos y regeneración de iconos. |
| [`docs/GPUI_FORK.md`](docs/GPUI_FORK.md) | Inventario de parches de `vendor/gpui-pre*` y procedimiento de actualización. |

## Marca e identidad

F0 completó el rebranding interno según el
[ADR 0007](docs/adr/0007-nomenclatura-y-datos-native-code.md):

- crates `native-code-core`, `native-code-gpui`, `native-code-mobile-link`;
  binario `native-code` (`native-code.exe` en Windows);
- variables de entorno `NATIVE_CODE_*` (`NATIVE_CODE_DATA_DIR`,
  `NATIVE_CODE_VERSION`, `NATIVE_CODE_UPDATER_*`, `NATIVE_CODE_SIGNING_IDENTITY`,
  proveedores y rendimiento);
- app id `ai.esagra.nativecode`, directorio de desarrollo
  `Native Code Development` y base `native-code.db`;
- bundle `Native Code.app`, instalador `NativeCode_*` y textos visibles
  «Native Code»; `--version` muestra `Native Code <versión>`.

La identidad visual (F1) usa un símbolo propio `N_`: una N geométrica con
diagonal cian-azul y cursor de terminal. Los SVG, iconos multirresolución y
paleta están en [`assets/branding/`](assets/branding/) y
[`docs/BRANDING.md`](docs/BRANDING.md); `npm run branding` regenera los
recursos rasterizados.

Quedan coincidencias heredadas únicamente en la allowlist del ADR 0007:
atribución legal e historial, compatibilidad explícita de datos/preferencias,
componentes y protocolo móvil/host pendientes de F4, comentarios de atribución
del fork GPUI (F3) y comentarios de atribución en las fuentes de
`scripts/editor-tools`. Los bundles regenerados exponen `nativeCode*` y
`NativeArcade` sin nombres globales heredados.

## Atribución y licencia

- Licencia **MIT**: ver [`LICENSE`](LICENSE). Se conserva el aviso de copyright
  original de Monocode junto al de Native Code y contribuyentes.
- Avisos de componentes de terceros (GPUI/Zed, Mermaid, iconos, bundles del
  editor, recetas de sonido, etc.): [`NOTICE`](NOTICE) y [`docs/licenses/`](docs/licenses/).
- Procedencia y compromisos: [`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md).

Native Code es un proyecto independiente y no está afiliado, respaldado ni
patrocinado por los creadores de Monocode ni por los propietarios de las marcas
de los agentes que puede controlar. Los nombres y logotipos de proveedores son
marcas de sus respectivos titulares.
