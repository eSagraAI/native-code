# Proveedores de agentes

Native Code no incluye modelos ni claves propias: ejecuta los **CLIs de agentes**
que instales y reutiliza sus sesiones y su autenticación. Basta con tener al menos
uno instalado e iniciado sesión.

La lista canónica de proveedores, binarios y transportes vive en
`crates/native-code-core/src/provider/kind.rs`. Al arrancar, la app sondea cada CLI
y deshabilita los que no encuentra mostrando una pista de instalación; un
proveedor ausente no impide usar los demás. Las rutas de los binarios se pueden
ajustar en **Settings → Providers**.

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
