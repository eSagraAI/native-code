# Sandboxes en la nube

Native Code se conecta directamente a proveedores de sandboxes en la nube desde
los turnos y los Bots. Las claves se guardan en este equipo; los agentes nunca
las ven ni las imprimen.

## Proveedor soportado

De momento solo **Instabox**, validado contra su API real (`api.instabox.sh`).

| Proveedor | Base URL | Auth | Crear | Estado | Exec | Ficheros | Parar | Borrar | URL |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **Instabox** | `https://api.instabox.sh/v1` | `X-API-Key` (`ibk_…`) | `POST /machines` + `Idempotency-Key` → operación | `GET /machines/{id}` | `POST /machines/{id}/exec` | `GET/PUT /machines/{id}/files` | `POST /machines/{id}/stop` + `Idempotency-Key` | `DELETE /machines/{id}?now=true` + `Idempotency-Key` y `X-Confirm-Delete` | `GET /machines/{id}/ports` |

Otros proveedores evaluados (Boat, Agent37, E2B, Daytona, Runloop, Fly Machines,
Modal, Cloudflare Sandboxes, Blaxel, Vercel Sandbox, Morph, Freestyle,
Northflank) no están incluidos: sin una cuenta con la que ejecutar un smoke test
real, sus adaptadores son deuda y falsa confianza. El registro
(`ProviderId::ALL`) y `adapters/mod.rs` están preparados para añadir uno nuevo
cuando pueda validarse contra su API real.

### Detalles de Instabox

- **Todas las mutaciones POST/DELETE exigen `Idempotency-Key`** (1–200 ASCII
  imprimibles). El adaptador genera una clave nueva por acción.
- **Crear, parar y borrar son asíncronos**: la API responde `202` con una
  operación. El adaptador consulta `GET /v1/operations/{id}?wait=25s` hasta
  `succeeded`/`failed` y devuelve la máquina resultante (`operation.machine` o
  `GET /machines/{machineId}`). Si la operación falla, el error incluye su
  código y mensaje; `no_capacity` se reporta como reintentable.
- **Templates y snapshots**: el campo de template admite un id de plantilla
  (`ci`, `agent-browser`, `android`, `omarchy`… según el plan) o un snapshot
  propio (`sn_…`/`im_…`), que se envía como `snapshotId` en vez de
  `templateId`. La validación lista los templates creables con
  `GET /v1/templates` y devuelve un error accionable con la lista si el valor no
  es válido.
- **Listado paginado** con `nextCursor`.
- **Exec**: `POST /machines/{id}/exec` con `timeoutSeconds` (1–600); devuelve
  `exit`, `stdout`, `stderr`, `truncated`.
- **Ficheros**: lectura/escritura en `/data/...`; UTF-8 o base64 en el modelo
  común.
- **Borrado**: `DELETE /machines/{id}` es permanente y necesita confirmación
  explícita del usuario; el adaptador añade `X-Confirm-Delete`.

## Configuración en la app

- **Settings → Sandbox Providers**: una fila por proveedor con **Connect**; el
  formulario (API key, base URL opcional, template por defecto y región) solo se
  abre al pulsarlo o al editar, y prueba la conexión antes de guardar. Encima,
  la lista de sandboxes con estado y un menú **⋯** (copiar URL, parar, borrar).
  Estados vacío/cargando/error en tema oscuro y claro.
- Las conexiones se guardan en `<datos>/sandbox/providers.json` (atómico; `0600`
  en Unix) solo con metadatos no secretos: `enabled`, `base_url`, `data_url`,
  `region`, `template` y la referencia `key_entry_id` del Vault. La API key vive
  en el Vault cifrado (DPAPI) como entrada `Instabox API key` con kind
  `api_key` y tags `sandbox` / `provider:instabox`; nunca se escribe en el JSON
  ni en logs. Los views solo exponen si hay clave y sus últimos cuatro
  caracteres, resueltos del Vault cuando hace falta.
- El campo de API key vacío en el formulario mantiene la clave guardada; los
  cambios de URL/template no exigen reintroducirla. Desconectar borra la entrada
  del Vault además de los metadatos.
- **Migración legacy**: si un `providers.json` antiguo trae `api_key` en claro
  (o se construye una config en memoria con `ProviderConfig::with_key`), al
  cargar/guardar se mueve al Vault de forma idempotente (actualizando la entrada
  existente si ya hay una para el proveedor, sin duplicar) y se reescribe el JSON
  atómicamente sin `api_key`. Las entradas de proveedores antiguos no soportados
  conservan sus metadatos y su clave también se mueve al Vault, pero la app las
  ignora.
- Si el Vault no está inicializado, está bloqueado o es un vault legacy con
  passphrase pendiente de migrar, guardar/validar/desconectar devuelve un error
  accionable que indica abrir Settings → Vault; la migración de arranque deja un
  aviso (`notice`) sin reescribir `providers.json` si no puede completarse.
- **Selector Environment del composer**: la fila inferior del composer muestra
  dónde trabaja el hilo; al pulsarlo lista **This computer**, las
  [máquinas remotas](REMOTE_ACCESS.md#5-abre-un-thread-tuyo-en-la-máquina) y los
  sandboxes de los proveedores conectados. Un hilo que corre en una máquina no
  se enlaza a un sandbox. Si se elige uno, queda enlazado al hilo y las herramientas pueden
  omitir `id`. La visibilidad se actualiza en vivo al conectar/desconectar el
  proveedor en Settings.
- **Capacidad Cloud sandboxes**: activable/desactivable por hilo o Bot como
  Browser y Computer Use (global + override).

## Herramientas para agentes

Los turnos reciben el bridge MCP `native_code_sandbox` y el CLI por turno
(`native-code sandbox …`). La guía completa se imprime con
`native-code sandbox docs`.

- `sandbox_providers` — proveedores conectados, URL base y template por defecto.
- `sandbox_list {provider?, limit?}` — sandboxes en formato compacto.
- `sandbox_create {provider, template?, name?, timeout?}`.
- `sandbox_status {provider, id}`.
- `sandbox_exec {provider, id, command, timeout?}`.
- `sandbox_upload {provider, id, path, content? | contentBase64?, encoding?}`.
- `sandbox_download {provider, id, path, encoding?, maxBytes?}`.
  En las dos, `localPath` lee o guarda un archivo de la carpeta de trabajo (hasta
  8 MiB, sin sobrescribir) sin pasar su contenido por el agente. En una máquina
  remota es la carpeta de esa máquina.
- `sandbox_url {provider, id, port?}`.
- `sandbox_desktop {provider, id, action?, width?, height?, control?, ttl?}` —
  escritorio gráfico del sandbox: `status`, `install`, `start`, `link` (enlace
  temporal, solo lectura salvo `control: true`) y `revoke`.
- `sandbox_stop {provider, id}`.
- `sandbox_delete {provider, id}` — destructivo.

Las respuestas son JSON compacto; los errores incluyen estado HTTP, código del
proveedor, pista cuando la API la da y enlace a Settings. Las claves se
redactan siempre. Preferir el template por defecto salvo que la tarea pida otro;
hacer polling con `sandbox_status` en vez de asumir que un sandbox ya está
listo; parar los sandboxes creados al terminar (cuestan por minuto) y no borrar
sin intención explícita del usuario.

## CLI fuera de un turno

`native-code sandbox …` funciona también desde una terminal normal: si no hay
variables de capability del turno, abre el Vault hermano (`<datos>/vault`,
auto-desbloqueado por DPAPI) y lee las conexiones de
`<datos>/sandbox/providers.json` sin imprimir claves; un Vault ausente o legacy
con passphrase devuelve un error accionable. Dentro de un turno usa el socket
loopback del bridge.

## Límites conocidos

- **Escritorio gráfico**: la API REST de Instabox lo instala, arranca y comparte
  (`POST /v1/machines/{id}/desktop` y `/desktop/stream`), pero no ofrece clics ni
  teclado; eso pasa por su MCP dentro de la máquina. Por eso `computer_*` no se
  dirige a un sandbox. Compartir enlaces exige la clave personal de quien creó el
  sandbox. Verificado con un servidor simulado según su OpenAPI, no en vivo.
- Esperas de operación: crear 300 s; parar/borrar 180 s. Al expirar, consultar
  estado antes de reintentar; no hay reintentos automáticos.
- `stop` sobre un sandbox pausado devuelve `409 operation_conflict` (API).
- El borrado es asíncrono y permanente; la UI confirma con el id exacto.
- Instabox limita los sandboxes según el plan (un sandbox en el plan gratuito);
  los snapshots propios no están limitados por template salvo los internos.
- Solo Windows 10/11 en la app de escritorio; las llamadas son HTTPS directas
  del core, sin runtime local.

## Verificación

- Tests de integración con un servidor HTTP mock local que reproduce las formas
  documentadas de Instabox (cabeceras `Idempotency-Key`, operaciones asíncronas,
  fallos, paginación, snapshots `sn_…` y errores de template). No se contacta
  ningún proveedor en tests; cada test usa un Vault temporal desbloqueado y las
  operaciones HTTP resuelven la key desde ahí.
- Tests de servicio con `VaultService` temporal: guardar deja `providers.json`
  sin la key y la key en el Vault; migración idempotente desde `providers.json`
  legacy con `api_key` en claro; desconectar borra la entrada del Vault;
  re-guardar actualiza la misma entrada sin duplicados; errores accionables con
  Vault ausente/no listo/legacy con passphrase y round-trip DPAPI en Windows.
- Smoke test real (17 dic 2026, `native-dev`): crear un sandbox `native-code-smoke`
  en Instabox, `exec` (`echo` + `uname`), `upload`/`download` de un fichero de
  23 bytes, `list`, `status`, `stop`, `delete` y `list` vacío. Un solo sandbox
  creado y eliminado al terminar.
- `cargo fmt --all --check`, Clippy estricto y build `native-dev` en verde.
