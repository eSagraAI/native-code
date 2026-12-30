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

## Malibu free preset (first free option)

Malibu is the first free preset offered in both first-run onboarding (Step 1,
**Provider & model**) and **Settings → Providers**: the **Start free with
Malibu** card sits at the top of the free/provider section. It needs no manual
CLI configuration or API key copy-paste.

- **Device sign-in (RFC 8628).** **Connect with browser** calls
  `POST https://api.malibu.tech/v1/auth/device/start` with
  `client_name: "native-code"` and `ref: "nativecode"` (so Malibu attaches the
  referral to the device-auth session and its `verification_uri_complete`),
  displays the returned `user_code` and opens `verification_uri_complete` (on
  `https://malibu.tech/console/connect`) with the Native Code referral
  parameter `ref=nativecode` ensured if the reply did not include it
  (`?code=…&ref=nativecode`; existing query parameters and any fragment are
  preserved, and an existing `ref` is replaced). The **Malibu Console ↗**
  upgrade link uses `https://malibu.tech/console/keys/?ref=nativecode`.
  A background worker polls `POST /v1/auth/device/poll` using the server's
  `interval` (clamped 2–30 s, with `slow_down` backoff), stops on cancel or
  code expiry (`expires_in`, default 600 s) and retries transient network,
  HTTP 429 and 5xx errors until the deadline. `authorization_pending` keeps
  waiting; `access_denied`, `expired_token` and `invalid_grant` end the flow
  with recoverable messages and a new **Connect with browser** attempt.
  Approved replies return the scoped `mp_...` key once.
- **Vault-only key.** The key is stored only in the encrypted Vault as the
  entry **Malibu API key** (tag `malibu`, API key kind). Metadata, UI state and
  logs never contain the secret. **Reconnect** starts the device flow again
  and updates the existing entry instead of duplicating it; **Disconnect**
  deletes the Vault entry and the managed harness provider block.
- **Live catalog and `free_access`.** After sign-in (and on **Refresh**) Native
  Code reads `GET https://api.malibu.tech/v1/models`, keeps chat models and
  parses each route's `free_access` metadata (`min_tier`, `requires`,
  `paid_alternative`, `expires_at`) plus tool, vision, reasoning, context and
  max-output capabilities. The model list is never hardcoded: the card shows
  every advertised `-free` route with its **Free** or **Locked · reason**
  badge (for example `$5+ deposit, Starter or Builder plan` or
  `Pro, Max or Unlimited plan`). Daily `-free` allowances reset at `00:00 UTC`
  (Malibu documents 25/100/250 requests/day for Test Drive / Entry Paid /
  Pro & Up, alongside the legacy 1M tokens/day community-pool quota).
  - Default selection is tier-aware from the winning poll's optional
    `account_status` (`funded`, `plan_tier`, `unlimited_active`): new verified
    signups and unknown tiers prefer `gpt-6-luna-free` (the active free route,
    25 requests/day for verified accounts; `glm-5.3-flash-free` was retired);
    Entry Paid and higher prefer `deepseek-v4.1-flash-1214-free` when it is
    available and unlocked. If routes rotate, the first unlocked free route (largest context
    first) is chosen; with no free routes, a paid coding model is used as the
    fallback. Choosing a free model in the card sets `default_provider = pi`
    and `default_models["pi"] = malibu/<model-id>`.
  - Pay-as-you-go models and Malibu Unlimited work on the same key. When the
    daily free cap is hit the gateway returns HTTP 429 `quota_exhausted`
    (reset at `00:00 UTC`, optional `X-Malibu-Paid-Alternative`); Native Code's
    existing usage-limit classification (`usage::Limit::from_error`) treats
    those messages as quota exhaustion and leaves transient
    `plan_slow_lane_paced` / `plan_slots_busy` pacing retryable. Offline,
    rejected-key (401/403 reconnect hint), rate-limited (429) and invalid
    catalog errors are shown in the card with **Refresh** / **Reconnect**
    recovery.
- **Harness path: managed Pi with tools.** The generic OpenAI-compatible
  engine transport is text-only, so the Malibu preset does not use it.
  Instead Native Code configures the managed **Pi** harness:
  - `~/.pi/agent/models.json` (or `$PI_CODING_AGENT_DIR/models.json`, matching
    Pi's own override semantics) is merged idempotently. Only
    `providers.malibu` is written or updated; every other provider, top-level
    key and existing custom model is preserved, and stale `-free` routes are
    pruned. The block uses `baseUrl: "https://api.malibu.tech/v1"`,
    `apiKey` field interpolating `$MALIBU_API_KEY` (never the secret),
    `api: "openai-completions"`, `authHeader: true`, Malibu's
    compatibility flags and the live free routes plus a curated set of paid
    coding models (`deepseek-v4.1-flash-1214`, `deepseek-v4.1-flash`,
    `glm-5.3-flash-uncensored`, `deepseek-v4.1-flash-1214-uncensored-tee`).
  - The original file is backed up once as `models.json.native-code.bak`
    before the first change. Invalid JSON or a non-object `providers.malibu`
    is left untouched and reported in the card.
  - `malibu::apply_harness_env` injects `MALIBU_API_KEY` into the child
    environment of Pi (and omp) processes from the Vault when
    `provider::launch_command` spawns them; the key never appears in argv or
    config files. If no Vault entry exists, the process environment is left
    untouched so a shell-provided `MALIBU_API_KEY` keeps working.
  - On Windows x64 the pinned Pi runtime in `runtime-lock.json` is offered by
    the card's **Install Pi** button (with verified download, progress and
    retry) and is started automatically after a successful Malibu connection
    when Pi is missing. On platforms without a pinned Pi artifact the card
    shows the manual hint (`npm install -g @earendil-works/pi-coding-agent`)
    and a link to Pi's docs; no network download is attempted without a
    verified hash.
  - **Disconnect** removes `providers.malibu` only when Native Code created it
    (`pi_config_initialized && !pi_provider_preexisting`); a pre-existing
    user provider block is preserved. `~/.pi/agent/auth.json` is never read or
    modified.
- **Persisted state.** `<data>/malibu.json` stores only non-secret metadata
  (`vault_entry_id`, `selected_model`, reported `account_status`, the cached
  catalog with `fetched_ms`, and the Pi config ownership flags). The catalog
  is reused offline and refreshed automatically when older than 15 minutes or
  on demand.
- **Verification limits.** Device start/poll, catalog parsing, tier selection,
  Vault storage and Pi config merging are covered by automated tests against a
  local mock HTTP server and a temporary Vault. The live API was probed on
  2026-12-30 for the documented response fields (`device_code`, `user_code`,
  `verification_uri_complete`, `expires_in: 600`, `interval: 5`; unauthenticated
  `/v1/models` advertises `free_access` on four `-free` routes). An actual
  Malibu account approval and a live model turn are not exercised by automated
  tests.

## Motores personalizados (`engines.json`)

Además de los proveedores fijos, Native Code puede ejecutar **motores definidos
por el usuario** sin tocar código: servidores/agentes **ACP** (por ejemplo
`vibe-acp`, Hermes o cualquier agente que hable ACP por stdio) y endpoints
**OpenAI-compatible** (Ollama, LM Studio, vLLM, servidores remotos…). La
configuración vive en `<datos>/engines.json` (el mismo directorio que
`native-code.db`; en desarrollo `%LOCALAPPDATA%\Native Code Development` o
`$NATIVE_CODE_DATA_DIR`).

```json
{
  "version": 1,
  "engines": [
    {
      "id": "vibe-local",
      "name": "Vibe local",
      "type": "acp",
      "command": "vibe-acp",
      "args": [],
      "env": { "MISTRAL_API_KEY": "vault:vibe-key" }
    },
    {
      "id": "ollama",
      "name": "Ollama",
      "type": "openai",
      "base_url": "http://127.0.0.1:11434/v1",
      "model": "qwen2.5-coder:7b"
    },
    {
      "id": "lm-studio",
      "name": "LM Studio",
      "type": "openai",
      "base_url": "http://127.0.0.1:1234/v1",
      "model": "local-model",
      "api_key": "vault:lm-studio-key"
    },
    {
      "id": "gateway-free",
      "name": "Gateway free tier",
      "type": "openai",
      "base_url": "https://gateway.example/v1",
      "model": "free-model",
      "headers": {
        "X-CE-Free-Only": "true",
        "X-Gateway-Key": "vault:gateway-key"
      }
    }
  ]
}
```

### Campos y validación

- `version` debe ser `1`; se rechazan campos desconocidos, versiones futuras,
  ids duplicados y archivos mayores de 512 KiB.
- `id` (slug) debe empezar por letra minúscula o dígito, usar solo
  `[a-z0-9._-]` y no superar 48 caracteres. Los ids de proveedores fijos
  (`codex`, `claude`, `cursor`, …) están reservados. El harness expuesto es
  `custom:<id>`.
- `name` es obligatorio (1–80 bytes, sin controles ni saltos de línea).
- `type` es `acp` u `openai`; los campos del otro transporte se rechazan.
- **ACP**: `command` es un nombre resoluble en `PATH` (con los mismos
  directorios de instalación habituales que los proveedores fijos) o una ruta
  absoluta; no se admiten rutas relativas ni `..`. `args` es una lista de hasta
  64 argumentos (cada uno ≤1024 bytes) y `env` un mapa de hasta 64 variables
  (`[A-Za-z_][A-Za-z0-9_]*`). Los argumentos se pasan tal cual, sin añadir
  `acp` automáticamente.
- **OpenAI-compatible**: `base_url` debe ser `http`/`https`, con host, sin
  usuario/contraseña, query ni fragmento, y apuntar a la raíz de la API (no a
  `/models` ni `/chat/completions`). `model` es obligatorio (1–200 bytes).
  `api_key` es opcional y, si existe, **debe** ser una referencia
  `vault:<entrada>` (id de entrada o nombre único en el Vault).
  `headers` es opcional (mapa `nombre: valor`, máximo 32 cabeceras; nombres
  token HTTP de hasta 128 caracteres y valores de hasta 4096 sin controles ni
  saltos de línea). Las cabeceras gestionadas por el transporte
  (`host`, `content-length`, `content-type`, `accept`, `connection`,
  `transfer-encoding`, `upgrade`, `te`, `trailer`, `proxy-connection`,
  `expect`) se rechazan, igual que duplicados sin distinguir mayúsculas y usar
  `Authorization` junto con `api_key`. Se envían tanto en
  `POST /chat/completions` como en `GET /models` (Test connection).
  `headers` pertenece solo a motores OpenAI-compatible; ACP lo rechaza.
- **Sin secretos literales**: las variables de entorno cuyo nombre contiene
  `KEY`, `TOKEN`, `SECRET`, `PASSWORD`, `PASSWD`, `CREDENTIAL` o `AUTH`, y los
  valores con prefijos de clave conocidos (`sk-`, `ghp_`, `AKIA`, JWT…), se
  rechazan salvo que sean `vault:<entrada>`. Lo mismo aplica a las cabeceras
  cuyo nombre parece sensible (`KEY`, `TOKEN`, `SECRET`, `PASSWORD`, `AUTH`,
  `COOKIE`…) y a cualquier valor con prefijo de secreto. Los valores `vault:`
  de `env` se resuelven en el momento del lanzamiento con `vault::global()` y
  los de `headers` al construir la petición HTTP; nunca se escriben en logs,
  errores ni `engines.json`. Los errores de resolución faltante nombran la
  cabecera y la entrada del Vault, nunca el valor secreto.

### Integración con el runtime

- `models.list` incluye un harness por motor con `id` `custom:<slug>`,
  `available`, `models` y `error`. Los modelos salen de `/v1/models` (OpenAI) o
  del `session/new` del sondeo ACP (`configOptions.model` o
  `models.availableModels`). El modelo configurado de un motor OpenAI siempre
  aparece como opción por defecto aunque el servidor no lo anuncie.
- `sessions.start` acepta `harness: "custom:<slug>"` y modelo/effort igual que
  los proveedores fijos. El model picker y Settings → Providers muestran los
  motores disponibles; el picker permite cambiar a un motor custom entre turnos
  y recuerda favoritos/recientes con su harness id.
- **ACP**: reutiliza la máquina de estados de `provider/acp.rs` y el pool de
  procesos en reposo. Hace `initialize` → `session/new` (o `session/load` con
  fallback a nueva) → `session/prompt`, inyecta MCP/instrucciones de Native
  Code, y respeta permisos ACP (`session/request_permission`): Supervisado pide
  aprobación, Auto-aceptar ediciones permite ediciones y pide el resto, Auto y
  Acceso completo permiten, y Solo lectura/Plan deniegan permisos no de lectura.
  Se anuncia elicitación en formulario y se traduce al panel de preguntas
  común. Los modos propios de un vendedor concreto (`plan`, `yolo`, etc.) no se
  envían a motores custom: solo se usan si el servidor los anuncia y el cliente
  aplica el control de permisos.
- **OpenAI-compatible**: transporte mínimo sobre `POST /v1/chat/completions`
  con `stream: true`. Soporta streaming de texto, razonamiento
  (`reasoning_content`/`reasoning`) y métricas de uso; también acepta respuestas
  JSON completas. Envía un mensaje `system` seguido de **todo el historial
  multiturno** (`user`/`assistant`) en orden y el mensaje actual del usuario:
  el runtime mapea los rows internos (`user`/`bot-system` → `user`,
  `assistant` → `assistant`), une los fragmentos del transcript y omite tarjetas
  de herramientas/razonamiento/avisos; el historial se acota a 256 KiB desde el
  turno más reciente y el cuerpo completo a 512 KiB (se descartan primero los
  turnos más antiguos). Las cabeceras `headers` personalizadas se resuelven en
  el hilo de la petición y se envían sin escribirse en errores. **No soporta
  herramientas, MCP, permisos ni edición de archivos**: si el servidor pide
  `tool_calls`, el turno falla con un error explícito; los adjuntos se siguen
  describiendo por ruta en el mensaje actual. La generación de título de sesión
  cae al texto inicial del usuario; no se invoca un CLI fijo.
- **Límites conocidos**: los motores custom no están disponibles en proyectos
  remotos, en el selector móvil ni en automatizaciones/subsessions de Bots
  (siguen usando proveedores fijos). Compactar contexto, editar el último turno,
  rewinds y «side questions» (`/btw`) solo están soportados por los transportes
  fijos y muestran un error claro si se intentan en un motor custom. Un motor
  custom que no anuncie modelos ACP puede usarse con «Default» (modelo del
  servidor) pero no ofrece modelos seleccionables.
- **Onboarding**: the first run lists the **Malibu** free preset first
  ("Start free with Malibu") and also lists configured `custom:*` engines,
  detected local free servers (Ollama/LM Studio) and a **Free API tier** card
  to create an OpenAI-compatible engine without a paid CLI (optional HTTP
  headers and optional Vault key). A user without installed built-in CLIs can
  pick or configure an engine and continue onboarding; the selected provider
  and model become `default_provider`/`default_models` and new threads use the
  `custom:*` harness (or `pi` with `malibu/<model>` for Malibu).

### UI: Settings → Providers → Custom engines

La sección **Custom engines** lista los motores de `engines.json` con
  `Add engine` y, en el menú **⋯** de cada fila, `Test connection` (handshake ACP
  o `GET /v1/models`), `Edit…` y `Remove…` (con confirmación inline), mostrando
  estado `Testing…`, `Connected…` o
  `Connection failed` con el detalle del error. El formulario valida antes de
  guardar: los argumentos se escriben separados por espacios con comillas, el
  entorno como pares `KEY=value` separados por `;` y, en motores
  OpenAI-compatible, las cabeceras HTTP como pares `Name=value` separados por
  `;` (los secretos siempre como `vault:<entrada>`).

Al abrir la página se escanean en segundo plano, con timeouts cortos (450 ms),
`127.0.0.1:11434` (Ollama) y `127.0.0.1:1234` (LM Studio), sin bloquear el
arranque. Si un servidor responde se ofrece **Add** (crea un motor
OpenAI con el primer modelo anunciado) o **Set up** si no anuncia ninguno.
`Find local` repite el escaneo.

### Test de conexión

- ACP: `initialize` + `session/new` mediante `provider::probe_acp_engine`; un
  fallo de proceso, JSON-RPC o timeout devuelve el error sin exponer secretos.
- OpenAI-compatible: `GET {base_url}/models` con timeout de 12 s; los errores
  HTTP incluyen estado y mensaje del servidor, nunca cabeceras de autorización.

Para probar sin red externa, los tests de `native-code-core` usan un servidor
HTTP local (`127.0.0.1:0`) y un fixture ACP mínimo en Python.

## Uso compartido con otros clientes

Native Code puede abrir conversaciones creadas por el propio CLI o por la app
original en macOS y Linux (el formato de base de datos es compatible mientras
dure la etapa heredada). Evita editar la misma conversación desde dos apps a la
vez: no hay coordinación entre procesos y el último en escribir gana. En builds
release, haz copia de seguridad de la base de datos antes de probar.
