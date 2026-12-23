# Proveedores de agentes

Native Code no incluye modelos ni claves propias: ejecuta los **CLIs de agentes**
que instales y reutiliza sus sesiones y su autenticación. Basta con tener al menos
uno instalado e iniciado sesión.

La lista canónica de proveedores, binarios y transportes vive en
`crates/native-code-core/src/provider/kind.rs`. Al arrancar, la app sondea cada CLI
y deshabilita los que no encuentra mostrando una pista de instalación; un
proveedor ausente no impide usar los demás. Las rutas de los binarios se pueden
ajustar en **Settings → Providers**.

En Windows x64, los proveedores con artefacto oficial fiable (Claude Code,
Codex, OpenCode, Pi y omp) ofrecen **Install/Update** en **Settings → Providers**
y en el onboarding: Native Code descarga una versión fijada y verificada por
SHA-256 en `<datos>/runtimes/...`, sin modificar el CLI del sistema ni el `PATH`.
El resto de proveedores mantienen su pista manual de instalación.

## Proveedores soportados

| Proveedor | Binario | Transporte | Instalación y acceso |
| --- | --- | --- | --- |
| **Claude Code** | `claude` | `stream-json` | Instala [Claude Code](https://claude.com/product/claude-code) y ejecuta `claude auth login`. |
| **Codex** | `codex` | app-server | Instala [Codex CLI](https://developers.openai.com/codex/cli) y ejecuta `codex login`. |
| **Cursor CLI** | `cursor-agent` | ACP | Instala [Cursor CLI](https://cursor.com/cli) y ejecuta `agent login`. |
| **Grok Build** | `grok` | ACP | `curl -fsSL https://x.ai/cli/install.sh \| bash` y después `grok login` ([docs](https://docs.x.ai/build/overview)). |
| **OpenCode** | `opencode` | HTTP/SSE (v1/v2) | Instala [OpenCode](https://opencode.ai) y ejecuta `opencode auth login`. |
| **Antigravity** | `agy_acp_server.par` | ACP | Solo macOS/Linux: `curl -fsSL https://antigravity.google/cli/install.sh \| bash`, ejecuta `agy` una vez para iniciar sesión ([docs](https://antigravity.google/docs/cli-install)). |
| **Pi** | `pi` | RPC | `npm install -g @earendil-works/pi-coding-agent` ([pi.dev](https://pi.dev/)). |
| **omp** | `omp` | RPC | `curl -fsSL https://omp.sh/install \| sh` ([omp.sh](https://omp.sh)). |
| **fx** | `fx` | ACP | `curl -fsSL https://fx.sh/setup.sh \| bash` y después `fx login` ([fx.sh](https://fx.sh)). |
| **Hermes Agent** | `hermes` | ACP | macOS/Linux: `curl -fsSL https://hermes-agent.nousresearch.com/install.sh \| bash`. Windows PowerShell: `iex (irm https://hermes-agent.nousresearch.com/install.ps1)`. Después ejecuta `hermes model` ([repositorio](https://github.com/NousResearch/hermes-agent)). |
| **Devin** | `devin` | ACP | macOS/Linux: `curl -fsSL https://cli.devin.ai/install.sh \| bash` (o `brew install --cask devin-cli`). Windows PowerShell: `irm https://static.devin.ai/cli/setup.ps1 \| iex`. Después `devin auth login` ([docs](https://docs.devin.ai/cli)). |
| **Mistral Vibe** | `vibe-acp` | ACP | macOS/Linux: `curl -LsSf https://mistral.ai/vibe/install.sh \| bash`. Windows (o cualquier plataforma con [uv](https://docs.astral.sh/uv/)): `uv tool install --python 3.14 mistral-vibe`. Inicia sesión con `vibe --setup` o define `MISTRAL_API_KEY` / `~/.vibe/.env`; valida con `vibe --version` ([repo](https://github.com/mistralai/mistral-vibe), [docs](https://docs.mistral.ai/vibe/code/overview)). |

Notas:

- Sigue siempre la guía oficial de cada proveedor para requisitos de plataforma y
  opciones de instalación; los comandos de la tabla son un resumen práctico.
- Claude Code y Codex son los únicos proveedores con lectura de **uso de
  suscripción** (`subscription_usage`); el resto se rige por su propio CLI.
- La detección busca en `PATH` y en directorios de instalación habituales
  (`.grok/bin`, `.opencode/bin`, `.fx/bin`, `.local/share/agy-acp`, los entornos
  virtuales de Hermes y, para Mistral Vibe, `~/.local/bin`, los directorios de
  `uv tool` —`UV_TOOL_BIN_DIR`, `UV_TOOL_DIR`, `~/.local/share/uv/tools/mistral-vibe`
  y `%APPDATA%`/`%LOCALAPPDATA%\uv\tools\mistral-vibe\Scripts` en Windows—).
  Tras instalar un CLI nuevo, reinicia la app o ajusta la ruta en Ajustes. La
  variable `NATIVE_CODE_<ID>_BINARY` (con guiones como `_`, p. ej.
  `NATIVE_CODE_MISTRAL_VIBE_BINARY`) fuerza una ruta concreta.
- Las pistas de proveedor ausente dicen «restart Native Code…» en inglés y no
  afectan al funcionamiento.
- La app original tenía un host remoto Node.js para ejecutar proveedores en otra
  máquina. Ese host ya **no** forma parte de este repositorio; consulta
  [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md) antes de intentar usar conexiones
  remotas.

## CLIs gestionados (Windows x64)

### Manifiesto fijado

La única fuente de URLs, versiones, tamaños y hashes es
`crates/native-code-core/runtime-lock.json`, compilado en el binario
(`include_str!` en `runtimes.rs`). Es un JSON versionado (`schema: 1`) con
entradas por plataforma y proveedor:

| Proveedor | Versión fijada | Artefacto oficial | SHA-256 |
| --- | --- | --- | --- |
| Claude Code | `2.1.357` | `claude-win32-x64.zip` (`anthropics/claude-code`) | `4e5f5c14efec14d18496165992feac9d7bcf799d9d54ce3ce5032a8f59502e92` |
| Codex | `0.180.0` | `codex-x86_64-pc-windows-msvc.exe.zip` (`openai/codex`) | `d2255d6a79415c27b146af88255f6ea66844340f9d225bc1dda47be851fcf271` |
| OpenCode | `2.6.7` | `opencode-windows-x64.zip` (`anomalyco/opencode`) | `f0714eb89b2dc8390b75f1a739f7ac6bd1a873b046db6673672dd9d8d939f1c2` |
| Pi | `1.11.0` | `pi-windows-x64.zip` (`earendil-works/pi`) | `551ef784e8cb1e9ad72fe0ba266302072517794e695db2463c1b6f5a39115811` |
| omp | `19.8.11` | `omp-windows-x64.exe` (`can1357/oh-my-pi`) | `a481c6a1e3268cee13edb900357d2ee79ae7d984306589b7b0cb09030bba5e2a` |

Cada entrada declara también `size`, `archive` (`zip` o `raw`), `entry` (ruta
del ejecutable dentro del archivo, si aplica) y `update_url` (feed de releases
para la comprobación diaria). Los hashes y tamaños se contrastaron con los
`SHASUMS`/`SHA256SUMS` oficiales y los metadatos de las releases de GitHub.

No se incluyen proveedores sin artefacto binario fiable y versionado para
Windows: Cursor CLI, Grok Build, fx, Hermes Agent, Devin, Mistral Vibe y
Antigravity (instaladores script/uv o solo macOS/Linux) mantienen su pista
manual en la tabla superior.

### Descarga, verificación y extracción

`runtimes::install_entry` se ejecuta siempre en un worker:

- Descarga HTTP(s) con `ureq`, timeout de conexión/lectura/total y progreso
  (`Downloading`, `Verifying`, `Extracting`).
- Exige `Content-Length`/tamaño descargado igual al del manifiesto y calcula
  SHA-256 en streaming; un hash incorrecto rechaza la instalación con un error
  explícito y limpia el staging.
- Extrae zip sin dependencias nuevas (lector propio sobre `flate2`): rechaza
  rutas absolutas, `..`, unidades de Windows, nombres duplicados, enlaces
  simbólicos, entradas cifradas, ZIP64, métodos desconocidos, CRC incorrecto y
  límites de tamaño por entrada y totales. Para `tar.gz` (formato soportado por
  el descargador) usa `tar` + `flate2` y rechaza enlaces/dispositivos y rutas
  que escapan del staging.
- Publica atómicamente `<datos>/runtimes/<kind>/<version>/`, escribe el marcador
  `.native-code-runtime.json` (versión, SHA-256 y binario) y borra las versiones
  gestionadas anteriores. El binario se renombra al nombre esperado
  (`codex.exe`, `pi.exe`, `omp.exe`…) cuando el archivo oficial usa otro nombre.
- Los errores (HTTP, timeout, tamaño, hash, archivo inválido) se muestran en la
  tarjeta del proveedor y no dejan versiones a medias.

### Precedencia de resolución

`provider::resolve_detailed` aplica este orden y expone el origen/versión en
Settings y onboarding:

1. Ruta explícita del usuario (`binary_paths` en preferencias / Settings).
2. Variable de entorno `NATIVE_CODE_<ID>_BINARY`.
3. Runtime gestionado (`<datos>/runtimes/<kind>/<version>` con marcador válido;
   si hay varias versiones, la semver más alta).
4. Descubrimiento en `PATH` y directorios habituales (`provider.rs`).

El CLI del sistema nunca se modifica ni se mueve; si el usuario configura una
ruta explícita, esta sigue ganando. El estado visible indica `Managed CLI vX`,
`System CLI`, `Custom path` o `Environment override`.

### Comprobación de actualizaciones

- `runtime-updates.json` en `<datos>` guarda `checked_at`, la última versión
  upstream por proveedor y los errores. Al arrancar se ejecuta una comprobación
  con caché diaria (24 h): si la caché está fresca no hay red. Sin conexión se
  conservan los últimos resultados y se marca `offline` sin bloquear la UI.
- La versión instalable siempre es la fijada en `runtime-lock.json`. Si el
  runtime gestionado instalado es anterior a la versión fijada, la UI muestra
  **Update**; si no hay runtime y hay entrada, **Install**. Una release upstream
  más nueva que el pin se muestra como informativa («pinned vX remains the
  verified build»), nunca se descarga sin hash en el manifiesto.
- **Check for updates** fuerza la comprobación upstream en **Settings →
  Providers** y en el onboarding, respetando offline.
- El updater legado de harness (`harness_updates.rs`, que ejecuta el
  `update/upgrade` propio del CLI) ignora los proveedores con runtime gestionado
  para no saltarse la verificación SHA-256.

## Transportes

El motor abstrae cada protocolo en `crates/native-code-core/src/provider/`:

- **`stream-json`**: Claude Code.
- **app-server**: Codex (incluye catálogo, streaming, reanudación, preguntas,
  compactación y modo plan según lo exponga el servidor).
- **HTTP/SSE**: OpenCode (v1/v2); su servidor y flujo de eventos quedan en la
  interfaz local del host.
- **ACP**: Cursor, Grok Build, Antigravity, fx, Hermes Agent, Devin y Mistral Vibe.
- **RPC**: Pi y omp.

Cada transporte traduce los eventos del CLI al modelo común de conversación
(mensajes, razonamiento, llamadas a herramientas, permisos, preguntas, tareas y
MCP). El estado de verificación en vivo por proveedor es desigual; consulta
[`LIMITATIONS.md`](LIMITATIONS.md).

### Límites de cuota y fallback

Los eventos estructurados de límite (`usage_limit` de Claude/Codex) y los
errores equivalentes se normalizan en `crates/native-code-core/src/usage.rs`.
Patrones cubiertos: `insufficient_balance` (OpenCode), `insufficient balance`,
`usage limit reached|exceeded`, `usage_limit_reached`, `usageLimitExceeded`,
`quota exceeded|exhausted`, `credits exhausted|depleted`, `out of credits`,
`plan limit reached`, límites mensuales/semanales/diarios y `rate_limit` exacto.
Los 429 transitorios con reintento no se tratan como cuota agotada.

Si el hilo (o el Bot, o una automatización con `onLimit: "fallback"`) tiene un
`fallback` configurado (`harness`, `model`, `model_settings`, `effort`), el
runtime reintenta una sola vez con ese objetivo y deja un aviso en el
transcript. Al cambiar de harness se usa la cuenta por defecto del harness de
respaldo; al mantener el harness se conserva la cuenta y la sesión del
proveedor. El modelo seleccionado del hilo no se sobrescribe. La contabilidad
del turno se atribuye al modelo que respondió.

### Mistral Vibe (`vibe-acp`)

- **Lanzamiento**: `vibe-acp` se ejecuta sin argumentos y habla ACP por stdio;
  no se le pasa `acp` ni flags. En Windows `uv tool install` crea el shim
  `vibe-acp.exe` (lanzador de consola de Python) dentro de la carpeta de
  binarios de `uv tool`, no necesariamente en `PATH`.
- **Autenticación**: reutiliza el login del CLI (`vibe --setup`, llavero del
  sistema, `MISTRAL_API_KEY` o `~/.vibe/.env`); no hay perfiles de cuenta
  propios. Si una sesión responde `-32000` / «Missing API key» / «Sign in to
  Mistral», Native Code muestra una pista accionable en lugar del error JSON.
- **Modelos y esfuerzo**: el catálogo lee `configOptions.model` (incluido
  `_meta.thinking_levels` por modelo) y `configOptions.thinking` como nivel de
  razonamiento (mapeado al ajuste común `effort`). Los modelos que Vibe ya no
  ofrece se ignoran con aviso y se usa el modelo actual del CLI.
- **Permisos y modo**: los modos ACP de Vibe son políticas de aprobación
  (`ask`, `accept-edits`, `auto-approve`; también puede anunciar
  `smart-approve`). Native Code mapea Supervisado/Plan/Solo lectura → `ask`,
  Auto-aceptar ediciones → `accept-edits` y Auto/Acceso completo →
  `auto-approve`. No existe un modo Plan nativo de Vibe: el modo Plan y
  Solo lectura se refuerzan denegando en el cliente cualquier permiso que no
  sea de lectura.
- **Preguntas**: `vibe-acp` solo habilita `ask_user_question` si el cliente
  anuncia elicitación ACP en modo formulario. Native Code lo anuncia y traduce
  `elicitation/create` al panel de preguntas común (respuesta `accept` con
  claves `q0…` o `decline`).
- **Sesiones y MCP**: se usan `session/new` y `session/resume` (con
  `mcpServers` inyectados en ambos; fallback a `session/load` y, si la sesión
  no existe, a una sesión nueva). Vibe expone comandos nativos
  (`available_commands_update`, p. ej. `/compact`, `/help`, `/mcp`, `/usage`) y
  los slash commands se envían sin expandir como skills locales.
- **Arranque en frío**: en Windows un inicio en frío de Python + harness puede
  tardar ~18–20 s; los timeouts de `initialize` (45 s) y del sondeo de catálogo
  (90 s) dejan margen.
- **Icono**: se usa el icono oficial de Mistral Vibe publicado en el repo
  `mistralai/mistral-vibe` (`distribution/zed/icons/mistral_vibe.svg`,
  Apache-2.0), en blanco sobre tesela neutra como el resto de marcas
  monocromas.

## Uso compartido con otros clientes

Native Code puede abrir conversaciones creadas por el propio CLI o por la app
original en macOS y Linux (el formato de base de datos es compatible mientras
dure la etapa heredada). Evita editar la misma conversación desde dos apps a la
vez: no hay coordinación entre procesos y el último en escribir gana. En builds
release, haz copia de seguridad de la base de datos antes de probar.
