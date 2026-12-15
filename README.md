# Native Code

**Native Code** es un entorno de desarrollo para agentes (ADE, _Agent Development
Environment_) completamente nativo: la interfaz se dibuja con **GPUI** y toda la
lógica vive en **Rust**. No hay webview, React, Tauri ni Node.js en tiempo de
ejecución.

Native Code parte del motor nativo (Rust + GPUI) de Monocode como base
independiente y evoluciona en su propio repositorio privado. La aplicación web,
el shell Tauri, la app móvil y el host Node.js del proyecto original **no** forman
parte de este repositorio. La procedencia y las obligaciones de licencia están
documentadas en [`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md).

> **Estado del proyecto**
>
> Esta es la base inicial de Native Code, recién separada del proyecto original.
> El código importado está limpio de la pila web/Tauri, pero el rebranding
> interno (identificadores `monocode-*`, variables `MONOCODE_*`, app id, rutas de
> datos y textos visibles) y la nueva identidad visual están planificados como
> las primeras fases de [`docs/ROADMAP.md`](docs/ROADMAP.md) (F0 y F1). Hasta
> entonces se conservan esos identificadores heredados para no introducir
> cambios de código sin el toolchain Rust disponible. Consulta
> [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md) y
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
- [Marca e identificadores heredados](#marca-e-identificadores-heredados)
- [Atribución y licencia](#atribución-y-licencia)

## Qué incluye

- **Sesiones por pestañas y paneles**: cada pestaña es una conversación con un
  agente; puedes dividir el área de trabajo para ver varias sesiones a la vez.
- **11 proveedores de agentes**: Claude Code, Codex, Cursor, Grok Build,
  OpenCode, Antigravity, Pi, omp, fx, Hermes Agent y Devin. Native Code reutiliza
  los CLIs instalados y sus sesiones iniciadas; no vende tokens ni requiere claves
  propias.
- **Proyectos, Git y worktrees**: conversaciones organizadas por proyecto, árbol
  de archivos, editor con resaltado y diffs, cambios de Git, commits y worktrees
  para tareas en paralelo.
- **Terminal integrado** y buscador de archivos.
- **Markdown, Mermaid y visuales interactivos**: los diagramas `mermaid` se
  renderizan en Rust y los agentes pueden publicar visuales interactivos (charts,
  tablas, controles, escenas 3D) dentro de la conversación.
- **Monos**: agentes experimentales que trabajan entre proyectos, con memoria,
  hábitos programados y delegación en segundo plano.
- **Inbox, notas, automatizaciones y conexiones remotas** (estas últimas
  pendientes de rediseño; ver [`docs/REMOTE_ACCESS.md`](docs/REMOTE_ACCESS.md)).
- **Enlace móvil**: el protocolo y el transporte TLS viven en
  `crates/mobile-link`; la app móvil no forma parte de este repositorio.

La arquitectura detallada está en [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

## Requisitos

| Herramienta | Versión | Notas |
| --- | --- | --- |
| **Node.js** | 22+ (recomendado 24) | Solo para los scripts de desarrollo, empaquetado y comprobaciones. **No** hace falta `npm install`: el repositorio no tiene dependencias npm. |
| **Rust** | Stable reciente (`rustup`) | Imprescindible para compilar y ejecutar la app. Se necesita `cargo`, `rustc`, `rustfmt` y `clippy`. |
| **Al menos un agente** | — | Instala e inicia sesión en un CLI soportado (ver [`docs/PROVIDERS.md`](docs/PROVIDERS.md)). |

Dependencias por sistema operativo (detalle en [`docs/INSTALL.md`](docs/INSTALL.md)):

- **macOS**: Xcode o Command Line Tools (SDK de macOS). Es la plataforma de
  referencia y la mejor verificada históricamente.
- **Linux**: compilador de C/C++, `cmake`, `ninja-build`, `pkg-config` y las
  librerías de desarrollo de X11/XCB, Wayland, xkbcommon, fontconfig, freetype,
  EGL/Vulkan, ALSA y D-Bus (imprescindible `libdbus-1-dev` para las pruebas del
  motor).
- **Windows**: toolchain MSVC de Rust y Visual Studio Build Tools con la carga de
  trabajo de C++ (el recurso de icono usa `rc.exe`). La experiencia de escritorio
  en Windows aún requiere validación.

## Inicio rápido

Desde la raíz del repositorio:

```bash
# Compila en perfil native-dev, empaqueta (en macOS) y abre la app con una base
# de datos de desarrollo aislada. Escribe "r" + Enter para reconstruir y reiniciar.
npm run dev

# Compila en release. En macOS genera "Monocode Native.app" (nombre heredado,
# pendiente de F0/F1); no abre la app.
npm run build

# Pruebas de los scripts Node.js (no requieren Rust; las que necesitan cargo o
# rustc se marcan como omitidas si no están instalados).
npm test
```

Para abrir un proyecto concreto en desarrollo:

```bash
npm run dev -- --cwd /ruta/al/proyecto
```

> **Atención con los datos**: las builds de **desarrollo** usan una base de datos
> separada (directorio `Monocode Development` heredado), pero las builds de
> **release** abren la base de datos de escritorio instalada
> (`com.monocode.desktop/monocode.db`), igual que hacía el proyecto original.
> Haz una copia de seguridad antes de probar builds release y no uses a la vez la
> app original y Native Code sobre la misma base de datos. Más detalles en
> [Datos y configuración](#datos-y-configuración).

## Comandos

| Comando | Qué hace |
| --- | --- |
| `npm run dev` | Compila el binario con el perfil `native-dev`, lo empaqueta en macOS y lo ejecuta con datos de desarrollo. Acepta argumentos tras `--` (`--cwd RUTA`, `--fixture`, `--chat-fixture`, `--visual-fixture`, `--monocode-data`…). |
| `npm run build` | Compila en perfil `release`; en macOS construye el bundle `.app` con firma local ad-hoc. No lanza la app. |
| `npm test` | Ejecuta las pruebas de los scripts (`scripts/*.test.mjs`) con `node --test`. |
| `npm run check` | Comprobación completa local: higiene del repositorio, pruebas de scripts y Rust (`cargo fmt`, `clippy` estricto y tests de `monocode-core` y `monocode-gpui`). Requiere Rust. |
| `npm run check:fast` | Higiene del repositorio + pruebas de scripts, sin Rust. Útil en máquinas sin toolchain. |
| `npm run check:scripts` | Solo las pruebas de scripts Node.js. |
| `npm run hooks:install` | Configura Git para usar los hooks versionados en `.githooks/` (`pre-push`). |

Scripts de empaquetado y rendimiento:

- `node scripts/package-native.mjs <macos|linux|windows> <binario> <salida> [arch]`
  empaqueta un binario ya compilado (requiere `MONOCODE_NATIVE_VERSION` con una
  versión `x.y.z-preview.N`). Ver [`docs/INSTALL.md`](docs/INSTALL.md).
- `scripts/perf/` contiene utilidades para medir frames y CPU durante streaming
  (ver [`scripts/perf/README.md`](scripts/perf/README.md)).

Opciones útiles del binario (`monocode-gpui`, nombre heredado):

```text
monocode-gpui [--cwd RUTA] [--dev-data | --monocode-data | --monocode-db RUTA]
              [--fixture | --chat-fixture | --visual-fixture]
              [--check-data]
monocode-gpui --version
monocode-gpui visual docs
monocode-gpui visual check --input archivo.js
monocode-gpui visual show --input archivo.js --title "Título"
```

- `--dev-data` abre la base de datos de desarrollo aislada.
- `--monocode-data` abre la base de datos de escritorio instalada.
- `--monocode-db RUTA` abre una base de datos concreta.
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
  (`crates/monocode-core/src/app_access/`).
- `/visualize`: pide un visual interactivo en una conversación local inactiva
  (ver [`docs/VISUALS.md`](docs/VISUALS.md)).
- **Monos**: chats con memoria persistente por proyecto, pestaña de resumen con
  calendario de contribución, subagentes, documentos y *heartbeat* opcional para
  revisar actividad cuando la app está abierta.
- **Mermaid**: los bloques cercados `mermaid` en Markdown se previsualizan de
  forma nativa, con vista de código fuente y copia
  ([`docs/MERMAID.md`](docs/MERMAID.md)).
- **Ajustes**: proveedores (rutas de binarios), apariencia, notificaciones,
  conexiones y preferencias de la app.

## Proveedores de agentes

Native Code orquesta los CLIs que ya usas y respeta su autenticación. La tabla de
transportes y las instrucciones de instalación/inicio de sesión de los 11
proveedores están en [`docs/PROVIDERS.md`](docs/PROVIDERS.md). En resumen:

- Transportes propios por proveedor: `stream-json` (Claude Code), app-server
  (Codex), HTTP/SSE (OpenCode), ACP (Cursor, Grok Build, Antigravity, fx, Hermes
  Agent, Devin) y RPC (Pi, omp).
- El catálogo de modelos, permisos, modo plan, preguntas, compactación, rewind y
  MCP se gestionan desde el motor (`crates/monocode-core/src/provider/`).
- Las builds locales no requieren claves ni servicios de Native Code.

## Datos y configuración

> Los nombres de esta sección son **heredados** del proyecto original y se
> renombrarán en F0. Hasta entonces, Native Code comparte formato de base de
> datos con el proyecto original.

**Desarrollo** (`npm run dev`, `--dev-data`):

| Plataforma | Directorio |
| --- | --- |
| macOS | `~/Library/Application Support/Monocode Development/` |
| Linux | `$XDG_DATA_HOME/Monocode Development/` o `~/.local/share/Monocode Development/` |
| Windows | `%LOCALAPPDATA%\Monocode Development\` |

La base de datos es `monocode.db` dentro de ese directorio. La variable de
entorno `MONOCODE_NATIVE_DATA_DIR` sobrescribe el directorio de desarrollo.

**Release** (binario compilado en release o bundle `Monocode Native.app`):

- Abre `com.monocode.desktop/monocode.db` dentro del directorio de datos de
  aplicación del usuario (macOS `~/Library/Application Support/`, Linux
  `$XDG_DATA_HOME` o `~/.local/share`, Windows `%APPDATA%`).
- En macOS, el bundle indica el modo de datos en `Info.plist` con la clave
  `MonocodeDataMode` (`monocode-data` o `dev-data`).

**Preferencias nativas**: se guardan junto a la base de datos en un archivo
`*.gpui.sqlite3` (por ejemplo `monocode.db.gpui.sqlite3`). En macOS y Linux se
leen preferencias del escritorio instalado (el lector de WebView2 en Windows
existe pero no está verificado con perfiles reales).

**Otras rutas**: sesiones y estado de Monos, notas, hábitos y automatizaciones
viven en la misma base de datos SQLite; los archivos auxiliares (por ejemplo
`heartbeat.json` o `remote-machines.json`) se guardan en el directorio de datos
de la app.

## Estructura del repositorio

```text
.
├── crates/
│   ├── monocode-core/     Motor Rust sin dependencia de UI (proveedores, SQLite,
│   │                      Git, archivos, cuentas, remoto, inbox, orquestación…)
│   ├── monocode-gpui/     Shell GPUI + workspace Cargo raíz (Cargo.toml/lock)
│   └── mobile-link/       Transporte TLS del enlace móvil
├── vendor/
│   ├── gpui-pre/          GPUI 0.3.9 (instantánea de Zed) con parches locales
│   └── gpui-pre-*/        Backends de plataforma (apple, linux, macos, windows)
├── assets/branding/       Iconos, Assets.car y entitlements TEMPORALES (F1)
├── crates/monocode-gpui/assets/
│                          Iconos, paletas, bundles JS embebidos y licencias
├── scripts/               dev-native.mjs, build-native.mjs, empaquetado, perf
├── docs/                  Documentación, ADR, guías y licencias de terceros
├── .github/               Plantillas de PR e issues (sin workflows)
├── .githooks/             Hook pre-push opcional (CI local)
├── package.json           Scripts Node.js (sin dependencias externas)
├── LICENSE / NOTICE       Licencia MIT y avisos de terceros
└── CHANGELOG.md           Historial de cambios
```

Los nombres `monocode-*` se renombrarán en F0; consulta
[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) para la responsabilidad de cada
crate y [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) para el flujo de trabajo.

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
| [`docs/VERIFICATION.md`](docs/VERIFICATION.md) | Registro honesto de lo verificado y lo pendiente, con resultados históricos. |
| [`docs/PROVIDERS.md`](docs/PROVIDERS.md) | Instalación y acceso de los 11 proveedores de agentes. |
| [`docs/INSTALL.md`](docs/INSTALL.md) | Compilación e instalación desde código fuente por sistema operativo. |
| [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md) | Limitaciones conocidas de la base importada. |
| [`docs/REMOTE_ACCESS.md`](docs/REMOTE_ACCESS.md) | Estado de las conexiones remotas tras eliminar el host Node.js. |
| [`docs/VISUALS.md`](docs/VISUALS.md) | API de visuales interactivos para agentes y límites del intérprete. |
| [`docs/MERMAID.md`](docs/MERMAID.md) | Renderizado nativo de diagramas Mermaid y sus límites. |
| [`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md) | Origen del código, qué se conserva y compromisos de licencia. |
| [`docs/adr/`](docs/adr/) | Registros de decisiones de arquitectura (ADR 0001–0006). |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Cómo contribuir, ramas, PRs y revisiones. |
| [`SECURITY.md`](SECURITY.md) | Cómo reportar vulnerabilidades. |
| [`CHANGELOG.md`](CHANGELOG.md) | Cambios por versión. |
| [`NOTICE`](NOTICE) | Avisos de componentes y marcas de terceros. |
| [`docs/licenses/`](docs/licenses/) | Textos de licencias de terceros (GPUI Apache-2.0, Mermaid MIT). |

## Marca e identificadores heredados

Para que la primera base compile y se pueda verificar sin riesgo, esta
importación mantiene deliberadamente los identificadores técnicos originales:

- crates y binario: `monocode-core`, `monocode-gpui`, `monocode-gpui`;
- variables de entorno: `MONOCODE_NATIVE_DATA_DIR`, `MONOCODE_NATIVE_VERSION`,
  `MONOCODE_NATIVE_UPDATER_ENDPOINT`, `MONOCODE_NATIVE_UPDATER_PUBKEY`,
  `MONOCODE_NATIVE_SIGNING_IDENTITY`, `MONOCODE_*` de proveedores y rendimiento;
- app id `dev.usemono.gpui`, rutas de datos `Monocode Development` y base de
  datos `monocode.db`;
- textos visibles heredados como el nombre del bundle `Monocode Native.app`, la
  salida de `--version` o algunas pistas de proveedores no instalados;
- recursos de marca temporales en `assets/branding/` y
  `crates/monocode-gpui/assets/monocode.png`.

El rebranding interno (F0) y la nueva identidad visual (F1) están planificados en
[`docs/ROADMAP.md`](docs/ROADMAP.md). Los enlaces del menú de ayuda y del
repositorio ya apuntan a `eSagraAI/native-code`.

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
