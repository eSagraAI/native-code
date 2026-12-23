# Webhooks entrantes

Native Code despierta **Bots** y **rutinas (automations)** desde servicios
externos (GitHub, Stripe, IFTTT, Zapier, CI, scripts propios…) mediante
webhooks entrantes con URL opaca, secreto en el Vault, firma HMAC-SHA256,
idempotencia, límite de tasa y registro de entregas redactado.

## Arquitectura

| Ruta | Responsabilidad |
| --- | --- |
| `crates/native-code-core/src/webhooks/` | Motor: `types.rs` (modelo, límites, vistas), `crypto.rs` (HMAC-SHA256, comparación en tiempo constante, cabeceras), `service.rs` (SQLite `webhooks.db`, secretos en el Vault, validación, idempotencia, rate limit, plantillas, envoltorio de datos no confiables, claims de automations), `server.rs` (receptor HTTP local y self-test firmado), `tools.rs` (`webhooks.*` con scoping), `docs.rs` (guía de agentes). |
| `crates/native-code-core/src/webhooks_bridge.rs` | CLI `native-code webhooks docs` y reenvío de `native-code webhooks <acción>` a las acciones `webhooks.*` de la capability de app del turno. |
| `crates/native-code-gpui/src/settings/pages/webhooks.rs` | Settings → Webhooks: lista, estado, URL con copiar, secreto enmascarado, copiar/rotar secreto, editar en diálogo modal, borrar con confirmación, «Send test» firmado, visor de entregas recientes y ajustes del receptor (puerto + LAN con aviso). |
| `crates/native-code-gpui/src/shell/webhooks.rs` | Ciclo de vida del receptor (arranca con el primer webhook activo, se reinicia al cambiar puerto/LAN, se para con la app) y despacho de eventos verificados al chat del Bot o a las automations. |
| `crates/native-code-gpui/src/settings/pages/` | Sección `Section::Webhooks` en Ajustes. |
| `crates/native-code-core/src/automations.rs` | Nuevo `trigger_kind: "webhook"` con `event`; reutiliza `claim_event` y `automation_event_claims` (dedupe durable). |
| `crates/native-code-core/src/mono/automations.rs`, `mono/api.rs` | Los Bots pueden declarar `{kind:"webhook", event:"…"}` en `automations.create/update` y gestionar `webhooks.*` con scoping. |
| `crates/native-code-gpui/src/monos/{mod,cards,profile}.rs` | `Monos::deliver_webhook` encola un turno interno con envoltorio de datos no confiables, tarjeta `webhook` en el chat y notificación de finalización; el perfil del Bot lista los webhooks que lo despiertan. |
| `crates/native-code-gpui/src/automations/{trigger_menu,editor}.rs` | Tipo «Webhook» en el selector de triggers y campo de evento editable en el editor. |

Datos en disco:

- `<data dir>/webhooks/webhooks.db` (SQLite): definiciones (`id` interno,
  `public_id` opaco `whk_…`, destino, evento/Bot, plantilla, timestamps,
  última entrega), últimas 50 entregas por webhook y claves de dedupe.
- Vault: una entrada `Webhook "<nombre>" (<id corto>)` (`kind: token`, tags
  `webhooks`, ámbito global) por webhook. **El secreto (`whsec_…`) nunca se
  guarda en SQLite, logs, listados, transcripts ni respuestas de tools.**
- Ajustes del receptor en la tabla `webhook_settings` del mismo SQLite.

> **No confundir con `trigger_kind: "app_event"`**: los disparadores de apps
> conectadas por Composio (GitHub, Gmail, Slack…) se gestionan en
> [`AUTOMATIONS.md`](AUTOMATIONS.md). Composio entrega eventos a un webhook
> HTTPS público del proyecto; el receptor local de esta página escucha en
> loopback, así que `app_event` usa polling de trigger logs de Composio y una
> tarjeta `app_event` en el chat del Bot. Los webhooks entrantes de esta página
> son independientes y usan `trigger_kind: "webhook"` con `event` propio.

## Modelo

- **Webhook**: `id`, `publicId` (path opaca `/webhooks/whk_<hex>`),
  `name`, `description`, `enabled`, `destination` (`bot` | `automation`),
  `target` (id de Bot o nombre de evento), `template`, `secretEntryId`
  (interno), `createdAt`, `updatedAt`, `lastDeliveryAt`,
  `lastDeliveryStatus`, `lastDeliveryError`.
- **Destino Bot**: `target` es el id del Bot. Se encola un mensaje interno
  (`internal: true`, sin burbuja de usuario) con el envoltorio de datos no
  confiables; el turno corre con los permisos/runtime mode ya configurados en
  el chat del Bot (nunca eleva permisos), no usa delegación (sin bucles) y
  produce la notificación de finalización normal. El chat recibe una tarjeta
  `type: "webhook"` con nombre, evento, preview redactado, id de entrega y la
  marca **Untrusted data**.
- **Destino Automation**: `target` es el nombre de evento. Cada automation
  habilitada con un trigger `{kind:"webhook", event:<target>}` reclama una
  ejecución con `claim_event` (clave `webhook:<webhookId>:<deliveryId>` en
  `automation_event_claims`); el prompt del run es el prompt de la automation
  más el envoltorio no confiable con la plantilla y el payload acotado.
- **Plantilla**: opcional. Variables `{{payload}}`, `{{text}}`, `{{event}}`,
  `{{delivery}}`, `{{webhook.name}}`, `{{webhook.id}}`,
  `{{webhook.description}}` y rutas del payload (`{{repository.full_name}}`,
  `{{commits.0.message}}`). Variables desconocidas → vacío. Sin plantilla se
  usa `Webhook "{{webhook.name}}" received an event.` + `{{payload}}`.
  Todo mensaje va dentro de:
  `[Incoming webhook "…" · untrusted external data]` …
  `--- BEGIN UNTRUSTED WEBHOOK DATA ---` / `--- END UNTRUSTED WEBHOOK DATA ---`,
  con presupuesto de bytes (`MAX_MESSAGE_BYTES = 24 000` para Bot,
  `MAX_AUTOMATION_ENVELOPE_BYTES = 9 000` para automation) para evitar
  prompt-injection y prompts desbordados.

## Receptor HTTP local

- Escucha en `127.0.0.1` por defecto, puerto estable **38471** configurable en
  Settings → Webhooks. Si el puerto preferido está ocupado enlaza un puerto
  efímero en la misma interfaz y lo indica (`fallback`) en la UI y en la
  respuesta de la API; si no puede enlazar, la UI muestra el error claro.
- Opción explícita **Listen on LAN (0.0.0.0)** desactivada por defecto y con
  aviso en la UI. Todas las peticiones siguen exigiendo firma.
- `POST /webhooks/<public_id>` únicamente. El receptor arranca al arrancar la
  app si hay al menos un webhook activo, se reinicia al cambiar
  puerto/LAN/estado, y se para al desactivar el último webhook o al salir.
- Límites: cuerpo máximo 256 KiB (`413`), cabeceras 16 KiB, timeouts de 5 s,
  máximo 16 conexiones concurrentes (`503`), `Content-Length` obligatorio
  (`411`), `Content-Type` `application/json`, `application/*+json` o
  `text/plain` (`415`). Los cuerpos de texto se exponen como
  `{"text": "…"}` / `{{text}}`.
- Autenticación (sobre los bytes exactos del cuerpo, comparación en tiempo
  constante):
  - `X-Hub-Signature-256: sha256=<hex>` (estilo GitHub);
  - `X-Webhook-Signature: sha256=<hex>` o `<hex>` (HMAC genérico);
  - `X-Webhook-Token`: `<hex>`, `sha256=<hex>` (HMAC) o el propio secreto
    compartido (comparado hasheando ambos lados primero). Se recomienda HMAC.
- **Sin filtrar existencia**: path desconocido, webhook desactivado y firma
  ausente/incorrecta responden todos `401 {"error":"unauthorized"}` (misma
  respuesta, mismo tamaño). Un Content-Type inválido o JSON mal formado solo se
  evalúan después de autenticar.
- **Idempotencia**: `X-GitHub-Delivery` o `Idempotency-Key` (ventana 24 h) o,
  si no hay cabecera, hash SHA-256 del cuerpo (ventana 10 min). Un duplicado
  responde `200 {"ok":true,"duplicate":true}` sin volver a despachar y queda
  registrado como `duplicate` en el log.
- **Rate limit**: 60 peticiones por webhook por minuto (ventana fija en
  memoria); al exceder responde `429` con `Retry-After`.
- **Entregas**: se guardan las últimas 50 por webhook con estado
  (`received`/`delivered`/`failed`/`duplicate`), código HTTP, evento
  (`X-GitHub-Event`/`X-Webhook-Event`), clave de idempotencia, error, duración
  y un preview del cuerpo **redactado** (claves sensibles como `token`,
  `secret`, `password`, `authorization`, `api_key`, `cookie`, `signature`,
  etc. → `[redacted]`; el secreto del webhook se sustituye en cualquier
  aparición; máximo 4 000 caracteres).
- **Self-test**: `webhooks.test` / «Send test» envía una petición HTTP real
  firmada al receptor local (`Idempotency-Key: test-…`, evento `test`,
  payload `{"test":true,…}`), de modo que prueba firma, dedupe, log y despacho
  de extremo a extremo. Requiere el webhook activo y el receptor en marcha.

## Settings → Webhooks

- **Local receiver**: estado (loopback/LAN/parado/error), dirección en
  escucha, puerto editable + Apply y switch «Listen on LAN (0.0.0.0)» con
  aviso. Un puerto ocupado muestra el fallback o el error.
- **Webhooks**: botón «New webhook», lista con nombre, destino resuelto
  (Bot · nombre / Automation event · evento), estado Active/Paused, switch,
  URL con «Copy URL» (deshabilitado si el receptor no está corriendo), secreto
  siempre enmascarado (`••••••••••••`), «Copy secret» (revela al Vault y copia
  al portapapeles), «Rotate secret» con confirmación inline, «Send test»,
  «Deliveries» (visor con detalle redactado), «Edit» y «Delete» con
  confirmación inline.
- **Diálogo crear/editar** (modal sobre el viewport, `Role::Dialog`, scrim,
  Escape/click fuera cierra): nombre, descripción, destino segmentado
  Bot/Automation event, target (input + chips de Bots disponibles), plantilla
  multilínea y switch Enabled. Guarda vía `WebhooksChanged` para que el shell
  re-evalúe el receptor.
- Tokens y componentes monocromos existentes (`group`, `row`, `toggle`,
  `status_badge`, `primary_button`, `secondary_button`), foco visible y
  etiquetas ARIA; sin animaciones propias (compatible con reduced-motion).
- **Automations**: el menú de triggers ofrece «Webhook → On webhook event»;
  la fila muestra `on webhook event` con un campo de evento editable; la
  galería/lista usan el icono `zap` y `Webhook: <evento>` como etiqueta.
- **Perfil del Bot**: sección «Webhooks» con los webhooks cuyo destino es ese
  Bot (nombre y estado), y la tarjeta de entrega aparece en su chat.

## Herramientas para agentes y CLI

Acciones (mismas para Operator y Bots vía app access; nunca devuelven
secretos):

- `webhooks.list {}` → `{total, webhooks, receiver}`.
- `webhooks.read {id}`.
- `webhooks.create {name, destination:"bot"|"automation", target, description?, template?, enabled?}`.
- `webhooks.update {id, name?, description?, destination?, target?, template?, enabled?}`.
- `webhooks.delete {id}`.
- `webhooks.rotate_secret {id}` (no devuelve el secreto nuevo).
- `webhooks.test {id}` (self-test firmado).
- `webhooks.deliveries {id, limit?}` (1–50, por defecto 20).

**Scoping**: un Bot solo ve y gestiona webhooks que lo despiertan a él
(`destination:"bot", target:<su id>`) o eventos usados por automations con
trigger webhook en sus proyectos asignados (y su workspace). Un hilo Operator
ve los Bots que trabajan en su proyecto y los eventos de automations de ese
proyecto. Crear/editar fuera de ese ámbito devuelve error. `webhooks.test`
requiere que el receptor esté corriendo (el shell lo arranca al crear o
activar un webhook; en llamadas encadenadas dentro del mismo turno el efecto
se aplica antes de responder).

CLI:

- `native-code webhooks docs` — guía completa con ejemplos `curl`,
  verificación HMAC en Python y Node.js (también disponible sin turno).
- `native-code webhooks <acción> --json '{...}'` dentro de un turno reenvía a
  `webhooks.<acción>` por la capability de app (`NATIVE_CODE_APP_*`).
- `native-code app webhooks.<acción> --json '{...}'` funciona igual desde
  cualquier turno.

Declarar el trigger desde un Bot:

```json
{
  "action": "automations.create",
  "input": {
    "name": "Deploy triage",
    "prompt": "Inspect the deployment event and summarize what changed.",
    "triggers": [{ "kind": "webhook", "event": "deploy" }]
  }
}
```

## Límites declarados

- El receptor escucha mientras la **app de escritorio** está abierta; no hay
  servicio independiente ni exposición pública/HTTPS. Un túnel inverso o proxy
  es responsabilidad del usuario.
- El modo LAN usa HTTP sin TLS: la firma HMAC protege la integridad y
  autenticidad del cuerpo, pero un atacante en la red puede ver el cuerpo y la
  URL. Úsalo solo en redes de confianza o delante de un proxy TLS.
- La idempotencia se guarda en SQLite por webhook; el rate limit es en memoria
  (se reinicia al reiniciar la app).
- El self-test despacha de verdad al Bot o automation destino (marcado como
  `{"test":true}` en el payload); un webhook de prueba a un Bot consume un
  turno real.
- Los secretos solo se revelan a la UI local en el momento de copiarlos; los
  agentes y las acciones `webhooks.*` nunca los reciben.
- Borrar un webhook con el Vault bloqueado elimina el registro pero puede
  dejar la entrada huérfana en Settings → Vault.
