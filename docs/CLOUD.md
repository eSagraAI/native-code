# Cuentas y relay en la nube

Native Code tiene una capa de cuentas y un relay propios para conectar el
escritorio con máquinas remotas a través de nuestro dominio, sin abrir puertos
en cada máquina ni depender de Tailscale. Todo vive en el VPS:

| Pieza | Dónde | Para qué |
| --- | --- | --- |
| Identidad (OIDC) | Zitadel en `https://auth.nativecode.zeryn.pro` | Login del escritorio (cliente público con PKCE), emisión de JWT de acceso. |
| Base de datos de identidad | Postgres dedicado de Zitadel | Usuarios, sesiones, clientes OAuth/OIDC. |
| Base de datos del relay | Postgres del relay | Solo la tabla `machines` (máquinas registradas). |
| API + relay | `nativecode-relay` en `https://relay.nativecode.zeryn.pro` (HTTP 8080 tras Traefik) | API de cuenta/dispositivos y puente WebSocket 1:1 entre escritorio y host. |
| Protocolo extremo a extremo | `crates/native-code-cloud-protocol` | Túnel cifrado y autenticado entre escritorio y host; el relay no puede leer el tráfico. |
| App de escritorio | Ajustes/Cuentas y `native-code-host` (fase 3) | Login, registro del host, fijado de la clave pública y transporte por el relay. |

La decisión está en el
[ADR 0009](adr/0009-cuentas-propias-y-relay.md). La guía de operación del
servicio (variables, Docker, compose con Traefik y copias de seguridad) está en
[`services/relay/README.md`](../services/relay/README.md). La identidad y el
onboarding dentro de la app son otro hilo; este documento describe el contrato
del servidor y del protocolo.

**Estado.** El crate de protocolo, el servicio de relay (desplegado por DevOps)
y la **fase 3** están implementados: `native-code-host` se conecta a
`/v1/relay/machine` y el escritorio a `/v1/relay/client?machine=<uuid>` con el
túnel E2E, y el acceso por SSH/Tailscale sigue como fallback. Ver
[Fase 3: transporte por el relay](#fase-3-transporte-por-el-relay) y
[`REMOTE_ACCESS.md`](REMOTE_ACCESS.md).

## Identidad con Zitadel

- **Issuer:** `https://auth.nativecode.zeryn.pro` (`OIDC_ISSUER`, configurable
  para pruebas). El relay lee
  `{issuer}/.well-known/openid-configuration` y después el `jwks_uri` publicado.
- **Cliente de escritorio:** cliente público (sin secreto) con PKCE. Su id es
  `OIDC_CLIENT_ID` en el relay. El escritorio obtiene un JWT de acceso y lo
  guarda en el Vault local (nunca en disco en claro ni en `remote.rs`); este
  hilo no toca esa UI ni el almacén de cuentas.
- **Validación de cada JWT de acceso** (cabecera `Authorization: Bearer`):
  - Firma RS256 o ES256 con una clave del JWKS cuyo `kid` coincida y cuyo
    tipo/curva coincida con el algoritmo (RSA para RS256, P-256 para ES256).
    El JWKS se cachea 5 minutos en memoria; un `kid` desconocido o la caché
    caducada provocan una sola recarga (descubrimiento solo la primera vez, la
    URI del JWKS se reutiliza). Si el IdP no responde, el relay devuelve `503
    auth_unavailable` y conserva la caché anterior para claves conocidas.
  - `iss` igual a `OIDC_ISSUER`; `exp` vigente; `nbf` si existe; `sub`
    obligatorio y no vacío; margen de reloj de 30 s; `exp`, `iss` y `sub`
    obligatorios.
  - Audiencia/cliente: se acepta si `azp == OIDC_CLIENT_ID`, si `aud` contiene
    `OIDC_CLIENT_ID` (cadena o lista) o si `OIDC_AUDIENCE` está configurado y
    `aud` lo contiene. Cualquier otro token es `401 unauthorized`.
  - Se extraen `sub`, `email`, `name` y `picture` (ausentes → `null`).
- **Token de máquina:** al registrar una máquina se genera un token de 32
  bytes aleatorios en base64url (43 caracteres). El relay devuelve el token
  **una sola vez** y en Postgres guarda solo su SHA-256 en hex (`token_hash`,
  único). Nadie en el relay (ni sus logs) conoce el token en claro; no se puede
  recuperar, solo revocar borrando la máquina y registrando otra.
- **Nunca se registran** tokens de acceso, tokens de máquina ni contenido de
  frames. Los errores usan códigos y mensajes fijos.
- **Cierre de sesión del escritorio:** antes de borrar la entrada del Vault,
  `CloudAccounts::sign_out` envía una revocación best-effort del refresh token
  al emisor: `POST {issuer}/oauth/v2/revoke` con
  `token=<refresh_token>&token_type_hint=refresh_token&client_id=<client_id>`
  y un timeout corto (~3 s). Si falla (red o 5xx) se ignora y el cierre de
  sesión local se completa igualmente; el token nunca aparece en logs ni en
  mensajes de error.

## API HTTP y WebSocket

URL pública: `https://relay.nativecode.zeryn.pro`. Los errores JSON tienen la
forma `{"error":"<código>","message":"<texto>"}`. Todos los endpoints
autenticados exigen una única cabecera `Authorization: Bearer <token>` con el
esquema exacto `Bearer ` y sin espacios en el token. Las fechas son RFC 3339 en
UTC.

| Método y ruta | Auth | Respuesta |
| --- | --- | --- |
| `GET /v1/health` | ninguna | `200 {"ok":true,"service":"nativecode-relay","version":"0.1.0"}` |
| `GET /v1/me` | JWT de usuario | `200 {"sub","email","name","picture"}` |
| `POST /v1/machines` | JWT de usuario | `201 {"id","name","machine_token","public_key","created_at"}` |
| `GET /v1/machines` | JWT de usuario | `200 {"machines":[{"id","name","platform","arch","host_version","public_key","online","last_seen_at","created_at"}]}` |
| `DELETE /v1/machines/{id}` | JWT de usuario, dueño | `204` sin cuerpo; corta los sockets de host y escritorio con `4003` |
| `GET /v1/relay/machine` | `Bearer <machine_token>` | Upgrade WebSocket del host |
| `GET /v1/relay/client?machine=<uuid>` | JWT de usuario, dueño | Upgrade WebSocket del escritorio |

**Registro (`POST /v1/machines`).** Cuerpo JSON con `name`, `platform`, `arch`,
`host_version` y `public_key` (se ignoran campos desconocidos; máximo 64 KiB).
`name` es obligatorio (no vacío tras recortar, hasta 120 caracteres);
`platform`, `arch` y `host_version` hasta 40 caracteres; `public_key` es la
clave pública X25519 de 32 bytes del host en base64url canónico sin relleno (se
normaliza al guardar). El host genera el par de claves X25519 al registrarse y
conserva la secreta; el escritorio fija la pública localmente (fuera de banda,
por ejemplo en su lista de máquinas). La lista nunca devuelve el token de
máquina ni su hash; `online` se calcula en memoria con los sockets vivos del
proceso y `last_seen_at` se persiste al conectar el host, cada ~25 s mientras
está conectado y al desconectar. El orden de la lista es por `created_at` y
luego `id`.

**Códigos de estado.** `400 invalid_request` (validación o UUID/consulta
incorrectos), `401 unauthorized` (`WWW-Authenticate: Bearer`), `403 forbidden`
(máquina de otra cuenta), `403 machine_limit` (se alcanzó
`MAX_MACHINES_PER_ACCOUNT`), `404 not_found` (máquina o ruta inexistente;
borrar una máquina ajena también es 404), `413 payload_too_large` (cuerpo JSON
> 64 KiB), `429 too_many_connections` (tope de sockets), `429 rate_limited`
(límite de tasa o cuota; incluye `Retry-After` en segundos y
`{"error":"rate_limited","message":"..."}`), `503 machine_offline` /
`auth_unavailable`, `500 internal_error`.

### Emparejamiento WebSocket

- **Host** (`/v1/relay/machine`): se autentica por el hash de su token de
  máquina antes del upgrade (`401` si es desconocido). Marca la máquina en
  línea, actualiza `last_seen_at` y espera a un escritorio. Una conexión de host
  más nueva sustituye a la anterior (y a su escritorio) con código `4002`.
- **Escritorio** (`/v1/relay/client?machine=<uuid>`): valida el JWT (`401`),
  la consulta (`400` si falta o no es UUID), la existencia (`404`) y la
  propiedad (`403`); si el host está desconectado responde **antes del
  upgrade** `503 {"error":"machine_offline",...}`. Un cliente nuevo sustituye
  al anterior (al viejo se le cierra con `4001`).
- **Puente 1:1:** mientras hay pareja, los frames de texto y binarios se
  reenvían sin cambios. El relay no parsea, no interpreta ni registra su
  contenido; solo aplica el límite de tamaño y el control de cola.
- **Cierres:** si el escritorio cierra, el host sigue abierto esperando al
  siguiente cliente (el host abre una sesión E2E nueva con cada `hello`). Si el
  host cierra, el escritorio emparejado recibe `4004` («machine offline»), la
  máquina pasa a offline y el siguiente cliente recibe `503`. Borrar la máquina
  cierra ambos sockets con `4003` y revoca el token del host.
- **Códigos de cierre:** `4001` cliente sustituido, `4002` host sustituido,
  `4003` máquina borrada, `4004` máquina offline, `1008` cuota de frames
  superada (policy violation), `1009` frame demasiado grande, `1013` peer
  lento (cola acotada llena), `1001` apagado ordenado del servidor.
- **Ping del relay:** un `Ping` WebSocket cada 25 s en cada socket; axum
  responde a los `Ping` de los pares. Un ping de relay es solo liveness de
  transporte, no un mensaje del protocolo E2E.

### Límites

| Límite | Valor |
| --- | --- |
| Mensaje/frame WebSocket (relay y protocolo) | 20 MiB (`MAX_FRAME_BYTES`) |
| Cuerpo JSON de la API HTTP | 64 KiB |
| Cola saliente por conexión | 4 frames; si se llena se cierra con `1013` |
| Ping del relay | 25 s |
| Sockets simultáneos por cuenta | 64 |
| Sockets simultáneos en el proceso | 4096 |
| Host / escritorio activos por máquina | 1 / 1 (el nuevo sustituye al viejo) |
| Cuerpo descifrado de una petición o respuesta E2E | 16 MiB (`MAX_PLAINTEXT_BODY`) |
| Peticiones E2E en vuelo por sesión | 1024 (`MAX_IN_FLIGHT`) |

Como el protocolo codifica el cuerpo en base64 dentro de un JSON cifrado que a
su vez va en base64url, sobre el relay manda el límite de 20 MiB del frame
(cuerpo efectivo ≈ 11 MiB). Los archivos grandes deben ir por los endpoints de
adjuntos/trozos del host, no en un único frame del relay.

### Límites de tasa y cuotas

Todo el estado de rate limiting vive en memoria del proceso (reiniciar el
relay lo limpia) y nunca es un bloqueo permanente: las ventanas deslizantes y
los backoffs temporales expiran solos. La IP de cliente es la del peer TCP;
solo si ese peer es loopback o privado (Traefik en la red interna) se toma la
primera dirección válida de `X-Forwarded-For` y, si no hay ninguna,
`X-Real-IP`. El servidor usa `ConnectInfo<SocketAddr>`; las pruebas aceptan
conexiones directas sin proxy.

| Límite | Defecto | Variable | Ámbito y efecto |
| --- | --- | --- | --- |
| Ventana deslizante | 60 s | `RATE_LIMIT_WINDOW_SECONDS` | Ventana de todos los límites "por minuto" |
| Peticiones HTTP | 120/ventana | `RATE_LIMIT_HTTP_PER_IP` | Por IP real, todos los endpoints; `429 rate_limited` + `Retry-After` |
| Mutaciones de máquinas | 30/ventana | `RATE_LIMIT_MACHINE_MUTATIONS_PER_ACCOUNT` | Por cuenta (`sub`) en `POST`/`DELETE /v1/machines`; `429 rate_limited` |
| Fallos de autenticación | 20/ventana | `RATE_LIMIT_AUTH_FAILURES` | Por IP en `/v1/me` y `/v1/relay/client` (401); al llegar al umbral y en intentos posteriores responde `429` con backoff creciente (30 s, 60 s, 120 s… hasta 300 s; `RATE_LIMIT_AUTH_BACKOFF_BASE_SECONDS`, `RATE_LIMIT_MAX_BACKOFF_SECONDS`); una autenticación correcta lo reinicia |
| Conexiones por token de máquina | 30/ventana | `RATE_LIMIT_MACHINE_TOKEN_CONNECTS` | Por hash SHA-256 del token en `/v1/relay/machine`, además del límite por IP; no usa cuenta |
| Máquinas por cuenta | 50 | `MAX_MACHINES_PER_ACCOUNT` | `POST /v1/machines` responde `403 machine_limit` al alcanzarlo |
| Frames reenviados por socket | 6000/ventana | `RATE_LIMIT_FRAMES_PER_SOCKET` | Solo frames de texto/binario recibidos del peer (pings/pongs excluidos); al superarlo se cierra el socket infractor con `1008` y se suelta el emparejamiento como con un peer lento |
| Frames reenviados por cuenta | 12000/ventana | `RATE_LIMIT_FRAMES_PER_ACCOUNT` | Compartido por todos los sockets y reconexiones de la cuenta; al superarlo se cierra el socket con `1008` |

Los bloqueos por IP (límite HTTP o backoff de autenticación) no afectan a
cuentas que llegan desde otra IP, y las cuotas por cuenta (`sub`) son
independientes entre cuentas. La cuota de frames por cuenta vive en el estado
del servidor: reconectar no la reinicia. `relay_machine` (WebSocket del host)
se autentica por token de máquina, así que se limita por IP y por hash del
token, nunca por cuenta.

## Metadatos y retención

El relay persiste únicamente la tabla `machines`: `id`, `owner_sub`, `name`,
`platform`, `arch`, `host_version`, `public_key`, `token_hash` (SHA-256 del
token de máquina), `created_at` y `last_seen_at`. Los sockets vivos, las colas
y los contadores de rate limiting viven solo en memoria del proceso. El relay
no guarda contenido de frames, tokens de acceso ni IPs en la base de datos ni
en los logs con `RUST_LOG=info`; las filas permanecen hasta que el dueño
elimina la máquina (`DELETE /v1/machines/{id}`).

## Protocolo E2E y fronteras de confianza

El crate [`native-code-cloud-protocol`](../crates/native-code-cloud-protocol/src/lib.rs)
implementa el túnel de extremo a extremo entre el escritorio y el host. El
relay solo transporta frames: **no puede leer, modificar ni falsificar el
tráfico**, y no necesita ninguna clave del host.

**Fronteras.**

- El escritorio **fija** la clave pública X25519 del host obtenida al
  registrar/emparejar la máquina. El relay conoce esa clave pública (está en
  `machines.public_key`), pero no la secreta.
- El relay ve metadatos: qué cuenta (`sub`) posee qué máquina, qué IP y cuándo
  se conectan host y escritorio, tamaños y tiempos de los frames, y a qué
  máquina se dirige un `hello`. Puede cortar, descartar, retrasar o reordenar
  frames (si lo hace, los AEAD fallan o los ids no casan y la sesión se cierra)
  y puede tirar el servicio (DoS). No puede derivar la clave de sesión ni
  producir un `welcome` válido sin la clave estática del host.
- Los frames de control (`ping`, `pong`, `bye`) no van cifrados y no están
  autenticados: son solo indicadores de liveness; nunca deben usarse para
  autorizar datos ni como prueba de nada. Antes del handshake se ignoran.
- Reenvío dentro de una misma sesión: el protocolo v1 rechaza ids duplicados
  **en vuelo** y respuestas a ids desconocidos, pero no mantiene un contador
  monótono ni recuerda ids ya respondidos; un relay malicioso podría reenviar
  un frame antiguo capturado en la misma sesión. Las operaciones del host deben
  seguir siendo idempotentes/deduplicadas por el identificador de orden del RPC
  (como ya hace `remote.rs`), y cada emparejamiento usa una clave de sesión
  nueva porque el `hello` lleva un efímero nuevo.
- TLS (Traefik) protege el salto escritorio/host ↔ relay, incluidos los tokens
  de acceso y de máquina; el cifrado E2E protege el contenido frente al propio
  relay y frente a quien vea ese salto fuera del TLS.

**Formato de cable (versión 1).** Cada frame WebSocket de texto es un objeto
JSON con `v` (debe ser `1`) y `type`. Se rechazan campos desconocidos, JSON
inválido, versiones o tipos desconocidos, base64url inválido, longitudes
incorrectas (efímero/clave pública 32 bytes, nonce 12 bytes, proof de tamaño
imposible), ids vacíos o con caracteres no imprimibles, y frames o ciphertext
mayores de 20 MiB. Todos los campos binarios usan base64url sin relleno.

1. **Handshake.**
   - Escritorio → `{"v":1,"type":"hello","eph":"<base64url X25519 efímero de 32 bytes>"}`.
   - Ambos lados calculan `shared = X25519(efímero, estática)` y
     `key = HKDF-SHA256(salt = bytes UTF-8 de machine_id, ikm = shared,
     info = "native-code-relay-v1", 32 bytes)`. Un `shared` todo ceros (punto
     de orden bajo) se rechaza.
   - Host → `{"v":1,"type":"welcome","proof":"<base64url AES-256-GCM(key,
     nonce = 0, AAD = "welcome", plaintext = machine_id)>"}`.
   - El escritorio descifra `proof` y compara `machine_id` en tiempo
     constante. Solo un host que tenga la secreta estática correspondiente a la
     pública fijada puede producir una prueba válida; una clave fijada
     incorrecta o un `machine_id` distinto fallan y la sesión no pasa a lista.
2. **Peticiones y respuestas cifradas.**
   - Petición (escritorio → host):
     `{"v":1,"type":"req","id":"<uuid v4>","n":"<base64url nonce de 12 bytes>","b":"<base64url ciphertext>"}`
     con texto plano
     `{"method":"POST","path":"/rpc","headers":[["x","y"]],"body":"<base64url>"}`.
   - Respuesta (host → escritorio): mismo sobre con `"type":"res"` y texto
     plano `{"status":200,"headers":[["x","y"]],"body":"<base64url>"}`.
   - AES-256-GCM; el AAD es `"req|" + id` o `"res|" + id` (liga dirección e
     id). Cada frame lleva un nonce aleatorio nuevo de 96 bits; el nonce del
     `welcome` es cero pero está aislado por su AAD (`welcome`).
   - El host valida `method` (no vacío, ASCII imprimible, ≤32), `path` (empieza
     por `/`, ASCII imprimible, ≤4096), cabeceras (≤128 pares, sin CR/LF/NUL en
     el valor, nombre sin `:` ni espacios, ≤64 KiB en total), `status`
     (100–599) y cuerpo (≤16 MiB). El escritorio añade ids UUID v4 únicos y
     retire el id al abrir la respuesta; el host rechaza un id ya en vuelo
     (`DuplicateId`), una respuesta a un id desconocido y una respuesta
     duplicada.
3. **Control.** `{"v":1,"type":"ping"}`, `pong` y `bye`.

**API Rust.** `HostKeypair::{generate, from_secret_bytes, secret_bytes,
public_key}`, `HostPublicKey::{from_bytes, from_base64url, to_base64url}`,
`ClientSession::{start, start_with_ephemeral, accept...}` (concretamente
`ClientSession::start(pinned, machine_id) -> (hello, session)`,
`session.open_frame(welcome)` y `seal_request`), y
`HostSession::accept(&keypair, machine_id, &hello) -> (welcome, session)`,
`open_frame` y `seal_response(&id, &response)`. `open_frame` devuelve
`ClientFrame::{Welcome, Response{id,response}, Ping, Pong, Bye, Ignored}` o
`HostFrame::{Request{id,request}, Ping, Pong, Bye}`. Las claves estáticas,
efímeras, derivadas y los textos planos descifrados se borran (`zeroize`) al
soltarse; `Debug` no imprime cuerpos.

**Pruebas del crate.** Vectores fijos de handshake calculados con una
implementación independiente (OpenSSL vía Node), ida y vuelta en ambos
sentidos, peticiones en paralelo y respuestas fuera de orden, manipulación de
cifrado/nonce/id, intercambio de dirección `req`↔`res` (AAD), truncado,
clave fijada incorrecta, `machine_id` incorrecto, efímero degenerado, frames
malformados (JSON, versión, tipo, base64, longitudes, campos extra/faltantes,
estado inválido, cabeceras), tamaños máximos, unicidad de nonces e ids, ids
duplicados/desconocidos, estados del handshake y límite de peticiones en vuelo.

## Autohospedaje y operación

El servicio es un binario Rust (`nativecode-relay`) con su propio workspace
Cargo y su propio `Cargo.lock`, en [`services/relay/`](../services/relay/README.md).
Depende por ruta de `crates/native-code-cloud-protocol` (solo para los límites
de frame). Características:

- **Configuración por entorno:** `BIND_ADDR` (`0.0.0.0:8080`), `DATABASE_URL`
  (obligatoria), `OIDC_ISSUER`, `OIDC_CLIENT_ID` (obligatoria),
  `OIDC_AUDIENCE` (opcional), `PUBLIC_URL`, `RUST_LOG`, y todas las variables
  `RATE_LIMIT_*` y `MAX_MACHINES_PER_ACCOUNT` de la tabla de límites de tasa y
  cuotas.
- **Migraciones automáticas:** `services/relay/migrations/0001_init.sql`
  crea `machines` (id uuid pk, owner_sub, name, platform, arch, host_version,
  public_key, token_hash único, created_at, last_seen_at) e índice por
  `owner_sub`; es idempotente y se ejecuta bajo un lock de transacción.
- **Docker:** `docker build -f services/relay/Dockerfile -t nativecode-relay:dev .`
  desde la raíz del repositorio (contexto raíz por la dependencia de ruta;
  `.dockerignore` recorta el resto). Multi-stage, runtime `debian:bookworm-slim`,
  usuario no root `10001`, `EXPOSE 8080`, `CMD ["nativecode-relay"]`, TLS
  terminado en Traefik (`relay.nativecode.zeryn.pro`). El relay escucha HTTP
  solo en la red privada; no se publica el 8080.
- **Postgres:** red privada sin TLS hacia la base de datos; usuario/base
  dedicados. Copias con `pg_dump`/`pg_basebackup`; solo contiene `sub` de
  usuario, nombres, claves públicas y hashes de tokens (nunca tokens en claro).
  Si se pierde la base, las máquinas deben registrarse de nuevo.
- **Cierre ordenado:** `SIGTERM`/Ctrl-C cierra los sockets con `1001` y espera
  a que terminen; el ping de 25 s mantiene vivos NAT/proxies.
- **Sin CI en la nube:** `services/relay` se prueba en local con `cargo fmt
  --check`, `cargo clippy --all-targets -- -D warnings` y `cargo test`; el test
  de Postgres se activa con `DATABASE_URL` y Docker (ver README).

Antes de desplegar, DevOps debe: construir y publicar la imagen, crear la base
y el usuario de Postgres, fijar `DATABASE_URL`, `OIDC_CLIENT_ID` y (si aplica)
`OIDC_AUDIENCE`, apuntar `relay.nativecode.zeryn.pro` a Traefik con TLS y
comprobar `/v1/health` y la tabla `machines`. Los pasos y el compose de ejemplo
están en [`services/relay/README.md`](../services/relay/README.md).

## Fase 3: transporte por el relay

El escritorio y el host hablan por el relay cuando la máquina está emparejada
por esa vía; SSH, Tailscale y «Connect by URL» siguen disponibles como antes.

### Flujo

```text
Escritorio (Settings → Connections)          Relay (relay.nativecode.zeryn.pro)          Host remoto
──────────────────────────────────          ──────────────────────────────────          ──────────────────────────────
1. native-code-host relay key (en el host) ──────────────────────────────────────────► relay-key.json (X25519, 0600)
2. Add machine → Connect through the relay
   POST /v1/machines {name,platform,arch,
     host_version,public_key}  ──────────────► 201 {id,machine_token,public_key}
   (machine_token se muestra UNA vez)
3. Copia el comando y ejecútalo en el host:
   native-code-host relay enroll --id ID --token TOKEN
                                              relay.json (0600): id, token, clave secreta
4. Host: serve (o serve --relay) ────────────► GET /v1/relay/machine  (Bearer machine_token)
   HostSession::accept(hello) → welcome ◄────  WS emparejado (frames opacos)
5. Escritorio: request() por la máquina
   ClientSession::start(pinned_key, id)
   hello ────────────────────────────────────►  reenvía al host
   welcome (proof con la clave fijada) ◄──────  HostSession::accept
   req E2E (AES-256-GCM) ────────────────────►  reenvía al host ──► handle_rpc (/rpc)
   res E2E ◄──────────────────────────────────  HostSession::seal_response
6. GET /v1/machines muestra online/last_seen; DELETE /v1/machines/{id}
   revoca el token y cierra ambos sockets con 4003.
```

### Host (`native-code-host`)

- `relay key [--rotate] [--json]`: genera (una vez) el par X25519 estático y
  lo guarda en `~/.native-code-host/relay-key.json` (`%USERPROFILE%\.native-code-host\relay-key.json`
  en Windows) con permisos privados (`0600` en Unix; ACL del perfil en
  Windows). Imprime solo la pública (`publicKey`, base64url sin relleno).
- `relay enroll --id <uuid> --token <token> [--url <relay>] [--json]`: valida
  UUID y token (43 caracteres base64url), guarda `relay.json` (id, token y
  clave secreta, `0600`). El token y la clave nunca se imprimen ni se loguean.
- `relay status [--json]` / `relay unlink [--json]`: estado sin secretos y
  borrado del emparejamiento local. El relay conserva la máquina hasta que se
  elimina desde el escritorio.
- `serve [--port PORT] [--relay|--no-relay]`: sirve en `127.0.0.1` como
  siempre (SSH/Tailscale) y, si hay `relay.json` o se pasa `--relay`, también
  abre el WebSocket del host. `--no-relay` fuerza solo local.
- **Windows:** `native-code-host.exe` ejecuta las mismas órdenes (`relay key`,
  `relay enroll`, `relay status`, `relay unlink`, `serve`, `pair`, `devices`…)
  y usa `native-tls` (SChannel) para el WebSocket `wss://`, sin OpenSSL. El
  inicio automático de `service install|status|restart|uninstall` es un valor
  `Native Code Host` en `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
  (sin administrador); `service uninstall`/`restart` terminan el proceso del
  host con `TerminateProcess`. Al existir `relay.json`, `serve` conecta al relay
  automáticamente. La app no instala hosts Windows por SSH: se descarga
  `native-code-host-windows-x64.zip` de la release y se empareja con **Add
  machine → Connect through the relay** (ver
  [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md)).
- El loop del relay: `Authorization: Bearer <machine_token>`, ping WebSocket
  cada 25 s, reconexión con backoff exponencial (1 s → 30 s), `HostSession`
  nuevo con cada `hello`, `req` → `handle_rpc` (mismo `Rpc::call` y mismas
  validaciones que `POST /rpc`) en un hilo de trabajo → `seal_response`.
  `bye` y cierres: `4002`/`4003` son terminales (otro host o máquina borrada),
  `4004` no aplica al host, `1001`/`1013` reconectan.
- Dispositivo del relay: el host crea una identidad `devices` propia
  (`relayDevice` en `metadata`); si se revoca (`devices revoke ID` o
  `devices.revokeSelf` desde el escritorio), el loop se detiene con un error
  claro y hay que volver a emparejar. No se recrea sola.
- Alcance del túnel: solo `POST /rpc` (los adjuntos y trozos grandes viajan
  como métodos RPC del mismo cuerpo; `/pair` no se expone por el relay). Los
  cuerpos descifrados y los tokens no se loguean.

### Escritorio

- `native-code-core/src/cloud/relay.rs`: cliente HTTP del registro
  (`POST/GET/DELETE /v1/machines`) con el JWT de usuario del Vault (refresco si
  está cerca de caducar) y mapeo de errores (`401/403`, `404`, `503
  machine_offline`, `429`).
- `native-code-core/src/remote/relay.rs`: transporte `RelayLink` por máquina
  (hilo trabajador con Tokio + `tokio-tungstenite` y TLS nativo del sistema).
  Un solo WebSocket multiplexa peticiones por id; `ClientSession::start` con
  la clave pública fijada; `welcome` obligatorio antes de enviar; ping de
  protocolo cada 25 s; timeouts por método; reconexión perezosa con backoff.
  Clasificación de errores: `machine_offline`/red → «Machine is unreachable.»
  (reintentable, compatible con `remote::unreachable`); `401` → «Sign in
  again»; `403/404` → terminal; cierre `4004` → offline; `4001` → otra ventana
  conectada; `4003` → máquina eliminada; `1009` → terminal; `1013`/`1001` →
  reintentable; clave fijada incorrecta → «pinned key does not match»
  (terminal).
- `Connections` (`remote.rs`) guarda `relay: {machineId, publicKey}` en
  `remote-machines.json` junto a la máquina y elige relay cuando está presente
  (SSH/URL si no). `relay_save`, `relay_register`, `relay_machines`,
  `relay_sync_presence`, `relay_delete` y `relay_reset` son la API que usa la
  UI. Tras el primer `environment.describe` se persiste el `environmentId` real
  del host para que `remote://` y las comprobaciones de identidad sigan igual.
- UI (Settings → Connections): «Add machine → Connect through the relay»
  registra la clave pública con el nombre indicado, guarda la máquina local,
  muestra **una vez** el comando `native-code-host relay enroll --id … --token
  …` con botón Copiar y el id/clave fijada. La sección «Relay machines» lista
  `GET /v1/machines` con online/offline/last seen y permite eliminar con
  confirmación (`DELETE`, revoca el token y quita la copia local). Requiere
  sesión iniciada en Settings → Account.
- Límites heredados del protocolo: 20 MiB por frame WS, 16 MiB de cuerpo
  descifrado (≈11 MiB efectivos tras base64), 1024 peticiones en vuelo, cola de
  4 frames en el relay. Los ficheros grandes deben seguir yendo por trozos RPC
  (`sessions.syncChunk`, `attachments.read/upload`), no en un frame único.

### Pruebas de la fase 3 (sin red externa)

- `crates/native-code-host/tests/relay.rs`: relay WS falso en loopback y motor
  del host real: handshake + `environment.describe`/`projects.list`/`audit.list`
  E2E, clave fijada incorrecta rechazada, offline (`503`) → «unreachable» y
  recuperación tras conectar el host, reinicio del host con reconexión del
  escritorio, peticiones concurrentes compartiendo un túnel y superficie CLI de
  `relay status/unlink`.
- `crates/native-code-host/src/relay.rs` (`#[cfg(test)]`): enroll/status/unlink,
  permisos `0600` en Unix, rechazo de UUID/token inválidos, rotación de clave,
  URL WS, mismas validaciones que HTTP (`version`, `environmentId`, método y
  ruta) y dispositivo del relay revocado.
- `crates/native-code-core/src/remote/relay.rs`: mapeo de URL, códigos de
  cierre, errores HTTP, clave fijada, backoff y respuestas del host.
- `crates/native-code-core/src/cloud/relay.rs`: registro/lista/borrado contra
  un servidor HTTP local y cabecera `Authorization` (sin exponer el token en
  `Debug`).
- GPUI (`settings/pages/connections.rs`): registro con sesión → comando de
  enroll visible y copiable → lista de máquinas del relay → borrado; y registro
  bloqueado sin sesión con aviso visible.

### Pendiente / límites conocidos

- No hay verificación en vivo contra `relay.nativecode.zeryn.pro` en este hilo
  (sí contra un relay WS falso en loopback con el protocolo real). El
  despliegue lo hace DevOps.
- El host sigue siendo la única vía para `/pair`; el emparejamiento por relay
  usa el token de máquina emitido por `POST /v1/machines`.
- La revocación del dispositivo del relay en el host exige volver a emparejar
  la máquina; no se rota el token automáticamente.
- La lista de «Relay machines» se refresca al abrir la página y tras
  registrar/eliminar; no hay sondeo periódico propio (el estado online de cada
  máquina emparejada lo refresca `Machines::refresh` con
  `relay_sync_presence`).
- Paridad con SSH: el transporte RPC es el mismo (`/rpc` y adjuntos/trozos);
  lo que no existe aún por relay es el flujo de instalación/actualización
  remota del host (instalar paquete, service install, túnel SSH de setup) y el
  diálogo de confianza de huella SSH.
