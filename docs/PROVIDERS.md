# Proveedores de agentes

Native Code no incluye modelos ni claves propias: ejecuta los **CLIs de agentes**
que instales y reutiliza sus sesiones y su autenticación. Basta con tener al menos
uno instalado e iniciado sesión.

La lista canónica de proveedores, binarios y transportes vive en
`crates/monocode-core/src/provider/kind.rs`. Al arrancar, la app sondea cada CLI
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

Notas:

- Sigue siempre la guía oficial de cada proveedor para requisitos de plataforma y
  opciones de instalación; los comandos de la tabla son un resumen práctico.
- Claude Code y Codex son los únicos proveedores con lectura de **uso de
  suscripción** (`subscription_usage`); el resto se rige por su propio CLI.
- La detección busca en `PATH` y en directorios de instalación habituales
  (`.grok/bin`, `.opencode/bin`, `.fx/bin`, `.local/share/agy-acp` y los entornos
  virtuales de Hermes). Tras instalar un CLI nuevo, reinicia la app o ajusta la
  ruta en Ajustes.
- Los textos de las pistas de proveedor ausente aún dicen «restart MonoCode…» en
  inglés; es copy heredado pendiente de F0 y no afecta al funcionamiento.
- La app original tenía un host remoto Node.js para ejecutar proveedores en otra
  máquina. Ese host ya **no** forma parte de este repositorio; consulta
  [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md) antes de intentar usar conexiones
  remotas.

## Transportes

El motor abstrae cada protocolo en `crates/monocode-core/src/provider/`:

- **`stream-json`**: Claude Code.
- **app-server**: Codex (incluye catálogo, streaming, reanudación, preguntas,
  compactación y modo plan según lo exponga el servidor).
- **HTTP/SSE**: OpenCode (v1/v2); su servidor y flujo de eventos quedan en la
  interfaz local del host.
- **ACP**: Cursor, Grok Build, Antigravity, fx, Hermes Agent y Devin.
- **RPC**: Pi y omp.

Cada transporte traduce los eventos del CLI al modelo común de conversación
(mensajes, razonamiento, llamadas a herramientas, permisos, preguntas, tareas y
MCP). El estado de verificación en vivo por proveedor es desigual; consulta
[`LIMITATIONS.md`](LIMITATIONS.md).

## Uso compartido con otros clientes

Native Code puede abrir conversaciones creadas por el propio CLI o por la app
original en macOS y Linux (el formato de base de datos es compatible mientras
dure la etapa heredada). Evita editar la misma conversación desde dos apps a la
vez: no hay coordinación entre procesos y el último en escribir gana. En builds
release, haz copia de seguridad de la base de datos antes de probar.
