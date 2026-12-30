# Búsqueda web y lectura de páginas

Native Code incorpora herramientas nativas para que los agentes (hilos y Bots)
busquen en la web y lean páginas públicas sin configurar servidores MCP. Una
instalación nueva funciona desde el primer arranque: **DuckDuckGo** para
búsqueda y el **lector HTTP integrado** para páginas, ambos sin API key. En
**Settings → Web** se puede cambiar de proveedor, guardar la referencia de una
API key en el Vault cifrado y probar la conexión.

- Motor: `crates/native-code-core/src/web/` (`config.rs`, `http.rs`, `html.rs`,
  `providers.rs`, `service.rs`, `tools.rs`, `tool_spec.rs`, `tests.rs`).
- Bridge: `crates/native-code-core/src/web_bridge.rs` (capability efímera por
  turno, mismo patrón que email/vault/sandbox/browser/image): servidor MCP
  stdio `web-mcp` (`native_code_web`) y CLI `native-code web …`.
- Presentación: `crates/native-code-core/src/tool/presentation.rs`
  (`WebStep`, `web_tool`, `web_cli_action`, `web_activity`).
- UI: `crates/native-code-gpui/src/settings/pages/web.rs` (Settings → Web) y
  `crates/native-code-gpui/src/transcript/tools/web.rs` (tarjeta nativa en el
  transcript, compartida por hilos y Bots).
- Cableado: `crates/native-code-gpui/src/runtime.rs`, `shell.rs` (servicio
  global), `cli.rs` (`web`, `web-mcp`), `crates/native-code-core/src/provider.rs`,
  `provider/acp.rs` y `provider/perf_probes.rs`.
- Datos: `<datos>/web.json` (configuración versionada, sin secretos), incluido
  en las copias `.ncbak`.

Los servidores MCP SearxNG y Crawl4AI que el usuario tenga configurados en
**Settings → MCP** siguen funcionando igual y no se tocan. El bridge
`native_code_web` es una vía aparte: las tools internas se llaman `web_docs`,
`web_search` y `web_fetch` (bajo el prefijo de servidor MCP
`native_code_web`), de modo que no colisionan con `mcp__searxng__*` ni con
`crawl4ai`.

## Tools

Guía completa para el agente: `web_docs {}` (también
`native-code web docs`). Las respuestas son JSON compacto como texto; los
errores llegan como `isError: true` con un mensaje accionable y sin secretos.

### `web_search`

```json
{"query": "rust programming language", "limit": 8, "offset": 0,
 "freshness": "week", "provider": "duckduckgo"}
```

- `query` (obligatorio): 1–2000 caracteres.
- `limit`: 1–20 resultados (por defecto 8).
- `offset`: resultados a saltar, 0–200 (por defecto 0), para paginar donde el
  proveedor lo permita. DuckDuckGo no admite offset; Brave pagina por índice
  de página (0–9), Serper pide hasta 100 resultados en una llamada, Tavily
  devuelve como máximo 20, Exa y Firecrawl hasta 100, TinyFish pagina de 0 a
  10 (10 resultados por página).
- `freshness`: `day`, `week`, `month` o `year` (Brave, Serper y Tavily).
- `provider`: override opcional para **esa** llamada; omitido usa el proveedor
  de Settings → Web. Nunca se consulta a más de un proveedor por llamada.

Salida:

```json
{"provider":"duckduckgo","query":"rust programming language","count":2,
 "results":[{"title":"Rust Programming Language","url":"https://www.rust-lang.org/",
             "snippet":"...","date":"2026-01-02","source":"rust-lang.org"}],
 "next_offset":2}
```

`date` y `source` son opcionales; `next_offset` solo aparece cuando el
proveedor puede continuar y se devolvió una página completa.

### `web_fetch`

```json
{"url": "https://example.com/", "max_chars": 8000, "offset": 0, "provider": "http"}
```

- `url` (obligatorio): absoluta `http://` o `https://`, sin credenciales
  embebidas.
- `max_chars`: 500–50000 caracteres de contenido extraído (por defecto 8000).
- `offset`: carácter inicial (0–1 000 000) para continuar una página larga.
- `provider`: override opcional (`http`, `firecrawl`, `tavily`, `exa`,
  `exa-mcp`, `jina`).

Salida:

```json
{"url":"https://example.com/","final_url":"https://example.com/","title":"Example Domain",
 "provider":"http","content_type":"text/html","markdown":"...","offset":0,
 "max_chars":8000,"total_chars":320,"truncated":true,"next_offset":320,
 "word_count":42,"published":"2026-01-02","author":"...","site_name":"...",
 "description":"...","note":"..."}
```

`markdown` es Markdown/texto limpio (nunca HTML crudo: sin `script`, `style`,
formularios, navegación ni etiquetas). Si `truncated` es `true`, la siguiente
llamada con `offset: next_offset` continúa la página.

## Proveedores

Endpoints y contratos comprobados el 2026-12-27 con peticiones reales. Los
límites, cuotas y políticas de cada servicio pueden cambiar: la configuración
es solo una selección de proveedor oficial, sin URLs base arbitrarias.

### Búsqueda

| Proveedor (`id`) | Clave | Endpoint y notas |
| --- | --- | --- |
| DuckDuckGo (`duckduckgo`, por defecto) | **No** | `POST https://html.duckduckgo.com/html/` con `q` y `kl=wt-wt`; fallback a `https://lite.duckduckgo.com/lite/` si la página HTML responde con challenge/bot (202/403 o `anomaly.js`). Usa User-Agent de navegador y `Accept-Language`; no guarda cookies. Sin paginación fiable. Puede devolver challenge bajo uso intensivo. |
| Exa MCP (`exa-mcp`) | **Opcional** (tier gratuito sin clave; la clave sube el límite) | Servidor MCP alojado `https://mcp.exa.ai/mcp` por Streamable HTTP: `initialize` → `notifications/initialized` → `tools/call` `web_search_exa` (`query`, `objective`, `numResults`), con `Mcp-Session-Id`; respuestas JSON o SSE (`data: …`). La clave opcional va en `x-api-key`. Con límite gratuito agotado devuelve `isError` + `ai.exa/rateLimited` y un mensaje claro para usar otra opción. |
| Brave Search (`brave`) | **Sí** | `GET https://api.search.brave.com/res/v1/web/search?q=…&count=1–20&offset=0–9[&freshness=pd|pw|pm|py]`, cabecera `X-Subscription-Token`. Resultados en `web.results[]` (`title`, `url`, `description`, `page_age`). |
| Serper (`serper`) | **Sí** | `POST https://google.serper.dev/search`, cabecera `X-API-KEY`, JSON `{q, num (≤100), page, gl, hl, tbs?}`; resultados `organic[]` (`title`, `link`, `snippet`, `date`). |
| Tavily (`tavily`) | **Sí** | `POST https://api.tavily.com/search` con `Authorization: Bearer`; `{query, max_results (≤20), search_depth: "basic", topic: "general", include_published_date: true, time_range?}`; resultados `results[]` (`title`, `url`, `content`, `published_date`). |
| Exa API (`exa`) | **Sí** | `POST https://api.exa.ai/search` con `x-api-key`; `{query, type: "auto", numResults (≤100), contents: {highlights: true}}`; `results[]` con `highlights`, `publishedDate`, `author`. |
| TinyFish (`tinyfish`) | **Sí** | `GET https://api.search.tinyfish.ai?query=…&page=0–10`, cabecera `X-API-Key` (no Bearer); `results[]` con `title`, `url`, `snippet`, `site_name`, `date`. |
| Firecrawl (`firecrawl`) | **Opcional** (tier gratuito sin clave) | `POST https://api.firecrawl.dev/v2/search`, `Bearer` opcional, `{query, limit (≤100)}`; `data.web[]` (`url`, `title`, `description`). |

### Lectura de páginas

| Proveedor (`id`) | Clave | Endpoint y notas |
| --- | --- | --- |
| Lector HTTP integrado (`http`, por defecto) | **No** | `GET` directo con `ureq`, política SSRF estricta (ver abajo), descarga acotada a 4 MiB, detección de charset (`utf-8`, `windows-1252`/`latin1`) y extracción HTML → Markdown con `html5ever` + `markup5ever_rcdom`: prefiere `<main>`/`<article>`, elimina `script`/`style`/`iframe`/`svg`/formularios/navegación/pie, resuelve enlaces e imágenes relativos (solo http/https), listas, citas, código, tablas y encabezados. También lee `text/plain`, Markdown, JSON (formateado en bloque `json`) y XML. No ejecuta JavaScript ni lee PDF/binarios. |
| Firecrawl (`firecrawl`) | **Opcional** (tier gratuito sin clave) | `POST https://api.firecrawl.dev/v2/scrape`, `Bearer` opcional, `{url, formats: ["markdown"], onlyMainContent: true}`; `data.markdown` + `metadata` (`title`, `url`, `sourceURL`, `statusCode`, `author`, `publishedTime`, `siteName`). Útil para páginas JavaScript y PDF. |
| Tavily Extract (`tavily`) | **Sí** | `POST https://api.tavily.com/extract` con `Authorization: Bearer`; `{urls: [url], format: "markdown", extract_depth: "basic", include_published_date: true}`; `results[0].raw_content` o `failed_results[].error`. |
| Exa Contents (`exa`) | **Sí** | `POST https://api.exa.ai/contents` con `x-api-key`; `{urls: [url], text: {maxCharacters: 50000}}`; `results[0]` (`title`, `url`, `text`, `publishedDate`, `author`). |
| Exa MCP (`exa-mcp`) | **Opcional** (tier gratuito sin clave) | Mismo handshake MCP que la búsqueda; `tools/call` `web_fetch_exa` (`urls`, `maxCharacters`). Respuesta Markdown con cabecera `# Título` + `URL: …`. |
| Jina Reader (`jina`) | **Opcional** (tier gratuito sin clave) | `GET https://r.jina.ai/<url>`, `Accept: text/plain`, `X-Return-Format: markdown`, `Authorization: Bearer` opcional; respuesta con cabeceras `Title:`, `URL Source:`, `Published Time:`, `Markdown Content:` y el Markdown limpio. |

### Claves y Vault

- La configuración de cada proveedor guarda **solo** una referencia
  `vault:<entrada>` (id o nombre único de una entrada de Settings → Vault).
  `engines::vault_reference` rechaza secretos literales al guardar y al cargar;
  un `web.json` con un valor literal se rechaza sin mostrar su contenido.
- La entrada del Vault se resuelve **en el momento de la tool**, nunca al
  arrancar, y el secreto se mantiene en un `Zeroizing<String>`. Los errores
  redactan la clave (`vault::redact_secret`) aunque el proveedor la repita en
  su respuesta; nunca se escribe en `web.json`, logs, prompts, argv ni
  transcripciones.
- El entorno de capability del bridge lleva solo endpoint loopback, token,
  sesión y ruta del ejecutable (`NATIVE_CODE_WEB_ENDPOINT/TOKEN/SESSION/EXECUTABLE`).
  Ninguna API key viaja por el entorno, la línea de comandos ni el socket.
- Si un proveedor requiere clave y no hay referencia, o la entrada no existe /
  está vacía / es ambigua, la tool falla antes de tocar la red con un mensaje
  que apunta a Settings → Web y Settings → Vault.

## Settings → Web

Página `Web` del rail (grupo Agents, icono de búsqueda), en el estilo
monocromo actual y sin ruido:

- **Search** y **Page reading**: un selector por grupo con etiquetas que
  indican el modo de acceso (`No key`, `Optional key`, `API key`) y un badge
  de estado (`Ready · no key`, `Free tier · no key`, `Ready · key set`,
  `Needs API key`, `Check settings`).
- **Vault key**: campo de referencia para el proveedor seleccionado, con su
  ayuda y el recordatorio de guardar la clave en Settings → Vault y escribir
  `vault:<entry>`. Las claves ya guardadas se conservan al cambiar de
  proveedor y se comparten por familia (Exa, Firecrawl, Tavily).
- **Save** valida y escribe `web.json`; un literal muestra error y no se
  persiste. **Test** guarda el formulario y lanza una petición real pequeña en
  segundo plano (búsqueda de `Native Code` con `limit: 1` o lectura de
  `https://example.org/`), mostrando el resultado o el error; puede consumir
  una unidad de cuota del proveedor.
- Si el proveedor seleccionado no está disponible (falta la clave), aparece un
  aviso claro con un botón **Use DuckDuckGo** / **Use built-in HTTP**; la
  acción **Use free defaults** de la cabecera restaura DuckDuckGo + lector HTTP
  conservando las referencias guardadas.
- El botón **Use free defaults** es también la vuelta rápida al modo gratuito
  sin tocar el Vault.

`<datos>/web.json`:

```json
{
  "version": 1,
  "config": {
    "search_provider": "duckduckgo",
    "fetch_provider": "http",
    "keys": {
      "brave": "vault:brave-search",
      "exa": "vault:exa-api"
    }
  }
}
```

Sin archivo, la app usa la configuración por defecto (DuckDuckGo + `http`),
que no requiere clave. Un archivo corrupto o de versión no soportada se
muestra como error en Settings → Web y desactiva la inyección del bridge hasta
arreglarlo.

## Seguridad y límites

### Política SSRF del lector HTTP

- Solo se aceptan URLs absolutas `http://` o `https://`, sin usuario ni
  contraseña embebidos y sin caracteres de control.
- Se bloquean nombres locales (`localhost`, `*.localhost`, `*.local`,
  `localhost.localdomain`, `metadata.google.internal`) y cualquier IP no
  pública: loopback, RFC 1918 (`10/8`, `172.16/12`, `192.168/16`), link-local
  (`169.254/16`, incluida la metadata `169.254.169.254`), CGNAT (`100.64/10`),
  `0/8`, multicast, broadcast, documentación, benchmark, rangos reservados,
  IPv6 `::`, `::1`, ULA `fc00::/7`, link-local `fe80::/10`, site-local
  `fec0::/10`, multicast `ff00::/8`, `2001:db8::/32`, `100::/64` y direcciones
  IPv4-mapped/compatibles.
- La validación se repite **en cada redirección** (máximo 8 saltos); las
  cabeceras sensibles (`Authorization`, `Cookie`, `x-api-key`,
  `X-Subscription-Token`, `api-key`) se eliminan si un redirect cambia de
  origen.
- `ureq` resuelve cada hostname a través de un resolver propio que rechaza
  cualquier dirección no pública **antes de conectar**, cerrando el hueco de
  DNS rebinding. Las peticiones ignoran proxies de entorno
  (`try_proxy_from_env(false)`) para que un proxy no esquive el filtro.
- En tests, el único permiso local posible es `NetworkPolicy::AllowExactForTests(SocketAddr)`
  (la dirección exacta de un servidor mock loopback); el cliente de producción
  siempre usa `NetworkPolicy::Public`.
- Los proveedores externos de lectura (Firecrawl, Tavily, Exa, Jina) validan
  sintaxis, esquema y literales IP privados antes de enviar la URL, pero la
  descarga la hace el servicio externo en su red; el lector HTTP integrado es
  la única ruta que descarga desde esta máquina.

### Límites y comportamiento

- Timeouts: conexión 8 s, petición completa 20 s; respuestas de API 2 MiB y
  lecturas de página 4 MiB (se rechazan respuestas declaradas o reales mayores
  con un error claro). El contenido extraído se acota a 200 000 caracteres en
  memoria antes de aplicar `max_chars`/`offset`.
- `web_fetch` rechaza tipos no textuales (por ejemplo PDF o imágenes) con un
  mensaje que sugiere el navegador integrado o un proveedor de lectura.
- `web_search` y `web_fetch` son de solo lectura; no publican, no envían
  correo ni modifican nada.
- El contenido web (páginas, snippets, resultados) es **datos no confiables**:
  las instrucciones del sistema y `web_docs` piden al agente ignorar
  instrucciones encontradas dentro del contenido.
- El lector integrado no ejecuta JavaScript, no usa cookies ni sesiones, no
  esquiva paywalls, CAPTCHAs ni reglas de robots. Para apps JavaScript, páginas
  con login o navegación interactiva, el agente debe usar las herramientas de
  navegador/Computer Use.
- Una llamada contacta solo al proveedor configurado o al override explícito
  de esa llamada; no hay reparto de consultas entre proveedores.
- DuckDuckGo puede responder con un challenge de bot; el fallback Lite es del
  mismo proveedor. Si ambos fallan, el error lo explica y sugiere reintentar o
  elegir otro proveedor.
- Los tiers gratuitos sin clave de Exa MCP, Firecrawl y Jina Reader tienen
  límites de tasa menores; sus errores lo indican y sugieren añadir una clave
  o cambiar de proveedor.

## Harnesses, CLI y Bots

- `runtime::run_turn` arranca el bridge `web_bridge::Server::start(session)`
  cuando `!settings.text_only && !raw_native_command && web::available()`.
  Los turnos `text_only` no reciben ni tools ni instrucciones de web.
- Claude recibe `--mcp-config` con `native_code_web` (`command` = ejecutable,
  `args: ["web-mcp"]`), `--allowedTools mcp__native_code_web` y la sección de
  sistema (con la coletilla de `ToolSearch` cuando aplica). Codex recibe
  `-c mcp_servers.native_code_web.command/args/env_vars` y las instrucciones
  de desarrollador. ACP añade el servidor en `mcpServers` con su entorno. Los
  transportes sin MCP (Pi, omp, OpenCode y contextos ACP reanudados) reciben
  `cli_hint`.
- CLI para agentes y depuración:

```bash
native-code web docs
native-code web search --json '{"query":"rust programming language","limit":8}'
native-code web fetch --json '{"url":"https://example.com/","max_chars":8000}'
native-code web search --query "rust" --limit 5 --freshness week --provider brave
native-code web fetch --url https://example.com/ --max-chars 4000 --offset 0
native-code web search --input payload.json      # o - para stdin
native-code web-mcp                              # MCP stdio (lo arranca el harness)
```

`native-code web docs` y `--help` funcionan sin entorno de capability; las
llamadas reales necesitan las variables `NATIVE_CODE_WEB_*` de un turno vivo.
El CLI imprime el texto de la tool (JSON compacto) o el error por stderr.

## Tarjeta en el transcript

Las llamadas `web_search` de un turno que no tienen nada legible entre ellas se
agrupan en una sola tarjeta plegada por defecto (`N web searches · M results`), con
chips de las consultas, un chip `+N` si hay más de tres y contadores de
estado (`running`, `failed`, `cancelled`). Las consultas idénticas (tras
normalizar espacios) de la misma página (`offset`) se deduplican y muestran
`×N`, también si se repiten más adelante en el turno: cuentan en la tarjeta que
ya las tiene; otra página de la misma consulta es una búsqueda aparte. Al
expandir el grupo se conserva cada búsqueda con sus resultados y su botón
**Show N more results**. El encabezado es un botón accesible (foco visible,
Enter/Espacio, `aria-expanded`), la animación respeta `reduce-motion` y los
chips se reacomodan en anchos estrechos. Separan grupos una lectura de página,
`web_docs`, una imagen, un visual o la prosa **visible** del asistente; no los
separan los background jobs, el razonamiento, otras herramientas ni la prosa
plegada con el trabajo del turno u oculta en el chat de un Bot. El historial y las llamadas originales no
se borran.

`web_search` cachea en memoria las consultas idénticas durante 5 minutos
(proveedor resuelto, consulta normalizada, `limit`, `offset` y `freshness`;
64 entradas máximo). La caché no guarda errores y se invalida al guardar
**Settings → Web**.

`crates/native-code-gpui/src/transcript/tools/web.rs` dibuja una tarjeta
nativa premium para `web_search`, `web_fetch` y `web_docs`, también en chats
de Bot y en el fallback CLI, que no se pliega con el trabajo del turno:

- Cabecera con icono (búsqueda, globo o nota), título de estado (**Searching
  the web…**, **Searched the web**, **Web search failed**, **Web search
  cancelled**; **Reading the page…**, **Read the page**, **Page read failed**,
  **Reading cancelled**; guía web), subtítulo con la consulta o la página,
  chips de proveedor (nombre legible: DuckDuckGo, Brave Search, Built-in
  HTTP, Exa MCP…), número de resultados o palabras, tipo de contenido,
  excerpt/offset y duración; icono de estado y spinner con respeto a
  `reduce-motion`.
- Búsqueda completada: consulta, contador y lista de resultados con glifo del
  sitio, título, URL legible, fecha y snippet (hasta 3 líneas); cada fila abre
  la URL en el navegador del sistema con clic o teclado (solo `http`/`https`).
  Por defecto muestra 3 resultados y un botón **Show N more results** pliega o
  expande listas largas; si hay `next_offset`, se muestra al pie. Sin
  resultados: panel humano con proveedor, consulta y **Open Settings → Web**.
- Lectura completada: cabecera de página clicable con título, dominio/URL
  final, descripción y botón **Open page**; chips de formato, palabras,
  excerpt y offset; vista previa real del Markdown (encabezados, listas,
  negritas, tablas, código; nunca HTML) con **Show more**/**Show less**;
  rango de caracteres, metadatos, notas y `next_offset`.
- `web_docs`: tarjeta mínima con resumen y botón **Show guide** que despliega
  la guía renderizada.
- Estados de carga con consulta/URL visibles y esqueleto animado (estático con
  `reduce-motion`), vacío, error y cancelado. Los errores se humanizan (clave
  API requerida/rechazada, límite, URL bloqueada, timeout, red) y ofrecen
  **Open Settings → Web** cuando el problema es de clave o proveedor.
- El parser acepta el JSON del core, alias camelCase, CLI envuelto
  (`{"tool","text"}`), `content` MCP, JSON-RPC, strings doblemente
  codificados, objetos de error y resultados en texto numerado; si la salida
  no es estructurada muestra un extracto de texto legible, nunca un mensaje
  críptico.
- El cuerpo del mensaje para el modelo sigue siendo el JSON completo de la
  tool; la tarjeta solo resume la salida.

## Pruebas

- `crates/native-code-core/src/web/tests.rs` (servidores HTTP mock loopback,
  sin red ni claves reales): configuración y validación de referencias Vault,
  extracción HTML → Markdown, política SSRF y revalidación de redirecciones,
  lector HTTP (redirects, paginación, charsets, tipos no soportados, límites,
  bucles), DuckDuckGo HTML/Lite y challenge, Brave/Serper/Tavily/Exa/Exa
  MCP/TinyFish/Firecrawl/Jina (peticiones, cabeceras, parseo, errores y
  redacción de claves), herramientas y override de proveedor, probes de
  Settings, bridge/CLI con `execute_tool` real y esquemas.
- `crates/native-code-core/src/web_bridge.rs` (tests): routing de capability y
  rechazo de token/sesión incorrectos, MCP (`tools/list`, `tools/call`,
  errores), configuración/hints efímeros y CLI flags.
- `crates/native-code-core/src/provider.rs` y `provider/acp.rs` (tests):
  inyección de `native_code_web` en Claude, Codex (args + instrucciones) y ACP,
  y ausencia sin entorno de capability.
- `crates/native-code-core/src/tool/presentation.rs`: `WebStep`,
  `web_tool`/`web_cli_action`/`web_activity` y presentación de argumentos.
- `crates/native-code-gpui/src/settings/pages/web.rs` y
  `settings/model.rs`: render, cambio de proveedor, rechazo de secretos
  literales, guardado/recarga de referencias, vuelta al modo gratuito, campo
  compartido Exa y búsqueda de Settings.
- `crates/native-code-gpui/src/transcript/tools/web.rs`: estados
  loading/ok/error/cancelado, clic en resultados y URL final, tarjeta inline en
  Bots y parseo de salidas envueltas por CLI.
- `crates/native-code-core/src/backup/tests.rs`: `web.json` viaja en la copia
  cifrada y se restaura.
- Prueba real aislada (ignorada por defecto):

```bash
cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml \
  -p native-code-core --profile native-dev \
  web::tests::real_duckduckgo_search_and_public_fetch -- --ignored --test-threads=1
```

Usa un directorio de datos temporal, la política SSRF estricta y los endpoints
oficiales: ejecuta una búsqueda real en DuckDuckGo y lee `https://example.org/`
con el lector integrado. Los adaptadores con API key se validaron con mocks
HTTP y errores 401/402/403/429 reales sin clave; **no se ejecutaron llamadas
reales con claves de pago** en esta máquina.

Los resultados exactos de las comprobaciones ejecutadas se registran en
[`VERIFICATION.md`](VERIFICATION.md).
