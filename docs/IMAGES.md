# Generación y edición de imágenes

Native Code expone herramientas nativas para que los agentes (hilos y Bots)
generen y editen imágenes con un proveedor HTTP configurable. La API key vive
en el Vault cifrado; la configuración guarda solo una referencia
`vault:<entrada>`. Las imágenes resultantes se normalizan a PNG, JPEG o WebP y
se guardan bajo `<datos>/generated/`, y el chat las muestra con una tarjeta
nativa con estados de carga, error y resultado. Está desactivado por defecto
hasta configurar un proveedor en **Settings → Images**.

- Motor: `crates/native-code-core/src/image/` (`config.rs`, `providers.rs`,
  `service.rs`, `tools.rs`, `tool_spec.rs`) y
  `crates/native-code-core/src/image_bridge.rs` (capability efímera por turno,
  mismo patrón que email/vault/sandbox/browser).
- Presentación de tools: `crates/native-code-core/src/tool/presentation.rs`
  (`ImageStep`, `image_tool`, `image_cli_action`, `image_activity`).
- UI: `crates/native-code-gpui/src/settings/pages/images.rs` (Settings →
  Images) y `crates/native-code-gpui/src/transcript/tools/image.rs` (tarjeta
  premium en el transcript, compartida por hilos y Bots).
- Cableado de turnos: `crates/native-code-gpui/src/runtime.rs`,
  `shell.rs` (servicio global), `cli.rs` (`image`, `image-mcp`),
  `crates/native-code-core/src/provider.rs`, `provider/acp.rs` y
  `provider/perf_probes.rs`.
- Datos: `<datos>/images.json` (configuración versionada, sin secretos) y
  `<datos>/generated/` (imágenes guardadas).

## Settings → Images

La página se integra en el estilo monocromo actual y persiste de inmediato los
cambios de proveedor, habilitación y límites; los campos de texto se guardan
con **Save**.

- **Image generation**: interruptor global (apagado por defecto). Solo
  cuando está activo, hay una referencia de Vault y la configuración es válida
  se inyectan las tools en los turnos.
- **Provider**: `OpenAI Images`, `OpenRouter` o `Google Gemini`.
  - OpenAI Images (por defecto): `gpt-image-1`; llama a
    `POST {base}/images/generations` y `POST {base}/images/edits`
    (multipart) con `Authorization: Bearer`.
  - OpenRouter: `google/gemini-2.5-flash-image` (editable); llama a
    `POST {base}/chat/completions` con `modalities: ["image", "text"]` y
    devuelve las imágenes como data URLs o `source.data`.
  - Google Gemini: `gemini-2.5-flash-image` (editable); llama a
    `POST {base}/v1beta/models/{modelo}:generateContent` con
    `responseModalities: ["TEXT", "IMAGE"]` y cabecera `x-goog-api-key`.
  - Para cada proveedor, un modelo vacío usa su modelo por defecto. El campo
    **Model** permite cambiarlo.
- **Vault key**: referencia `vault:<entrada>` (id o nombre
  único de la entrada en Settings → Vault). Las claves literales se rechazan
  al validar (`engines::vault_reference`) y nunca se escriben en
  `images.json`, logs ni errores. La entrada se resuelve en el momento de la
  tool, por lo que el Vault debe estar disponible; los errores indican la
  entrada concreta sin imprimir su valor.
- **Base URL**: override del endpoint por defecto para proxies o
  pruebas locales; debe ser `http(s)://`, sin credenciales embebidas.
- **Limits**:
  - **Images per turn** (`1–10`, por defecto 4): presupuesto del turno en
    el bridge; se reinicia al terminar el turno.
  - **Images per request** (`1–4`, por defecto 4): tope del parámetro `n` de
    `generate_image`/`edit_image`.

`<datos>/images.json` usa `{"version": 1, "config": {...}}`, se escribe de
forma atómica y las versiones desconocidas se rechazan sin sobrescribir el
archivo. Estados mostrados en la página: `Disabled`, `Needs Vault key`,
`Invalid settings` o `Ready`.

## Tools para agentes

El bridge MCP se llama `native_code_image` (CLI `native-code image-mcp`) y
expone:

- `image_docs {}`: guía completa (flujo, parámetros, salida, límites, CLI y
  seguridad). El CLI `native-code image docs` funciona sin turno activo.
- `generate_image {prompt, size?, n?}`: genera imágenes a partir de texto.
  - `prompt` obligatorio (hasta 8000 bytes).
  - `size` por defecto `1024x1024`; admite `1536x1024`, `1024x1536`, `auto`
    u otro `WxH` con lados entre 64 y 4096. OpenAI Images recibe el tamaño
    exacto; OpenRouter y Gemini reciben además una indicación de proporción
    (`aspect ratio`) en el prompt (mejor esfuerzo).
  - `n` entre 1 y 4 (por defecto 1), acotado por `max_per_call` y por el
    presupuesto restante del turno.
- `edit_image {prompt, image? | artifact?, size?, n?}`: edita una imagen.
  - `image`: ruta local (absoluta o relativa al workspace del turno), URL
    `file://`, id de imagen generada (`img-…`) o `generated:<id>`.
  - `artifact`: id de un artifact nativo de tipo `image` cuyo cuerpo sea
    `data:image/...;base64,...` (hasta 20 MiB).
  - Debe aportarse exactamente una de las dos fuentes. Las fuentes BMP, TIFF,
    GIF o ICO se convierten a PNG; las no imagen fallan con un error claro.

Cada llamada devuelve un JSON compacto:

```json
{"images":[{"id":"img-0123456789abcdef","path":"<datos>/generated/img-0123456789abcdef.png","url":"file:///...","mime":"image/png","width":1024,"height":1024,"provider":"openai","model":"gpt-image-1","size":"1024x1024"}],"count":1}
```

`partial: true` aparece si el proveedor devolvió menos imágenes que las
pedidas en `n`. El prompt y la clave nunca se incluyen en la salida.

### Límites y errores

- Si las tools están desactivadas o sin proveedor configurado, los turnos no
  reciben el bridge; una llamada directa devuelve un error que remite a
  Settings → Images y al Vault.
- El contador por turno es atómico y vive en el bridge; al agotarse devuelve
  un error accionable indicando el límite y cuántas imágenes quedaban.
- Timeouts: conexión 15 s y hasta 120 s por petición HTTP; el socket de la
  capability espera hasta 600 s (cubre `n` llamadas secuenciales en
  OpenRouter/Gemini).
- Tamaño: 20 MiB por imagen y fuente; dimensiones máximas 8192 px por lado y
  40 MP. Las respuestas HTTP se leen con tope de 64 MiB.
- Errores accionables sin filtrar secretos: 401/403 remite a la entrada del
  Vault y permisos del proveedor; 404 al modelo/base URL; 429 al límite de
  tasa; 5xx a reintentar; los fallos de red muestran solo el host. Cualquier
  aparición de la clave en el cuerpo de error se redacta con
  `vault::redact_secret`.
- Los prompts no se registran en logs; solo viajan al proveedor configurado y
  quedan como argumentos locales de la tool en el transcript.

## Almacenamiento y tarjeta en el chat

- Cada imagen se valida, se normaliza (PNG/JPEG/WebP; otros formatos raster
  se convierten a PNG) y se guarda en `<datos>/generated/<id>.<ext>`, donde
  `id` es `img-<16 hex>` derivado del SHA-256 del contenido. Bytes idénticos
  reutilizan el mismo nombre estable; los archivos se escriben con temporal +
  rename.
- La URL local (`file:///...`) y la ruta absoluta acompañan a la referencia
  devuelta al agente.
- En el chat, tanto en hilos como en chats de Bot, `generate_image` y
  `edit_image` se dibujan como una **tarjeta premium** nativa (monocroma, con
  borde y sombra suaves), fuera del plegado de trabajo y fuera del panel de
  actividad del Bot:
  - **Loading**: spinner, texto de acción (`Creating N image(s) · tamaño` o
    `Editing image`) y chips de tamaño/cantidad solicitados.
  - **Error**: icono y mensaje accionable devuelto por el proveedor o por los
    límites/configuración, con borde y fondo semánticos de fallo.
  - **Cancelled**: estado neutro cuando la petición se cancela.
  - **OK**: imágenes decodificadas en segundo plano (escala máxima 1024 px,
    proporción conservada, hasta 420 px por imagen individual o 250 px en
    grupo), chips de proveedor, modelo, tamaño y número de imágenes, duración
    y, por imagen, botones **Open** (abre el visor de imágenes nativo,
    `ImageLightbox`) y **Download** (diálogo nativo de guardado, copiando el
    archivo y mostrando confirmación o error en la propia tarjeta).
- Los datos de la tarjeta se derivan del propio `ToolCall` (`input` y salida
  JSON), de modo que el transcript restaurado o en streaming muestra el mismo
  estado sin duplicar filas ni cuerpos en la base de datos.
- El CLI de respaldo (`native-code image generate|edit ...` ejecutado en un
  turno) también se reconoce como acción de imagen y usa la misma tarjeta
  cuando la salida contiene el JSON de referencias.

## CLI y bridge por turno

Dentro de un turno, el runtime arranca el bridge solo si
`image::available()` (servicio global inicializado en `<datos>`, config
habilitada, referencia de Vault y configuración válida). El entorno inyectado
es efímero (`NATIVE_CODE_IMAGE_ENDPOINT`, `_TOKEN`, `_SESSION`, `_EXECUTABLE`)
y no se guarda en la configuración de la conversación.

```sh
native-code image docs
native-code image generate --json '{"prompt":"un escritorio monocromo","size":"1024x1024","n":1}'
native-code image edit --json '{"prompt":"añade una lámpara","image":"/ruta/a/fuente.png"}'
native-code image generate --prompt "un escritorio" --size 1536x1024 --n 2
native-code image edit --artifact painted --prompt "añade luz de luna"
native-code image generate --input request.json   # o - para stdin
```

- Claude Code recibe el servidor MCP `native_code_image` (con
  `mcp__native_code_image__generate_image` / `edit_image` / `image_docs`
  permitidas) e instrucciones breves en el prompt de sistema.
- Codex recibe `mcp_servers.native_code_image.*` e instrucciones de
  desarrollador.
- ACP recibe el servidor stdio con su entorno.
- Pi, omp, OpenCode y contextos ACP/Grok/fx reanudados reciben una pista CLI
  con `image docs` y los subcomandos.

## Pruebas y seguridad

- Tests de core con un servidor HTTP local (`127.0.0.1:0`): configuración,
  generación/edición OpenAI (JSON/multipart), Gemini y OpenRouter, `n` en
  bucle, límites por llamada/turno, argumentos inválidos, errores 401/429/500
  con redacción de clave, almacenamiento normalizado, artifacts de imagen y
  presupuestos por turno. También cubren el bridge MCP/CLI (token/sesión,
  entorno efímero, guía, ayuda y flags).
- Tests GPUI: formulario real de Settings → Images (proveedor, guardado,
  rechazo de clave literal, toggle y límites) y tarjeta en hilos y Bots
  (loading, error, cancelled, ok, apertura del visor y presencia en el chat
  del Bot).
- No se ejecutan llamadas reales de pago en las pruebas; las claves usadas
  son fixtures locales.

## En una máquina remota

La generación ocurre en este PC con sus claves. El host envía la imagen de
partida (hasta 8 MiB), copia los resultados en `~/.native-code-host/generated` y
comprueba su SHA-256, así que el agente puede abrir la ruta que recibe.

## Límites conocidos

- OpenRouter y Gemini emiten una imagen por petición; `n > 1` se resuelve con
  llamadas secuenciales (cuentan para el presupuesto y pueden tardar más).
- El tamaño en OpenRouter/Gemini es una indicación de proporción en el
  prompt, no un parámetro exacto; OpenAI Images lo envía tal cual.
- No hay máscara/inpainting, streaming de progreso por pasos ni control por
  hilo/Bot: la habilitación y los límites son globales de Settings → Images.
- El guardado usa el diálogo nativo de archivo; no hay descarga directa sin
  interacción.
