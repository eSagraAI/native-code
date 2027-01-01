# Privacidad

Native Code no tiene telemetría automática: **nada sale de tu máquina por su
cuenta**. No hay pings en segundo plano, ni subida de uso, ni informes de crash
automáticos. Lo único que puede salir de la app son el **feedback** y los
**informes de crash** que tú decides enviar pulsando **Send** / **Send report**.

## Resumen rápido

| Qué | Cuándo se envía | Qué incluye | Por defecto |
| --- | --- | --- | --- |
| Uso, cuota y coste | Nunca | — (todo local en tu base de datos) | Local |
| Feedback | Solo al pulsar **Send** | Mensaje, contacto opcional, versión, SO/arquitectura, install id, marca de tiempo | Manual |
| Informe de crash | Solo con *Voluntary reports* activado **y** al pulsar **Send report** | Nota opcional, campos de crash editables (mensaje, ubicación, backtrace, cola de log), versión, SO/arquitectura, install id, marca de tiempo | Desactivado |
| Analítica web (`*.zeryn.pro`) | Al visitar la web | Umami autoalojado, sin cookies, solo agregados | Web |
| Cuenta opcional (OIDC) | Solo al pulsar **Sign in** | Intercambio OIDC con el IdP configurado (código, PKCE, client id); identidad del IdP | Desactivado: local por defecto |

## Cuenta opcional de Native Code (OIDC)

- **Local por defecto.** Native Code no requiere ninguna cuenta. El primer
  arranque ofrece **Sign in** o **Continue in local**; las funciones locales
  nunca dependen de una cuenta.
- **Solo al pulsar Sign in** se abre tu navegador con la página del proveedor
  de identidad autoalojado (Zitadel; ofrece Google y GitHub). La app recibe el
  código por `127.0.0.1:17843` con PKCE S256 y `state`/`nonce`, y lo canjea en
  el endpoint de tokens del IdP. Si el perfil del ID token está incompleto,
  consulta el endpoint `userinfo` con el nuevo token de acceso. La identidad
  (sub, email, nombre, foto) viene del IdP.
- **Qué se guarda y dónde.** Los tokens de acceso y refresco, su caducidad y
  el perfil se guardan **solo** en la entrada cifrada `Native Code account`
  del Vault (DPAPI, keyring del sistema o passphrase maestra del Vault). Nunca
  hay un archivo en texto plano, ni tokens en logs, transcripciones o informes
  de crash.
- **Qué no se envía.** Chats, archivos, proyectos, proveedores, uso/coste,
  ajustes, secretos del Vault ni logs. Iniciar sesión no sube nada de eso y no
  hay telemetría automática. La validación opcional contra el relay
  (`/v1/me`) solo ocurre si se invoca explícitamente, nunca en el arranque.
- **Refresco y cierre.** Sin sesión, el arranque no hace red. Con sesión solo
  se refresca el token en segundo plano cuando está cerca de caducar; si el
  IdP responde `invalid_grant` se borra la entrada del Vault y se pide iniciar
  sesión de nuevo. **Sign out** elimina la entrada del Vault en local y no
  afecta a ninguna función local.
- Detalle técnico, variables de entorno y autohospedaje:
  [`ACCOUNTS.md`](ACCOUNTS.md).

## Analítica de la web

Las webs de `zeryn.pro` (incluida la landing de Native Code) usan **Umami
autoalojado**: no usa cookies, no crea un identificador persistente de
visitante y solo recoge métricas agregadas de página (visitas, referidos,
dispositivo/navegador aproximados). Esas métricas son del sitio web, no de la
app de escritorio, y la app no las consulta ni las envía.

## Feedback voluntario (en la app)

- **Entrada manual**: Ajustes → **Privacy & feedback** → **Send feedback…**,
  el botón **Send feedback** del pie de la barra lateral/rail, el menú
  **Help → Send Feedback…**, la paleta de comandos (**Send feedback**) o
  **Report a problem** en Ajustes → Diagnostics.
- **Nada se envía hasta pulsar Send.** El diálogo muestra *What will be sent*
  con el contenido exacto antes de enviar: mensaje (máx. 4000 caracteres),
  contacto opcional escrito por ti (máx. 200), versión de la app, SO y
  arquitectura, el **install id** aleatorio y la marca de tiempo UTC.
- **No se adjuntan logs, archivos, cuentas, conversaciones ni configuración.**
- **Install id anónimo**: un UUID v4 aleatorio generado una vez en este PC y
  guardado en `<datos>/install_id`. No se deriva de hardware, nombre de equipo,
  usuario ni hostname. No se envía automáticamente; solo viaja, **completo y
  visible en el diálogo**, cuando pulsas Send. Sirve para correlacionar envíos
  del mismo PC sin identificarte.
- **Envío**: un único `POST` a
  `https://hooks.zeryn.pro/nc-feedback/v1/feedback` con JSON schema 1:

  ```json
  {
    "schema": 1,
    "kind": "feedback",
    "install_id": "<uuid v4>",
    "app_version": "<versión>",
    "os": "windows|macos|linux",
    "arch": "x86_64|aarch64",
    "message": "...",
    "contact": "",
    "occurred_at": "<RFC 3339 UTC>",
    "details": {}
  }
  ```

  `User-Agent: NativeCode/<versión>`, `Content-Type: application/json`, sin
  cookies, timeout de ~10 s, sin reintentos ni envíos en segundo plano. Un
  fallo se muestra en línea y no se reintenta. `details` queda vacío en
  feedback. Para tests/staging, `NATIVE_CODE_FEEDBACK_URL` sobrescribe el
  endpoint.

## Informes de crash (opt-in, envío explícito)

- **Interruptor**: Ajustes → **Privacy & feedback** → **Voluntary reports**
  (por defecto **OFF**). Activarlo o desactivarlo **nunca envía nada**.
- **Con el interruptor OFF** no se escribe ningún marcador de crash y no se
  muestra ningún aviso; los marcadores antiguos se ignoran y se borran.
- **Con el interruptor ON**, el hook global de pánico escribe un marcador
  saneado en `<datos>/crash/last-crash.json`: versión, SO/arquitectura, hora
  UTC, mensaje del pánico, ubicación, backtrace y cola acotada del log. Todo
  pasa por el redactor de secretos (tokens, claves, contraseñas, cookies,
  cabeceras de autorización, JWT, claves PEM) y además se eliminan el
  directorio del usuario y su nombre de usuario. **Nunca** incluye variables de
  entorno, configuración, tokens del Vault ni contenido de conversaciones. La
  truncación, si ocurre, queda marcada de forma visible en el propio texto.
- **Aviso al siguiente arranque**: si el interruptor sigue ON y hay marcador,
  la app muestra un diálogo no bloqueante que explica que se cerró de forma
  inesperada. El preview es **editable** y muestra el contenido exacto y
  completo del backtrace y de la cola de log (desplazable, línea a línea);
  puedes borrar líneas antes de enviar. **No se envía nada que no aparezca en
  el preview**: el payload `details.crash` se construye con los campos tal
  como quedan editados. Botones: **Send report** (envía `kind: "crash"`),
  **Don't send** (borra el marcador) y **Turn off voluntary reports**
  (desactiva el interruptor y borra el marcador). Un marcador corrupto o
  inválido se descarta sin aviso y se borra para evitar bucles de arranque.
- **Límites**: el marcador serializado se acota a ~16 KB y el payload completo
  a 256 KB; si el preview editado supera el límite, el envío se bloquea con un
  error en línea en vez de recortar en silencio.

## Retención y terceros

- Los envíos llegan a un endpoint propio (`hooks.zeryn.pro`) gestionado por el
  proyecto y se usan solo para triage de feedback y fallos. No se venden ni se
  comparten con terceros. Cualquier espejo a issues de GitHub se hace tras
  filtrar manualmente los envíos; la app **no** crea issues automáticamente.
- El install id permite localizar y borrar los envíos asociados si lo pides;
  sin él no podemos vincular un envío a tu PC (y no guardamos tu IP con ese
  fin).
- Nada de esto afecta a las conexiones que tú configuras con proveedores de
  modelos, GitHub, Telegram u otros servicios: esas se rigen por sus propias
  políticas.

## Cómo desactivarlo

- No hay nada que desactivar para telemetría: no existe.
- Para informes de crash: Ajustes → **Privacy & feedback** → **Voluntary
  reports** OFF (o **Turn off voluntary reports** en el aviso de crash). Borra
  `<datos>/crash/last-crash.json` si quedara alguno. Para eliminar el install
  id, borra `<datos>/install_id`; se generará uno nuevo la próxima vez que
  envíes algo.

## Contacto

- Fallos y sugerencias: [issues de GitHub](https://github.com/eSagraAI/native-code/issues)
  o el propio diálogo **Send feedback**.
- Seguridad: ver [`SECURITY.md`](../SECURITY.md).
