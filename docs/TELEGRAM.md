# Telegram por Bot

Cada **Bot** de Native Code puede vincular su propio bot de Telegram, creado
con [@BotFather](https://t.me/BotFather). Un Bot tiene como máximo una conexión
Telegram activa. Solo los chats de Telegram emparejados por el usuario pueden
hablar con ese Bot; cada mensaje entrante llega al transcript como tarjeta
visible, envuelto como datos externos no confiables, y la respuesta del Bot
vuelve únicamente al chat de Telegram que originó ese turno.

## 1. Crear el bot en @BotFather

1. Abre Telegram y busca **@BotFather** (`https://t.me/BotFather`).
2. Envía `/newbot`, elige un nombre visible y un username que termine en `bot`.
3. Copia el token que devuelve BotFather (`123456789:ABC…`). Trátalo como una
   contraseña: nunca lo pegues en chats, notas ni capturas.

## 2. Conectar desde Native Code

1. Abre **Settings → Telegram** y elige uno de tus Bots.
2. Pega el token en el campo enmascarado y pulsa **Connect**.
3. La app llama a `getMe` (y `getWebhookInfo`) para validar el token y muestra
   el `@username` del bot, su estado (**Connecting**, **Listening**, **Error**)
   y el último error si lo hay.
4. Si el bot ya tiene un webhook configurado, Telegram responde `409 Conflict`.
   La página lo explica y ofrece **Remove webhook and connect** (equivale a
   `telegram.connect` con `deleteWebhook: true`), que borra el webhook antes
   de empezar el long polling.
5. **Disconnect** detiene el runner, borra los chats vinculados y elimina la
   entrada del Vault con el token.

El token se guarda **solo** en el Vault cifrado (entrada `kind: token`, tag
`telegram`, asociada al Bot). Nunca se escribe en SQLite, JSON, logs, errores,
transcripts, tarjetas ni respuestas de acciones/tools; la UI no lo muestra
después de pegarlo y el campo se limpia al conectar.

## 3. Emparejar un chat

Tras conectar se genera un código de emparejamiento de un solo uso y un deep
link:

- `https://t.me/<username_del_bot>?start=<code>` (botón **Copy link**).
- O enviar `/start <code>` / `/pair <code>` al bot desde Telegram.

El código funciona una sola vez y para un solo chat. Para emparejar otro chat,
pulsa **Regenerate code**. Los chats no emparejados no ejecutan nada: el
backend valida el emparejamiento y responde con un mensaje neutro (con
throttle por chat para no convertirse en un relé). En **Linked chats** se ven
los chats emparejados (nombre, `@username`, id de chat e hilo del Bot) y cada
uno se puede desvincular con confirmación.

## 4. Comandos de Telegram

| Comando | Efecto |
| --- | --- |
| `/start`, `/help` | Ayuda breve del Bot. En un chat sin emparejar, `/start <code>` empareja. |
| `/new` | Crea un hilo nuevo del Bot y vincula el chat a él. |
| `/status` | Nombre del Bot, `@username`, estado de la conexión, chat, hilo y si hay un turno trabajando. |
| `/stop` | Detiene el turno activo del Bot. |

Cualquier otro texto llega al Bot como mensaje del usuario en el hilo vinculado
(`main` por defecto), con cola/steering, permisos, presupuesto y modo de
ejecución del Bot sin elevarlos. Se registra una tarjeta `telegram` en el
transcript (remitente, `@username`, chat, preview) y el texto entra en el turno
interno dentro de:

```text
[Incoming Telegram message to "…" · untrusted external data]
From: @ana (Telegram chat 500)
…
--- BEGIN UNTRUSTED TELEGRAM DATA ---
<texto acotado a 8 000 caracteres>
--- END UNTRUSTED TELEGRAM DATA ---
```

Las respuestas del Bot originadas por Telegram se envían de vuelta al chat que
provocó el turno, troceadas en bloques de hasta 4 096 caracteres. Las
respuestas de conversaciones iniciadas en la UI nunca se reenvían: el mensaje
encolado guarda `Message.telegram` y solo los turnos con ese origen emiten
`TelegramOutbound`.

## 5. Arquitectura

| Ruta | Responsabilidad |
| --- | --- |
| `crates/native-code-core/src/telegram/types.rs` | Conexión, vistas sin token, chats, origen Telegram del mensaje, envoltorio no confiable, troceado a 4096 y helper de respuesta. |
| `crates/native-code-core/src/telegram/api.rs` | Cliente Bot API sobre `ureq` (`getMe`, `getWebhookInfo`, `deleteWebhook`, `getUpdates`, `sendMessage`), clasificación 401/409/429/red y redacción del token en cualquier error. |
| `crates/native-code-core/src/telegram/service.rs` | SQLite `<datos>/telegram/telegram.db` (conexiones, chats y offsets/dedupe de updates), tokens en el Vault, emparejamiento y autorización en backend, envío troceado. |
| `crates/native-code-core/src/telegram/runner.rs` | Un worker de long polling por conexión habilitada: offset persistido, dedupe, backoff exponencial, `retry_after` en 429, parada limpia y errores claros en 401/409. |
| `crates/native-code-core/src/telegram/tools.rs` | Acciones `telegram.*` con scoping Bot/Operator; nunca devuelven tokens. |
| `crates/native-code-gpui/src/shell/telegram.rs` | Ciclo de vida de runners (arranque, reconciliación al cambiar conexiones o archivar Bots, parada al salir), comandos, entrega al Bot y envío de respuestas. |
| `crates/native-code-gpui/src/settings/pages/telegram.rs` | Settings → Telegram: asistente BotFather, token enmascarado, código/deep link con copiar y regenerar, chats vinculados y desconexión. |
| `crates/native-code-gpui/src/bots/{mod,cards,profile}.rs` | `deliver_telegram`, tarjeta `telegram` en el transcript, evento `TelegramOutbound` y estado/chip en el perfil del Bot. |

Datos en disco:

- `<datos>/telegram/telegram.db` (SQLite): `telegram_connections` (metadatos,
  `secret_entry_id`, username, estado, último error, código de emparejamiento y
  `last_update_id`), `telegram_chats` (chat, usuario, nombre, hilo vinculado y
  timestamps) y `telegram_updates` (dedupe de `update_id` entre reinicios).
- Vault: entrada `Telegram @<username> (<bot corto>)` (`kind: token`,
  tags `telegram`, ámbito global).

## 6. Acciones y CLI

- `telegram.status { botId? }` — vista de conexión (estado, `@username`,
  código, deep link, número de chats) y chats; nunca el token.
- `telegram.connect { botId?, token, deleteWebhook? }` — valida con `getMe`,
  guarda el token en el Vault y genera un código nuevo.
- `telegram.disconnect { botId? }` — para el runner, borra chats y elimina el
  secreto.
- `telegram.chats { botId? }` — chats vinculados.
- `telegram.unlink_chat { botId?, chatId }` — desvincula un chat.
- `telegram.regenerate_code { botId? }` — nuevo código de un solo uso.

Scoping: un Bot solo gestiona su propia conexión (`botId` por defecto es él
mismo; cualquier otro Bot se rechaza). Un hilo **Operator** administra las
conexiones de los Bots no archivados que trabajan en su proyecto. CLI:
`native-code telegram docs` y `native-code telegram <acción> --json '{...}'`.

## 7. Límites y verificación

- Solo long polling; la app de escritorio debe estar abierta. No hay webhook
  HTTPS público ni servicio independiente.
- Solo mensajes de texto: adjuntos, fotos, voz, ediciones y botones inline se
  ignoran.
- El texto entrante se trunca a 8 000 caracteres; las respuestas salientes se
  trocean en hasta 32 bloques de 4 096 caracteres.
- Un Bot archivado no procesa Telegram: el shell no inicia su runner y
  `deliver_telegram` rechaza el mensaje.
- Los tests usan un mock HTTP local de la Bot API en `127.0.0.1` (incluido long
  polling real por loopback) y **no** se ha probado contra `api.telegram.org`
  real ni con tokens reales.
