# ADR 0009 — Cuentas propias y relay E2E para Native Code

- **Estado:** Aceptada
- **Fecha:** 2027-01-01
- **Decisores:** proyecto Native Code
- **Fases relacionadas:** F4 (remoto), Hito 0 (confiar), Hito 2 (relay)

## Contexto

El acceso remoto por SSH del [ADR 0008](0008-host-propio-para-maquinas-remotas.md)
funciona entre equipos de una misma red o una red privada como Tailscale, pero
exige que el escritorio pueda llegar a la máquina (IP, túnel o tailnet) y un
usuario/SSH configurado. Native Code quiere además cuentas propias y un camino
para que un escritorio autenticado se conecte a una máquina registrada en su
cuenta desde cualquier red, sin abrir puertos en cada máquina y sin depender de
un tercero. El roadmap ya prevé un relay propio para webhooks públicos, push y
WhatsApp en el Hito 2; esta decisión lo introduce para el transporte remoto y la
identidad en el Hito 0.

Requisitos:

- Los usuarios inician sesión en el escritorio con OAuth 2.1/OIDC (PKCE) y los
  tokens viven en el Vault local; la app sigue siendo local-first y arranca sin
  cuenta.
- El escritorio puede listar, registrar y borrar máquinas de su cuenta; cada
  máquina tiene un token propio revocable y una identidad criptográfica (clave
  pública) que el escritorio fija.
- El tráfico entre escritorio y host es confidencial y autenticado de extremo a
  extremo: el relay, el VPS y quien observe el salto TLS con el relay no leen ni
  pueden falsificar las órdenes, archivos ni sesiones.
- Se despliega en un solo VPS detrás de Traefik, con Postgres, sin GitHub
  Actions y con operación reproducible (Docker, migraciones automáticas).

Alternativas consideradas:

- **Authentik:** OIDC válido, pero más pesado de operar (Django/Postgres y más
  servicios) para un solo VPS; su flujo de clientes públicos y APIs es más
  general y menos directo para este caso.
- **Keycloak:** completo, pero JVM + memoria y actualizaciones pesadas para
  nuestro tamaño; su superficie de configuración es grande y el coste de
  mantenimiento no compensa.
- **Autenticación propia (tabla de usuarios, JWT emitidos por el relay):**
  obliga a construir y proteger recuperación, MFA, OAuth/PKCE, rotación de
  claves, bloqueo de fuerza bruta y auditoría; riesgo alto para un equipo
  pequeño.
- **Solo Tailscale (sin reelay ni cuentas):** no da cuenta ni identidad de
  máquina, exige instalar Tailscale en cada equipo, no encaja con móvil ni con
  webhooks públicos y deja el acceso remoto atado a un tercero.
- **Solo relay con tokens de usuario propios sin OIDC estándar:** dificulta
  añadir MFA, passkeys, invitaciones y recuperación después; Zitadel ya los
  ofrece y habla OIDC estándar.
- **Relay que termina el cifrado (TLS del escritorio al relay y del relay al
  host):** más simple, pero el relay leería todo el tráfico; se rechaza por
  privacidad y por radio de impacto (un relay comprometido vería sesiones y
  archivos).

## Decisión

1. **Identidad con Zitadel autohospedado** en `https://auth.nativecode.zeryn.pro`
   con su propio Postgres dedicado. Cliente público de escritorio con PKCE
   (sin secreto embebido). El relay valida JWT de acceso RS256/ES256 contra el
   descubrimiento OIDC y JWKS, con `iss`, `exp`/`nbf` (margen 30 s),
   `sub` y audiencia (`azp == OIDC_CLIENT_ID`, `aud` contiene
   `OIDC_CLIENT_ID` o `OIDC_AUDIENCE`). Extrae `sub`, `email`, `name` y
   `picture`. El escritorio guarda sus tokens en el Vault local; la app sigue
   siendo local-first.
2. **Relay Rust propio** (`nativecode-relay`, en `services/relay/`, workspace
   Cargo y `Cargo.lock` independientes) en
   `https://relay.nativecode.zeryn.pro`, HTTP 8080 tras Traefik. Postgres con
   tabla `machines` y migración automática al arrancar. API `/v1/health`,
   `/v1/me`, `/v1/machines` y WebSocket `/v1/relay/machine` y
   `/v1/relay/client`. Los tokens de máquina son 32 bytes aleatorios en
   base64url, se devuelven una vez y solo se guarda su SHA-256. El relay
   reenvía frames de texto/binarios sin interpretarlos.
3. **Túnel E2E X25519 + HKDF-SHA256 + AES-256-GCM** en el crate compartido
   `crates/native-code-cloud-protocol`. El host genera un par estático X25519
   al registrarse; el escritorio fija su clave pública fuera de banda. El
   handshake usa un efímero X25519 del escritorio, deriva la clave con sal
   `machine_id` e info `native-code-relay-v1` y el host prueba la posesión de su
   secreta con un `welcome` cifrado (nonce 0, AAD `welcome`). Después, cada
   petición y respuesta va cifrada con nonce aleatorio de 12 bytes y AAD
   `req|id` / `res|id`, con ids UUID en vuelo únicos, límites de tamaño (20 MiB
   de frame/ciphertext, 16 MiB de cuerpo) y borrado de secretos en memoria.
4. **Un host y un escritorio por máquina** como máximo; un cliente nuevo
   sustituye al anterior (`4001`), el host sigue esperando tras cerrar el
   escritorio, y la caída del host cierra al escritorio con `4004`. Límites
   fijos: 64 conexiones por cuenta, 4096 en el proceso, cola saliente de 4
   frames, ping de 25 s.
5. **Servicio autocontenido y operable**: Dockerfile multi-stage no root,
   `.dockerignore` en la raíz, migraciones idempotentes, cierre ordenado por
   `SIGTERM`, configuración solo por entorno y guía de operación/compose en
   [`services/relay/README.md`](../../services/relay/README.md). Detalle del
   contrato en [`docs/CLOUD.md`](../CLOUD.md).

## Consecuencias

- **Positivas:** identidad estándar (OIDC/PKCE/MFA) sin implementar auth propia;
  el escritorio se conecta a cualquier máquina registrada sin abrir puertos ni
  copiar claves; el relay no puede leer ni falsificar el tráfico; las máquinas
  se revocan borrando su registro o rotando el token; un solo Postgres pequeño
  para el relay; pruebas offline deterministas (JWT con claves locales, API en
  memoria, puente WebSocket con el protocolo real) y prueba opcional contra
  Postgres real.
- **Negativas / riesgos:**
  - El VPS y su Postgres son un punto único de fallo para *nuevas* conexiones;
    la app local y el host siguen funcionando, y el acceso SSH actual no
    desaparece, pero un relay caído bloquea el camino en la nube.
  - El relay ve metadatos (cuenta, máquina, IPs, tiempos y tamaños) y puede
    cortar o descartar tráfico (DoS). No hay contador monótono por sesión: un
    relay malicioso podría reenviar un frame antiguo dentro de la misma sesión;
    las órdenes del host deben seguir siendo idempotentes/deduplicadas por su
    identificador, y cada emparejamiento usa claves nuevas.
  - Dependemos de mantener Zitadel actualizado (upgrades, backups) y de su
    disponibilidad para el login; la recuperación de cuenta depende del IdP.
  - TLS hacia Postgres desde el relay no se negocia (red privada); exponer la
    base fuera de la red exigiría TLS o un proxy.
  - La clave pública del host debe fijarse de forma fiable en el escritorio; la
    confianza inicial viene del registro autenticado de la máquina en la cuenta
    (fase 3 en la app/host).
  - El cuerpo útil por frame sobre el relay queda en ~11 MiB por el base64
    anidado; los archivos grandes deben seguir yendo por trozos/adjuntos.

## Referencias

- [`docs/CLOUD.md`](../CLOUD.md) — contrato de la API, emparejamiento,
  protocolo E2E, límites y operación.
- [`services/relay/README.md`](../../services/relay/README.md) — variables,
  endpoints, Docker, compose con Traefik, migraciones y backups.
- [`crates/native-code-cloud-protocol`](../../crates/native-code-cloud-protocol/src/lib.rs)
  — implementación y documentación del protocolo.
- [`docs/REMOTE_ACCESS.md`](../REMOTE_ACCESS.md) y
  [ADR 0008](0008-host-propio-para-maquinas-remotas.md) — acceso remoto actual
  por SSH y host propio.
