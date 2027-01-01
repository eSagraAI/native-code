# Copias de seguridad y restauración (`.ncbak`)

Native Code exporta y restaura hilos, Bots, memoria, skills, artefactos y
ajustes en **un único archivo cifrado** con extensión `.ncbak`. La copia se
protege con una passphrase del usuario mediante AES-256-GCM y
PBKDF2-HMAC-SHA256, reutilizando la criptografía del vault
([`VAULT.md`](VAULT.md)).

- **Motor**: `crates/native-code-core/src/backup/` (`mod.rs`, `format.rs`,
  `collect.rs`, `restore.rs`, `tests.rs`).
- **UI**: `crates/native-code-gpui/src/settings/pages/backup.rs`
  (Settings → Backup & Restore), con el arranque aplicando restauraciones
  pendientes en `crates/native-code-gpui/src/main.rs`.
- **Acciones de operador**: `backup.inspect`, `backup.export` y
  `backup.restore` a través de `native-code app` (solo hilos con acceso de
  operador).
- **Datos**: el archivo se guarda donde el usuario elija; el estado temporal de
  una restauración vive en `<datos>/.backup-pending/` y se elimina al aplicarse
  o descartarse.

## Formato `.ncbak` (versión 1)

El archivo es un contenedor binario con esta disposición:

```text
magic (8 bytes: "NCBAK\r\n\x1a")
header_len (u32 little-endian)
header_json (header_len bytes, JSON canónico en claro)
ciphertext (AES-256-GCM de un tar.zst; el tag GCM de 16 bytes va al final)
```

Cabecera en claro (`BackupHeader`, JSON con `camelCase` y campos estrictos):

| Campo | Contenido |
| --- | --- |
| `format` | `"native-code-backup"` |
| `version` | `1`; una versión futura se rechaza con «Update Native Code» antes de descifrar |
| `cipher` | `"aes-256-gcm"` |
| `kdf` | `algorithm: "pbkdf2-hmac-sha256"`, `salt` base64 (16 bytes aleatorios) e `iterations: 600000` |
| `nonce` | base64 de 12 bytes aleatorios, **nuevo en cada exportación** |
| `createdAtMs` | fecha de creación (Unix ms) |
| `appVersion` | versión que creó la copia |
| `summary` | `threads`, `messages`, `bots`, `artifacts`, `files`, `sourceBytes` para la previsualización |
| `archiveSize` / `archiveSha256` | tamaño y SHA-256 del tar.zst comprimido (texto plano del cifrado) |
| `ciphertextSize` | tamaño del ciphertext; debe ser `archiveSize + 16` |

- **AAD**: `magic + header_len + header_json` completos. Cualquier cambio en la
  cabecera (versión, KDF, nonce, resumen, tamaños, checksum) invalida el tag
  GCM. El nonce y la sal son únicos por exportación; la clave se deriva con
  `vault::crypto::derive_kek` (PBKDF2-HMAC-SHA256, 600 000 iteraciones) y se
  zeroiza (el vault ya usa la misma derivación y AES-256-GCM).
- **Integridad**: el tag AES-256-GCM autentica cabecera + ciphertext; además se
  verifica `archiveSha256` del texto plano descifrado y el SHA-256 por archivo
  del manifiesto interior. El tamaño exacto del archivo debe coincidir con la
  cabecera: un archivo truncado o con bytes extra se rechaza limpiamente.
- **Passphrase**: mínimo 8 caracteres al crear; no se escribe en el archivo ni
  en logs y una passphrase incorrecta falla con un mensaje accionable sin
  modificar ningún dato. En las copias manuales desde Settings → Backup la
  elige el usuario y no se guarda en ningún sitio (perderla deja la copia
  ilegible). En las copias de operador (`backup.export`) la app genera una
  passphrase aleatoria fuerte (CSPRNG del sistema, 43 caracteres URL-safe) y la
  guarda cifrada en el Vault como entrada `Password` llamada
  `Native Code backup <yyyy-mm-dd HH:MM>` (con sufijo ` (2)`, ` (3)`… si se
  repite el minuto), con la ruta del archivo en las notas; recuperarla depende
  de que el Vault siga disponible.

Interior cifrado: un tar comprimido con zstd que contiene:

1. `manifest.json` (primer miembro obligatorio): `format`
   `"native-code-backup-payload"`, `version`, fecha, versión de app, resumen y
   lista de archivos (`path`, `size`, `sha256`).
2. Los archivos de datos en rutas relativas.

La extracción solo acepta entradas regulares (nada de symlinks, hardlinks,
dispositivos ni directorios), rutas relativas con `/` sin `..`, sin prefijo de
unidad ni `\`, y pertenecientes a la lista explícita de datos soportados. El
manifiesto se valida contra la cabecera autenticada (fecha, versión, resumen,
tamaños y checksums) antes de escribir nada; después se comprueba el tamaño y
SHA-256 de cada archivo extraído.

Límites de la versión 1: 512 MiB para el `.ncbak` y para el total de datos
originales, 256 MiB por archivo, 20 000 miembros; archivos que superen 512 MiB
se rechazan con un error claro.

## Qué incluye y qué queda fuera

**Incluido** (si existe en la carpeta de datos):

- `native-code.db`: hilos/sesiones y mensajes (bloques), artefactos nativos y
  sus versiones, notas, recordatorios, automatizaciones, webhooks y demás
  tablas de la app. Se copia con `VACUUM INTO`, que incluye los frames
  confirmados del WAL y produce una base autocontenida sin `-wal`/`-shm`.
- `native-code.db.gpui.sqlite3`: ajustes nativos, `workspace` (preferencias de
  UI), roster de Bots (`bot-roster`), To-dos, recibos y ledger de uso.
  También se copia con `VACUUM INTO`.
- `native-code.db.gpui.json` (metadatos legacy, si existe).
- `bots/`: `index.json` y `bots/<id>/` con `SOUL.md`, `MEMORY.md`,
  `DIARY.md`, `habits.json`, `heartbeat.json`, `memory/*.md` y
  `memory/revisions.sqlite3` (copiada como snapshot SQLite consistente).
  **Se excluye** `bots/<id>/workspace/`: es un árbol de trabajo arbitrario del
  Bot, no estado de Bot, y puede contener repositorios completos.
  Los backups de versiones anteriores pueden usar `monos/`; el export lo
  admite y restore lo migra a `bots/`.
  Los ajustes legacy (`mono-roster`, `monos`, `mono-app-receipt:*`) se
  recolectan y renombran a sus claves actuales.
- `skills-library/`: índice y skills instaladas (`index.json`, `skills/**`).
- Ajustes/preferencias: `engines.json`, `mcp-servers.json`, `images.json`,
  `remote-machines.json`, `connectors/connectors.json`, `webhooks/webhooks.db`
  (snapshot SQLite con definiciones y entregas; los secretos HMAC viven en el
  vault y no se incluyen), `backgrounds/`, `project-images/` y `generated/`
  (imágenes y fondos referenciados por la UI/los hilos).

**Excluido deliberadamente** (no entra en el archivo, ni siquiera cifrado):

- `vault/` (`vault.ncv` y backups de migración): secretos del Vault.
- `provider-accounts/`: credenciales de cuentas de proveedor.
- `external-access.json` y `mobile-access.json`: grants/tokens de acceso.
- `sandbox/`: conexiones y claves de sandboxes.
- `checkpoints/`: snapshots de rewind de archivos (grandes y específicos del
  proyecto).
- `browser/`, `computer/`, `runtimes/`, `control/`, `email/` (caché y
  adjuntos), `localstorage/` y logs/cachés efímeros.
- `bots/<id>/workspace/` (ver arriba).

Decisión sobre credenciales: los secretos del Vault, logins de proveedores y
grants de acceso **nunca** se copian. Otros ajustes que podrían contener
referencias o valores de configuración (por ejemplo `mcp-servers.json` o
`connectors.json`) sí se incluyen, pero **solo dentro del contenedor cifrado**:
el archivo `.ncbak` no contiene ningún dato de la app en claro, y los ajustes
incluidos se cifran con la misma passphrase que el resto. Restaurar una copia
no toca `vault/`, `provider-accounts/` ni las credenciales locales.

## API de core

```rust
use native_code_core::backup;

let report = backup::export(data_dir, destination, passphrase)?;
let report = backup::export_with_vault(data_dir, destination, &vault)?; // passphrase generada y guardada en el Vault
let info = backup::inspect(&destination)?; // fecha, hilos, mensajes, Bots, artefactos, tamaño
backup::restore(data_dir, &destination, passphrase)?; // swap inmediato (offline/tests)

let staged = backup::stage_restore(data_dir, &destination, passphrase)?;
let pending = backup::pending_restore(data_dir)?; // Some(BackupInfo) si hay una restauración esperando
backup::apply_pending_restore(data_dir)?; // la aplica al arrancar; Ok(None) si no había
backup::discard_pending_restore(data_dir)?; // descarta la pendiente sin tocar datos vivos
```

- `export(data_dir, destination, passphrase)` — recolecta la carpeta de datos,
  empaqueta, cifra y escribe `destination` de forma atómica (temporal en la
  misma carpeta + `sync_all` + rename). Devuelve `ExportReport { info, bytes }`.
- `export_with_vault(data_dir, destination, &vault)` — genera la passphrase con
  el CSPRNG del sistema, la guarda en el Vault (entrada `Password`, nombre
  `Native Code backup <yyyy-mm-dd HH:MM>`, ruta del archivo en notas) y exporta
  con ella. Devuelve `VaultExportReport { path, bytes, vault_entry }`; la
  passphrase nunca forma parte del resultado. Si el Vault no está listo
  (sin inicializar, bloqueado o con migración legacy pendiente) falla cerrado
  con `VAULT_UNAVAILABLE_MESSAGE`/`vault_not_ready_error()` sin escribir ni el
  archivo ni la entrada. Si el export falla después de guardar la entrada, esa
  entrada se borra.
- `inspect(path)` — lee y valida la cabecera clara y devuelve `BackupInfo`
  (`path`, `fileBytes`, `version`, `createdAtMs`, `appVersion`, `summary`). No
  necesita passphrase ni descifra; por eso el resumen de la cabecera es una
  previsualización y la autenticación real del resumen ocurre en
  `restore`/`stage_restore` (se compara con el manifiesto autenticado).
- `restore(data_dir, archive, passphrase)` — restaura inmediatamente con el
  mismo swap transaccional que usa la restauración diferida. Si los archivos
  están bloqueados (por ejemplo la app abierta en Windows), falla sin dañar
  datos y explica la causa.
- `stage_restore`, `apply_pending_restore`, `pending_restore`,
  `discard_pending_restore` — flujo usado por la UI y las acciones de operador.

### Restauración atómica y recuperación

1. **Verificación y staging**: se valida versión/formato, se descifra y se
   extrae en `<datos>/.backup-pending/staged/`, comprobando manifiesto, tamaño
   y SHA-256 de cada archivo. Si algo falla (passphrase incorrecta, archivo
   corrupto/truncado, versión futura), se borra el staging y los datos vivos no
   se tocan.
2. **Marcador pendiente**: se escribe `.backup-pending/pending.json` solo tras
   verificar todo el staging. Mientras está pendiente, los datos vivos siguen
   intactos.
3. **Swap con rollback (journal)**: al aplicar, se escribe
   `.backup-pending/journal.json` con los objetivos gestionados y si existían;
   los elementos actuales se mueven a `.backup-pending/rollback/`, luego se
   mueven los del staging a su sitio. Si cualquier movimiento falla, se
   deshace todo (se restauran los originales desde rollback y se eliminan los
   nuevos) y se devuelve un error; los datos previos quedan como estaban. Si el
   propio rollback falla, el journal y el rollback se conservan para que el
   siguiente arranque reintente la recuperación.
4. **Commit**: tras mover todo, se elimina primero `pending.json` y después el
   directorio de trabajo. Un fallo entre medias deja como mucho un directorio
   desechable, nunca una restauración aplicada a medias.
5. **Recuperación de un swap interrumpido**: si al arrancar existe
   `journal.json`, `apply_pending_restore` revierte desde rollback los
   originales y elimina los elementos nuevos que se hubieran movido, deja los
   datos previos intactos y devuelve un error explicativo.

Objetivos gestionados por el swap: las dos bases SQLite y sus `-wal`/`-shm`
(se eliminan los WAL antiguos al restaurar), `native-code.db.gpui.json`,
`bots/`, `skills-library/`, `backgrounds/`, `project-images/`, `generated/`,
`engines.json`, `mcp-servers.json`, `images.json`, `remote-machines.json`,
`connectors/connectors.json`, `webhooks/webhooks.db` y sus `-wal`/`-shm`.
Cualquier cosa fuera de esa lista (incluido `vault/` y las credenciales) no se
toca. Los elementos gestionados que no existan en la copia se eliminan (por
ejemplo Bots o ajustes creados después); la restauración **sustituye** el
conjunto gestionado, no lo fusiona.

Por qué la UI no aplica el swap en caliente: la app mantiene abiertas sus
conexiones SQLite y en Windows no se pueden reemplazar los archivos mientras
tanto. La UI verifica y deja la restauración pendiente; el siguiente arranque
la aplica antes de abrir el store (`apply_pending_restore` en `main.rs`). En
macOS/Linux ocurre lo mismo por consistencia: nunca se mezcla una base abierta
con archivos reemplazados por debajo.

## Settings → Backup & Restore

- **Crear copia**: botón *Create backup…* abre un diálogo con passphrase y
  confirmación (ambos campos enmascarados, `set_secret(true)`, excluidos de
  accesibilidad y limpiados al cerrar o terminar). Valida longitud mínima (8)
  y coincidencia; después abre el diálogo nativo de guardar con el nombre
  sugerido `native-code-backup-YYYYMMDD-HHMMSS.ncbak`. El progreso se muestra
  en el diálogo y en la página; el éxito indica ruta y tamaño.
- **Restaurar**: *Choose file…* abre el selector nativo de archivos,
  inspecciona la cabecera y muestra una previsualización con fecha, tamaño,
  hilos, mensajes, Bots, artefactos, archivos y versión de app. Un aviso visible
  (`Role::Alert`) explica que la restauración **sustituye** todos los datos
  actuales y que los secretos del Vault quedan fuera. La passphrase se pide tras
  la previsualización; *Restore and replace* verifica y prepara la restauración.
  Una passphrase incorrecta deja la previsualización abierta para reintentar y
  no cambia nada.
- **Pendiente**: si hay una restauración preparada, aparece un banner con
  *Restart now* (reinicia la app) y *Discard restore* (descarta el staging).
- **Estados**: banner de éxito/error (`backup-notice`), fila de progreso
  (`backup-progress`) y errores dentro del diálogo (`backup-export-error`).
  Todos los trabajos de cifrado, snapshot y staging corren en el executor de
  fondo. La página usa solo la paleta monocroma (`content(alpha)`) con los
  colores semánticos de estado para error/aviso; botones e inputs son
  enfocables y tienen nombre accesible.

## Acciones de operador (pruebas y automatización)

Disponibles en el puente de la app (`native-code app ACTION --json ...` y MCP
`app`) solo desde hilos con `/operator` habilitado:

- `backup.inspect {path}` — devuelve `BackupInfo` sin passphrase; permitido
  también con política de solo lectura.
- `backup.export {path}` — exporta la carpeta de datos de la app a `path`
  (absoluto) con la passphrase que genera la app y guarda en el Vault
  (`Settings → Vault`). Devuelve solo `{path, bytes, vaultEntry}`; nunca la
  passphrase. Exige un Vault inicializado, desbloqueado y sin migración legacy
  pendiente: si no está listo falla con un error accionable que apunta a
  `Settings → Vault` y `Settings → Backup` y no exporta nada. Pasar un campo
  `passphrase` se rechaza sin repetir su valor (no se ignora en silencio).
- `backup.restore {path, passphrase}` — verifica y **prepara** la restauración
  (`{staged:true, requiresRestart:true, info}`); se aplica en el siguiente
  arranque, igual que en la UI. Para copias creadas por `backup.export`, la
  passphrase es la de la entrada del Vault indicada en `vaultEntry`; `restore`
  no la lee del Vault automáticamente.

Validación: rutas absolutas no vacías (≤4096 bytes), campos desconocidos
rechazados; `backup.restore` exige una passphrase de 8–1024 caracteres y
`backup.export` rechaza cualquier `passphrase`. Los Bots no pueden invocar
estas acciones (su despacho no las implementa).

## Límites declarados

- No hay copias incrementales, automáticas ni en la nube: una exportación es
  una instantánea completa.
- `bots/<id>/workspace`, checkpoints, correo y perfiles de navegador/computer
  no se copian; una restauración no los restaura ni los modifica.
- Los secretos del Vault y las credenciales de proveedor no se copian; tras
  restaurar en otra máquina/usuario habrá que volver a añadirlos. Los ajustes
  que los referencian (p. ej. `vault:<entrada>`) se restauran tal cual.
- La restauración inmediata (`backup::restore`) falla limpiamente si la app
  tiene abiertas las bases; la UI y `backup.restore` usan staging + reinicio.
- La passphrase manual no se puede recuperar; perderla deja la copia ilegible.
  Las passphrases generadas por `backup.export` viven en el Vault: sin el Vault
  (o sin su desbloqueo en otro equipo) tampoco se pueden recuperar. Restaurar
  una copia de `backup.export` exige leer antes la entrada del Vault nombrada
  por `vaultEntry`; `backup.restore` no la busca solo.
- La cabecera clara de `inspect` no está autenticada hasta que se descifra en
  la restauración; no se debe confiar en el resumen de un archivo no verificado
  más allá de la previsualización.
- El contenedor se limita a 512 MiB; carpetas de datos mayores deben excluir
  `generated/`, `backgrounds/` o `project-images/` manualmente o esperar a una
  versión con límites configurables.
- `--native-code-db RUTA` con un nombre de base distinto de `native-code.db`
  no está soportado por el layout de backup (usa el layout estándar de la
  carpeta de datos).
