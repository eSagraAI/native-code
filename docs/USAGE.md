# Uso, cuotas y coste local

Native Code separa dos fuentes de verdad:

1. **Cuotas de suscripción** (`crates/native-code-core/src/usage.rs`): instantáneas
   de los límites que expone el proveedor (Codex, Claude, Devin, OpenCode Go,
   Pi). No se modifican cuentas ni credenciales: las sondas solo leen.
2. **Contabilidad local por turno** (`crates/native-code-core/src/usage_ledger/`):
   un ledger SQLite propio con tokens reales reportados por cada proveedor y un
   coste estimado con una tabla de precios documentada.

## Qué se captura por turno

Al cerrar un turno local, `runtime/persistence.rs` (`record_turn_usage`) toma
los metadatos que ya viajaban por los frames del proveedor (`Event::Metrics` de
`provider.rs`, `provider/acp.rs`, `provider/opencode/events.rs` y
`provider/pi.rs`):

- `input_tokens`, `output_tokens`, `cache_read_tokens` y
  `cache_write_tokens` (creación de caché);
- `user_messages` y `assistant_messages` del turno (filas de prompt y respuestas
  no vacías del transcript, incluidas las continuaciones aceptadas);
- `session_id`, `project` (cwd de la sesión), `agent` (nombre del Bot si el
  turno pertenece a un Bot o a una sesión lanzada por él; si no, `Main`),
  `model`, `harness` (proveedor), día local `YYYY-MM-DD` y timestamp;
- `has_token_data = false` cuando el proveedor no emitió métricas de tokens. La
  fila se guarda para poder avisar, pero queda **excluida** de todos los totales,
  gráficos y desgloses.

La clave de idempotencia es `(session_id, turn_key)`: `turn_key` usa el
`provider_turn_id` cuando existe o `row:<índice>` como respaldo. Reintentos o
recargas del mismo turno hacen `UPSERT` y nunca duplican totales.

El ledger vive en la base nativa sidecar (`native-code.db.gpui.sqlite3`) o en la
base de prototipo, nunca en el esquema compartido de escritorio. No se recalcula
ni se recorre el transcript completo en cada render: los agregados salen de
consultas SQL agrupadas con índices por día, modelo, agente y harness.

### Fallback al agotar cuota

Cuando un proveedor devuelve cuota agotada, el turno puede reintentarse **una
sola vez** con un objetivo de respaldo configurado:

- **Hilo normal**: en el selector de modelo, `Fallback on quota limit` abre el
  picker existente de harness + modelo y un submenú de effort. El objetivo se
  guarda en la configuración persistente del hilo (`Settings.fallback`) y no
  cambia el modelo seleccionado.
- **Bot**: en el panel del Bot (General → Model) se configuran `Fallback on
  quota limit` y `Fallback effort`; se persisten en `Bot.fallback`, se muestran
  en el perfil y viajan en las plantillas portables (`settings.fallback`).
- El objetivo se normaliza y valida: harness conocido, modelo existente en el
  catálogo en caché de ese harness y effort admitido por el modelo. Las APIs de
  Bots (`bots.create/update`, `fallback`) aplican la misma validación.

Detección (`usage.rs::Limit::from_error`): además de los eventos estructurados
`usage_limit` existentes, se clasifican como cuota agotada los errores de
proveedor con vocabulario equivalente: `insufficient_balance` / `insufficient
balance` (OpenCode), `usage limit reached|exceeded`, `quota exceeded|exhausted`,
`credits exhausted|depleted`, `out of credits`, `plan limit reached`,
`exceeded your plan limit`, límites mensuales/semanales/diarios, `rate_limit`
exacto y `credit balance is too low`. Los HTTP 429 transitorios («rate limit
exceeded, retry in 3 seconds») **no** se clasifican como cuota agotada y siguen
siendo reintentables por el proveedor.

Comportamiento:

1. Si el intento falla por cuota, hay fallback configurado y no se ha usado ya,
   se añade al transcript un aviso discreto (`interjection` tipo `Notice`):
   `Usage limit reached on X; using Y as fallback for this turn.`
2. Se reintenta el turno con el harness/modelo/effort de respaldo. Al cambiar de
   harness se usa la cuenta por defecto de ese harness y se descarta el
   `provider_id` del hilo; si el harness es el mismo se conserva la cuenta y la
   sesión del proveedor. El prompt se vuelve a preparar para el harness de
   respaldo.
3. El reintento es único: si el respaldo también falla, se devuelve el error
   normal y no se encadena otro fallback. No hay bucle.
4. El modelo seleccionado del hilo no se modifica: los eventos `ConfigChanged`
   del intento de respaldo no se persisten y la UI no cambia el `model`/identidad
   del hilo. El fallback es solo para ese turno.

Contabilidad: el recibo del turno (`TurnInfo.provider`, `model_id`) se
actualiza al modelo que realmente respondió (el de respaldo) antes de cerrar el
turno. `record_turn_usage` usa esos campos, por lo que la fila del ledger, el
coste estimado y el dashboard se atribuyen al modelo/harness del respaldo. El
intento fallido no genera una fila propia.

### Proveedores sin datos

Los proveedores que no reportan tokens (por ejemplo Mistral Vibe u OpenCode en
modo sin métricas) siguen cerrando turnos normalmente. El dashboard muestra la
nota dinámica:

> Some turns with X have no token data. These totals do not include them.

El nombre de X sale del `harness` real de los turnos sin métricas del rango
seleccionado (se muestra el nombre legible del proveedor cuando existe).

## Precios y coste estimado

`crates/native-code-core/src/usage_ledger/pricing.rs` incluye una tabla de
precios por millón de tokens en USD con fuentes oficiales consultadas el
**2026-12-31**:

- Anthropic: <https://platform.claude.com/docs/en/about-claude/pricing>
- OpenAI: <https://developers.openai.com/api/docs/pricing.md>
- xAI: <https://docs.grok.com/developers/pricing>
- OpenCode Go (catálogo público `/inference/go/v1/models`):
  <https://opencode.ai/inference/go/v1/models>
- Google Gemini 4 (Argon/Carbon/Neon/Hydrogen):
  <https://cloud.google.com/model-garden/pricing>
- OpenDesign Router (rutas economy de DeepSeek/Moonshot):
  <https://router.open-design.ai/providers/deepseek/> y
  <https://router.open-design.ai/models/kimi-k3-2-flash-eco>
- Malibu (tarifa pública `GET /v1/rate-card?include_routed=1`):
  <https://malibu.tech/docs/guides/economics>

Los cálculos usan tarifas estándar de contexto corto (sin Batch, Priority,
Fast mode ni multiplicadores regionales). Si un modelo no está en la tabla, o
si un turno usa una categoría sin tarifa documentada (por ejemplo creación de
caché en un modelo que no publica ese precio), `cost_usd` queda en `NULL`: no
se inventa un coste cero. El dashboard indica qué modelos quedaron sin precio.

**Resolución de modelos (`PricingTable::price_for`):** los ids llegan como
rutas de proveedor (`opencode-go/deepseek-v4.1-flash`,
`malibu/deepseek-v4.1-flash-1214`, `opendesign/...-eco-1214`,
`anthropic/claude-sonnet-5-6`), ids con punto (`claude-opus-5.6`), sufijos de
snapshot (`-latest`, fecha de 8 dígitos `YYYYMMDD` o versión de 4 dígitos
`MMDD` como `-1214`) y alias cortos de harness (`opus` → `claude-opus-5-6`;
`codex` → `gpt-6.3-astra`). Un sufijo de 4 dígitos solo hereda la tarifa si su
base existe en la tabla y el sufijo es una fecha válida (mes 01–12, día 01–31);
así `deepseek-v4-pro-0813`, que tiene tarifa propia, conserva su fila y
`qwen3-30b-a3b-instruct-2507` no hereda nada. Los alias están declarados en
`ALIASES` y solo se aplican cuando no hay precio exacto.

Los precios son estimaciones locales de lista, no la factura del proveedor. No
incluyen herramientas del servidor, búsquedas, imágenes, audio ni descuentos.

### Actualizar o añadir precios

La tabla se puede sobrescribir con JSON en el ajuste `usage-pricing` del store
nativo (o con `Store::save_usage_pricing_override(json)`). El JSON se valida
antes de guardarse; los modelos existentes se pueden parchear por campos y los
nuevos deben incluir `input` y `output`:

```json
{
  "models": {
    "my-custom-model": {
      "label": "My Custom Model",
      "input": 1.5,
      "output": 6.0,
      "cacheRead": 0.15,
      "cacheWrite": 1.875
    },
    "claude-opus-5-5": { "output": 24.0 }
  }
}
```

`input`, `output`, `cacheRead` y `cacheWrite` son USD por 1M de tokens. El
cambio aplica a los turnos que se capturen después; el ledger guarda el coste
estimado de cada fila al cerrarla.

## Presupuestos de gasto

Los presupuestos se guardan en el ajuste nativo `usage-budgets` (JSON
versionado) y reutilizan el coste estimado del ledger:

- **Ámbitos:** un tope global opcional (todas las filas del ledger) y overrides
  opcionales por Bot (`botId`). El tope global sigue aplicándose aunque el Bot
  tenga override.
- **Periodo:** diario, semanal (lunes a domingo) o mensual, en hora local;
  `amountUsd` > 0 y `warningPercent` entre 1 y 100 (80 por defecto).
- **Cálculo:** `Store::usage_budget_status` / `usage_budget_overview` agregan
  `cost_usd` del ledger dentro de los límites del periodo. Los turnos con
  `has_token_data = 0` quedan fuera; los modelos o categorías sin precio se
  cuentan en `unpricedTurns` y no suman coste (no se inventa cero). Las filas
  nuevas llevan `agent_id`; las antiguas (sin `agent_id`) se casan por el
  nombre `agent`.
- **Aviso y pausa:** al cruzar `warningPercent` se muestra un banner en el
  popover/dashboard de uso, en el perfil del Bot y en Settings → Usage, y un
  toast discreto con «Open Usage». Al llegar al 100 % el ámbito queda pausado:
  `Budget exceeded: …` bloquea nuevos turnos/mensajes en chat, dock/móvil,
  webhooks, delegaciones/salas, acciones de app/CLI (`sessions.start`,
  `sessions.send`, `bots.send`, `bots.send`) y evita que arranquen hábitos,
  heartbeats y automatizaciones del Bot (o globales). Cada aviso/pausa se emite
  una vez por periodo (`warnedPeriod`, `pausedPeriod`).
- **Reanudar o subir el tope:** en Settings → Usage o en el perfil del Bot se
  puede editar el importe/periodo/umbral o pulsar «Resume for this period»
  (`resumedPeriod`), que permite el resto del periodo actual. Editar el tope
  limpia el marcador de reanudación para aplicar el nuevo límite.
- **Settings → Usage:** crea, edita y elimina el tope global y los overrides
  por Bot con barra de progreso, restante USD, estados vacíos y controles
  accesibles. El popover de uso y el perfil del Bot muestran la misma barra y
  restante.
- **Operator app/CLI:** `budgets.list` (solo lectura) devuelve el estado global
  y por Bot; `budgets.set {scope:"global"|"bot", botId?, period?, amountUsd?,
  warningPercent?, remove?, resume?}` crea/edita/elimina/reanuda. Requiere una
  sesión Operator con `operator_enabled` y respeta el modo solo lectura.

Límites: los turnos remotos y los trabajos internos no pasan por el ledger
local; un turno ya iniciado no se corta al cruzar el tope; el aviso se evalúa
como máximo cada 30 s o al guardar Settings → Usage; las filas antiguas de un
Bot renombrado sin `agent_id` no se reatribuyen por el nombre nuevo.

## Popover de cuotas

El chip del pie (`usage_footer.rs`) resume la ventana más ajustada como
porcentaje restante y cuenta atrás humanizada (`86% · 19 min`) o, si el
proveedor no está conectado, ofrece `Connect <proveedor>` en lugar del antiguo
`not connected` seco. Al abrirlo:

- cabecera con logo y nombre del proveedor, cuenta activa (si aplica), botón de
  refrescar y botón de dashboard (icono de gráfico);
- filas grandes por ventana real: **Session** (5 h / 300 min), **Daily**
  (24 h), **Weekly** (7 d) y **Monthly** (30 d), con porcentaje **restante**
  (`100 - used_percent`), barra proporcional y `Resets in …` humanizado
  (`19 min`, `1 h 37 min`, `30 d 2 h`);
- estados de carga, conectado, sin conexión con explicación del proveedor y CTA
  para conectar o refrescar, y error con reintento y acceso al dashboard;
- se conservan cambio de cuenta, resets bancarizados de Codex, saldo extra y
  sugerencia de cambio de cuenta.

Proveedores con flujo de login de CLI (Claude, Codex, Devin, Cursor, Grok, Fx)
muestran el CTA de conexión; OpenCode/Pi indican cómo conectar su CLI y ofrecen
refrescar; los proveedores sin cuota de suscripción explican que no la exponen
y enlazan al dashboard de tokens/coste.

## Suscripciones locales (solo disco, sin red)

`crates/native-code-core/src/usage/subscriptions.rs` detecta qué CLIs tienen
suscripción o clave local **leyendo solo archivos locales** (nunca llama a
`usage::fetch_for` ni a endpoints de proveedor, ni escribe credenciales):

- **Claude Code**: `~/.claude/.credentials.json` (`claudeAiOauth.subscriptionType`,
  `expiresAt`) y `~/.claude.json` (`oauthAccount.organizationType`), respetando
  `CLAUDE_CONFIG_DIR` y perfiles. Reutiliza los parsers de
  `accounts/identity.rs`.
- **Codex CLI**: `$CODEX_HOME/auth.json` o `~/.codex/auth.json` (`auth_mode`,
  claims del `id_token`: `chatgpt_plan_type` y `exp`) y `OPENAI_API_KEY`.
- **OpenCode Go**: `opencode-go` en `OPENCODE_AUTH_CONTENT`, en
  `opencode.json`/`opencode.jsonc` (`provider.options.apiKey`) o en
  `<data>/auth.json`, con la misma precedencia que `usage/opencode.rs`. Solo
  registra presencia y origen de la clave (no hay plan/expiración local).
- **Devin** (`credentials.toml`) y **Pi** (`auth.json`: `anthropic` y
  `openai-codex`): presencia de clave o sesión OAuth y su expiración local.
- La clave de Native Code `opencode-go` no se lee del Vault/ajustes: solo se
  consultan las rutas de OpenCode; si no hay archivo, la fila no aparece y
  OpenCode Go queda en «Not detected locally».

Cada fila muestra proveedor, plan (`Claude Pro`, `ChatGPT Plus`, `OpenCode Go`…),
estado (**Signed in** / **Expired** / **Key present**), origen del dato y una
nota «Detected locally · no requests». Nunca se muestran tokens ni correos.

## Dashboard de uso

Se abre desde el botón de gráfico del popover (modal accesible por teclado,
`Escape` para cerrar, foco devuelto al pie). Incluye:

- rango **Today / 7 days / 30 days** sobre días locales;
- coste diario estimado en USD con gráfico de barras y coste total del rango;
  un chip «Unpriced turns excluded» aparece cuando hay turnos sin tarifa y las
  tarjetas **Priced turns** / **Unpriced turns** detallan la cobertura;
- totales: tokens sin lecturas de caché (`input + cache creation + output`),
  tasa de aciertos de caché (`cache read / (input + cache read + cache creation)`),
  tokens procesados con lecturas de caché, lectura de caché, creación de
  caché, entrada sin caché, salida, mensajes del usuario y del asistente,
  turnos con precio y turnos sin precio;
- tarjeta **Subscriptions** con las suscripciones detectadas localmente (o el
  estado vacío y la lista de proveedores no detectados);
- desglose con pestañas **Model / Agent / Day / Harness**, columnas
  **Cost / Share / Tokens / Cache hit rate**, ordenables por cualquier columna
  (por defecto coste descendente). Las filas sin tarifa se marcan **Unpriced**
  con una insignia «No list price» (nunca como `$0`) y las parcialmente sin
  tarifa muestran «N unpriced»;
- estados vacíos (`No token data yet`) y notas dinámicas de proveedores sin
  datos y modelos sin precio;
- **actualización en vivo**: al abrir el dashboard, al volver a enfocar la
  ventana y cada 1,5 s mientras está abierto se comprueba el contador de
  turnos registrados (`runtime::usage_epoch`) y la firma stat de los archivos
  de suscripción; solo se recalcula cuando algo cambió, sin peticiones de red
  ni recarga manual.

## Memoria del Bot: historial, diff y revert

Cada escritura de la memoria de un Bot (`memory.add/replace/remove/pin/fit`,
ediciones de temas y `memory.revert`) guarda antes una revisión inmutable en
`<datos>/bots/<id>/memory/revisions.sqlite3` con id, timestamp, acción, origen
(`agent`/`user`/`api`), archivo/tema, entrada afectada, snapshots `before` y
`after` y sus hashes. Se conservan las 200 revisiones más recientes; la rotación
nunca pierde ni modifica `MEMORY.md` ni los temas vivos.

- `memory.history {topic?, limit?}` devuelve las revisiones más recientes
  primero con fecha, acción y diff simple (`added`/`removed`); sin `topic`
  incluye todos los archivos, `main`/`MEMORY.md` filtra el archivo principal y
  un nombre de tema filtra ese tema.
- `memory.show_revision {id}` devuelve el contenido completo (`before`/`after`),
  `memory.diff {id}` el diff simple y `memory.revert {id}` restaura el snapshot
  previo de forma atómica y registra una revisión nueva `revert` (repetirlo una
  vez restaurado es un no-op con `reverted: false`).
- En el panel de Memoria del Bot, la pestaña **History** lista las revisiones
  con fecha, acción y diff y ofrece **Revert** con confirmación modal.
- Las escrituras y reversiones se serializan con un lock de proceso y
  comprobación de hash con reintentos; una escritura concurrente con un revert
  no deja el archivo a medias.

## Notas por hilo (retiradas)

La función **Thread notes** se eliminó por completo: ya no hay panel sobre el
composer, ni acciones `sessions.notes.*`, ni tools MCP `thread_notes_*`, ni CLI
`native-code thread-notes`, ni bloque `<thread_notes>` en el prompt del hilo.
Los ajustes `thread-notes:<sessionId>` que ya existieran en la base de datos se
conservan sin borrarse, pero la app deja de leerlos, mostrarlos e inyectarlos.

## Límites conocidos

- El ledger empieza a registrar turnos **a partir de esta versión**; no se
  reimportan recibos antiguos del transcript.
- Sesiones remotas (`remote://`) y trabajos de texto internos no pasan por el
  hook local de captura.
- Los subagentes internos ocultos de un proveedor (por ejemplo el trabajo hijo
  de Claude tras `Agent`) no se suman al turno padre, igual que antes; los
  Bots y las sesiones que lanzan sí quedan etiquetados con el nombre del Bot.
- El coste es una estimación de lista; los proveedores con suscripción pueden
  no facturar por token esas llamadas.
- No hay todavía una pantalla de edición de la tabla de precios: se configura
  mediante el ajuste `usage-pricing` o la API del store documentada arriba.
