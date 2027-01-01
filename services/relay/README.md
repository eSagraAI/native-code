# nativecode-relay

Self-hosted account API and opaque end-to-end relay for Native Code. It runs
behind Traefik at `https://relay.nativecode.zeryn.pro`, listens on plain HTTP
`0.0.0.0:8080`, verifies Zitadel access tokens, stores registered host machines
in Postgres and bridges an authenticated desktop to a paired host over a 1:1
WebSocket pair. The relay forwards frames without reading them; confidentiality
and authentication live in `crates/native-code-cloud-protocol` (see
[`docs/CLOUD.md`](../../docs/CLOUD.md)).

## Configuration

| Variable | Required | Default | Meaning |
| --- | --- | --- | --- |
| `BIND_ADDR` | no | `0.0.0.0:8080` | Listen address (`host:port`). TLS is terminated by Traefik. |
| `DATABASE_URL` | **yes** | — | Postgres connection string, e.g. `postgres://relay:secret@relay-db:5432/relay`. Plain TCP on the private network; TLS to Postgres is not negotiated. |
| `OIDC_ISSUER` | no | `https://auth.nativecode.zeryn.pro` | Issuer (`iss`) expected in every access token. Discovery is read from `{issuer}/.well-known/openid-configuration`. |
| `OIDC_CLIENT_ID` | **yes** | — | Zitadel desktop public client id. A token is accepted when `azp == OIDC_CLIENT_ID` or `aud` contains `OIDC_CLIENT_ID`. |
| `OIDC_AUDIENCE` | no | — | Optional API audience; a token whose `aud` contains it is also accepted. |
| `PUBLIC_URL` | no | `https://relay.nativecode.zeryn.pro` | Public origin, logged at startup and used in docs/clients. |
| `RUST_LOG` | no | `info` | `env_logger` filter. Tokens, frame contents and secrets are never logged. |
| `RATE_LIMIT_WINDOW_SECONDS` | no | `60` | Sliding window for every "per minute" limit. |
| `RATE_LIMIT_HTTP_PER_IP` | no | `120` | Overall HTTP requests per real client IP per window. |
| `RATE_LIMIT_MACHINE_MUTATIONS_PER_ACCOUNT` | no | `30` | `POST`/`DELETE /v1/machines` per account (`sub`) per window. |
| `RATE_LIMIT_AUTH_FAILURES` | no | `20` | 401 failures per IP per window on `/v1/me` and `/v1/relay/client` before temporary backoff. |
| `RATE_LIMIT_AUTH_BACKOFF_BASE_SECONDS` | no | `30` | First auth-failure backoff; repeat triggers double it. |
| `RATE_LIMIT_MAX_BACKOFF_SECONDS` | no | `300` | Cap for every temporary backoff. |
| `RATE_LIMIT_MACHINE_TOKEN_CONNECTS` | no | `30` | `/v1/relay/machine` attempts per machine-token hash per window, in addition to the per-IP HTTP limit. |
| `MAX_MACHINES_PER_ACCOUNT` | no | `50` | Registered machines per account; `POST /v1/machines` returns `403 machine_limit` when reached. |
| `RATE_LIMIT_FRAMES_PER_SOCKET` | no | `6000` | Forwarded text/binary frames per socket per window; exceeding closes the socket with `1008`. |
| `RATE_LIMIT_FRAMES_PER_ACCOUNT` | no | `12000` | Forwarded frames per account per window across sockets and reconnects; exceeding closes the socket with `1008`. |

Startup applies the idempotent schema migration automatically (under a
transaction advisory lock, safe with several replicas). A missing required
variable or an unbindable `BIND_ADDR` exits non-zero.

## Endpoints

All JSON errors use `{"error":"<code>","message":"<text>"}`. Authenticated
endpoints require exactly one `Authorization: Bearer <token>` header (exact
`Bearer ` scheme, no whitespace in the token).

| Method & path | Auth | Result |
| --- | --- | --- |
| `GET /v1/health` | none | `200 {"ok":true,"service":"nativecode-relay","version":"0.1.0"}` |
| `GET /v1/me` | user JWT | `200 {"sub","email","name","picture"}` (`null` when the claim is absent) |
| `POST /v1/machines` | user JWT | `201 {"id","name","machine_token","public_key","created_at"}` |
| `GET /v1/machines` | user JWT | `200 {"machines":[{"id","name","platform","arch","host_version","public_key","online","last_seen_at","created_at"}]}` |
| `DELETE /v1/machines/{id}` | user JWT, owner | `204`; closes the host and desktop sockets with code `4003` |
| `GET /v1/relay/machine` | `Bearer <machine_token>` | WebSocket upgrade for the host |
| `GET /v1/relay/client?machine=<id>` | user JWT, owner | WebSocket upgrade for the desktop |

`POST /v1/machines` body: `{"name","platform","arch","host_version","public_key"}`.
`name` is required (trimmed non-empty, at most 120 characters); `platform`,
`arch` and `host_version` are at most 40 characters; `public_key` is the host's
canonical base64url (unpadded) 32-byte X25519 public key (it is normalized on
storage). `machine_token` is 32 random bytes in base64url (43 characters) and
is returned **once**; only its SHA-256 hex digest is stored (`token_hash`), and
neither the token nor its hash ever appears in list responses.

Timestamps are RFC 3339 UTC. `online` reflects live relay sockets in this
process; `last_seen_at` is persisted on host connect, every ~25 s while
connected, and on disconnect.

Status codes: `400` validation (`invalid_request`), `401` missing/unknown token
(`unauthorized`, with `WWW-Authenticate: Bearer`), `403` another account's
machine (`forbidden`) or machine quota reached (`machine_limit`), `404`
unknown machine/route (`not_found`), `413` JSON body over 64 KiB
(`payload_too_large`), `429` connection cap (`too_many_connections`) or rate
limit/quota (`rate_limited`, with `Retry-After` seconds and
`{"error":"rate_limited","message":"..."}`), `503` machine offline
(`machine_offline`) or IdP unreachable (`auth_unavailable`), `500`
(`internal_error`).

### WebSocket pairing

- **Host** (`/v1/relay/machine`): authenticates by `machine_token` hash before
  upgrade (`401` if unknown), marks the machine online and `last_seen_at`, and
  waits for a desktop client. A newer host connection replaces the previous
  host (and its client) with close code `4002`.
- **Desktop** (`/v1/relay/client?machine=<uuid>`): authenticates by user JWT
  (`401`), validates the UUID (`400`), finds the machine (`404`) and checks
  ownership (`403`), then rejects offline machines with `503
  {"error":"machine_offline",...}` **before** the upgrade. A newer desktop
  replaces the previous one (old socket closed with `4001`).
- While paired, text and binary frames are forwarded 1:1 and unchanged. The
  relay never parses or logs them.
- If the desktop closes, the host socket stays open waiting for the next
  client. If the host socket closes, the paired desktop is closed with
  `4004 machine offline`, the machine goes offline and a new desktop is
  rejected with `503`. Deleting the machine closes both sockets with `4003`.
- Close codes: `4001` client replaced, `4002` host replaced, `4003` machine
  deleted, `4004` machine offline, `1008` frame quota exceeded (policy
  violation), `1009` frame too large, `1013` slow peer (bounded queue
  overflow), `1001` server shutting down.

### Limits

| Limit | Value |
| --- | --- |
| WebSocket message / frame size (protocol and relay) | 20 MiB (`MAX_FRAME_BYTES`) |
| JSON request body | 64 KiB (unknown fields are ignored) |
| Per-connection outbound queue | 4 frames, then the pairing closes (`1013`) |
| Relay ping interval | 25 s |
| Simultaneous sockets per account | 64 |
| Simultaneous sockets per relay process | 4096 |
| Active host / desktop per machine | 1 / 1 (new replaces old) |
| HTTP requests per IP | 120 per window (`RATE_LIMIT_HTTP_PER_IP`) |
| Machine mutations per account | 30 per window (`RATE_LIMIT_MACHINE_MUTATIONS_PER_ACCOUNT`) |
| Auth failures per IP (`/v1/me`, `/v1/relay/client`) | 20 per window, then 30 s → 300 s temporary backoff, reset on success (`RATE_LIMIT_AUTH_FAILURES`) |
| Host WS attempts per machine-token hash | 30 per window (`RATE_LIMIT_MACHINE_TOKEN_CONNECTS`), plus the per-IP HTTP limit |
| Registered machines per account | 50 (`MAX_MACHINES_PER_ACCOUNT`) |
| Forwarded data frames | 6000 per window per socket, 12000 per window per account (`RATE_LIMIT_FRAMES_PER_SOCKET`, `RATE_LIMIT_FRAMES_PER_ACCOUNT`) |

Because the E2E protocol base64-encodes a request body inside encrypted JSON
inside a base64url frame, the 20 MiB frame limit is the binding one over the
relay (effective body ceiling ≈ 11 MiB). Larger transfers belong in the host's
own attachment/chunk endpoints, not in one relay frame.

### Rate limits and quotas

All limiter state is in process memory and expires with its sliding window or
temporary backoff; nothing is a permanent ban and a restart clears it. The
client IP is the TCP peer address; only when that peer is loopback or private
(Traefik on the internal network) does the relay use the first valid
`X-Forwarded-For` address, falling back to `X-Real-IP`. The server binds with
`ConnectInfo<SocketAddr>`; tests may send direct requests without a proxy.

- `429` responses carry `Retry-After` (whole seconds) and
  `{"error":"rate_limited","message":"..."}`.
- Auth-failure backoff is per IP, so a noisy IP cannot block accounts from
  other IPs; mutation and frame quotas are per account (`sub`) and independent
  between accounts.
- `relay_machine` authenticates by machine token: it is limited by IP plus a
  short window keyed by the SHA-256 token hash, never by account.
- Only forwarded text/binary data frames from peers count towards the frame
  quotas; relay and protocol pings/pongs do not. Exceeding either quota closes
  the offending socket with `1008` and drops its pairing like a slow peer. The
  per-account frame window lives in server state, so reconnecting cannot reset
  it.

### Metadata and retention

The relay persists only the `machines` table: `id`, `owner_sub`, `name`,
`platform`, `arch`, `host_version`, `public_key`, `token_hash` (SHA-256 of the
machine token), `created_at` and `last_seen_at`. Live sockets, queues and rate
limit counters exist only in process memory. No frame contents, access tokens
or IPs are stored in the database or logged at `RUST_LOG=info`; rows remain
until the owner deletes the machine. See [`docs/CLOUD.md`](../../docs/CLOUD.md)
for the full table and sign-out revocation details.

## Build and test

The relay is its own Cargo workspace (own `Cargo.lock`); it is not a member of
the desktop app workspace. It path-depends on
`../../crates/native-code-cloud-protocol`.

```sh
cd services/relay
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test              # offline: JWT verifier, HTTP API, WebSocket bridge, config
```

`tests/postgres.rs` runs only when `DATABASE_URL` is set and otherwise prints a
skip note:

```sh
docker run --rm -d --name nc-relay-pg -p 55432:5432 \
  -e POSTGRES_USER=relay -e POSTGRES_PASSWORD=relay -e POSTGRES_DB=relay \
  postgres:17-alpine
DATABASE_URL=postgres://relay:relay@127.0.0.1:55432/relay \
  cargo test --test postgres -- --nocapture
docker stop nc-relay-pg
```

## Docker image

The build context is the repository root (the protocol crate is copied in):

```sh
docker build -f services/relay/Dockerfile -t nativecode-relay:dev .
docker run --rm -p 8080:8080 \
  -e DATABASE_URL=postgres://relay:secret@host.docker.internal:5432/relay \
  -e OIDC_CLIENT_ID=native-code-desktop \
  -e OIDC_AUDIENCE=nativecode-api \
  nativecode-relay:dev
```

The image is multi-stage (`rust:1.100-bookworm` → `debian:bookworm-slim`), runs
as non-root UID `10001`, exposes `8080` and starts with `CMD
["nativecode-relay"]`. `curl http://127.0.0.1:8080/v1/health` returns the health
JSON.

## Compose + Traefik example

Do **not** publish port 8080 on the public interface; Traefik terminates TLS for
`relay.nativecode.zeryn.pro` and proxies WebSocket upgrades automatically. Keep
Traefik's read/idle timeouts above the 25 s ping interval (defaults are fine).

```yaml
services:
  relay-db:
    image: postgres:17-alpine
    restart: unless-stopped
    environment:
      POSTGRES_DB: relay
      POSTGRES_USER: relay
      POSTGRES_PASSWORD: ${RELAY_DB_PASSWORD}
    volumes:
      - relay-db:/var/lib/postgresql/data
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U relay -d relay"]
      interval: 10s
      timeout: 5s
      retries: 5
    networks: [internal]

  relay:
    image: nativecode-relay:${RELAY_TAG:-latest}
    restart: unless-stopped
    depends_on:
      relay-db:
        condition: service_healthy
    environment:
      BIND_ADDR: 0.0.0.0:8080
      DATABASE_URL: postgres://relay:${RELAY_DB_PASSWORD}@relay-db:5432/relay
      OIDC_ISSUER: https://auth.nativecode.zeryn.pro
      OIDC_CLIENT_ID: ${OIDC_CLIENT_ID}
      OIDC_AUDIENCE: ${OIDC_AUDIENCE}
      PUBLIC_URL: https://relay.nativecode.zeryn.pro
      RUST_LOG: info
    expose:
      - "8080"
    labels:
      traefik.enable: "true"
      traefik.http.routers.nativecode-relay.rule: "Host(`relay.nativecode.zeryn.pro`)"
      traefik.http.routers.nativecode-relay.entrypoints: "websecure"
      traefik.http.routers.nativecode-relay.tls.certresolver: "letsencrypt"
      traefik.http.services.nativecode-relay.loadbalancer.server.port: "8080"
    networks: [internal, traefik]

volumes:
  relay-db:

networks:
  internal:
  traefik:
    external: true
```

Secrets (`RELAY_DB_PASSWORD`, etc.) belong in the deployment's secret store,
not in committed files. The relay needs outbound HTTPS to the OIDC issuer
(discovery + JWKS) and inbound HTTP from Traefik.

## Database, migrations and backups

Table `machines`:

```sql
id uuid PRIMARY KEY,
owner_sub text NOT NULL,
name text NOT NULL,
platform text NOT NULL,
arch text NOT NULL,
host_version text NOT NULL,
public_key text NOT NULL,
token_hash text NOT NULL UNIQUE,
created_at timestamptz NOT NULL,
last_seen_at timestamptz
-- plus index machines_owner_sub_idx (owner_sub)
```

Migrations live in `migrations/` and run automatically on startup
(`0001_init.sql`, idempotent `CREATE ... IF NOT EXISTS` under
`pg_advisory_xact_lock`).

- **Backup:** `pg_dump`/`pg_dumpall` the relay database on the same schedule as
  the rest of the VPS Postgres data (or `pg_basebackup` / snapshot the volume).
  Dump format `pg_dump -Fc`, encrypted at rest/offsite; a backup contains user
  `sub` identifiers, machine names, public keys and token hashes (never raw
  tokens or access tokens).
- **Restore:** restore into a fresh database, point `DATABASE_URL` at it and
  restart the relay; startup migrates if needed. Machines keep their ids and
  public keys, and existing machine tokens keep working because only their
  hashes are stored.
- **Loss:** without the database, everyone must register their machines again;
  hashed tokens cannot be reversed or recovered.

## What DevOps needs to deploy

1. Build and publish the image from the repository root:
   `docker build -f services/relay/Dockerfile -t <registry>/nativecode-relay:<tag> .`
   (needs the `crates/native-code-cloud-protocol` and `services/relay` paths in
   the context; root `.dockerignore` already trims the rest).
2. Create the Postgres database/user and set `DATABASE_URL`,
   `OIDC_CLIENT_ID` and optionally `OIDC_AUDIENCE` in the relay's environment.
3. Ensure DNS `relay.nativecode.zeryn.pro` and Traefik route
   `Host(relay.nativecode.zeryn.pro)` → relay:8080 (TLS via Traefik).
4. Verify `https://relay.nativecode.zeryn.pro/v1/health` returns
   `"ok": true`, and that Postgres has the `machines` table after startup.
5. Confirm the Zitadel application/API audience matches `OIDC_CLIENT_ID` /
   `OIDC_AUDIENCE`; the relay only verifies tokens and does not create clients.
