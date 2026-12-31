# Logs de diagnóstico

Native Code escribe logs persistentes para que un fallo en Windows (o en los
otros puertos) deje rastro en disco sin depender de una consola adjunta. La
implementación vive en `crates/native-code-gpui/src/app_log.rs`.

## Dónde se guardan

Siempre bajo `logs/` dentro de la carpeta de datos que usa la app:

| Modo | Carpeta de datos | Archivo |
| --- | --- | --- |
| `NATIVE_CODE_DATA_DIR=<ruta>` | `<ruta>` (gana sobre el resto) | `<ruta>/logs/native-code.log` |
| Desarrollo (`--dev-data` o build debug) | Windows: `%LOCALAPPDATA%\Native Code Development`; macOS: `~/Library/Application Support/Native Code Development`; Linux: `$XDG_DATA_HOME/Native Code Development` o `~/.local/share/Native Code Development` | `logs/native-code.log` |
| App instalada (`--native-code-data` o release) | Carpeta del `native-code.db` instalado (`ai.esagra.nativecode`): Windows `%APPDATA%\ai.esagra.nativecode`; macOS `~/Library/Application Support/ai.esagra.nativecode`; Linux `$XDG_DATA_HOME/ai.esagra.nativecode` | `logs/native-code.log` |

`--native-code-db PATH` y `--legacy-db PATH` colocan los logs junto al
directorio de la base indicada. `NATIVE_CODE_DATA_DIR` es el aislamiento
recomendado para pruebas y para `--dev-data`; no toca el perfil instalado.

El antiguo log macOS `~/Library/Logs/Native Code/gpui.log` deja de escribirse:
GPUI y la app comparten ahora `logs/native-code.log` en la carpeta de datos.

## Formato y rotación

Cada línea lleva fecha/hora local con milisegundos, nivel, módulo (target de
`log`) y mensaje:

```text
2026-12-25 09:08:07.123 ERROR native_code_gpui::runtime: Turn failed for session 42 (codex): ...
```

- Archivo activo: `native-code.log`.
- Rotación por tamaño: 5 MiB por archivo, con copias `native-code.log.1` a
  `native-code.log.4` (archivo activo + 4 copias = 5 archivos como máximo,
  ~25 MiB). Al rotar se descarta la copia más antigua; al abrir se podan
  copias `.N` sobrantes.
- Un registro individual se recorta a 64 KiB para que un pánico o un mensaje
  gigante no desborde el archivo.
- Se registran todos los niveles `Warn`/`Error` de cualquier crate; `Info` de
  los módulos `native_code*` y de las líneas `gpui_macos`; `Debug` de
  `native_code*` solo en builds de desarrollo. `Trace` queda fuera.
- La UI no escribe disco: `log()` formatea, redacta y entrega la línea a una
  cola acotada (2048 líneas) que vacía el hilo `native-code-log`. Si la cola se
  llena, la línea se descarta y se incrementa `Dropped messages` en el resumen
  de diagnóstico.

## Redacción de secretos

Antes de salir de memoria se sustituyen por `[REDACTED]`:

- Cabeceras `Authorization`, `Proxy-Authorization`, `Cookie`, `Set-Cookie` y
  `X-Api-Key` (también en JSON con comillas).
- Claves `api_key`/`apiKey`, `token`, `access_token`, `refresh_token`,
  `id_token`, `auth_token`, `client_secret`, `secret`, `password`, `passwd`,
  `pwd`, `session_id`, `private_key` y variantes con `-`/`_`/camelCase, en
  `clave=valor`, `clave: valor` o JSON.
- `Bearer`, `Basic` y `Digest` con su credencial.
- Credenciales embebidas en URLs (`https://usuario:contraseña@host`).
- JWT (`eyJ…`), bloques PEM de clave privada y prefijos conocidos de tokens
  (`sk-…`, `ghp_…`/`github_pat_…`, `xoxb-…`, `AKIA…`/`ASIA…`, `AIza…`,
  `glpat-…`, `npm_…`).

La redacción es una defensa por patrones, no una garantía matemática: los
mensajes nuevos deben evitar volcar payloads, cuerpos de respuesta o valores
sensibles aunque no encajen en un patrón conocido. El resumen de diagnóstico
vuelve a aplicar la redacción al leer las últimas líneas.

## Pánico global

`app_log::init` instala un hook global con `std::panic::set_hook` que escribe
de forma síncrona (sin cola) una entrada `ERROR native_code_gpui::panic` con:

- hilo, ubicación `archivo:línea:columna` y mensaje del pánico;
- backtrace capturado con `std::backtrace::Backtrace::force_capture()`;
- `sync_data` del archivo para que sobreviva a una terminación inmediata.

Después llama al hook anterior, así que el comportamiento de consola/stderr no
cambia.

Solo si **Settings → Privacy & feedback → Voluntary reports** está activado,
el hook escribe además un marcador saneado en `<datos>/crash/last-crash.json`
(mensaje, ubicación, backtrace y cola acotada del log; secretos redactados y
home/usuario eliminados). Al siguiente arranque la app ofrece revisarlo,
editarlo y enviarlo manualmente; nada se envía solo. Con el interruptor
desactivado no se escribe ningún marcador. Detalle en [`PRIVACY.md`](PRIVACY.md).

## Eventos registrados

- Arranque (versión, PID, SO/arquitectura, modo de datos) y cierre/salida.
- Errores de turno/proveedor en `runtime::run_turn` (incluido el cambio a
  modelo fallback por límite de uso).
- Fallos de servicios y bridges: `app`/`external`/`mobile`, email, sandbox,
  browser, Computer Use, vault, connectors, imágenes, webhooks e interacción
  nativa; los errores de arranque de bridge de browser/computer se propagan al
  error de turno registrado por `runtime`.
- Errores graves de UI: guardado de workspace, apertura de carpeta, creación
  de sesión/pane, archivado, actualizaciones, recordatorios, atajo/captura de
  Ask the screen, email y browser.
- Interfaz bloqueada: `The interface has not answered for 5s` al detectarlo y
  `The interface answers again after about Ns` al recuperarse
  (`hang_watchdog.rs`; en macOS además guarda una muestra de pilas en
  `gpui-hangs/`).
- Esperas de más de 250 ms por la base compartida: `Waited N ms for the session
  store at archivo:línea (hilo)`. El hilo `main` es la interfaz.

Los errores que solo devuelve el motor a una tool o a un formulario sin pasar
por estos puntos no se registran por separado; el límite es deliberado para no
convertir el log en un volcado de cada interacción.

## Settings → Diagnostics

La sección **Diagnostics** de Settings muestra la carpeta de logs y ofrece:

- **Log folder → Open folder**: crea la carpeta si falta y la abre en el gestor del
  sistema.
- **Latest log → Open**: abre `native-code.log` o la copia más reciente.
- **Diagnostic summary → Copy summary**: copia un texto con versión, SO/arquitectura,
  build, PID, estado del logger (`active`/`inactive`), mensajes descartados,
  rutas, número/tamaño de archivos y las últimas 200 líneas (hasta 128 KiB de
  cola) redactadas de nuevo. No se envía a ningún servidor.

La acción de app `logs.path {}` (CLI `native-code app logs.path --json '{}'`,
MCP y Operator) devuelve la carpeta y el archivo activo en JSON:

```json
{"path":"C:\\...\\logs","file":"C:\\...\\logs\\native-code.log"}
```

Es de solo lectura y se acepta también en sesiones con política de solo
lectura.
