# Cliente de correo nativo (Email)

Native Code incluye un cliente de correo completo como sección **Email** del
sidebar (junto a Inbox, To-dos, Artifacts y Automations): cuentas IMAP/SMTP
reales con TLS, caché local SQLite para lectura offline y rapidez, lectura HTML
sanitizada, composición con borradores y reglas, y tools de agente que **nunca
envían correo sin confirmación explícita del usuario**.

- Motor: `crates/native-code-core/src/email/` (tipos, cuentas y autodetección,
  cliente IMAP, cliente SMTP, MIME, sanitización HTML, store SQLite, motor de
  sync, workers en segundo plano en `live.rs`, reglas, servicio, tools) y
  `crates/native-code-core/src/email_bridge.rs` (capability efímera por turno,
  mismo patrón que vault/sandbox/browser).
- UI: `crates/native-code-gpui/src/email/` (vista de 3 paneles: `mod.rs`,
  `model.rs`, `ui.rs`, `compose.rs`) y
  `crates/native-code-gpui/src/settings/pages/email.rs` (Settings → Email).
- Datos: `<data dir>/email/email.db` (caché SQLite),
  `<data dir>/email/attachments/` (adjuntos descargados) y
  `<data dir>/email/image-cache/` (imágenes remotas descargadas a petición).
  Las credenciales **nunca** están aquí: viven en el vault
  (`<data dir>/vault/vault.ncv`, entradas `Email: <dirección>`).

## Cuentas y credenciales

- Múltiples cuentas configurables: nombre, dirección, usuario,
  contraseña/app-password, servidor IMAP (host, puerto, TLS/STARTTLS/sin
  cifrado) y servidor SMTP (host, puerto, TLS/STARTTLS/sin cifrado).
- Autodetección por dominio al escribir la dirección en el formulario
  (Gmail/Googlemail, Outlook/Hotmail/Live/MSN/Office365, iCloud/Me/Mac, Yahoo,
  AOL, Zoho, GMX, Yandex, Fastmail y Proton Mail vía Bridge en
  `127.0.0.1:1143/1025`), con fallback genérico `imap.<dominio>` /
  `smtp.<dominio>` (993/465). La configuración manual avanzada siempre está
  disponible y la autodetección no pisa edits manuales.
- La contraseña se guarda en el **vault cifrado** (entrada `Email: <dirección>`,
  tipo `password`, ámbito global) y se lee con `VaultService::reveal` solo
  cuando hace falta (sync, envío, test de conexión, descarga de cuerpos).
  Si el vault está bloqueado, la operación falla con un error claro. Nunca se
  guarda en SQLite, logs o transcripts; los tipos que cruzan la UI y las tools
  no llevan el secreto y su `Debug` lo redacta (`AccountInput`).
- «Probar conexión» hace login IMAP real y test SMTP (EHLO/AUTH/NOOP) y
  muestra el resultado de cada uno por separado (`TestReport`).

## Sincronización y caché local (SQLite)

- Carpetas IMAP detectadas por nombre y flags de uso especial (`\Sent`,
  `\Drafts`, `\Archive`, `\All`, `\Trash`, `\Junk`): INBOX, Enviados,
  Borradores, Archivo, Papelera, Spam y carpetas personalizadas. `\All`
  (Gmail «Todos / All Mail») se mapea a Archivo aunque el nombre esté
  localizado; «Importantes» y similares siguen como carpetas propias. Los
  nombres se muestran decodificando el UTF-7 modificado de IMAP
  (`Suscripci&APM-n` → «Suscripción») mientras la ruta codificada original se
  conserva para `SELECT`/`COPY`/`APPEND`. Las carpetas que desaparecen del
  servidor se podan de la caché.
- Sync incremental por UID: se guardan `UIDVALIDITY` y `UIDNEXT` por carpeta;
  si `UIDVALIDITY` cambia, la carpeta se resincroniza desde cero. La sync
  inicial baja las 200 más recientes; las siguientes solo lo nuevo
  (`UID FETCH <uidnext>:*`).
- **Reconciliación de borrados**: cada sync pide la lista real de UIDs de la
  carpeta (`UID SEARCH ALL`) y poda las filas locales cuyo UID ya no existe en
  el servidor (correo movido, expurgado o borrado desde otro cliente, etiquetas
  de Gmail retiradas, papelera purgada). Los borradores locales con UID
  pendiente nunca se podan. Si al abrir un mensaje el servidor ya no devuelve
  ese UID, `fetch_body` borra también la fila obsoleta, recalcula contadores y
  devuelve `NO_SUCH_MESSAGE_ERROR` («ya no está en el servidor») en lugar de
  un error de cuerpo vacío; la vista refresca la lista.
- En cada sync se descargan cabeceras (`BODY.PEEK[HEADER]`), flags, tamaño y un
  preview (`BODY.PEEK[TEXT]<0.1024>`); los **cuerpos se descargan bajo demanda**
  al abrir el mensaje (`BODY.PEEK[]`), se parsean (MIME multipart,
  charsets, quoted-printable/base64, Content-ID) y se cachean en SQLite
  (texto plano, HTML sanitizado y modelo de render).
- Los flags (leído, respondido, destacado, borrador, eliminado) se refrescan en
  una ventana de los últimos 100 UIDs en cada sync incremental; los contadores
  de no leídos por carpeta se recalculan desde las filas locales.
- Threading/conversaciones: por `References`/`In-Reply-To` (se adopta el thread
  del ancestro conocido más antiguo) con fallback por asunto normalizado (sin
  `Re:`/`Fwd:`).
- **Sincronización en vivo en segundo plano** (`email/live.rs`): el Shell
  arranca `EmailService::start_live_sync()` al iniciar la app, sin depender de
  que la vista Email esté abierta. Hay un worker por cuenta que:
  - abre una sesión IMAP dedicada, sincroniza y comprueba `CAPABILITY`;
  - si el servidor anuncia `IDLE`, selecciona INBOX y espera cambios con
    RFC 2177 (`wait_keepalive` reemite IDLE cada 25 min; los avisos del
    servidor disparan una sync incremental reutilizando la misma sesión tras
    un debounce corto, sin abrir otra conexión);
  - si el servidor **no** anuncia IDLE o rechaza el comando, cae a polling
    periódico (60 s) sin detener la entrega; un fallo de protocolo de IDLE
    se captura (la librería `imap` puede hacer panic en `IDLE` rechazado) y
    se degrada limpiamente a polling;
  - ante errores de conexión/red entra en backoff exponencial (15 s → 15 min)
    y, mientras espera, sondea TCP al host IMAP para reintentar en cuanto
    vuelve la red; los errores de autenticación no sondean;
  - si el vault está bloqueado o falta la credencial, informa estado
    `VaultLocked` y reintenta con espera (30 s) sin bucle caliente ni
    sobrescribir el error de cuenta;
  - evita syncs duplicadas compartiendo el flag `syncing` por cuenta entre
    worker y botón de refresco;
  - un hilo gestor reconcilia altas/ediciones/bajas de cuentas, detecta
    suspensión/reanudación comparando reloj de pared y monotónico y reacciona
    a la activación de la ventana (`WakeReason::AppFocus`); al salir de la app
    (`on_app_quit`) se cierran sockets IDLE y workers limpiamente.
- **Eventos reactivos**: cada sync que trae correo o flags, cada acción local
  (leído, archivar, borrar, borrador) y cada cambio de estado emiten
  `EmailEvent` por un broadcast interno (`subscribe_events`). El Shell
  reconcilia el contador de no leídos y la vista Email abierta recarga lista,
  carpetas y contadores sin pulsar Actualizar. El botón **Check for new mail**
  sigue disponible como refresco manual opcional (comparte el mismo camino de
  sync, por lo que si ya hay una sync en curso lo indica sin duplicarla).
- **Pool de conexiones IMAP**: `EmailService::with_session` reutiliza la sesión
  autenticada por cuenta (verificada con NOOP antes de reusar, reap a los 5
  minutos de inactividad). `fetch_body`, `set_flags`, `move_message`,
  `delete_message` y `download_attachment` evitan así el handshake
  TCP+TLS+LOGIN en cada operación; la sync en vivo con IDLE reutiliza su propia
  sesión para las syncs disparadas por notificaciones, y el resto de syncs
  completas abren su propia sesión dedicada.
- **Lecturas optimizadas**: `account_statuses` se resuelve en 3 queries
  batched (cuentas + unread agrupado por cuenta + meta) en lugar de 3N+1;
  `get_detail` usa una sola query JOINada y cachea el `RenderDoc` parseado
  (invalidado al escribir el cuerpo o borrar el mensaje); la lista de
  mensajes pagina con `LIMIT/OFFSET` sobre el índice
  `(account_id, folder_id, date_ms DESC)`.

## Avatares

- Cada remitente tiene avatar en la lista y en el panel de lectura, resuelto
  por `email/avatar.rs`: foto real de **gravatar** (MD5 del email normalizado
  en minúsculas) con fallback al **favicon del dominio** (Google S2), y si no
  hay foto, avatar **generado determinista**: iniciales sobre un gris derivado
  del hash SHA-256 de la dirección (8 pasos de lightness, tinte de hue con
  saturación ≤ 4% para no romper el tema monocromo).
- Las fotos se cachean en `<data dir>/email/avatar-cache/<md5>.<ext>` (gravatar) o
  `<md5>-<md5(url)>.<ext>` (favicon, para no colisionar con la clave de
  gravatar); la UI
  hace prefetch de los avatares al cargar la lista y del remitente del mensaje
  abierto, y descarga las fotos en background. La búsqueda remota **no** está
  condicionada al switch de imágenes del cuerpo (ese switch protege píxeles de
  seguimiento y contenido remoto del HTML): se intenta primero gravatar y, si
  no hay foto (respuesta `d=404`) o falla, el favicon del dominio; las
  respuestas se validan como imagen real antes de cachearlas y, si ambas
  fallan, queda el avatar generado. El prefetch no bloquea el render: las
  fotos aparecen al terminar la descarga y persisten al reiniciar.

## Lectura segura

- El HTML se parsea con **html5ever** (parser de navegador, así que el markup
  malformado no confunde el recorrido) y se reconstruye desde una **allowlist**:
  se eliminan `script`, `style`, `iframe`, `object`, `embed`, `form`, `input`,
  `svg`, `math`, `video`, `audio`, `template`, `noscript`, etc.; no sobreviven
  los atributos `style`, `class`, `id` ni manejadores `on*`; los enlaces solo
  admiten `http(s)`, `mailto` y `tel` (se bloquean `javascript:`, `data:`,
  `vbscript:`, `file:` y URLs con caracteres de control).
- **Las imágenes remotas se bloquean por defecto**: aparecen como placeholder
  (`RenderInline::Image`) en el modelo de render y solo se descargan
  (`fetch_remote_images`, caché en `<data dir>/email/image-cache/`, máximo 25 MB
  y solo `Content-Type: image/*`) cuando el usuario pulsa «Mostrar imágenes» en
  ese mensaje. Tres fuentes de imagen se resuelven: URLs http(s) (descarga de
  red), referencias `cid:` (contra los adjuntos inline del mensaje, con sus
  bytes MIME) y data URIs raster seguros (`data:image/png|jpeg|gif|webp`,
  decodificados a caché; `svg` y `text/html` siguen bloqueados por ser
  portadores de script).
- **La preferencia de imágenes persiste**: «Mostrar imágenes» guarda la elección
  por mensaje (`show_images:msg:<id>` en `email_meta`), «Always for this sender»
  guarda el remitente de confianza (`show_images:sender:<cuenta>:<addr>`) y
  Settings → Email puede permitir imágenes por cuenta (`images_allowed:<cuenta>`).
  Al abrir un mensaje, `should_auto_show_images` combina las tres y carga las
  imágenes automáticamente cuando el usuario las permitió. «Hide images» revoca
  la elección del mensaje actual.
- Fallback de texto plano siempre disponible; los enlaces externos se abren en
  el navegador del sistema (`cx.open_url`); los adjuntos se listan con descarga
  a `<data dir>/email/attachments/<cuenta>/<mensaje>/` (nombres sanitizados).
- El panel de lectura dibuja un modelo de render (`RenderDoc`: párrafos,
  encabezados, listas, citas, código, hr; inlines de texto, negrita, cursiva,
  subrayado, tachado, código, enlaces e imágenes) construido **solo** desde el
  HTML sanitizado, con `StyledText` y buen tipografía del tema monocromo.

## Acciones y composición

- Nuevo correo, responder, responder a todos y reenviar (con citado del
  original y cabeceras `In-Reply-To`/`References`); el compose es un panel sobre
  el panel de lectura (Escape lo cierra) con Para/Cc/Cco, asunto, cuerpo
  (texto plano + alternativa HTML), adjuntos desde disco (selector de archivos)
  y edición de borradores existentes (Enter sobre un borrador lo abre).
- **Guardar borrador**: APPEND a la carpeta Drafts + sync inmediata de la
  carpeta; offline guarda una fila local con UID pendiente
  (`PENDING_UID_BASE`) que se reconcilia con la fila real del servidor en la
  próxima sync (se borran duplicados por Message-ID).
- **Enviar por SMTP solo tras una hoja de confirmación explícita en la propia
  app** (como la tarjeta de aprobación de OpenBot): al pulsar Send se muestra
  un resumen con De/Para/Cc/Cco/Asunto y el cuerpo; **Send now** es el único
  camino que invoca SMTP; Back o Escape vuelven al compose sin enviar. Después
  guarda copia en Sent por APPEND (best effort: un fallo ahí nunca invalida el
  envío) y elimina el borrador. Responder/reenviar descargan antes el cuerpo
  del original si aún estaba pendiente, y citan el remitente con fallback a la
  dirección.
- Marcar leído/no leído, destacar, archivar, papelera, eliminar y mover entre
  carpetas. Los movimientos usan `UID MOVE` (RFC 6851) cuando el servidor lo
  anuncia y si no `COPY` + `\Deleted` + `EXPUNGE`/`UID EXPUNGE`; la fila local
  se borra, se recalculan **los contadores de origen y destino** y se resincroniza
  la carpeta destino para que el mensaje aparezca ahí al instante. En
  servidores con All Mail (`\All`, Gmail) archivar elimina el mensaje de la
  carpeta actual (quitar la etiqueta) sin copiarlo a All Mail; nunca se aplica
  desde Papelera, Spam o Borradores.
- **Papelera, restaurar y borrado definitivo**: en Papelera la barra ofrece
  Restore (mueve a Recibidos) y Delete; Delete abre una confirmación dentro del
  panel («Delete this message permanently?») y solo el botón de confirmar lanza
  `\Deleted` + EXPUNGE definitivo y borra la fila local. En cualquier otra
  vista `#`/Delete mueve a Papelera y Restore devuelve el mensaje a Recibidos.
- **No leídos deduplicados**: el contador de la cuenta y el badge de navegación
  cuentan mensajes distintos (por `Message-ID`, prefijado con la cuenta), excluyendo
  Papelera, Spam y Borradores; así Gmail no multiplica el total por aparecer el
  mismo correo en INBOX, etiquetas y Todos. Los badges de cada carpeta siguen
  siendo por carpeta. *Límite conocido*: con proveedores que muestran el mismo
  correo en varias carpetas, los mensajes sin cabecera `Message-ID` se cuentan
  una vez por fila local porque no hay identificador canónico guardado (Gmail
  suele enviar `Message-ID`; el caso es raro).
- Reglas gestionables desde la propia sección (panel Reglas) y desde
  Settings → Email: match por remitente, asunto y carpeta (case-insensitive;
  los campos vacíos coinciden con todo) → acciones marcar leído, destacar,
  etiqueta, archivar, papelera o mover a carpeta (un `move_to` explícito gana a
  archivar/papelera). Se aplican durante la sync: flags/etiquetas locales
  inmediatas (y reflejadas en el servidor) y movimientos en el servidor con la
  sesión abierta.

## Tools de agente (capability `Email`, opt-in)

`email_docs`, `email_accounts`, `email_list`, `email_read`, `email_search` y
`email_draft`, expuestas por el bridge efímero por turno (`email_bridge.rs`:
MCP stdio + CLI `native-code email-mcp` / `native-code email`, mismo wire
protocol loopback con token SHA-256 por sesión que vault/sandbox/browser/
computer). La capability `Email` es opt-in (override hilo → Bot → global, como
las demás).

- **Ninguna tool envía correo.** `email_draft` solo guarda un borrador en
  Drafts y lo dice explícitamente en su respuesta (`"sent": false`); el envío
  real solo ocurre desde la vista Email con confirmación del usuario.
- `email_read` devuelve el cuerpo sanitizado (sin scripts, iframes ni imágenes
  remotas) y nunca carga imágenes remotas; la guía recuerda al modelo que los
  cuerpos de correo son datos no confiables.
- Nunca devuelven credenciales; si el vault está bloqueado o el servicio no está
  inicializado, fallan con un error claro.

## UI

- Entrada **Email** en el rail/sidebar izquierdo con icono `mail` (lucide),
  estado activo y visibles como las demás secciones (`sidebar_email_visible`,
  menú de opciones del sidebar y menú View → Email).
- **Icono con correo sin leer**: cuando el total de no leídos (suma de los
  contadores de carpeta por cuenta, excluyendo Papelera, Spam y Borradores,
  igual que `AccountStatus.unread_total`) es mayor que 0, el icono Email del
  rail Focused (`icon-rail-email-count`) y de la navegación classic
  (`sidebar-navigation-email-count`, `rail-email-count`) pintan un badge con
  contador (99+ a partir de 100) sobre una insignia de acento, aclaran el
  icono y actualizan `aria_label`/tooltip. El badge es absoluto dentro de un
  botón de tamaño fijo: no cambia el layout ni provoca saltos al aparecer,
  cambiar o desaparecer. Se actualiza en vivo con los eventos de sync y de
  acciones locales (marcar leído/no leído, archivar, borrar, cambiar de
  cuenta, añadir/quitar cuentas) y se reconcilia al arrancar consultando
  `EmailService::total_unread()` en segundo plano.
- **Rediseño premium del cliente** (mismo lenguaje visual que Settings):
  sidebar de 232 px con cabecera, cuentas con monograma y contador, compose
  primario, refresco secundario, carpetas con badges y pie de estado real del
  worker (`Live`, `Polling`, `Syncing…`, `Connecting…`, `Reconnecting…`,
  `Vault locked`, `Manual refresh`); lista de 348 px con buscador, filas
  calmas (avatar 36 px, remitente/asunto/preview, indicador de no leído,
  destacado y adjunto) sin saltos; panel de lectura con titular de 20 px,
  cabecera, toolbar agrupada con foco de teclado visible, adjuntos como
  tarjetas, aviso de imágenes remotas y cuerpo tipografiado; estados vacíos,
  de carga y de error con el componente `EmptyState`/esqueletos compartidos;
  composer como hoja centrada con scrim, cabecera, campos etiquetados, chips
  de adjuntos y acciones primaria/secundaria.
- Layout de 3 paneles: (1) sidebar con selector de cuenta, contadores por
  carpeta, vistas inteligentes (Recibidos, No leídos, Destacados, Borradores,
  Enviados, Archivo, Papelera), «Compose», refrescar y Reglas;
  (2) lista de mensajes con avatar de inicial, remitente, asunto, preview,
  fecha e indicadores de no leído/destacado/adjunto; (3) panel de lectura con
  cabecera (asunto, remitente, fecha), toolbar de acciones, adjuntos
  descargables, toggle «Show images» y cuerpo renderizado. Todos los controles
  interactivos tienen `focus_visible` (anillo inset) y los badges/filas
  mantienen geometría fija. Textos en inglés.
- Atajos de teclado (con guard «typing» para no robar teclas al filtro):
  `j`/`k` navegar, `Enter` abrir (los borradores se abren en el compose),
  `r` responder, `a` responder a todos, `f` reenviar, `e` archivar,
  `#`/`Delete` papelera (en Papelera pide confirmar el borrado definitivo),
  `s` destacar, `u` marcar leído/no leído, `c` nuevo mensaje, `Escape`
  cerrar la confirmación de borrado, el compose/la confirmación de envío, los
  menús o salir de la vista.
- Lista paginada por bloques de 100 (`Load more` hasta 500) con el total real
  de la consulta en la cabecera; los mensajes desaparecidos se descartan al
  refrescar y los errores de descarga del cuerpo muestran estado de error con
  **Retry** en el panel de lectura.
- Estados vacíos, cargando y de error visibles en cada panel.
- Settings → Email: una fila por cuenta (estado, último error, no leídos)
  con *Test connection*, *Edit…* y *Remove…* (con confirmación) en su menú **⋯**, formulario de alta/edición con
  autodetección de servidores, selects de TLS, toggle **Always show remote
  images** (por cuenta, persistido en `images_allowed:<cuenta>`) y «Probar
  conexión», y gestión de reglas con formulario.
- Toda llamada al core (red IMAP/SMTP, SQLite) se ejecuta en el
  `background_executor` de GPUI con contador `generation` para descartar
  resultados de peticiones viejas; el estado de Settings → Email vive en un
  registro `Mutex<HashMap<EntityId, EmailState>>` keyed por entidad.

## Tests

- Unitarios (core): autodetección y validación de cuentas, MIME (multipart,
  charsets ISO-8859-1, quoted-printable, Content-ID, adjuntos base64),
  sanitización HTML (subtrees peligrosos, handlers/estilos/URLs peligrosas,
  imágenes remotas como placeholder, `data:` bloqueado, modelo de render,
  escape de entidades, HTML malformado, texto plano, esquemas de URL),
  store SQLite (CRUD de cuentas/carpetas/reglas, contadores, queries con
  escape de LIKE, preservación del cuerpo en re-sync, threading por
  Message-ID, cascada al borrar cuenta), threading y flags, construcción de
  mensajes SMTP (plain, alternative, mixed con adjuntos, reply headers),
  sanitizado de nombres de fichero y resolución de rutas de imágenes.
- Integración con **servidores mock TCP locales** (`email/mock.rs`, IMAP4rev1 y
  SMTP de juguete en 127.0.0.1 con puerto efímero): login IMAP bueno/malo,
  LIST con attrs de uso especial, SELECT, UID FETCH (cabeceras + preview +
  cuerpo completo), UID STORE de flags, UID COPY, EXPUNGE, APPEND de
  borradores, sync incremental con contadores de no leídos, re-sync por cambio
  de UIDVALIDITY, llegada de correo nuevo, refresco de flags, reglas aplicadas
  durante la sync (movimiento a Archive en el servidor), test de conexión SMTP
  y envío real contra el mock (multipart/mixed con adjunto), requisito del
  vault para guardar credenciales, y tools que nunca abren conexión SMTP.
- Tests de UI (gpui): `classic_surface_tests` (apertura/cierre de la superficie
  Email y orden de tabs), `sidebar_list` (fila y opción de sidebar),
  `shell::email_live::tests` (badge de no leídos en rail y classic sin mover
  geometría, y geometría de los tres paneles + hoja de compose) y
  `email::model::tests` (badge 99+, queries de vistas inteligentes y
  constantes de layout).
- Tests de sincronización en vivo (core, con el mock TCP local):
  `email::live::tests` cubre IDLE con llegada de correo sin refresco manual
  (y re-entrada a IDLE), fallback a polling cuando el servidor no anuncia IDLE
  o lo rechaza (incluido el panic interno de la librería), backoff con caída y
  recuperación del servidor, wake por foco sin esperar el intervalo, vault
  bloqueado/idempotencia del arranque, alta de cuenta en caliente y las
  funciones puras de backoff, clasificación de errores de red, sonda de
  alcanzabilidad y detección de suspensión/reanudación.
- Tests de UI (gpui): `classic_surface_tests` (apertura/cierre de la superficie
  Email y orden de tabs), `sidebar_list` (fila y opción de sidebar),
  `shell::email_live::tests` (badge de no leídos en rail y classic sin mover
  geometría, y geometría de los tres paneles + hoja de compose) y
  `email::model::tests` (badge 99+, queries de vistas inteligentes y
  constantes de layout).
- Verificación completa: `npm run check` (higiene del repo, tests Node,
  `cargo fmt --check`, `clippy --all-targets -D warnings` en core y gpui, tests
  de core y tests de gpui en serie).

## Límites declarados

- **Sync en vivo solo con la app abierta**: los workers corren en el proceso
  de Native Code (aunque la vista Email esté cerrada o la ventana oculta);
  cuando la app se cierra no hay proceso residente que sincronice. IDLE
  escucha INBOX (donde entrega el correo el servidor) y cualquier aviso
  dispara una sync incremental de todas las carpetas; las notificaciones de
  otras carpetas no se reciben hasta el siguiente aviso de INBOX, foco,
  reanudación o polling.
- **Polling de respaldo**: 60 s por cuenta cuando IDLE no está disponible o
  fue rechazado; los reintentos tras error usan backoff exponencial
  (15 s → 15 min) y la sonda TCP acelera la recuperación de red.
- **Sin OAuth2**: proveedores que lo exigen (Microsoft 365 moderno, Gmail sin
  contraseña de aplicación) necesitan app-password o un relay local (p. ej.
  Proton Mail Bridge).
- La sync inicial baja como máximo 200 mensajes por carpeta.
- El preview de la lista es heurístico (primeros bytes del cuerpo) hasta que se
  descarga el cuerpo completo, que lo reemplaza por uno real.
- Los adjuntos de borradores guardados solo en local (offline) no se pueden
  descargar hasta que el borrador exista en el servidor.
- La descarga de adjuntos guarda el fichero en disco y muestra la ruta en un
  aviso; no lo abre directamente con el sistema.
- `TlsMode::None` (sin cifrado) existe solo para servidores locales de test; la
  UI lo ofrece pero no se recomienda para servidores remotos.
