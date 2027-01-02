# Verificación

Registro de las comprobaciones reales ejecutadas sobre esta base. No es una
certificación de todas las funciones: las pruebas Rust y de scripts son
automáticas y reproducibles; lo que no se ha ejecutado se indica como
**pendiente** o **no ejecutado**.

> **Nota de publicación:** al preparar el repo para hacerse público se
> sustituyeron por placeholders los identificadores reales de infraestructura
> (IDs de sandbox/snapshot de Instabox y PIDs del equipo de verificación). Las
> capturas de prueba (`docs/screenshots/`), la app móvil (`mobile/`) y el host
> remoto (`host/`) se han excluido del árbol público mediante `.gitignore`; las
> capturas que mostraban rutas locales (`C:\Users\…`) o estado de ventanas del
> equipo se retiraron y el resto son locales/no versionadas. Los resultados
> descritos se mantienen tal cual se ejecutaron.

Última actualización: **2027-01-02**.

## Host Windows x64 (2027-01-02)

Worktree `NativeCode-worktrees/nc-native-2047445919014219-1798897989861`
(rama `nc/native-2047445919014219-1798897989861`, base `dev` `4d83889`,
Native Code v0.9.6). Windows 10.0.26300 x64, Rust 1.100.1 MSVC.

### Qué cambió

- `crates/native-code-host/src/service/windows.rs` y `src/windows.rs`: manager
  de servicio para Windows sin administrador (valor `Native Code Host` en
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`), inicio desacoplado con
  `DETACHED_PROCESS | CREATE_NO_WINDOW`, parada con `TerminateProcess`, manejo
  de Ctrl+C/Ctrl+Break/cierre con `SetConsoleCtrlHandler` y limpieza de
  `HANDLE_FLAG_INHERIT` en los std handles para que el hijo desacoplado no
  retenga la tubería de salida del CLI. `service/windows.rs` sustituye la
  alternativa `schtasks /SC ONLOGON`, que devuelve «Acceso denegado» sin token
  elevado.
- `relay::serve` marca el relay activo con un lock de archivo (`relay.running`)
  en lugar de sondear el PID: Windows reutiliza PIDs cortos y `relay status`
  podía ver su propio PID reciclado como vivo.
- `scripts/package-host-windows.ps1` empaqueta
  `native-code-host-windows-x64.zip` (release sin LTO, strip, 16 CGUs, versión
  comprobada) con `native-code-host.exe`, `LICENSE`, `NOTICE` y
  `docs/licenses/LICENSE-CUA-DRIVER-MIT` más su `.sha256`;
  `scripts/release-native.mjs` lo exige y publica como quinto paquete del host.
- Documentación: `docs/REMOTE_ACCESS.md`, `docs/CLOUD.md`,
  `docs/RELEASES.md`, `docs/DEVELOPMENT.md`, `docs/ARCHITECTURE.md` y
  `CHANGELOG.md` `[Unreleased]`.

### Comandos y resultados reales (después del último cambio)

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** |
| `cargo check --manifest-path crates/native-code-gpui/Cargo.toml --locked --all-targets --profile native-dev` | **OK** (solo warning preexistente de `native-code-core/src/store/shared.rs:127` y `tests/relay.rs:88`) |
| `cargo test --locked --profile native-dev -p native-code-host` | **31 passed, 0 failed** (lib 16, host 9, relay 6; `tests/ssh.rs` omitido por falta de `NATIVE_CODE_TEST_SSH_TARGET`) |
| `npm run check:fast` | **OK** — 32 tests: 29 pass, 3 skipped (macOS), 0 fail |
| `npm run check:repo` | **OK — 6 comprobaciones** |
| `scripts/package-host-windows.ps1 --out <temp>` | **OK** — `native-code-host-windows-x64.zip` (9.758.378 bytes, SHA-256 `0cd1d24d…2fbc2`) y `.sha256` verificado con `sha256sum -c`; entradas `native-code-host.exe`, `LICENSE`, `NOTICE`, `docs/licenses/LICENSE-CUA-DRIVER-MIT`; `--version` = `0.9.6` |
| Manual local: `relay key --json`, `relay status --json`, `relay enroll` de prueba y `serve --port 41297 --no-relay` | **OK** — `POST /rpc` responde `401`; `relay status` pasa de `running=false` a `running=true` con el host vivo y vuelve a `false` tras matarlo |
| Manual local: `service install --port 41298`, `service status`, `service restart`, `reg query` y `service uninstall` (HOME temporal) | **OK** — arranca, conserva el puerto al reiniciar, crea/borra el valor de `HKCU\...\Run` y deja `installed=false`, `running=false` |
| Manual local: Ctrl+Break a `serve` en consola nueva (`GenerateConsoleCtrlEvent`) | **OK** — sale con código 0, escribe `Stopping` y borra `running.json` |

### No ejecutado o límites

- No se probó contra el relay real `wss://relay.nativecode.zeryn.pro` (sin
  credenciales de máquina); sí el E2E loopback del host y `native-tls`
  (SChannel) compilado en Windows.
- `tests/ssh.rs` se omite en Windows sin `NATIVE_CODE_TEST_SSH_TARGET`; la app
  sigue sin instalar hosts Windows por SSH (se emparejan por el relay o URL).
- No se compiló ni ejecutó en macOS/Linux en este hilo; los caminos Unix de
  `service.rs`/`home.rs` conservan sus `cfg` y no se añadieron dependencias.

## MCP directos de connectors en el control de turno local (2027-01-02)

Worktree `NativeCode-worktrees/nc-native-2840352092927171-1798898335053`
(rama `nc/native-2840352092927171-1798898335053`, base `dev` `4d83889`).
Windows 10.0.26300 x64.

### Qué cambió

- **Control de turno** (`crates/native-code-core/src/control.rs`):
  `prepare_turn_for_runtime` añade los servidores directos de connectors
  conectados (`direct_control_servers`) a `TurnControl.mcp` solo con la
  capability `connectors` activa; `include_direct_connectors` ignora un
  servicio ausente o credenciales sin resolver y nunca duplica un servidor del
  registro (gana el del registro).
- **Runtime local** (`crates/native-code-gpui/src/runtime.rs`): el control se
  prepara después de resolver las capabilities efectivas y pasa
  `capabilities.connectors`; así un Bot o hilo sin Connectors no recibe los MCP
  directos y el gateway diferido `native_code_mcp` los incluye en
  `find_tools`/`call_tool` (omp, Pi, OpenCode, ACP).
- **Sin duplicados por harness** (`provider.rs`, `provider/acp.rs`,
  `connectors_bridge.rs`): Claude, Codex y ACP omiten los servidores directos
  que ya entrega `TurnControl.mcp`; los bindings de credenciales siguen en
  variables de entorno (`NATIVE_CODE_MCP_<SERVER>_HEADER_N` /
  `_ENV_N`), nunca en argv/config/JSON de gateway.
- **Docs**: `docs/CONNECTORS.md` y `CHANGELOG.md` `[Unreleased]`.

### Ejecutado (Windows x64, 2027-01-02)

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | OK |
| `cargo check --manifest-path crates/native-code-gpui/Cargo.toml --locked --all-targets --profile native-dev` | OK (solo warning preexistente `store/shared.rs:127`) |
| `cargo test ... -p native-code-core --lib --profile native-dev -- control::tests --test-threads=1` | 12 passed, 0 failed (incluye `connectors_direct_servers_join_turn_control_with_gateway_bindings`) |
| `... -- connectors_bridge::tests` | 10 passed, 0 failed |
| `... -- mcp_gateway::tests` | 7 passed, 0 failed |
| `... -- provider::tests::connector_direct_servers_are_injected_once_in_codex_and_claude` | 1 passed, 0 failed |
| `... -- provider::tests::control_layer` | 3 passed, 0 failed |
| `... -- provider::acp::tests::` | 21 passed, 0 failed |
| `... -- provider::pi::tests::` | 8 passed, 0 failed |
| `npm run check:fast` | OK (32 tests: 29 pass, 3 skipped) |
| `npm run check:repo` | OK (6 comprobaciones) |
| `native-code.exe connectors list --json '{}'` (app instalada en ejecución) | OK: GitHub y Cloudflare conectados por MCP directo (`connected: true`, `backend: direct`) |

### No ejecutado o límites

- La app instalada en ejecución (`0.9.6`, PID ajeno al worktree) es anterior a
  este cambio y no se reinició ni reemplazó (regla del hilo: no matar la app en
  ejecución). Por eso no se lanzó un `sessions.start` real con omp contra el
  binario nuevo; la inyección en `TurnControl.mcp` y en la config del gateway
  queda cubierta por el test determinista de `control::tests`, sin token en
  claro. El bridge remoto ya incluía los directos vía
  `direct_control_servers` en `Gateway::for_servers`.
- Solo Windows x64; no se tocaron `web/`, `main`, release ni
  `crates/native-code-host`.

## Endurecimiento del relay y revocación al cerrar sesión (2027-01-01)

Worktree `NativeCode-worktrees/nc-native-896952063344175-1798841504058`
(rama `nc/native-896952063344175-1798841504058`, base `dev` `4e13da9`,
Native Code v0.9.5). Windows 10.0.26300 x64.

### Qué cambió

- **Rate limiting y cuotas del relay** (`services/relay/src/limits.rs`,
  `api.rs`, `relay.rs`, `config.rs`, `main.rs`, `store.rs`, `postgres.rs`):
  ventanas deslizantes en memoria con backoff temporal progresivo (sin bloqueo
  permanente), `429 rate_limited` con `Retry-After`, IP de cliente por
  `ConnectInfo<SocketAddr>` con `X-Forwarded-For`/`X-Real-IP` solo desde peer
  loopback/privado, cuota de mutaciones por cuenta, backoff por fallos de auth
  en `/v1/me` y `/v1/relay/client`, límite por hash de token de máquina en
  `/v1/relay/machine`, `Store::count_machines` (memoria y Postgres) con
  `403 machine_limit`, y cuota de frames por socket/cuenta con cierre `1008`
  compartida entre reconexiones. Nuevas variables `RATE_LIMIT_*` y
  `MAX_MACHINES_PER_ACCOUNT`; `main.rs` sirve con
  `into_make_service_with_connect_info`.
- **Revocación al cerrar sesión** (`crates/native-code-core/src/cloud/oidc.rs`,
  `service.rs`, `config.rs`): `CloudAccounts::sign_out` revoca el refresh token
  best-effort en `POST {issuer}/oauth/v2/revoke` (timeout ~3 s configurable en
  `CloudConfig.revoke_timeout`) antes de borrar la entrada del Vault; ignora
  fallos de red/5xx/timeout y nunca expone el token.
- **Tests nuevos**: rate limit HTTP (ráfaga, `Retry-After`, recuperación,
  aislamiento por IP y por cuenta), backoff de auth progresivo y reset por
  éxito, límite por hash de token de máquina, límite de máquinas, cuotas de
  frames por socket y por cuenta (incluida reconexión), tráfico realista
  (128 chunks binarios + 16 RPC en rondas de 4 concurrentes) y revocación al
  cerrar sesión (orden antes de borrar, fallo 500, timeout y sesión sin refresh
  token). El mock OIDC añade `/oauth/v2/revoke`.
- **Docs**: `docs/CLOUD.md` (tabla de límites y cuotas, códigos de error y
  cierre, variables de entorno y «Metadatos y retención»),
  `services/relay/README.md`, `docs/ACCOUNTS.md` y `CHANGELOG.md`
  `[Unreleased]`.

### Ejecutado (Windows x64, 2027-01-01)

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --manifest-path services/relay/Cargo.toml -- --check` | OK |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | OK |
| `cargo check --locked --all-targets --profile native-dev --manifest-path crates/native-code-gpui/Cargo.toml` | OK (solo warning preexistente `store/shared.rs:127`) |
| `cargo test --manifest-path services/relay/Cargo.toml --locked` | 40 passed, 0 failed (15 unit + 8 api + 7 limits + 1 postgres omitido sin `DATABASE_URL` + 9 ws) |
| `cargo clippy --manifest-path services/relay/Cargo.toml --locked --all-targets -- -D warnings` | OK |
| `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --lib --profile native-dev -- cloud::tests -- --test-threads=1` | 37 passed, 0 failed |
| `node scripts/check-repo.mjs` | OK (6 comprobaciones; 580 enlaces válidos) |
| `npm run check:fast` | OK (32 tests: 29 pass, 3 skipped, 0 fail) |

### No ejecutado o límites

- Sin verificación en vivo contra `relay.nativecode.zeryn.pro` ni cambios en
  VPS/Traefik/`web/` (fuera de alcance; DevOps gestiona infraestructura y
  Zitadel).
- El test de integración de Postgres (`tests/postgres.rs`) se omite sin
  `DATABASE_URL`; los tests de memoria cubren `count_machines` y las cuotas.
- Sin compilación ni pruebas en Linux/macOS en este hilo (solo Windows x64);
  el código nuevo no añade APIs de SO específicas.
- No se tocó la UI ni la app abierta; los tests de `cloud::tests` usan el
  proveedor OIDC mock en loopback (sin red externa).

## Relay fase 3: host y escritorio por el túnel E2E (2027-01-01)

Rama `nc/native-5670349819018110-1798832416496` sobre `dev` (`6e84c22`).
Se implementa el transporte por el relay en `native-code-core` y
`native-code-host`, y el flujo de emparejamiento en Settings → Connections.
`services/relay` y `web/` no se tocan.

### Ejecutado (Windows x64, 2027-01-01)

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | OK |
| `cargo check --manifest-path crates/native-code-gpui/Cargo.toml --locked --all-targets --profile native-dev` | OK (solo warnings preexistentes) |
| `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-host --test relay --profile native-dev -- --test-threads=1` | 6/6 OK |
| `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-host --lib --profile native-dev -- relay::tests --test-threads=1` | 6/6 OK |
| `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --lib --profile native-dev -- remote::relay::tests --test-threads=1` | 6/6 OK |
| `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --lib --profile native-dev -- cloud::relay::tests --test-threads=1` | 4/4 OK |
| `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev -- settings::pages::connections::tests --test-threads=1` | 4/4 OK |
| `npm run check:fast` | OK |
| `node scripts/check-repo.mjs` | OK |

Cubre: handshake E2E y RPC (`environment.describe`, `projects.list`,
`audit.list`) contra un relay WS falso en loopback y el motor real del host;
clave fijada incorrecta rechazada sin respuesta; `503 machine_offline` →
«Machine is unreachable» y recuperación al conectar el host; reinicio del host
y reconexión del escritorio; peticiones concurrentes por un solo túnel;
enroll/status/unlink con permisos `0600` en Unix, validación de UUID/token,
rotación de clave, revocación del dispositivo del relay; mapeo de URL/cierres/
errores HTTP/backoff; cliente HTTP de `POST/GET/DELETE /v1/machines` con JWT;
UI GPUI de registro (comando de un solo uso, copiar, lista, borrar) y bloqueo
sin sesión.

### No ejecutado

- Verificación en vivo contra `https://relay.nativecode.zeryn.pro` con Zitadel
  real (no hay credenciales/sesión en este entorno; se probó el protocolo real
  contra un relay WS falso).
- Compilación Linux x64 y macOS x64/arm64 (solo Windows x64 aquí).
- Captura visual de la app real; la UI se cubrió con pruebas GPUI de widgets.
- Servicio systemd/launchd con `serve --relay` en una máquina real.

## Cloudflare MCP directo (2027-01-01)

Rama `nc/native-4001279440603242-1798833597216` sobre `dev` (`6e84c22`).
Windows 10.0.26300 x64. No se tocó `web/`, la app abierta del usuario ni `main`; sin release ni merge.

### Cambios

- `connectors/catalog.rs`: `DirectSupport::Cloudflare` y app curada `cloudflare` (Developer, `composio_slug: cloudflare`, monograma CF, accent `0xf38020`).
- `connectors/direct.rs`: detección Vault > `CLOUDFLARE_API_TOKEN` > `CF_API_TOKEN`, `CLOUDFLARE_MCP_URL` (`https://mcp.cloudflare.com/mcp`), `CLOUDFLARE_TOKEN_ENV` (`NATIVE_CODE_CONNECTORS_CLOUDFLARE_TOKEN`), `cloudflare_ready/source/hint` y `DirectServer::Http` `cloudflare` solo si la preferencia no es Composio.
- `connectors/cloudflare.rs`: sonda real `initialize` + `notifications/initialized` + `tools/list` (JSON/SSE, `Mcp-Session-Id`, 8 s por petición, máximo 4 páginas, errores redactados).
- `connectors/service.rs`: `Cloudflare API token` en el Vault (tags `connectors`/`cloudflare`), `save_cloudflare_token`/`forget_cloudflare_token`/`cloudflare_token`/`cloudflare_test`; snapshot con `cloudflare_token_saved`; Cloudflare nunca necesita API key de Composio y con preferencia `Direct` sin token no cae en silencio a Composio.
- `connectors/http.rs`: `HttpResponse.headers` para reenviar `mcp-session-id`.
- `connectors_bridge.rs`: Cloudflare se inyecta por el camino `DirectServer::Http` existente en Claude (`Bearer ${VAR}`), Codex (`bearer_token_env_var`), ACP y control; el token nunca va en argv ni en `NATIVE_CODE_CONNECTORS_MCP`.
- UI (`marketplace/mod.rs`, `detail.rs`): bloque Cloudflare con campo enmascarado, Save/Forget/Test, estado (conectado directo con token en Vault / entorno, token guardado, sin conectar), enlace a API tokens y selector Auto/Direct/Composio; assets `cloudflare.svg` y marca en `tool/connectors.rs`.
- Docs: `docs/CONNECTORS.md`, `CHANGELOG.md` [Unreleased], `docs/ATTRIBUTION.md`.

### Checks ejecutados (Windows, tras el último cambio)

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK**; solo aviso preexistente `HistoryRevision::matches` y `imap-proto`. |
| `cargo test --locked -p native-code-core --profile native-dev connectors:: -- --test-threads=1` | **OK — 65 passed, 0 failed** (incluye Vault save/forget/validación, prioridad Vault > env, `direct_servers` respetando preferencias, `environment_for`, snapshot/fallback, sonda MCP con mocks JSON/SSE/401/redacción, bridge Claude/Codex/ACP/control sin secretos en argv). |
| `cargo test --locked -p native-code-gpui --bin native-code --profile native-dev marketplace:: -- --test-threads=1` | **OK — 29 passed, 0 failed** (incluye `marketplace_cloudflare_card_detail_and_token_states`, `every_catalog_app_has_a_brand_mark...` y conteos Developer=6). |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** (94 archivos obligatorios, 255 includes, 566 enlaces, 1030 archivos sin secretos). |
| `npm run check:fast` | **OK — 29 passed, 3 skipped** (scripts macOS). |
| Sonda real sin token: `POST https://mcp.cloudflare.com/mcp` `initialize` sin `Authorization` | **HTTP 401**, `WWW-Authenticate: Bearer realm="OAuth", resource_metadata="https://mcp.cloudflare.com/.well-known/oauth-protected-resource/mcp", scope="user:read account:read"`, cuerpo vacío. El cliente lo mapea a un error accionable (test con `MockTransport` 401). |
| Metadata OAuth real | `GET /.well-known/oauth-authorization-server` **200**: `issuer`/`authorization_endpoint`/`token_endpoint`/`registration_endpoint` en `https://mcp.cloudflare.com`, `protected_resources: ["https://mcp.cloudflare.com/mcp"]`, `code_challenge_methods_supported: ["S256"]`. `GET /.well-known/oauth-protected-resource/mcp` **200** con `resource`, `authorization_servers`, `scopes_supported: ["user:read","account:read"]`. |
| Sonda real con token (`initialize` + `tools/list`) | **No ejecutada**: no había `CLOUDFLARE_API_TOKEN`/`CF_API_TOKEN` ni token en el Vault en este entorno. El handshake queda cubierto con `MockTransport` (JSON y SSE, sesión, paginación, 401) y el 401 real sin token. |
| Linux x64 / macOS | **No compilado ni probado** en este hilo; sin APIs de SO nuevas. |
| App real / capturas | **No ejecutada** (no se lanzó otra instancia para no interferir con la app abierta); la superficie se cubrió con el test GPUI de bounds/click. |

### Límites y pendientes

- OAuth 2.1 + DCR: metadata verificada, flujo navegador + callback loopback + refresh en Vault **no implementado**; no hay botón «Sign in with Cloudflare».
- La sonda `Test` no ejecuta tools; `tools/list` se corta a 4 páginas.
- En Pi/Omp/OpenCode y ACP reanudado los servidores directos no se inyectan (comportamiento previo); el agente usa el bridge/CLI.

## Perfil de cuenta premium y privado (2027-01-01)

Rama `nc/native-1551787546946979-1798832574780` sobre `dev` (`6e84c22`),
Windows 10.0.26300 x64. Sin tocar `web/`, sin release.

### Qué cambió

- **Core (`crates/native-code-core/src/cloud/profile.rs`, `types.rs`, `mod.rs`)**:
  `mask_email` (`a•••@g•••.com`; conserva primera letra del local y del host +
  TLD; inválidos → `•••`), `normalize_display_name` (trim, 1–60 caracteres,
  vacío = sin override), `validate_avatar` (extensión PNG/JPG/JPEG/WebP, ≤ 10 MB,
  formato real y dimensiones ≤ 8192), `LocalProfile` (resolución compartida de
  nombre/iniciales/avatar: override local → foto del IdP → iniciales) y
  `LocalProfileStore` (`<data dir>/profile.json` atómico + `avatars/` con
  nombre único por cambio; borra solo copias propias; `show_email` oculto por
  defecto). `CloudProfile` del IdP no se muta.
- **GPUI (`cloud_ui.rs`)**: `CloudState` guarda el perfil local y `show_email`;
  `VisibleProfile` resuelve identidad + email enmascarado/revelado; avatar
  local vía `ImageSource` de archivo con fallback a iniciales; `account_row`
  muestra nombre/email resueltos y botón ojo (revelar/ocultar) sin abrir
  Settings; `sidebar_account_label` nunca lleva el email completo si está
  oculto. `onboarding.rs` usa el perfil resuelto.
- **Settings → Account (`settings/pages/account.rs`, `settings/mod.rs`)**:
  hero card con avatar grande anillado, nombre resuelto, email + switch
  **Show email** (`aria_label`, persistido), badge de sesión, **Edit profile**
  (nombre + **Change photo** con diálogo nativo `prompt_for_paths` validado en
  background + **Remove photo** + preview, Guardar/Cancelar, feedback inline),
  Manage account, Sign out, relay/estado y privacidad. Mantiene
  `settings-row-account-profile` / `settings-row-account-waiting`.
- **Shell (`shell.rs`, `shell/account.rs`)**: el `CloudState` se inicializa con
  el data dir; fila sidebar/rail y onboarding reflejan los overrides al
  instante. `set_profile_root` solo en tests.
- **Docs**: `docs/ACCOUNTS.md` (privacidad por defecto, overrides locales,
  code map, límites incluido que Zitadel no se actualiza por API sin scopes
  nuevos), `CHANGELOG.md` `[Unreleased]`.

### Comandos y resultados reales (después del último cambio)

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (sin diffs) |
| `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --lib --profile native-dev -- cloud::profile::tests -- --test-threads=1` | **7 passed, 0 failed** (máscara en varios formatos + inválidos, nombre, resolución de overrides, round-trip del store, avatar inválido/fuera de `avatars/`, `profile.json` corrupto) |
| `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev -- shell::account::tests shell::onboarding::tests -- --test-threads=1` | **18 passed, 0 failed** (incluye email enmascarado por defecto + toggle desde Settings y desde el ojo del sidebar sin abrir Settings, editar nombre/avatar con PNG temporal y propagación al sidebar, quitar foto, Cancelar y nombre inválido inline) |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK** (ver fila siguiente) |
| `npm run check:fast` | **OK** — 32 tests: 29 pass, 3 skipped (macOS), 0 fail |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones**, 565 enlaces en 67 archivos |

### No ejecutado o límites

- No se abrió la app ni se capturó pantalla (se cubre con tests GPUI
  deterministas por `debug_bounds`/estado; la instancia abierta del usuario no
  se tocó).
- Solo Windows x64 compilado/probado; sin APIs de SO nuevas fuera de `cfg(...)`.
- La actualización de nombre/avatar en Zitadel no se implementó (requiere
  scopes/management API no solicitados por el cliente público); los overrides
  son locales y el `CloudProfile` del IdP queda intacto.
- El avatar se guarda tal cual (sin recorte/reescalado; EXIF conservado).

## Cuentas propias y relay E2E (2027-01-01)

Rama `nc/native-5826864666392607-1798815256262` sobre `dev` (`7282d0a`).
Se añaden el crate compartido `native-code-cloud-protocol` (handshake X25519 +
HKDF-SHA256, `welcome`, frames `req`/`res` AES-256-GCM con AAD por dirección e
id, límites y pruebas), el servicio `services/relay` (workspace Cargo propio;
API `/v1/health`, `/v1/me`, `/v1/machines`, sockets `/v1/relay/machine` y
`/v1/relay/client`, verificación JWT OIDC/JWKS con recarga por `kid`, store en
memoria y Postgres con migración automática, Dockerfile y README), y los
documentos [`CLOUD.md`](CLOUD.md) y
[`ADR 0009`](adr/0009-cuentas-propias-y-relay.md). No se tocan la app/UI,
`crates/native-code-core/src/remote.rs` ni `crates/native-code-host`.

| Check | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` (Windows) | **OK** (3m03s); solo el aviso preexistente `HistoryRevision::matches` y el aviso `imap-proto`. |
| `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-cloud-protocol --all-targets -- -D warnings` | **OK**. |
| `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-cloud-protocol` | **25 passed + 1 doctest**, 0 failed. |
| `services/relay`: `cargo fmt --check` · `cargo clippy --locked --all-targets -- -D warnings` | **OK** · **OK**. |
| `services/relay`: `cargo test --locked` | **OK**: 11 unit (config y JWT/JWKS), 8 API (store en memoria + auth), 1 Postgres (se omite sin `DATABASE_URL`), 5 WebSocket (puente real con el protocolo E2E, sustitución de cliente, caída de host, borrado y auth); 0 failed. |
| Postgres real (`docker run postgres:17-alpine` + `DATABASE_URL=… cargo test --locked --test postgres`) | **1 passed**: doble migración idempotente, CRUD, hash único, `touch_machine` y aislamiento de dueño. |
| `docker build -f services/relay/Dockerfile -t nativecode-relay:verify .` (contexto raíz) | **OK** (136 MB, runtime `debian:bookworm-slim`, UID 10001). |
| Contenedor de la imagen contra Postgres | **OK**: `/v1/health` → `200 {"ok":true,"service":"nativecode-relay","version":"0.1.0"}`; `/v1/me` sin token → `401`; `/v1/relay/machine` sin token → `401`; la migración creó `machines` con índice `machines_owner_sub_idx` y `machines_token_hash_key`. |
| `node scripts/check-repo.mjs` · `npm run check:fast` | **OK — 6 comprobaciones** · **OK — 29 passed, 3 skipped** (scripts macOS). |
| Plataformas | Windows: app workspace + protocolo. Linux (contenedor Debian bookworm): compilación release y ejecución del relay dentro de la imagen. No ejecutado en macOS; sin UI nueva. |
| App real y despliegue | No se levantó la app del usuario ni se desplegó en el VPS; pendiente DevOps y fase 3 (transporte host↔escritorio por el relay). |

## Botijo avatars (2026-12-31)

Branch `nc/native-1582711701604443-1798722092164` on `dev` (based on `4bf2665`,
merged `origin/dev` through `fb88636`). Real app runs used their own
`NATIVE_CODE_DATA_DIR`, user folder and an invented `harbor` project; the
user's open app was not touched.

**Changes.** `native_code_core::botijo` ports Botijo 0.4.0 and replaces Bloub;
`bots/avatar.rs` rasterises it in the background in the app and synchronously
under `cfg(test)` (a test has no frame loop, and a pending still finishing
mid-test woke the window with an extra frame that advanced the composer motion
clock); the still shelf evicts only finished drawings so pending views are
still repainted when their rasterisation lands. `bots/look.rs` is the new
editor. See "Avatares" in [BOTS.md](BOTS.md#avatares).

| Check | Observed result |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` (Windows) | **OK**; only the known `imap-proto` notice and the pre-existing `HistoryRevision::matches` warning. |
| `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui -p native-code-host --all-targets --profile native-dev` | **OK** (exit 0); only pre-existing warnings (`shared.rs`, `malibu.rs`, `web/service.rs`, `runtime.rs`, `shell.rs`, `transcript.rs`, `user_links.rs`, `bots/rooms.rs` test, `activity_tests.rs`); none in the Botijo files. |
| Same check on Linux x64 (`native-code-linux`, Ubuntu 20.04 container) | **OK**; not run on a Linux desktop. |
| Same check on macOS x64 (MacBook Pro Intel over SSH) | **OK**. The connection dropped before the core tests ran there, so on macOS the port is compiled, not tested or seen. |
| Core tests: `botijo`, `project_appearance`, `bot::`, `desktop_preferences`, `app_access`, `mobile` on Windows; `botijo` on Linux | **200 passed, 1 ignored** on Windows; **7 passed** on Linux. Re-run after the final changes: `botijo` **7 passed**, `project_appearance` **8 passed**, `bot::` **117 passed**. The `botijo` ones compare the port with drawings and motion recorded from the original 0.4.0 engine. |
| GPUI sweep: `bots::`, `project`, `notifications`, `usage`, `unified_nav`, `rooms`, `composer` (334, in five processes with `--test-threads=1`) | **328 passed, 6 failed** before the final fix: `opening_a_session_card_uses_the_shared_sidebar_state`, `bot_chat_renders_the_pending_agent_interaction_card_above_its_composer`, `a_document_deleted_by_the_desktop_while_its_bot_is_inactive_returns_to_documents`, `banked_cards_require_confirmation_cancel_without_claiming_and_hide_when_empty`, `focused_new_button_starts_a_blank_thread_in_the_current_project` and `first_submit_moves_the_painted_composer_down_without_resizing_chat`. The first five also fail by themselves in a clean `dev` checkout at `2e475be`; `first_submit_...` passes 10/10 there and failed 10/10 here while async still rasterisation repainted mid-test; after rasterising stills synchronously under `cfg(test)` it passes here too. |
| Targeted GPUI tests after the final fix (`--test-threads=1`) | **OK, 0 failed**: `bots::avatar` **8 passed** (including `a_full_shelf_keeps_the_drawings_still_on_their_way`), `conversation::composer_motion_tests::first_submit_moves_the_painted_composer_down_without_resizing_chat` **1 passed**, `settings_color_popover_follows_its_mascot_when_the_window_resizes`, `sidebar_bot_card_paints_a_large_avatar_with_name_context_and_time`, `pinned_bot_hero_card_paints_the_centered_tile_and_reopens_the_chat`, `sidebar_right_click_opens_bot_menu_outside_the_bot_and_edits_its_look`, `room_editor_sidebar_and_delete_flow_render_and_persist` and `bots_column_is_bots_only_without_the_projects_section` (1 each), `bots::tests::room` **6 passed**. |
| `node scripts/check-repo.mjs` · `npm run check:fast` | **OK — 6 checks** · **OK — 29 passed, 3 skipped** (macOS-only scripts). |
| Real app on Windows | Sidebar, chat, composer, room, profile and every tab of the editor seen in the dark theme at 1x and 2x; sidebar, chat, composer and the editor's Cast tab also in the light theme. Native notifications and the phone were not looked at. |
| CPU over 8 s with five Bots on screen, `native-dev`, busy machine | Window active: 12.3 % of a core before, 14.5 % now. Window in the background: 11.9 % before, 1.2 % now. Private memory: 175 MB before, 122 MB now. One run each, so read them as an order of magnitude. |

## Aviso proactivo de actualizaciones disponibles (2026-12-31)

Rama `nc/native-4323881268939982-1798727859491` sobre `dev` (`2e475be`).
Windows 10.0.26300 x64, Rust 1.100.1, Node 24.22.3. No se tocó la app abierta
del usuario (`%APPDATA%\ai.esagra.nativecode`, 0.9.3) ni `main`; no hubo
release ni merge.

### Cambios verificados

- `notifications/updater.rs`: `Updater` persiste la versión descartada
  (`native-code.dismissedUpdate`), guarda el error de instalación para la
  tarjeta, limpia el descarte al instalar o cuando un check manual confirma una
  versión nueva (un check fallido o al día conserva el descarte) y expone el
  view-model `notice()`. Re-check al recuperar foco solo si la fase es
  `Idle`/`Current` y pasaron ≥30 min desde el último check; el poll sigue cada
  4 h y los fallos en segundo plano no emiten error visible.
- `notifications/app_update.rs`: `AvailableUpdateNotice` renderiza la tarjeta
  en la pila superior derecha compartida (mismo `Updater` que Ajustes y el pie
  de barra lateral): notas del feed convertidas a viñetas limpias (máx. 12,
  160 caracteres por viñeta, 3 visibles y «What's new» para expandir), botones
  con anillo de foco y `tab_index`, progreso de descarga/instalación, error
  inline con «Try again» y «Later»/X para descartar sin robar foco. Sin
  animación añadida (compatible con reduce-motion).
- `shell/notifications.rs`: la tarjeta se inserta en la pila solo cuando
  `notice()` devuelve algo; los errores de instalación ya no duplican la
  tarjeta genérica de error. `shell.rs` llama al re-check de foco al activarse
  la ventana.
- Builds sin instalación nativa (`Phase::Disabled`/`Idle`), versión al día
  (`Current`) o descartada para esa versión: no se muestra nada; Ajustes sigue
  ofreciendo la actualización y un check manual la vuelve a mostrar.

### Checks ejecutados (Windows, tras el último cambio)

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| `cargo check --manifest-path crates/native-code-gpui/Cargo.toml --locked --all-targets --profile native-dev` | **OK** (solo aviso preexistente `HistoryRevision::matches` sin uso en `native-code-core`). |
| `cargo test ... -p native-code-core --profile native-dev app_update -- --test-threads=1` | **OK — 11 passed, 0 failed** (feed firmado, versiones, artefactos, instalación/rollback). |
| `cargo test ... --bin native-code --profile native-dev notifications:: -- --test-threads=1` | **OK — 23 passed, 0 failed**: incluye `notice_tracks_available_progress_dismissal_and_errors`, `stale_focus_check_waits_for_the_interval_and_skips_busy_phases`, `dismissed_version_loads_independently_of_the_feed_config`, `dismissed_versions_parse_from_json_or_plain_text`, `release_note_bullets_are_plain_and_limited` y el test visual `available_update_card_offers_update_now_progress_and_later` (tarjeta en pila 360 px a 12 px del borde, notas, expandir, progreso 42 %, click en **Update now** contra endpoint loopback rechazado → error inline y «Try again» visible, **Later** persiste la versión y oculta la tarjeta con `Action::Install` aún en Ajustes, nueva versión 9.9.10 reaparece). |
| `npm run check:fast` | **OK** — higiene, versión y 32 tests de scripts (29 pass, 3 omitidos de macOS). |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** (94 archivos obligatorios, 259 includes, 515 enlaces, 963 archivos sin secretos). |
| Linux x64 / macOS | **No compilado ni probado** en este hilo. El código nuevo es Rust/GPUI sin APIs de SO nuevas (solo `std::time::Instant`, `std::path` y el store existente). La integración de teclado/foco usa primitivas compartidas y el mismo layout de notificaciones multiplataforma. |
| App real / capturas | **No ejecutada**: no se lanzó otra instancia para no interferir con la app abierta del usuario; la superficie se cubrió con el test visual GPUI de bounds/click. |

## Conversación premium: burbuja con adjunto, tarjetas de background jobs y reentrancia GPUI (2026-12-31)

Rama `nc/native-6486498129406169-1798722094971` sobre `dev` (`4bf2665`).
Windows 10.0.26300 x64, Rust 1.100.1, Node 24.22.3. La app abierta del usuario
y `main` no se tocaron.

### Causas encontradas

1. **Burbuja de usuario con imagen.** En el chat layout, una prompt de una sola
   fila no recibía ancho medido (`split_prompt_width` devolvía `None`) y el
   contenedor de fotos (`flex_col().items_end()`) se dimensionaba por su
   max-content. Con la captura adjunta la burbuja medía **3158 px** en una línea
   y, al estar alineada a la derecha, desbordaba 2265 px por la izquierda
   (`left=-2265` a 1000 px de ventana; el test de regresión lo reprodujo antes
   del arreglo). Las filas de una sola prompt con adjuntos reciben ahora un
   ancho definido con tope de 36rem y el wrapper/burbuja llevan `w_full` /
   `max_w_full`, de modo que el texto envuelve dentro de la columna.
2. **Background jobs largos en texto plano.** `Transcript::append` parte el JSON
   de una interjección en filas de `ROW_BYTES`; `phases::job(&Row)` decodificaba
   solo la primera fila, fallaba el parseo y `Body::Interjection` caía al
   `note_card` gris con «Show more». El nuevo `phases::job_at(rows, at)` une
   todas las filas del mensaje antes de decodificar; lo usan fases, panel de
   actividad, caché de turnos, origen del job y el popover Workers. Cubierto con
   un job de comando largo (> 2 KB) partido en varias filas.
3. **`RefCell already borrowed` repetido en el log.** El aviso venía de
   `gpui_util::log_error_with_caller` (target vacío) cuando `on_input` de
   `gpui-pre` llamaba a `handle.update` con el `App` ya prestado: un diálogo
   nativo modal (selector de archivos, etc.) bombea mensajes de la ventana
   durante el `update` y los eventos se perdían. `on_input` encola esos eventos
   y los entrega en orden al liberar el `RefCell`; test en `gpui_fork_tests`.

### Cambios de UI/UX

- `note_card` usa la misma superficie elevada y lenguaje de estado que las
  tarjetas de job (tile de icono, chip de tono para avisos/bloqueos, cuerpo
  plegable con fade de altura y «Show more» con foco visible).
- El botón «Show more» de la prompt de usuario tiene foco de teclado y anillo
  inset; las fotos adjuntas elevan borde/sombra al hover; los tiles de imagen
  se abren con Enter/Espacio y muestran anillo de foco; los chips de archivo usan
  el tinte de la tinta de la burbuja.
- Se conserva el sistema de diseño y el modo de movimiento reducido.

### Checks ejecutados (Windows, tras el último cambio)

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| `cargo check --locked --all-targets --profile native-dev` | **OK** (solo aviso preexistente de `native-code-core`: `HistoryRevision::matches` sin uso). |
| `cargo test ... transcript::follow_tests::a_user_message_with_a_photo_wraps_inside_a_narrow_chat` | **OK — 1 passed** (regresión: nada de desbordamiento a 1000/600/420 px, tope 576 px, texto envuelto). |
| `cargo test ... expanded_user_chunks_paint_one_aligned_bubble` | **OK — 1 passed**. |
| `cargo test ... transcript::activity_tests::` | **OK — 16 passed**: tarjetas de job (incluido el reporte largo partido en filas), notas plegables, conectores y asientos. |
| `cargo test ... a_long_job_report_split_across_rows_keeps_its_result_card` | **OK — 1 passed** (hilo y chat de Bot). |
| `cargo test ... workers_include_a_long_job_report_split_across_rows` | **OK — 1 passed** junto a `workers_snapshot_lists_active_tasks_and_recent_job_notices`. |
| `cargo test ... input_sent_while_the_app_updates_is_delivered_afterwards` | **OK — 1 passed**; `a_window_notice_sent_while_the_app_updates_is_applied_afterwards` **OK**. |
| `cargo test ... transcript::` (suite del módulo) | **238 passed, 1 failed**: el fallo es el preexistente ya documentado en `dev`, `phases::tests::a_failed_job_stands_out_once_and_routine_ones_join_the_phase`; falla igual antes de este cambio y no guarda relación con él. |
| `npm run check:fast` | **OK** — 29 pass, 3 skipped (macOS). |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones**. |
| `node scripts/gpui-fork/sync.mjs verify` | **OK** — upstream 0.3.9 + 5 parches reproducen `vendor/`. |
| App real `--dev-data --jobs-fixture` con tour `NATIVE_CODE_JOBS_TOUR` (860 px, dark) | **OK** — captura revisada de `Jobs · Results` y `Jobs · Running`: tarjetas premium de background jobs/threads con estado, detalle y superficie; sin abrir la app del usuario. |

No se probó Linux ni macOS en este hilo; el cambio de GPUI es común (solo usa
`AsyncApp::update_window` y el ejecutor foreground), pero no se compiló allí.
Las pruebas de UI se ejecutaron con la app en `--dev-data` aislada; no se
reinició la app abierta del usuario.

## Hotfix 0.9.3 — Bot delegation startup, hidden steers and Bot dictation (2026-12-31)

Branch `nc/native-3884839813711949-1798675902892` on `dev` (`8a32a70`). The
user's open app and `main` were not touched.

**Root cause.** `runtime::read_store` caches a read-only connection opened once
per writer store; that connection registered session identities only for the
sessions that existed when it opened. A session created later (a Bot's
`sessions.start` or a new Bot chat) was unknown to the reader, so
`Store::persisted_session_id` returned `Session no longer exists`. In
`Conversation::load`, `store.follow_ups(id)` failed first and the early return
left `loaded=false`, never ran `run_history_actions`, and stranded the deferred
`install_app_launch` (and its accepted prompt) in the queue forever. Opening
the board view later retried `load` after another reader query had registered
the session, which is why the prompt only left the draft block at the visible
thread's `sentAt`.

**Changes.** `Store::persisted_session_id` resolves a missing handle from the
session table and caches it on the connection (`crates/native-code-core/src/store/shared.rs`),
so readers see sessions created after they opened. Bot chats render the same
dictation button/status as the thread composer and honor Esc and the dictation
preference (`crates/native-code-gpui/src/conversation/bot.rs`).

| Check | Observed result |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK**; only the known `imap-proto` build notice and the pre-existing `HistoryRevision::matches` dead-code warning. |
| Regression captured before the fix: core reader test and `bot_launched_session_sends_its_prompt_without_opening_the_view` against the unpatched `shared.rs` | **FAILED as expected**: core test `Err("Session no longer exists")`; GPUI test panicked with `history must load before the view is opened: Session no longer exists`. Same tests pass after restoring the fix. |
| Core targeted tests (`-p native-code-core --lib store::shared::tests::read_connection -- --test-threads=1`) | **OK — 2 passed**: later writes and sessions created after the reader opened. |
| GPUI targeted tests (`-p native-code-gpui --bin native-code --profile native-dev <filter> -- --test-threads=1`) | **OK**: `bot_launched_session_sends_its_prompt_without_opening_the_view` (1), `sessions_send_steers_a_hidden_thread_created_after_the_reader_opened` (1), `bot_composer_dictation_shows_states_and_inserts_without_sending` (1), `dictation_tests` (3), `button_face_tracks_dictation_state` (1), `delegation_follow_up_steers_same_chain_supersedes_and_retries_without_duplicates` (1), `room_steer_replaces_the_same_room_turn_and_queue_mode_waits` (1), `external_send_steers_or_queues_idempotently_and_preserves_drafts` (1), `bots_send_delegations_with_visible_attribution_cards_and_idempotence` (1), `the_bot_composer_addresses_the_bot_by_name` (1), `sessions_start_enforces_concurrent_sub_agent_limit` (1), `app_actions_are_project_scoped_and_mutation_retries_are_idempotent` (1). |
| `node scripts/check-repo.mjs` | **OK — 6 checks**. |
| `npm run check:fast` | **OK — 29 passed, 3 skipped** (macOS-only scripts). |
| Platforms | Windows x64 only. Changes are platform-neutral Rust/GPUI; Linux/macOS were **not built**. |

## Malibu device-start referral field (2026-12-30)

Branch `fix/malibu-device-ref` on `dev` (`268cdcd`). No live Malibu network
request was made; the running app and `native-dev` were not touched.

**Change.** `crates/native-code-core/src/malibu.rs` sends `ref: "nativecode"`
in the `POST /v1/auth/device/start` JSON body (the documented optional field:
Malibu syntax-checks it and appends it to the returned
`verification_uri_complete`). `referral_url()` remains as a client-side
fallback that keeps `ref=nativecode` if a reply omits it.

| Check | Observed result |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK**; only the known `imap-proto` future-incompatibility notice. |
| Core Malibu tests (`... -p native-code-core --lib malibu:: -- --test-threads=1`) | **OK — 16 passed, 0 failed**. The mock device-start handler asserts the request body carries `client_name` and `ref=nativecode`; the fixture's `verification_uri_complete` already includes `ref=nativecode` and the opened URL still ends in `&ref=nativecode`. |
| `node scripts/check-repo.mjs` | **OK — 6 checks**. |

## Malibu referral links and active free-tier fallback (2026-12-30)

Branch `feat/malibu-referral` on `dev` (`0ca29d8`). Runs used an isolated
`CARGO_TARGET_DIR` under `%TEMP%`; the user's open app, `dev`/`main`,
`native-dev` and GitHub Actions were not touched. No live Malibu network
request was made.

**Changes.** `crates/native-code-core/src/malibu.rs` adds `REFERRAL_REF`
(`nativecode`) and `referral_url()`, which appends `ref=nativecode` while keeping
existing query parameters and any fragment and replacing an older `ref`;
`DeviceAuth::open_url()` returns that attributed URL and `console_url()` does
the same for `CONSOLE_URL`. The GPUI card reuses `referral_url()` for both the
device sign-in browser URL (including "Open browser again") and the
**Malibu Console ↗** upgrade link. `PREFERRED_FREE_MODEL` now points to
`gpt-6-luna-free` (the active Test Drive route with a verified account;
`glm-5.3-flash-free` is retired), so new/unknown-tier signups pick it from the
live catalog and the offline default; Entry Paid and higher keep preferring
`deepseek-v4.1-flash-1214-free` when available.

| Check | Observed result |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK**; only the known `imap-proto` future-incompatibility notice. |
| Core Malibu tests (`... -p native-code-core --lib malibu:: -- --test-threads=1`) | **OK — 16 passed, 0 failed**. New: referral URL keeps `code`, appends `ref=nativecode`, replaces an existing `ref`, preserves fragments and is idempotent; `open_url()` falls back to `verification_uri` with the referral; the full mock device flow (start → `Auth` event → poll → approved) opens `verification_uri_complete?code=…&ref=nativecode` and still connects; tier defaults now pick `gpt-6-luna-free` for Test Drive/unknown, `deepseek-v4.1-flash-1214-free` for Entry Paid/Pro+, and prefer `gpt-6-luna-free` over the retired route when both are advertised. |
| GPUI targeted tests (`... -p native-code-gpui --profile native-dev malibu -- --test-threads=1`) | **OK — 2 passed**: onboarding and Settings → Providers Malibu cards select the new `malibu/gpt-6-luna-free` default and reject locked routes. |
| `node scripts/check-repo.mjs` · `npm run check:fast` | **OK — 6 checks** · **OK — 29 pass, 3 skipped** (macOS-only scripts). |
| Clippy `-D warnings` | **Not clean on the baseline**: `needless_lifetimes` on untouched `error_code` in `malibu.rs`, `redundant_closure` in `store/shared.rs` and `items_after_test_module` in `web/service.rs`; none are in the changed lines. |
| Platforms | Windows x64 only. The changed code is portable Rust/GPUI with no OS-specific branches; Linux and macOS were **not built**. |

Not executed: real browser sign-in against Malibu (network intentionally left
untouched), a live `/v1/models` fetch, and a real model turn.

## Background job cards and duplicate search/thread cards (2026-12-30)

Branch `nc/native-1685696468181698-1798628835218` on `dev` (`9109d7a`). Every
run used its own `CARGO_TARGET_DIR` under `%TEMP%` and isolated data and user
folders; the user's open app, its target, `native-dev`, `dev`/`main` and GitHub
Actions were not touched.

**Causes.** (1) Launch cards were deduplicated only inside one turn. A steer adds
a prompt and therefore a turn, so the `sessions.send` that follows drew a second
card for the same session; the phone had the same rule, and
`Bot::apply_thread_work` kept one `Launch` per thread that had used the session.
(2) Searches were grouped by work phase. Job results, connectors, panels and
prose that the settled turn folds away (or a Bot hides) close a phase without
leaving anything on screen, so the cards ended up touching each other; the dedupe
key also ignored `offset`, which hid page 2 of a query. (3) A job report without
a command was not recognized when its output had a parenthesis, and carried no
duration, title or code.

**Changes.** `TranscriptView::rebuild_rows` keeps each launch card at its first
place and updates it there; `mobile/transcript.rs` and `bot/work.rs` follow the
same rule. `web_search_groups` separates searches only by what the reader sees.
`transcript/job_card.rs` draws running and settled jobs with one shape, using
`JobLaunch`, `readable_command` and `NoticeCard::outcome` from the core.

| Check | Observed result |
| --- | --- |
| Regression tests on the code before the change (same new `dedupe_tests.rs`) | **6 of 8 fail, as expected**: steered thread (2 cards instead of 1), job between searches, folded prose, a Bot's hidden prose, a repeated query and a second page of results. The two that pass are controls: simultaneous searches in one phase and two different threads. |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK**; only the known `imap-proto` future-incompatibility notice. |
| Core tests (`transcript::`, `bot::`, `tool::`, `store::bots`, `--test-threads=1`) | **OK — 174 passed, 0 failed**, including one launch per session with its learned times, `JobLaunch`, `readable_command`, `outcome` and a report whose output has parentheses. |
| GPUI `transcript::` without `follow_tests` | **174 passed, 1 failed**. The failure, `phases::tests::a_failed_job_stands_out_once_and_routine_ones_join_the_phase`, is the one already recorded on `dev`; it fails the same way before this change. Covers `dedupe_tests` (8), the running/completed/failed card shape, borrowed title, code and duration, and keyboard use. |
| GPUI `follow_tests` | **OK — 58 passed**. |
| GPUI `mobile::`, `background_tasks`, `activity::`, `status::`, `bots::cards`, `cli::` | **OK — 56 passed**, including a followed-up session staying on the card of the run that started it. |
| All `bots::`, `conversation::`, `shell::` and `mobile::` GPUI tests (656, in five parallel processes, each with `--test-threads=1`) | **652 passed, 4 failed**: `the_environment_menu_binds_a_sandbox_to_the_thread`, `operator_budgets_api_lists_sets_gates_sends_and_resumes`, `focused_new_button_starts_a_blank_thread_in_the_current_project` and `opening_a_session_card_uses_the_shared_sidebar_state`. Run by themselves three times on this branch and on the code before it, all four also fail on the old code (the last one passed once here, so it is intermittent). |
| `node scripts/check-repo.mjs` · `npm run check:fast` | **OK — 6 checks** · **OK — 29 pass, 3 skipped** (macOS-only scripts). |
| Real captures, before and after | **OK — 20 + 20 PNG** in `docs/screenshots/job-cards/` (not versioned): `{before,after}-{dark,light}-{1600,860}-{results,results-open,running,steered,searches}.png`, from `native-code --dev-data --jobs-fixture` with `NATIVE_CODE_JOBS_TOUR=<folder>`. Before: "started a thread" drawn twice after a steer, separate "Searched the web" cards under a "Ran a tool" line, and an evaluated script shown as "Background job / sent an update". After: one thread card, one `3 web searches · 7 results` group and the new job cards. A sample across both themes and both widths was looked at, with no overlap or overflow. |
| Platforms | Windows x64 only. The change is portable Rust/GPUI without OS-specific code; Linux and macOS were **not built**. |

Not executed: a live provider turn with real background jobs or a real steer (the
states come from fixtures and tests), hover and focus captures, and the phone app
itself (its JSON is covered by tests).

## Malibu free preset in onboarding and Providers (2026-12-30)

Branch `nc/native-3434565391375477-1798599295473` on `dev` (`bcb7860`).
All runs used an isolated `CARGO_TARGET_DIR` under `%TEMP%` and isolated
app data/user folders (`NATIVE_CODE_DATA_DIR`, `USERPROFILE`, `HOME`); the
user's open app, `dev`/`main`, `native-dev` and GitHub Actions were not
touched. No real Malibu account approval, API key or chat completion was
used.

**Changes.** `crates/native-code-core/src/malibu.rs` adds the RFC 8628 device
flow (`/v1/auth/device/start` and `/poll`) with backoff/cancel/expiry, live
`GET /v1/models` parsing with `free_access` metadata, tier-aware default
selection, Vault-only key storage (`Malibu API key`, tag `malibu`), the
idempotent Pi `~/.pi/agent/models.json` merge (one-time backup, other
providers preserved, `apiKey` interpolating `$MALIBU_API_KEY`), non-secret
`<data>/malibu.json` state and `apply_harness_env`. `provider::launch_command`
injects `MALIBU_API_KEY` from the Vault into Pi/omp child processes.
`usage::Limit::from_error` also recognizes Malibu's daily free request limit
while leaving `plan_slow_lane_paced` / `plan_slots_busy` retryable.
`crates/native-code-gpui/src/malibu_ui.rs` renders the shared card in
onboarding (first item of the free/provider section) and Settings → Providers,
with **Connect with browser**, user code/browser reopen/cancel, free/locked
model rows with tier reasons, refresh/reconnect/disconnect, and the Pi harness
status/install prompt. Onboarding and Settings both apply
`default_provider = pi` + `default_models["pi"] = malibu/<model>` when a free
model is selected; Settings exposes a search entry for the preset.

| Check | Observed result |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** — no differences. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK** — no warnings from this change; only the pre-existing `imap-proto` future-incompatibility notice. |
| Core Malibu tests (`cargo test --locked ... -p native-code-core --lib malibu:: -- --test-threads=1`) | **OK — 14 passed, 0 failed**: mock HTTP server device start/poll (pending, `slow_down`, approved, 503 retry, denied/expired/invalid_grant, timeout, cancel), Vault storage/update/delete without duplicates, offline and 401/429 catalog errors with no key leakage, `free_access` parsing and tier defaults/fallbacks, Pi config create/merge/backup/invalid-JSON/idempotency/remove, state round-trip without secrets, env injection without argv. |
| Core usage-limit test (`... -p native-code-core --lib exhausted_accounts_wait_for_all_windows_and_resume_only_when_armed`) | **OK — 1 passed** (includes `Daily free request limit reached. Resets at 00:00 UTC.`, `quota_exhausted`, and retryable Malibu pacing codes). |
| Targeted GPUI tests (`cargo test --locked ... -p native-code-gpui --profile native-dev <filter> -- --test-threads=1`) | **OK**: `malibu` filter — **2 passed**: onboarding Malibu card first free preset, connected free/locked rows, default chip, locked click ignored, login code/cancel, disconnect confirm + `MalibuDisconnected` clearing defaults; Settings → Providers Malibu group above Accounts/Agents, locked click ignored, model click emits `SettingsEvent::Changed` with `pi` + `malibu/glm-5.3-flash-free`, login/error render. Existing coverage still green: `onboarding` filter **7 passed** (including custom engines, local free servers and the Free API tier form); `providers_page_shows_managed_install_update_progress_and_errors`, `custom_engines_section_lists_and_saves_engines` **1 passed each**. |
| `node scripts/check-repo.mjs` | **OK — 6 checks** (required files, version, no Actions, includes, Markdown links, secret scan). |
| `npm run check:fast` | **OK — 29 pass, 3 skip** (macOS-only script skips), editor bundle and GPUI fork checks unchanged. |
| Live API probe (unauthenticated) | `GET https://api.malibu.tech/v1/models` returned four `free_access` routes (`glm-5.3-flash-free` `test_drive` / `verified_account`, `deepseek-v4.1-flash-1214-free` `entry_paid` / `active_paid_subscription_or_deposit`, `deepseek-v4.1-flash-1214-uncensored-free` and `gpt-6-luna-free` `pro_plus` / `pro_max_or_unlimited_subscription`). `POST /v1/auth/device/start` with `client_name` returned `device_code`, `user_code`, `verification_uri`, `verification_uri_complete`, `expires_in: 600`, `interval: 5`. The probe code was not approved and no key was issued; live auth approval and a real model turn are **not executed**. |
| Visual check (isolated app/fixtures) | Screenshots in `%TEMP%\nc-malibu-shots` (outside the repo): `onboarding-disconnected-dark.png` (isolated `--dev-data` binary, fresh data dir: Malibu card first under **FREE PRESETS & CUSTOM ENGINES** with **Connect with browser**), `onboarding-connected-dark.png` (seeded fixture Vault key + cached catalog: Connected, Test Drive allowance, four free rows with locked reasons and `Free` badge), `providers-dark/providers-1.png` and `providers-light/providers-1.png` (Settings → Providers via `scripts/perf/settings-run.ps1 -Mode tour -Pages providers -Look wide[,light]`: Malibu group first above Accounts/Agents, default line, Pi harness install prompt with verified v1.11.0 · 59 MB). The onboarding capture shows an unrelated pre-existing "shortcut already in use" toast because the user's main Native Code instance owns the global hotkey. A temporary core integration seeder created the fixture Vault/state and was removed afterwards. |
| Platforms | Windows x64 only in this verification. The new code is portable Rust/std/ureq with no OS-specific branches; pinned Pi downloads remain Windows x64 in `runtime-lock.json` and macOS/Linux show the manual Pi install hint (not built here). |

Not executed: full core/GPUI suites, macOS/Linux builds, a real Malibu
device approval, or a live Pi chat turn against Malibu.
## Arreglos de rendimiento de la auditoría: transcripción, presupuestos y persistencia (2026-12-30)

Rama `nc/native-3600006428066497-1798600252098` sobre `dev` (`bcb7860`),
Windows 11 x64, Rust 1.100.1. Datos y binarios aislados en el directorio de
trabajo temporal del worktree; no se tocó la app abierta del usuario, `dev` ni
`main`. La lista completa de cambios y lo pendiente está en
[`docs/PERFORMANCE.md`](PERFORMANCE.md).

**Implementado.** P0-1 (pasos 1-2 y 6): caché `ToolFacts`/`Arc<ToolCall>` en la
transcripción, fases, grupos web, paneles de actividad, tarjetas y turnos Git;
agrupación de actualizaciones de streaming en un parche por frame (sin cruzar
`finished`, aprobaciones, preguntas, entrega, configuración, worktree,
background ni título). P0-2: presupuestos de Bots desde `budget_overview` en
memoria, tick sin candado, refresco tras registrar gasto y recomprobación en
segundo plano antes de lanzar. P1-1: un candado por hilo al leer extractos en
Projects & threads. P1-2: `Store::session_account_id` y
`Store::save_turn_info` ligeros, con paridad nativa/compartida/remota. P1-6:
`fuzzy_score` y montículo top-40 en core; nombres de fichero puntuados en
segundo plano en la paleta. P1-8: segundos sin frames con hilo principal >50 %,
última operación de interfaz en el watchdog, retenedores/esperas lentas del
almacén, contador `transcript:tool_parse` y resumen de arranque en `info`.
P3-2/P3-3 y P0-3 paso 4 parcial: CPU/memoria en Windows/Linux, vigilantes Linux
sin directorios ignorados, cachés acotadas a 256 y pragmas SQLite
(`WAL`, `synchronous=NORMAL`, `cache_size=-65536`).

**Medido (replay de `scripts/perf/fake-claude-stream.py`, 8 s tras 3 s de
calentamiento, `REPLAY_TOOLS` a 16 KB, binario `native-dev` de esta rama):**

| Escenario | Antes (informe de auditoría) | Después (esta rama) |
| --- | --- | --- |
| 300 herramientas de 16 KB + texto | Principal 70-85 %; 1 fps | 36 fps de media (mín. 26), principal 18,1 % de media (máx. 28,1 %), `transcript:tool_parse=0` en régimen |
| 800 herramientas de 16 KB + texto | 0 fps desde el segundo 6; congelada | 34,9 fps de media (mín. 25), principal 16,1 % de media (máx. 21,7 %), ningún segundo sin frames, `transcript:tool_parse=0` |

**Comprobaciones ejecutadas.**

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --all -- --check` | OK |
| `cargo check --locked --all-targets --profile native-dev` | OK |
| `npm run check:fast` | OK — 29 pasan, 0 fallan, 3 omitidas (32) |
| Core: `usage_ledger::budget` (incluye `overview_blocks_from_memory_like_the_store_query`) | OK — 4 pasan |
| Core: `search::tests` (incluye paridad del montículo top-40) + `store::tests::session_account_id_and_turn_info_match_full_agent_settings` | OK — 9 pasan |
| Core: `store::shared::tests::light_account_and_receipt_never_decode_blocks` | OK — 1 pasa |
| Core: `store::shared::tests::writer_cache_reuses_blocks_until_another_connection_writes` y `snippets_are_cached_by_session_and_updated_at` | OK — 2 pasan (reutilización de caché, rechazo de escritor obsoleto, 120 extractos filtrados por `updated_at` y persistentes al reabrir) |
| Core: `resources::tests` (incluye `host_usage_reports_memory_pressure_and_cpu`) | OK — 2 pasan |
| Core: `mcp_registry::tests::health_cache_stays_bounded_after_a_thousand_servers` | OK — 1 pasa |
| GPUI: `bots::tests::scheduler_tick_returns_while_the_store_lock_is_held` | OK — termina en <5 ms con el candado retenido en otro hilo |
| GPUI: `search::tests::app_search_debounce_scope_keyboard_and_stale_results` | OK — 1 pasa |
| GPUI: `runtime::stream_coalesce_tests` | OK — 2 pasan |
| GPUI: `transcript::` | 220 pasan, 1 falla: `a_failed_job_stands_out_once_and_routine_ones_join_the_phase`, fallo preexistente en `dev` ya documentado arriba |
| GPUI: `transcript::user_links::tests::hover_card_caches_stay_bounded_after_a_thousand_links` | OK — 1 pasa |
| `cargo fmt --all -- --check` y `cargo check --locked --all-targets --profile native-dev` tras el último cambio de código (`conversation.rs`) | OK |

**No ejecutado / pendiente.** No se compiló para Linux ni macOS en esta rama
(solo Windows; los cambios nuevos de plataforma están bajo `cfg(windows)` y
`cfg(target_os = "linux")`). No se repitieron los bancos de contención de
almacén ni las mediciones de paleta/Projects; los tiempos de `write_rows` con
15 MB no cambian hasta la migración a bloques por fila (P1-14), que no se hizo.
El resto de partidas de la lista de la auditoría (P0-1 pasos 3-5, P0-3 pasos
1-3, P1-3/P1-4/P1-5/P1-7, P2-1 a P2-5, P3-1) quedan pendientes y se detallan
en `docs/PERFORMANCE.md`. P2-6 tiene debounce de 250 ms sin medir el
redimensionado de 5 s con el candado ocupado; P1-1 tiene extractos cacheados
pero no se midió el tiempo de 120 hilos; P0-3 paso 2 tiene caché de bloques
pero aún codifica y escribe el blob completo dentro del candado. P1-4 queda
parcial: suscripción de plan y carga de conversación salen del hilo de interfaz,
pero `active_capabilities`, `budget_block_for_send` y el resto de accesos
siguen pendientes; no se ejecutó el test de «candado retenido 2 s» para abrir,
cambiar y enviar.

### Ronda 2: conexión de lectura, guardado preparado, capacidades y listas (2026-12-30)

Rama rebasada sobre `dev` (`986a635`, tras integrar #222) y forzada con
`--force-with-lease`; conflicto en `docs/VERIFICATION.md` resuelto conservando
ambas entradas. Solo Windows x64; no se probó Linux/macOS.

- **P0-3 paso 1 (item 8):** `Store::open_reader`/`runtime::read_store` con
  conexión `READ_ONLY` cacheada por escritor, `snapshots` compartido, lectura
  de historial, paginación, extractos, presupuestos, plan, uso de barra y
  ajustes migrantes a la conexión de lectura. `main` precalienta el lector.
- **P1-4 (item 9):** generación de capacidades e invalidación; caché en
  `Shell::active_capabilities`; presupuesto de envío en memoria publicado por
  Bots/Shell; carga de conversación y suscripción de plan fuera del candado;
  comprobación de recuperación de edición por lector.
- **P0-3 paso 2 (item 11):** `prepare_shared_write` mezcla y codifica JSON
  fuera del candado; `commit_prepared_write` verifica ticket y escribe en
  `BEGIN IMMEDIATE`; reintento ante ticket obsoleto. No medido el candado con
  15 MB ni implementado bloques por fila (P1-14).
- **P2-2 (item 15 parcial):** Email con `ListState`; Inbox con caché de
  `visible_items` invalidada por fuente/búsqueda/filtros/equipos/revisión/minuto.
- **P2-4/P2-5/P2-6 (item 16 parcial):** `session_observations` por sesión con
  limpieza; Browser/PiP ocultos sin `tick`; chats ocultos cada 2 s; debounce de
  estado de ventana de la ronda anterior.

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --all -- --check` | OK |
| `cargo check --locked --all-targets --profile native-dev` | OK |
| Core: `prepared_blob_write_rejects_stale_tickets_and_external_edits`, `read_connection_sees_later_writes_without_the_writer_lock`, `writer_cache_reuses_blocks...`, `snippets_are_cached...` | OK — 4 pasan |
| Core sonda `probe_prepared_write_of_a_long_thread` (`--nocapture`, `native-dev`) | 5 MB: preparar 30,3 ms / commit con candado 29,4 ms (máx 30,3); 15 MB: preparar 91,3 ms / commit con candado 88,9 ms (máx 90,1); **objetivo <20 ms no cumplido** (UPDATE del blob; requiere P1-14) |
| GPUI: `runtime::persistence::tests` | OK — 9 pasan |
| GPUI: `budget_` (incluye `budget_send_gate_reads_memory_while_the_store_lock_is_held`) | OK — 5 pasan |
| GPUI: `active_capabilities_reads_the_cache_while_the_store_lock_is_held` | OK — 1 pasa |
| GPUI: `inbox::ui::tests` | OK — 9 pasan |
| GPUI: `email::ui::tests::a_message_with_remote_images_draws_its_banner_blocked_and_shown` | OK — 1 pasa |
| GPUI: `shell::needs_you_tests` (tras bajar el sondeo y el escaneo móvil) | OK — 6 pasan |

Pendiente de esta ronda: peor frame de Email/Inbox con 200/1.000 elementos,
prueba de 200 sesiones abiertas y cerradas, y el test de «candado retenido
2 s» para abrir, cambiar y enviar en
la app real. P0-1 pasos 3-5, P1-3, resto de P1-5, P1-7, P1-14, P2-3, P2-1 y
P3-1 siguen abiertos; P2-4 conserva sondeos sin canales `watch`. El commit de
guardado preparado mide ~89 ms con 15 MB en `native-dev` (no cumple <20 ms
hasta bloques por fila).

## Tarjetas web agrupadas, dedupe de búsquedas y caché de `web_search` (2026-12-30)

Rama `nc/native-1397496904567901-1798586826223` sobre `dev` (`e2bd0df`).
Datos aislados con `NATIVE_CODE_DATA_DIR`/`USERPROFILE` temporales; no se tocó
la app abierta del usuario, `dev`/`main`, `native-dev` ni GitHub Actions.

**Diagnóstico.** En la sesión real `Developer` (OMP, 1 209 bloques y 628
llamadas de tool) la base guarda 17 `web_search` con `callId` distintos y 17
consultas distintas (sin ids ni queries exactamente repetidas en los bloques
persistidos): el transcript no duplicaba eventos ni el streaming creaba filas
de más. El problema era la presentación: cada `web_search` se dibujaba como
tarjeta completa, siempre visible fuera del plegado del trabajo, con 3
resultados y su botón de ampliar; las tandas de 5–10 búsquedas del agente (por
ejemplo 409–410, 440–441, 444–445 y 1034–1035) apilaban varios miles de
píxeles y consultas afines devolvían los mismos resultados. En el core,
`web_search` no reutilizaba respuestas para consultas idénticas.

**Cambios.**
- `crates/native-code-core/src/web/service.rs` añade una caché acotada (LRU
  de 64 entradas, TTL 5 min) en `WebService::search` por proveedor resuelto,
  consulta normalizada (espacios), `limit`, `offset` y `freshness`; los errores
  no se guardan y `save_config` la invalida. `providers.rs` deriva `Hash` en
  `Freshness`.
- `crates/native-code-gpui/src/transcript.rs` y `measurements.rs`: campo
  `Body::Tool.web_group` con `WebSearchSummary`; `collect_web_search_groups`
  agrupa las búsquedas de una misma fase aunque haya bash/read/reasoning entre
  ellas y corta en prosa, prompts, `web_fetch`/`web_docs`, imágenes, visuales y
  artefactos. Las filas miembro no se renderizan por separado; la presentación
  deduplica consultas iguales normalizando espacios, elige la llamada
  representante (completada con más resultados primero) y conserva todos los
  recuentos de estado.
- `crates/native-code-gpui/src/transcript/tools/web.rs`: tarjeta de grupo
  plegada por defecto (`N web searches · M results`), chips de hasta 3
  consultas + `+N`, chip `×N` para duplicados, contadores running/failed/
  cancelled, cabecera `Role::Button` con `aria-expanded`, foco visible y
  activación Enter/Espacio; animación con `Disclosure`/`Motion` existentes y
  `reduce-motion`; `WebCard` admite modo embebido y al expandir conserva los
  resultados y **Show N more results**.
- `fixtures.rs` y `shell/web_tour.rs`: hilos `Web · Grouped searches` y
  `Web · Grouped states` (páginas `grouped` y `grouped-states`).
- `CHANGELOG.md` ([Unreleased], inglés), `docs/SEARCH.md` y
  `docs/ARCHITECTURE.md`.

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** — sin diferencias. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK** — core, host y gpui; solo el aviso no bloqueante preexistente de `imap-proto`. |
| Tests core dirigidos (`... -p native-code-core --profile native-dev --lib web:: -- --test-threads=1`) | **OK — 18 passed, 0 failed, 1 ignored** (`real_duckduckgo_search_and_public_fetch`): incluye caché LRU/TTL/límite de entradas, errores no cacheados, limpieza al guardar settings y CLI/MCP compartiendo caché. |
| Tests GPUI dirigidos (`... -p native-code-gpui --profile native-dev transcript::tools::web -- --test-threads=1`) | **OK — 20 passed, 0 failed**: agrupación colapsable, teclado Enter/Espacio, dedupe con `×2`, trabajos intercalados, separación por prosa/lectura, estados running/failed/cancelled y ancho 320. |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones**. |
| `npm run check:fast` | **OK** — 29 pass, 3 skip macOS. |
| Verificación visual aislada | **OK** — `native-code.exe --dev-data --web-fixture` con tour (`NATIVE_CODE_WEB_TOUR`) y capturas PNG en `docs/screenshots/web-group/` (no versionadas): `before-dark-1600-stacked.png` (binario previo a este cambio, `Proyectos/NativeCode/.../native-code.exe` del 29-dic, sobre las mismas filas de fixture: 4 búsquedas apiladas, 2 visibles en el viewport), `after-dark-1600-grouped.png`, `after-light-1600-grouped.png`, `after-dark-860-grouped.png`, `after-light-860-grouped-states.png` y `after-dark-1600-grouped-expanded.png` (resultados y **Show 2 more results**). Revisadas: claro/oscuro, 1600/860, sin desbordes; el grupo ocupa una tarjeta compacta frente a las tarjetas apiladas. |
| Plataformas | Solo Windows x64 en esta verificación; el cambio no añade APIs por SO (Rust/GPUI puro). Linux/macOS no compilados aquí. |

No se ejecutó la suite completa de `native-code-core` ni de `native-code-gpui`.

## Versión de escritorio para macOS (2026-12-29)

Rama `nc/native-2756183097748970-1798571797567` sobre `dev` (`0debaf1`). Rust
1.101.0 y Node 22.24.0 en el Mac; 1.100.1 y 24.22.3 en Windows. Se probó en un
**MacBook Pro Intel** (`x86_64`, macOS 15.8.5, build 24H350) por SSH, con datos
aislados (`NATIVE_CODE_DATA_DIR` y `--dev-data`). **No se ejecutó en Apple
Silicon** y no se publicó nada. Las capturas no están versionadas.

### Compilación y paquetes

- `scripts/package-macos.sh --out … --arch x64` (release, `x86_64-apple-darwin`):
  `NativeCode_0.9.0_x64.dmg` (44,3 MB) y `NativeCode_0.9.0_x64.zip` (39,4 MB),
  cada uno con su `.sha256`; `shasum -a 256 -c` OK.
- El `.dmg` monta con `Native Code.app` y el enlace `Applications`; el `.zip`
  se extrae con `ditto -x -k`; en ambos `codesign --verify --deep --strict` OK y
  `Contents/MacOS/native-code --version` imprime `Native Code 0.9.0`.
- Firma **ad-hoc** (`flags=0x2(adhoc)`, `TeamIdentifier=not set`), `lipo -archs`
  = `x86_64`. `Info.plist`: `CFBundleIdentifier=ai.esagra.nativecode`,
  `LSMinimumSystemVersion=12.3`, `CFBundleIconFile=native-code.icns`,
  `NativeCodeDataMode=native-code-data`, `NSAppleEventsUsageDescription`;
  `Contents/Resources/licenses` con `LICENSE`, `NOTICE`, `LICENSE-BLOUB-MIT`,
  `LICENSE-CUA-DRIVER-MIT`, `LICENSE-GPUI-APACHE`, `LICENSE-MERMAID-MIT`,
  `hugeicons.LICENSE`, `dark-plus.LICENSE`, `native-editor.LICENSE.txt` y
  `material-icons.LICENSE`.
- **arm64**: `scripts/package-macos.sh --arch arm64` cruza desde el Mac Intel y
  deja `NativeCode_0.9.0_arm64.dmg` y `NativeCode_0.9.0_arm64.zip` con su
  `.sha256`; `shasum -a 256 -c` OK, `lipo -archs` = `arm64` en el binario, en el
  `.app` del `.dmg` y en el extraído del `.zip`, y `codesign --verify --deep
  --strict` OK. No se ha ejecutado (un Intel no corre arm64). `verifyMacosPackages`
  con los cuatro paquetes ad-hoc reales (x64 y arm64) los reconoce sin objetivos
  de updater y `ghReleaseArgs` los incluye.
- Node en el Mac: `node --test scripts/bundle-native-macos.test.mjs
  scripts/package-native.test.mjs scripts/native-update.test.mjs` → **26/26**
  (sin omitidas; incluye la notarización simulada de macOS y el script de menú
  del tarball de Linux).

### Interfaz y plataforma

Sobre las builds reales (release y `native-dev`), con una librería inyectada
por `DYLD_INSERT_LIBRARIES` en el proceso propio para enviar eventos y capturar
sus ventanas; no se concedió ningún permiso TCC:

- Arranque con onboarding de 3 pasos y Marketplace desde el paso 2; ventana
  principal, sidebar, composer y selector de proveedor.
- **Semáforos nativos** y barra de menús (`Native Code`, Archivo, Editar, Ver,
  Ventana, Ayuda) con sus atajos Cmd; `Settings…` y `Quit Native Code` desde el
  menú funcionan y el proceso sale limpio.
- **Bandeja**: `NSStatusItem` con la plantilla monocroma 18×18, tooltip y menú
  `Hide/Show Native Code`, `Quick Composer`, `Quit Native Code`; ocultar y
  mostrar la ventana desde el menú cambia su visibilidad sin matar el proceso.
- **Quick Composer** desde el menú de la bandeja: panel flotante 680×155 con el
  campo enfocado, proveedor y acciones (`start`, `start and open`).
- **Cerrar la ventana** con el botón rojo la oculta, el proceso sigue vivo con
  el icono del Dock; `open -a` (reopen del Dock) recupera la misma instancia y
  la ventana vuelve visible y con foco. No se creó un segundo proceso.
- **Dock lateral** (panel `GPUIPanel` 497×640 en el borde derecho, no activante,
  `ignoresMouseEvents=1` en reposo): al llevar el puntero sobre la pestaña pasa
  a `0` y se despliega (botón +), y al salir vuelve a `1`; pulsar el botón abre
  el menú del dock y le da foco de teclado (`key=1`), y la ventana principal
  recupera el foco al hacer clic en ella. Se corrigió que AppKit dibujaba sombra
  y marco alrededor del rectángulo vacío: el panel pasó a ser un `NSPanel`
  **borderless** no activante (`setHasShadow(false)`,
  `setTitlebarSeparatorStyle(None)` y `setStyleMask(Borderless |
  NonactivatingPanel)` en `platform/macos.rs`; medido `style=0x80`,
  `hasShadow=0`, `canBecomeKeyWindow=1`). El usuario confirmó en pantalla que,
  tras desactivar la sombra y dejar el panel borderless, el dock se ve limpio
  sin rectángulo ni línea alrededor.
- **Teclado**: Tab recorre el foco con anillo visible, la barra de búsqueda y
  los campos de texto aceptan escritura sintética.
- **Settings → General**: Ask the screen muestra que falta el permiso de
  Grabación de pantalla (`Allow…` + `Shortcut`) y Quick Composer muestra
  `⌘⇧Space from any app.` sin error de registro. Las filas de **Advanced**
  (`Menu bar icon`, `Keep running when the window closes`) no se vieron en
  pantalla porque el desplazamiento sintético no llegó a la lista; su efecto sí
  (icono en la barra presente y cerrar oculta sin salir).
- **Permisos**: al arrancar apareció el diálogo del sistema de permiso de
  notificaciones (no se respondió). No se concedió Grabación de pantalla.

### Vault en macOS

- **Llavero**: app release lanzada en la sesión gráfica (`open -a` con
  `--env NATIVE_CODE_DATA_DIR=…`): al arrancar creó `vault/vault.ncv` con
  `"key_mode": "keyring"` y sin clave en claro en el archivo; Settings → Vault
  mostró **Ready**; se añadió la entrada `OpenAI prueba` y el valor no aparece
  en `vault.ncv`; tras salir con el menú y relanzar, el vault se abrió solo con
  la entrada presente.
- **Sin Llavero accesible** (app lanzada por SSH, donde el Llavero de inicio
  devuelve `User interaction is not allowed`): Settings → Vault muestra el aviso
  con la causa («No system keyring is available… Unlock the login keychain in
  Keychain Access, or protect the vault with a master passphrase.») y el alta
  con passphrase; se creó un vault `"key_mode": "passphrase"` (la passphrase no
  está en el archivo); tras reiniciar aparece **Unlock your vault** (Locked) y
  con la passphrase pasa a **Ready**.
- El vault con clave en el Llavero queda abierto solo en la sesión gráfica; en
  SSH el sistema no da acceso al Llavero y cae a passphrase, como en Linux sin
  Secret Service.
- **Build ad-hoc distinta**: con una build nueva (otra CDHash), macOS mostró su
  diálogo de permiso para acceder a la llave del vault creado por la build
  anterior. Tras pulsar «Permitir siempre» (lo hizo el usuario), la entrada ya
  no aparecía en el Llavero —`NoEntry` por la API, y el listado completo de
  contraseñas genéricas no muestra ninguna `ai.esagra.nativecode.vault`— y el
  vault quedó `Unavailable` («The system keyring has no key for this vault…»).
  Con la misma build sí abre. Queda pendiente explicarlo con una build estable
  (Developer ID); la entrada de prueba del Llavero no dejó restos.

### Tests y checks

- Mac, Node: `bundle-native-macos.test.mjs`, `package-native.test.mjs`,
  `native-update.test.mjs` → 26 pasan, 0 fallan.
- Windows (Rust 1.100.1): `cargo fmt --all -- --check` OK;
  `cargo check --locked --all-targets --profile native-dev` OK;
  `cargo clippy --locked -p native-code-core -p native-code-gpui
  -p native-code-host --all-targets --profile native-dev -- -D warnings` OK;
  `cargo test --locked -p native-code-core --lib app_update` → 11/11;
  `cargo test --locked -p native-code-gpui --bin native-code -- --test-threads=1
  global_hotkey tray:: dock:: ask_screen:: settings:: vault` → 158/158;
  `npm run check:fast` OK.
- Mac (Rust 1.101.0): `cargo clippy --locked -p native-code-core
  -p native-code-gpui -p native-code-host --all-targets --profile native-dev --
  -D warnings -A clippy::items_after_test_module` OK sobre el estado final (dos
  avisos nuevos de 1.101 en código ajeno a este cambio: `git_picker.rs` y
  `pickers.rs`).
- Windows (estado final tras el último cambio de código): `cargo fmt --all --
  --check` OK, `cargo check --locked --all-targets --profile native-dev` OK,
  `cargo clippy … -- -D warnings` OK y `npm run check:fast` OK.

No ejecutado: ejecución en Apple Silicon, captura real de Ask the screen con
ScreenCaptureKit, disparo del atajo global sintetizado, entrega real de
notificaciones, firma Developer ID y notarización con certificado real,
actualización desde un feed firmado publicado, edición en el editor con IME y
accesibilidad.

## Versión de escritorio para Linux (2026-12-29)

Rama `nc/native-4294401946981863-1798564948475` sobre `dev` (`27995f7`), Rust
1.100.1. Todo se hizo en contenedores de Docker Desktop (x86_64) con datos aislados
(`NATIVE_CODE_DATA_DIR`), Xvfb y **GPU por software**. No se ha probado en un PC con
Linux, escritorio completo y GPU reales, ni en ARM64. La VPS de pruebas no respondió
por SSH, así que no se usó. Las capturas no están versionadas.

### Compilación y paquetes

- `scripts/package-linux.sh` dentro de `scripts/linux/Dockerfile` (Ubuntu 20.04):
  release correcta y tres paquetes con su `.sha256`: `.deb` 34,5 MB, `.AppImage`
  46,6 MB y tarball 50,3 MB. `sha256sum -c` y `desktop-file-validate`, correctos.
- El ejecutable pide como mucho glibc 2.30 y solo enlaza xkbcommon, xcb, libgcc y
  glibc; OpenSSL y D-Bus van dentro.

| Sistema limpio | Paquete | Instala y CLI | Ventana desde la entrada de menú |
| --- | --- | --- | --- |
| Ubuntu 24.04 | `.deb` | Sí | Sí |
| Ubuntu 24.04 | `.AppImage` (`--appimage-extract-and-run`, sin menú) | Sí | Sí |
| Ubuntu 22.04 | `.deb` | Sí | Sí |
| Debian 12 | `.deb` y tarball | Sí | Sí |
| Fedora 41 | tarball | Sí | Sí |
| Ubuntu 20.04, Debian 11 | `.deb` | Sí | **No** sin GPU: «No GPU adapter found» |

`apt remove` deja el sistema sin restos de la app.

En Ubuntu 22.04 y Debian 12 la ventana salía **negra** con el Vulkan por software de
su Mesa (23.2 y 22.3). La app lo aparta al arrancar y pinta por OpenGL cuando no hay
otra cosa; la tabla es posterior a ese arreglo.

### Interfaz

Con capturas de cada pantalla en openbox (sin bandeja, llavero ni compositor), XFCE
(con los tres) y sway (Wayland):

- Onboarding, inicio, Projects, Needs you, Inbox, Email, To-dos, Artifacts,
  Automations, Marketplace, Settings (General, Keybindings, Vault) y alta de un Bot.
- Un turno de chat completo con streaming contra un motor local de prueba compatible
  con OpenAI, terminal integrado y teclado español (`ñ é ú ç @ €`).
- Vault con llavero (la clave queda en Secret Service y el archivo no la contiene) y
  con passphrase, incluido el error cuando no coinciden.
- Dock (reposo, hover, chat, menú), chat en ventana propia y Ask the screen con
  `Alt+Q`, región y colores correctos.
- Bandeja: icono, clic, menú y aviso de «sigue en marcha». Sin bandeja, cerrar la
  ventana termina el proceso con código 0.
- Wayland: onboarding y ventana principal; dock y Ask the screen no se ofrecen.
- CLI: `--version`, `--help` y `status --all --grant`. Sin `DISPLAY` ni
  `WAYLAND_DISPLAY`, la app lo dice y sale con código 1.
- CPU sin GPU: unos dos núcleos con la ventana enfocada y animaciones a la vista,
  1 % minimizada.

Sin ejecutar: actualización real desde un feed firmado con paquetes de Linux, sonidos,
envío real de correo, el navegador integrado, Computer Use sobre el PC, KDE y GNOME.

### Tests y checks

- **Linux** (Ubuntu 24.04, `--test-threads=1` por proceso):
  - Core: 1563 tests, 1556 pasan, 6 ignorados. `rejected_idle_falls_back…` falló en
    paralelo y pasa solo.
  - App: 1427 tests, 1421 pasan, 1 ignorado. `the_environment_menu…` pasa solo. Fallan
    cuatro que también fallan en `dev` sin estos cambios: `grouped_endpoint_expansion…`
    (aserción de depuración de `mermaid-rs-renderer`), `focused_new_button…`,
    `a_failed_job…` y `banked_cards…`.
  - Host: 13 de 13. El test ignorado del atajo X11 pasa con Xvfb.
- **Windows**:
  - Core: 1542 tests, 1535 pasan y `real_browser_end_to_end…` falló en paralelo y pasa
    solo.
  - App: 1423 tests, 1418 pasan. `the_environment_menu…` pasa solo y fallan los mismos
    tres de `dev` (`focused_new_button…`, `a_failed_job…`, `banked_cards…`).
- `cargo clippy --all-targets -- -D warnings` en core y app: limpio en Windows y Linux.
- `cargo fmt --all -- --check`, `cargo check --locked --all-targets --profile
  native-dev`, `node scripts/check-repo.mjs` y `npm run check:fast` (31 tests, 28
  pasan, 3 omitidos): correctos en Windows.

## Marketplace virtualizado y filas flex en toda la app (2026-12-29)

Rama `nc/native-8786386217302397-1798552777869` sobre `dev` (`091d55e`),
Windows 10.0.26300 x64, Rust 1.100.1. Todo se midió con datos aislados
(`NATIVE_CODE_DATA_DIR`, `USERPROFILE`/`HOME` y proyecto temporales), 2500 apps
remotas en `connectors/catalog-cache.json` y 300 skills descubiertas, usando
`CARGO_TARGET_DIR=C:/nc-target-perf` para no tocar el `native-dev` ni la app
abierta del usuario. Las capturas y perfiles quedaron en `C:/nc-target-perf`
(no versionados).

### Causas raíz encontradas

- **Sin windowing de tarjetas en Marketplace**: cada frame reconstruía y
  medía el árbol de todas las tarjetas visibles del catálogo (4 por categoría
  en la vista curada y hasta 60 en resultados de búsqueda). Teclear reconstruía
  las 60 tarjetas de Apps por carácter; el pico medía ~24,6 ms y la media
  ~18,4 ms en esta máquina (≈40–54 fps), con `shape:chars` de miles de
  caracteres y layout/pintura de las 60 tarjetas en cada frame.
- **Rejilla CSS de Taffy en otras vistas**: además de Marketplace, quedaban
  `.grid()`/`.grid_cols()` en Bots (`machine.rs`, `workplace.rs`), onboarding,
  Settings (`widgets.rs`), usage dashboard y visuals. Taffy re-mide el subárbol
  de cada celda varias veces por pase; en las migraciones se cambia por filas
  flex equivalentes.
- **Sondas de ancho duplicadas**: Marketplace tenía dos `canvas` de ancho
  (`catalog_anchor` y `surface_anchor`) que podían disparar notificaciones
  independientes al cambiar columnas.

### Cambios

- `marketplace/mod.rs`: `Marketplace` pasa de un `ScrollHandle` con scroll
  libre a un `ListState` + `list()` que virtualiza la página entera en filas
  (`MarketRow`: cabecera, bloque superior, preámbulo con toolbar/avisos/chips,
  cabecera de sección, **fila de tarjetas** —como máximo `cols` tarjetas—,
  cuerpo vacío/carga, detalle y pie). Solo se construyen y miden las filas
  cerca del viewport (`overdraw` de 240 px); `sync_rows()` reconstruye el
  modelo barato de filas solo cuando cambian la derivación (consulta, categoría,
  orden, instantánea, revisión de skills/templates), las columnas responsivas,
  la pestaña o el detalle, y hace `reset` del estado de la lista en ese caso.
  La sonda de ancho es una sola (`surface_anchor` sobre el viewport de la
  lista) y decide a la vez `narrow`, columnas de Apps y columnas de
  Skills/Templates. Las vistas de detalle se mantienen como una única fila.
  Se añade el contador de test `cards_built`.
- `marketplace/skills.rs`, `marketplace/templates.rs`: mismas filas
  virtualizadas para Skills (incluida la paginación con **Show N more**) y
  Templates; los derivados cacheados siguen alimentando cabeceras, conteos y
  tarjetas sin reconstruir el catálogo.
- `primitives.rs`: helpers `grid_row` / `grid_rows` (filas flex con celdas
  `flex_1().min_w_0()` en columna para estirar el hijo y un hueco por celda
  faltante). Sustituyen todas las rejillas CSS de producto: `bots/machine.rs`
  (4 columnas), `bots/workplace.rs` (4), `onboarding.rs` (3),
  `settings/widgets.rs` (segmentado en una fila), `usage_dashboard.rs`
  (tarjetas en 3 columnas) y `visuals.rs` (`Node::Grid` con columnas
  responsivas). `marketplace::card_rows` delega en el helper.
- `shell/marketplace_perf.rs`: el tour admite filtrar temas y anchos de forma
  independiente (`-Look dark,light` ya hace todas las anchuras; `-Look
  light,860` las cruza) y `skill-detail` elige la primera skill ya cargada en
  lugar de capturarla antes de abrir la pestaña Skills.
- Tests nuevos/actualizados: virtualización de resultados de Apps y de
  colecciones de Skills (solo se construyen filas cercanas al viewport, el
  scroll renderiza nuevas filas, la última tarjeta del límite de 60 no se
  construye fuera de pantalla); geometría de `grid_row/grid_rows`; y
  comprobaciones de columnas/anchuras iguales en usage dashboard, onboarding,
  Bots machine/workplace, Settings segmentado y visuals `Node::Grid`.

### Medidas antes/después (mismo arnés y script)

Perfil `native-dev` real con `scripts/perf/marketplace-run.ps1`, datos
aislados y mismas fases. El «Antes» es `dev` en `091d55e` (binario compilado en
`C:/nc-target-perf`); el «Después» es este cambio en el mismo perfil. Las
cifras son `Window::draw` medio/máximo por fase del informe del arnés.

| Fase | Antes (`091d55e`) | Después |
| --- | --- | --- |
| `open:cold` | 10,76 / 20,33 ms | **2,93 / 5,62 ms** |
| `close` | 6,84 / 16,66 ms | **1,52 / 4,33 ms** |
| `tabs:load` | 7,84 / 19,02 ms | **2,98 / 5,46 ms** |
| `tabs:switch` | 11,68 / 23,39 ms | **3,78 / 4,87 ms** |
| `hover:apps` | 14,47 / 14,47 ms | **2,46 / 3,21 ms** |
| `scroll:apps` | 14,16 / 18,42 ms | **2,70 / 4,11 ms** |
| `search:apps` (tecleo, 60 resultados) | 18,38 / 24,62 ms | **3,91 / 6,66 ms** |
| `category:apps` | 7,22 / 14,84 ms | **2,57 / 2,95 ms** |
| `sort:apps` | 12,73 / 13,28 ms | **3,07 / 4,06 ms** |
| `detail:apps` | 9,99 / 18,18 ms | **3,75 / 5,45 ms** |
| `search:skills` | 13,84 / 26,67 ms | **2,33 / 3,34 ms** |
| `category:skills` | 7,11 / 23,11 ms | **1,91 / 4,01 ms** |
| `hover:templates` | 5,44 / 7,84 ms | **2,33 / 2,95 ms** |
| `scroll:templates` | 7,13 / 7,56 ms | **2,64 / 4,47 ms** |
| `resize` (1600/1400/1100/900/860/1200) | 6,51 / 6,66 ms | **2,62 / 3,39 ms** |
| `AVERAGE` del frame log (`draw` medio / peor) | 7,00 / 40,78 ms | **2,70 / 25,53 ms** |
| `busy` / `main` | 6,5 % / 10,9 % | **2,6 % / 7,8 %** |
| CPU total del proceso | 7,41 s | **4,41 s** |
| RSS pico | 129 MB | **121 MB** |

Objetivo de tecleo: peor frame de `search:apps` **24,62 → 6,66 ms** (≈150 fps
en el peor paso; media 3,91 ms ≈ 255 fps), por debajo del objetivo de ≤8–10 ms.
El peor valor del `AVERAGE` (25,53 ms) sigue siendo el primer segundo de
arranque de la app, no una fase de Marketplace. `idle3s:*` sigue en 0 frames.

### Verificación visual real

Tour completo regenerado con el binario final aislado y
`NATIVE_CODE_MARKETPLACE_TOUR`: 24 capturas reales con `PrintWindow` en
`C:/nc-target-perf/shots` (no versionadas): Apps, detalle de app, Skills,
detalle de skill, Templates y detalle de plantilla en oscuro/claro y 1600/860
px. Revisadas capturas de Apps (1600 oscuro), Skills (860 claro), detalle de
skill (1600 oscuro) y Templates (claro/oscuro): sin solapes, sin desbordes
horizontales, 2 columnas en Apps a 1600 y 1 a 860, tarjetas de ancho completo
a 860 y detalle cabe; la barra de scroll y el espaciado conservan el diseño
anterior. Las capturas muestran rutas temporales del perfil aislado y la
detección local de GitHub directo (no se versionan).

### Comprobaciones ejecutadas

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** — sin diferencias. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK** — solo aviso no bloqueante preexistente de `imap-proto`. |
| `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui -p native-code-host --all-targets --profile native-dev -- -D warnings` | **OK** — 0 warnings/errores. |
| Tests Marketplace (`-- marketplace --test-threads=1`) | **OK — 31 passed, 0 failed**: incluye las 2 pruebas nuevas de virtualización (Apps y Skills) y las de caché/invalidación previas. |
| Tests `primitives::tests::flex_grid_rows_keep_equal_columns_and_short_rows_aligned` | **OK — 1 passed**. |
| Tests usage dashboard / onboarding (`-- usage_dashboard`, `-- shell::onboarding`) | **OK — 3 / 6 passed**, con las nuevas comprobaciones de columnas iguales. |
| Tests Bots (`-- bots::tests::machine::`, `-- bots::tests::workplace::`) | **OK** — incluye las comprobaciones de filas de 4 columnas en máquina y workplace. |
| Tests visuals (`-- visuals:: --test-threads=1`) | **OK — 23 passed**: incluye el nuevo test de `Node::Grid` en 2 columnas. |
| Tests Settings (`-- settings::layout_tests:: --test-threads=1`) | **OK — 26 passed**: incluye el segmentado de tema con columnas iguales y las páginas de Settings con filas flex. |
| Tests de superficies clásicas (`shell::classic_surface_tests --test-threads=1`) | **OK — 18 passed**. |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** (archivos, versión 0.8.3, sin workflows, 255 includes, 466 enlaces Markdown, secretos). |
| `npm run check:fast` | **OK** — higiene, bundles, fork GPUI y Node (24 pass, 2 skip macOS). |
| Perfil `native-dev` real, antes y después | **OK** — `scripts/perf/marketplace-run.ps1` con `C:/nc-target-perf/native-dev/native-code.exe`, procesos aislados. |
| Tour visual real | **OK** — 24 PNG en `C:/nc-target-perf/shots` con `-Mode tour` (sin `-Look`, todas las combinaciones). |

### Límites

- Virtualización por filas: las filas fuera del viewport más el `overdraw` no
  se construyen ni aparecen en el árbol de accesibilidad hasta que se hacen
  visibles al hacer scroll (igual que las listas virtualizadas existentes de
  transcript/diff). Los tests de superficie que consultan elementos lejanos
  usan ventanas altas; los nuevos tests de virtualización usan 760 px y
  comprueban explícitamente que la tarjeta 60 no existe.
- El tamaño del scrollbar de una lista virtualizada se afina a medida que se
  miden las filas visibles (modo `Visible` de `ListState`); el contenido de
  detalle se sigue dibujando como una sola fila sin virtualizar (coste medido
  ~3–5 ms).
- No se recompiló el perfil `release` en esta pasada; todas las medidas son
  `native-dev` con el mismo arnés que la pasada #200. No se ejecutó la suite
  completa de `native-code-core`/`native-code-gpui`; la verificación fue
  dirigida a las áreas tocadas, higiene y scripts.

## Inbox con Gitea (2026-12-29)

Nuevo proveedor `gitea` en core, página Inbox y **Settings → Inbox → Services**
(URL base con barra/subruta, token en `gitea-config.json`, detección del repo
por remoto, issues/PRs, detalle, hilo con comentarios y reviews, comentario,
archivos/diff, paginación y glifo `inbox-gitea`).

- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check`:
  OK.
- `cargo check --locked --all-targets --profile native-dev` (con
  `CARGO_TARGET_DIR` temporal propio): OK.
- `cargo clippy --locked -p native-code-core -p native-code-gpui -p
  native-code-host --all-targets --profile native-dev -- -D warnings`: OK.
- `cargo test --locked -p native-code-core --profile native-dev gitea --
  --test-threads=1`: 14 pruebas pasan (URL con barra/subruta/`/api/v1`, remoto
  Git real con `git init`, cabecera `Authorization: token`, config secreta,
  401/404, parseo de issues/pulls/labels/assignees/draft/merged/mergeable,
  paginación por `Link` y `X-Total-Count`, búsqueda asignada/review pedida,
  detalle, hilo, reviews, comentario POST, archivos y diff, y claim de eventos
  `issue_opened`/`pull_request_opened` en automatizaciones).
- `cargo test --locked -p native-code-gpui --profile native-dev gitea --
  --test-threads=1`: 3 pruebas pasan (flujo de conexión/lista en Inbox, glifo
  embebido y fila de Settings).
- `node scripts/check-repo.mjs`: 6 comprobaciones OK.
- `npm run check:fast`: 24 pasan, 2 omitidas por plataforma.
- Verificación visual real en Windows con la app compilada en un target
  temporal, datos aislados y un mock local de Gitea: tema oscuro (Inbox y
  pestaña Code con diff/archivos), tema claro (Inbox, Settings → Inbox con
  Gitea conectado y diálogo Manage con URL, token y ayuda). Capturas locales
  fuera del repo porque `docs/screenshots/` está ignorado.

No probado en esta sesión: conexión contra la instancia Gitea real de la VPS
(el usuario configurará allí su token en la UI) y la publicación real de un
comentario en esa instancia.

## Máquina en el selector de un thread y Bots remotos con lo mismo (2026-12-29)

Sobre `dev` (`affdddc`), Windows 11 x64. Diseño y límites en
[`REMOTE_ACCESS.md`](REMOTE_ACCESS.md).

### Pruebas automáticas

- `cargo fmt --check`, `cargo check --locked --all-targets --profile native-dev`
  y Clippy `-D warnings`: sin avisos.
- `native-code-core`: 1525 en seis procesos; 1518 pasan y 6 se omiten.
  `browser::…real_browser_end_to_end_fixture_workflow` falló en esa tanda y pasa
  a solas.
- `native-code-host`: 13 pasan. `tests/ssh.rs` se omite: no había una máquina
  indicada en `NATIVE_CODE_TEST_SSH_TARGET`.
- `native-code-gpui`: 1401 en ocho procesos; 1395 pasan. De las seis que
  fallaron, una era una expectativa mal escrita de esta rama, ya corregida;
  `the_environment_menu_binds_a_sandbox_to_the_thread` pasa a solas, y las otras
  cuatro son las que ya constan como fallidas en `dev` en la entrada de máquinas
  remotas. La suite entera no se repitió tras la corrección: sí las 40 pruebas de
  las áreas tocadas, y pasan.
- `npm run check:fast`: 24 pasan, 2 omitidas por plataforma.
- El puente se prueba con un host en loopback y servicios simulados: Vault,
  sandboxes, imágenes y MCP, con sus permisos y rechazos. Del escritorio solo se
  prueba qué turnos pueden usarlo.

### En la app real

Con datos, perfil y escritorio de Windows aislados, y un host de prueba en
loopback:

- El binario de `dev` no ofrecía máquinas al abrir un thread. Con esta rama, el
  menú lista este PC y las máquinas con su estado.
- Al elegir una carpeta, el thread vacío pasa a la máquina, conserva el borrador
  y cambia a un agente que exista allí. También vuelve a este PC.
- Teclado, claro y oscuro, 1400 px y ancho mínimo (unos 820 px): sin solapes.
- Al parar el host, el thread lo dice y ofrece **Retry**.

### No comprobado

- Nada de esto en un Mac real, ni el host compilado en macOS con estos cambios.
- Un turno real de un agente en un thread remoto creado desde el selector.
- Vault, sandboxes, imágenes, MCP y escritorio Docker con servicios reales desde
  una máquina.

## Marketplace superfluido: filas flex, cachés derivadas y apertura sin trabajo (2026-12-29)

Rama `nc/native-1667490116507040-1798544261297` sobre `dev` (`affdddc`),
Windows 10.0.26300 x64, Rust 1.100.1. Todo se midió con datos aislados
(`NATIVE_CODE_DATA_DIR`, `USERPROFILE`/`HOME` y proyecto temporales), 2500 apps
remotas en `connectors/catalog-cache.json` y 300 skills descubiertas, usando
`CARGO_TARGET_DIR=C:/nc-target-marketplace` para no tocar el `native-dev` ni la
app abierta del usuario. Las capturas y perfiles quedaron en `C:/tmp` (no
versionados).

### Causas raíz encontradas

- **Rejilla CSS de Taffy**: las secciones de Apps/Skills/Templates usaban
  `div().grid().grid_cols(N)`. En Taffy 0.13 eso obliga a medir/re-layoutar el
  subárbol de cada tarjeta varias veces por frame: con 35 tarjetas de Apps,
  `compute_layout` costaba ~450 ms por frame (~930 ms con búsqueda de 60
  tarjetas) y el frame completo 250–900 ms. Cambiar a filas flex equivalentes
  bajó `compute_layout` a ~26 ms/frame antes del resto de cambios y a ~11 ms
  con cachés.
- **Derivados reconstruidos en cada render**: Apps filtraba/ordenaba el
  catálogo remoto (2500 apps), contaba categorías y agrupaba dos veces por
  frame; Skills clonaba todas las skills varias veces y construía `format!`
  por skill en la búsqueda; Templates clonaba el catálogo en cada render. Los
  selectores `format!` de tarjetas se calculaban fuera de `debug_selector`.
- **Apertura con trabajo repetido**: `open_marketplace` llamaba a
  `set_context` + `refresh`; con Skills cargadas relanzaba `refresh_skills` en
  cada apertura y `refresh_connectors` siempre, aunque el contexto no cambiara.
- **Repintados ajenos**: Marketplace se incrustaba en el Shell sin
  `ViewElement` cacheado, así que cualquier `notify` del Shell lo reconstruía.
- **Sondas de ancho con doble render**: al medir por primera vez, el `canvas`
  programaba `on_next_frame + notify` incluso si las columnas ya coincidían.
- **Listas largas sin cota**: al pulsar una colección de Skills (p. ej.
  Personal con 300 elementos) se construían las 300 tarjetas.

### Cambios

- `marketplace/mod.rs`, `skills.rs`, `templates.rs`: rejillas convertidas a
  filas flex equivalentes (`card_rows`, con hueco para filas impares);
  derivados cacheados por instantánea/consulta normalizada/categoría/orden
  (Apps), revisión/tamaño/consulta/colección/orden/página (Skills) y
  consulta/categoría/orden (Templates); índices de búsqueda en minúsculas por
  instantánea/revisión; `sort_apps` con `sort_by_cached_key`; contadores y
  secciones visibles reutilizados entre frames; Skills pagina colecciones
  largas de 60 en 60 con **Show N more**; sondas de ancho sólo notifican si
  cambian las columnas reales.
- `marketplace/mod.rs` (`set_context`/`refresh`): reabrir con el mismo
  contexto no lanza conectores ni skills; un cambio de ámbito cancela la tarea
  anterior (`generation`) y recarga sólo si corresponde.
- `shell/app_views.rs`: Marketplace se incrusta con `Entity::cached` para que
  los repintados ajenos del Shell no lo reconstruyan.
- `shell/marketplace_perf.rs` + `scripts/perf/marketplace-run.ps1`: arnés de
  perfilado y tour real con catálogo grande y perfil ya incorporado (sin el
  diálogo de bienvenida tapando la superficie). Sin cambios en el runtime de
  la app fuera de `Marketplace` y de la caché de vista de su AppView.
- Tests nuevos en `marketplace/gpui_tests.rs`: cachés e invalidación de Apps
  (incluida equivalencia con el pipeline de referencia), Skills y Templates;
  render repetido sin reconstruir; refresh inactivo con datos cargados; y
  paginación real con **Show N more** (clic en `Show 10 more`).

### Medidas antes/después (mismo arnés y script)

Perfil `native-dev` (el que usa la app de desarrollo), datos aislados, mismas
fases y mismo `marketplace-run.ps1` antes y después; el «antes» es la base
`affdddc` con solo el arnés añadido. La tabla principal es la media del
registro de frames (`AVERAGE` impreso por el script); en la ejecución combinada
los contadores por fase pueden repartirse con el corte por segundo del propio
frame log, por lo que se citan también fases representativas.

| Métrica (AVERAGE del frame log) | Antes (`affdddc`, native-dev) | Después (native-dev) | Después (release) |
| --- | --- | --- | --- |
| `draw` medio | 252,29 ms | **6,51 ms** | **5,37 ms** |
| `draw` peor | 1881,35 ms | **39,01 ms** | 122,88 ms (incluye arranque; fase máx. 20,2 ms) |
| `busy` (dibujo) | 73,6 % | **5,3 %** | **5,9 %** |
| `main` (CPU hilo principal) | 68,7 % | **17,3 %** | **15,5 %** |
| CPU total del proceso | 57,81 s | **6,92 s** | **6,33 s** |
| RSS pico | 154 MB | 132 MB | 124 MB |

| Fase (draw medio/máx.; handler si aplica) | Antes | Después native-dev | Después release |
| --- | --- | --- | --- |
| `open:cold` (abrir Marketplace + cargar catálogo) | 140,8 / 412,6 ms | 11,7 / 19,2 ms | 12,3 / 19,6 ms |
| `close` (5 cierres + renders del Shell) | 124,9 / 318,4 ms | 4,5 / 17,0 ms | 5,2 / 19,4 ms |
| `reopen` (5 reaperturas) | 0,21 ms handler (frames perdidos por el log) | 0,14 ms handler, 0 frames/generación | 0,08 ms handler |
| `tabs:switch` (Apps/Skills/Templates ×2) | ~102 / 398 ms en carga | 7,0 / 12,7 ms | 7,0 / 14,1 ms |
| `hover:apps` | 288,0 / 291,2 ms | 11,6 / 12,6 ms | 12,7 / 13,7 ms |
| `scroll:apps` | 301,3 ms | 11,6 / 13,1 ms | 13,8 / 20,2 ms |
| `search:apps` (tecleo, 60 tarjetas) | 294,2 ms (log 500–600 ms) | 15,7 / 20,3 ms | 15,1 / 20,2 ms |
| `category:apps` | 122,8 / 285,1 ms | 5,9 / 13,1 ms | 5,0 / 12,7 ms |
| `sort:apps` | 280,6 ms | 12,6 / 15,9 ms | 9,3 / 10,3 ms |
| `detail:apps` | 164,1 / 322,6 ms | 17,6 ms (1 frame) | 6,6 / 10,3 ms |
| `hover:skills` / `scroll:skills` | 19,5 / 20,4 ms | 2,6 / 3,4 y 2,2 ms | 2,1 / 3,3 y 2,1 ms |
| `search:skills` | 11,5 / 20,0 ms | 10,4 / 18,2 ms | 8,3 / 15,6 ms |
| `hover:templates` / `scroll:templates` | ~29–54 ms | 4,7 / 5,3 y 4,7 / 5,1 ms | 3,6 / 4,2 y 3,6 / 4,0 ms |
| `resize` (1600/1400/1100/900/860/1200) | 50,2 / 54,7 ms | 5,1 / 6,2 ms | 4,3 / 5,9 ms |
| `idle3s:*` (Apps/Skills/Templates) | 0 frames | 0 frames | 0 frames |

Las fases de scroll/hover de Apps quedan en ~11–14 ms por frame (≈70–85 fps
medidos como tiempo de `Window::draw`) y las de Skills/Templates en 2–5 ms; el
tecleo en Apps, que reconstruye hasta 60 tarjetas por carácter, medía ~15 ms de
media y ~20 ms de pico en esta máquina. El `reopen` ya no ejecuta trabajo de
fondo ni provoca frames de Marketplace (`generation` de conectores/skills
intactas, cubierto por test).

### Verificación visual real

Instancia aislada con el perfil ya incorporado y `NATIVE_CODE_MARKETPLACE_TOUR`;
24 capturas reales con `PrintWindow` en `C:/tmp/nc-marketplace-shots` (no
versionadas): Apps, detalle de app, Skills, detalle de skill, Templates y
detalle de plantilla en oscuro/claro y 1600/860 px. Revisadas: sin solapes,
sin desbordes horizontales, scroll correcto; 1600 usa 2 columnas en Apps y 3 en
Templates; 860 pasa a 1 columna con tarjetas a ancho completo y el detalle cabe.
Las capturas muestran las rutas temporales del perfil aislado y la detección
local real de GitHub directo (se revisaron antes de compartir; no se versionan).

### Comprobaciones ejecutadas

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** — sin diferencias. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK** — solo aviso no bloqueante preexistente de `imap-proto`. |
| `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui -p native-code-host --all-targets --profile native-dev -- -D warnings` | **OK** — 0 warnings/errores. |
| Tests GPUI/unitarios dirigidos (`-- marketplace --test-threads=1`) | **OK — 29 passed, 0 failed**: incluye las 3 pruebas nuevas de caché/invalidación, paginación de Skills y los 16 tests GPUI previos de Marketplace/plantillas/rail/onboarding. |
| Tests GPUI de superficies clásicas (`shell::classic_surface_tests --test-threads=1`) | **OK — 18 passed, 0 failed** (caché de AppView de Marketplace en el Shell). |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** (archivos, versión 0.8.3, sin workflows, 253 includes, 459 enlaces Markdown, secretos). |
| `npm run check:fast` | **OK** — higiene, bundles, fork GPUI y Node (24 pass, 2 skip macOS). |
| Perfil `native-dev` real | **OK** — `scripts/perf/marketplace-run.ps1` con `C:/nc-target-marketplace/native-dev/native-code.exe` (proceso aislado, sin tocar la app abierta). |
| Perfil `release` real | **OK** — mismo script con `C:/nc-target-marketplace/release/native-code.exe`. |

### Límites

- No hay virtualización/windowing de tarjetas: Apps sigue dibujando la vista
  previa de 4 por categoría y hasta 60 resultados de búsqueda; por eso el peor
  frame de tecleo ronda 18–20 ms en esta máquina (≈50 fps) aunque la media
  quede en ~15 ms. Release no mejoró esos picos respecto a `native-dev` en esta
  medición (variación de la máquina; ambos perfiles comparten el mismo coste
  de layout/pintura de 60 tarjetas).
- La rejilla CSS de Taffy sigue siendo lenta en otras vistas del producto que
  usan `.grid()` fuera de Marketplace (Bots, onboarding, Settings); no se tocó
  su alcance en este cambio.
- El arnés sintético mide con eventos `Window::dispatch_event` y llamadas a los
  handlers reales; no sustituye una prueba manual con ratón/trackpad real en
  todos los DPI. El perfil release incluye en su `AVERAGE` el primer segundo de
  arranque (de ahí su peor valor de 122,88 ms).
- No se ejecutó la suite completa de `native-code-core`/`native-code-gpui`; la
  verificación fue dirigida a Marketplace, superficies clásicas, higiene y
  scripts.

## Sin GitHub Actions: paquetes del host locales en la release (2026-12-29)

Se elimina `.github/workflows/host.yml`; `scripts/check-repo.mjs` vuelve a
rechazar cualquier workflow (ADR 0004) y `npm run release` ya no descarga
artefactos de Actions: exige los cuatro paquetes del host en `dist/host` (o
`--host-packages`) y verifica su SHA-256 antes de publicar. ADR 0008 y
[`RELEASES.md`](RELEASES.md) actualizados.

- `node scripts/check-repo.mjs`: 6 comprobaciones OK, incluido «Sin workflows de
  GitHub Actions»; con un `.github/workflows/test.yml` temporal falla con «No
  debe haber workflows de GitHub Actions».
- `node --test scripts/native-update.test.mjs`: 10 pasan; la prueba de paquetes
  del host cubre carpeta inexistente, faltan archivos (los nombra todos),
  `.sha256` inválido, SHA-256 que no coincide y la copia con `.sha256`
  normalizado.
- `node scripts/release-native.mjs --dry-run --host-packages …`: con carpeta
  inexistente, vacía, sin `linux-arm64` o con un SHA-256 falso se detiene antes
  de compilar con el error correspondiente.
- `npm run release -- --dry-run` (con los cuatro paquetes locales de CI previa
  en `dist/host` y clave efímera): compila release, empaqueta el instalador
  NSIS, firma el feed, verifica con `verify_native_update` (`Verified signed
  feed and package NativeCode_0.8.3_x64-setup.exe`), deja `SHA256SUMS.txt` con
  los seis artefactos (verificados con `sha256sum -c`) y no publica nada.
  `--skip-build` termina con código 0 en 40 s.
- `npm run check:fast`: 24 pruebas pasan, 2 omitidas por plataforma.
- Sin Actions en el repositorio (`actions/permissions.enabled=false`), sin
  ejecuciones en curso.

Sin probar en esta sesión: la compilación cruzada `darwin-arm64` en el Mac Intel
y `linux-arm64` en Linux x64 (el script comprueba el target de Rust, exporta el
linker y el compilador cruzados y da instrucciones si faltan); los paquetes
usados en la prueba se descargaron de la última ejecución de CI ya existente.

## Máquinas remotas y Bots en un Mac o Linux (2026-12-29)

Host propio (`crates/native-code-host`), Settings → Connections y **Runs on** de
los Bots. Diseño en [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md) y
[ADR 0008](adr/0008-host-propio-para-maquinas-remotas.md).

### En un MacBook Pro Intel real (macOS 15.8.5)

- Compilado allí con Rust 1.101.0: 11 pruebas del host y 179 de core
  (`computer::`, `remote::`, `bot::`) pasan. Paquete `darwin-x64` de 8,6 MB.
- Bootstrap de instalación y actualización con el servicio en marcha: 0,9 s,
  agente de launchd activo en `127.0.0.1:3774`, archivos 0600, carpetas 0700 y
  la misma identidad tras actualizar y reiniciar.
- Desde Windows, por un túnel: emparejamiento, código rechazado al repetirlo,
  token falso rechazado, permisos denegados por defecto, proyecto con espacios y
  acentos, y revocación efectiva.
- Turno real con OpenCode 2.6.7: ejecutó `uname`, creó un archivo y terminó. Con
  el túnel cortado a mitad de otro, el trabajo acabó en el Mac y al reconectar
  no se repitió.
- Un Bot movido al Mac por el código de la app trabajó en su carpeta y ejecutó
  `todos.list` a través del puente, respondido desde Windows.
- Computer Use: driver 0.87.0 descargado, verificado y ejecutado en 18 s; el
  estado indica bien que faltan Accesibilidad y Grabación de pantalla.
- La app de Windows, con datos aislados, mostró el Mac conectado y sus detalles.
- Todo lo instalado en ese Mac se retiró después.

### En Linux (contenedores)

- 11 pruebas del host pasan en el contenedor de compilación. Paquete `linux-x64`
  de 10 MB.
- `scripts/test-host-ssh.sh`: alta, reconexión, repetición, actualización,
  revocación y desinstalación por SSH real en Debian 12 con systemd, y en
  AlmaLinux 8 con systemd sin servicios de usuario y sin systemd. Las tres pasan.
- El mismo recorrido con el cliente OpenSSH de Windows contra Debian 12,
  aceptando la huella y con contraseña: alta en 2,4 s.

### En Windows

- `cargo fmt --check`, `cargo check --all-targets` y Clippy `-D warnings` en todo
  el workspace: sin avisos.
- `native-code-core`: 1511 pasan, 6 omitidas. Las dos de
  `{telegram,webhooks}_bridge::…need_app_capability` solo pasan con una sesión
  de la app en el entorno, y así pasan.
- `native-code-host`: 11 pasan.
- `native-code-gpui`: las 1389 ejecutadas en siete procesos con
  `--test-threads=1`; pasan todas salvo las cinco de abajo.
- `npm run check:fast` → OK (24 pruebas de scripts, 2 omitidas por plataforma).

Fallan igual en `dev` sin estos cambios, comprobado con un binario de `dev`:
`transcript::phases::…a_failed_job_stands_out_once…`,
`shell::sidebar_list::…focused_new_button…`,
`runtime::attachment_tests::bot_chat_turns_send_their_images…` y
`usage_footer::resets::…banked_cards…`. `terminal::…a_login_shell…` falla solo si
las pruebas se lanzan desde Git Bash, por su variable `SHELL`.

### No comprobado

- **Add machine** por SSH contra el Mac: exigía autorizar una clave o escribir la
  contraseña. Se probaron por separado el mismo script en el Mac y el mismo
  cliente contra Linux.
- Uso de la pantalla del Mac con los permisos concedidos.
- Navegador en el Mac: no tenía Chrome, Edge, Brave ni Chromium.
- Claude Code o Codex reales en la máquina remota.
- Descarga desde una release publicada: la primera con paquetes del host será la
  siguiente a este cambio.
- Equipos arm64 reales: solo se compilaron y probaron en runners de CI cuando
  existían; sin CI, `darwin-arm64` y `linux-arm64` se compilan cruzados con
  `scripts/package-host.sh --arch arm64` y no se han ejecutado en hardware
  arm64.

## Telegram por Bot con @BotFather (2026-12-28)

Rama `nc/native-3085705616697758-1798479864937` sobre `dev` (`03f2b5a`),
Windows 11 x64. Sin tocar `native-dev` ni la app abierta del usuario.

### Cambios verificados

- **Motor** (`crates/native-code-core/src/telegram/`): cliente Bot API sobre
  `ureq` (`getMe`, `getWebhookInfo`, `deleteWebhook`, `getUpdates`,
  `sendMessage`) con clasificación 401/409/429/red y redacción del token en
  errores; SQLite `<datos>/telegram/telegram.db` con conexiones, chats y
  dedupe/offset de updates; token solo en el Vault (tag `telegram`); runner
  de long polling por conexión con backoff, `retry_after` y parada limpia;
  acciones `telegram.*` con scoping Bot/Operator que nunca devuelven el token.
- **App**: `Bots::deliver_telegram` encola un turno interno con tarjeta
  `telegram` en el transcript y envoltorio `BEGIN UNTRUSTED TELEGRAM DATA`;
  `Message.telegram` conserva el origen y solo los turnos originados en
  Telegram emiten `TelegramOutbound` para responder al chat de origen;
  `shell/telegram.rs` reconcilia runners con la app y los Bots no archivados
  (arranque, cambios de conexión, archivado y salida); comandos `/start`,
  `/help`, `/new`, `/status` y `/stop`.
- **UI**: **Settings → Telegram** en el grupo Bots con asistente BotFather,
  token enmascarado y limpiado al conectar, estado del runner, código de un
  solo uso + deep link con copiar/regenerar, chats vinculados con desvincular
  y desconexión con confirmación; chip de estado en el perfil del Bot.
- **Docs**: nueva [`TELEGRAM.md`](TELEGRAM.md); actualizados
  [`BOTS.md`](BOTS.md), [`ARCHITECTURE.md`](ARCHITECTURE.md),
  [`CLI.md`](CLI.md) y `CHANGELOG.md` `[Unreleased]`.

### Comprobaciones ejecutadas

- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` → OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` → OK.
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev -- -D warnings` → falla solo por un aviso preexistente ajeno a este cambio (`clippy::unnecessary_to_owned` en `crates/native-code-core/src/store/shared.rs:935`, sin tocar en esta rama); con `-A clippy::unnecessary_to_owned` el clippy estricto termina sin warnings.
- `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev telegram` → **18 pasan, 0 fallan**: mock HTTP local de la Bot API en loopback con long polling real (`getMe`/`getWebhookInfo`/`deleteWebhook`/`getUpdates`/`sendMessage`), token inválido 401, conflicto 409 con y sin `deleteWebhook`, emparejamiento correcto/incorrecto y de un solo uso, rechazo de chats desconocidos y de remitentes bot, dedupe/offset tras reabrir, 401/409/429/backoff de red, troceado >4096 con Unicode, envío sin fuga de token, persistencia y scoping Bot/Operator, CLI `telegram docs`.
- `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev telegram -- --test-threads=1` → **2 pasan, 0 fallan**: entrega al Bot con tarjeta y envoltorio no confiable, rutado de respuestas solo para turnos Telegram y rechazo de Bot archivado; página Settings → Telegram con mock loopback (asistente, token enmascarado, conexión real por `getMe` desde la UI, código/deep link, chats vinculados, confirmación de desconexión con Escape).
- `node scripts/check-repo.mjs` y `npm run check:fast` → OK (higiene, enlaces Markdown, secretos, bundles, fork GPUI y 23 pruebas de scripts sin fallos; 2 skip esperados).

### Límites

- No se contactó `api.telegram.org` real ni se usaron tokens reales de
  @BotFather: toda la verificación de red es contra el mock loopback.
- No se hizo prueba visual/smoke sobre una build real de escritorio con
  `NATIVE_CODE_DATA_DIR` aislado; la UI se verificó en el harness de tests GPUI
  con dobles locales y el perfil del Bot solo se valida por compilación y tests
  del manager (sin captura real).
- El runner y el despacho de comandos/eventos del shell no tienen un test de
  integración con la ventana real; su lógica de transporte está cubierta en
  core y la de entrega/respuesta en `Bots` + `TelegramOutbound`.

## Rendimiento y crash de Bots: prompt, Marketplace y contención del almacén (2026-12-28)

Rama `nc/native-5814840968552366-1798480009077` sobre `dev` (`ea35061`),
Windows 11 x64, Rust 1.100.1, perfil `native-dev` con target propio del
worktree. No se tocó la app abierta del usuario ni `native-dev`; los números se
midieron con probes y tests deterministas locales (sin red real ni datos del
usuario).

### Causas raíz encontradas

- **Crash reproducible** (`2026-12-28 18:44:31`, log de desarrollo): al lanzar
  `sessions.start` desde un Bot con Projects & threads activo, `Bots::call_work`
  ejecutaba el efecto `Start` dentro de su propio update, actualizaba el Shell
  (`bot_install_app` → `invalidate_chrome` → `refresh_projects_view` →
  `project_thread_ids`) y éste volvía a leer `Bots::hidden_session` mientras
  `Bots` seguía prestado (`cannot read native_code::bots::Bots while it is
  already being updated`). `group_launch`, las tarjetas de automatización y el
  navegador flotante tenían la misma reentrada latente.
- **Contención del almacén** (958 avisos `Waited … ms for the session store` en
  el log): `needs_you` leía todos los historiales de Bots cerrados con un solo
  `MutexGuard` (esperas de 1–3,8 s en workers y main); `active_capabilities`
  recargaba y normalizaba el roster completo (`Roster::load`) en cada update del
  Shell; `bot_track_sessions` retenía el candado durante todo el bucle;
  `Bots::save` normalizaba y serializaba el roster con el candado cogido; y
  `blocks::merge` proyectaba todo el historial guardado en cada guardado.
- **Marketplace**: `Marketplace::render` clonaba la instantánea completa de
  conectores (hasta ~2500 apps remotas) varias veces por frame y reconstruía el
  catálogo curado de respaldo (`default_snapshot`) en cada frame animado de
  carga; Apps y Skills filtraban/agrupaban clonando todo el catálogo (Skills
  clonando instrucciones de todas las skills) antes de dibujar solo una vista
  previa.
- **Enviar prompt**: `prepare_prompt` tomaba el candado del almacén incluso sin
  `@nota`, y `budget_block_for_send`/capacidades esperaban detrás de los
  candados largos anteriores.

### Cambios y mediciones

| Medición / cambio | Antes | Después |
| --- | --- | --- |
| `probe_streaming_saves_of_a_long_thread` (1 MB, mediana ms con candado) | 20,9 ms | 15,1 ms (mejor serie: 10,6 ms) |
| `probe_streaming_saves_of_a_long_thread` (5 MB, mediana ms con candado) | 114,5 ms | 69,7 ms (mejor serie: 68,9 ms) |
| `probe_capability_resolution_reloads_roster` (resolver capacidades por update) | 202,2 µs/llamada | 2,8 µs/llamada (147,5 → 2,2 µs en la última pasada) |
| `probe_catalog_filtering_and_skill_cloning` Apps curadas (2500 apps) | 0,873 ms/render | 0,025 ms/render |
| `probe_catalog_filtering_and_skill_cloning` búsqueda (2500 apps) | 1,694 ms/render | 0,964 ms/render |
| `probe_catalog_filtering_and_skill_cloning` Skills (150 con 5 KiB de instrucciones) | 0,501 ms/render | 0,351 ms/render |

`blocks::merge` cuenta las filas del prefijo no afectado con
`project_block_firsts` (sin proyectar texto ni salidas de herramientas) y solo
proyecta la cola que toca el delta; el probe `long::load` (sin cambios de
código) varió 9,9→7,5 ms (1 MB) y 49,4→33,2 ms (5 MB) entre ejecuciones, lo que
indica la variabilidad de la máquina; se citan ambas series de `write_rows`.

### Comprobaciones ejecutadas

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** — sin diferencias. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK** — todos los targets; solo el aviso no bloqueante preexistente de `imap-proto`. |
| `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev -- -D warnings` | **OK** — 0 warnings/errores. Incluye dos avisos nuevos de Rust 1.100 en `shared.rs`/`blocks.rs` corregidos en el cambio. |
| Test de regresión del crash (`bots::tests::app_launch_with_projects_view_open_does_not_reenter_bots`) | **OK — 1 passed** tras el último cambio; abre Projects & threads y lanza `sessions.start` desde un Bot sin panic y con la sesión instalada. |
| Tests GPUI de Marketplace (`marketplace::` incluye `gpui_tests`) | **OK — 22 passed, 0 failed** (incluye el probe A/B y `fallback_snapshot_is_built_once_for_every_loading_frame`); tras los últimos retoques, `marketplace::tests::` **10 passed**. |
| Tests GPUI de Projects & threads (`shell::projects_view_tests::`) | **OK — 10 passed, 0 failed**. |
| Tests GPUI de Needs you y Hub (`shell::needs_you_tests::`, `shell::hub_tests::`) | **OK — 6 + 6 passed, 0 failed** (capacidades por hilo, persistencia y UI del hub). |
| Tests GPUI de persistencia de streaming (`runtime::persistence::tests::`) | **OK — 9 passed, 0 failed** (guardado con debounce, recepción atómica y reanudación). |
| Tests GPUI de envío y autocompletado (`composer_completion::`, `conversation::submission_tests::`) | **OK — 9 + 10 passed, 0 failed**. |
| Tests GPUI de Bots afectados (`launch`, `incoming_webhook_wakes`, `sessions_start_enforces`, `bot_todo_actions`, `bot_automations_actions`, `sidebar_hidden`) | **OK — 17 + 1 + 1 + 1 + 1 + 1 passed, 0 failed**. |
| Tests core (`store::shared::`, `skills::catalog::`, `capabilities::`, `bot::tests::`, `store::shared::blocks::`) | **OK — 62 + 9 + 5 + 18 + 14 passed, 0 failed** (incluye `light_projection_matches_full_projection_counts_and_flags` y `streaming_merge_only_rewrites_the_tail`). |
| Probes core (`store::perf_probes::probe_`) | **OK — 6 passed**, cifras en la tabla superior. |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** (archivos, versión, includes, 419 enlaces Markdown, secretos). |
| `npm run check:fast` | **OK** — 23 pass, 2 skip macOS. |

No se ejecutó la suite completa de `native-code-core` ni la de
`native-code-gpui`; no se hizo smoke visual con binario release ni se tocó la
instancia abierta del usuario. Queda como límite que la escritura de un
historial muy grande sigue parseando/serializando el `blocks_json` completo
bajo el candado (aunque `merge` ya no reproyecta el prefijo): reducir más ese
tiempo requiere separar el parseo/serializado del `Mutex` o trocear el
almacenamiento por bloques.

## Proactividad seleccionable: líder, seguimiento y avisos (2026-12-28)

Rama `nc/native-8030319226828302-1798464363232` sobre `dev` (`34fec29`),
Windows 11 x64. Checks y tests con el target compartido de compilación; el
binario de humo se compiló con `--profile dev` (carpeta `debug`), sin
reconstruir `native-dev` ni tocar la app abierta del usuario.

### Cambios verificados

- **Settings → Proactivity** aparece en el grupo Bots con el sistema visual de
  Settings: maestro opt-in, pestañas Temas / Seguimiento / Avisos / Fuentes,
  selector de agente líder y miembros, estados vacíos, pie de privacidad,
  foco/ARIA y `debug_selector` estables. Capturas antes/después y por estado en
  `%TEMP%\nc-proactivity-capturas` (23 PNG: oscuro 1146×753 con Temas,
  Seguimiento pendientes/historial/confirmación/historial vacío, Avisos y
  Fuentes; claro 1146×753 con las mismas pestañas y pie de privacidad; estrecho
  815×753 con Temas, Seguimiento pendientes, historial vacío, Avisos y Fuentes).
- **Instancia aislada real** (`NATIVE_CODE_DATA_DIR=%TEMP%\nc-proactivity-smoke\data`,
  `--dev-data`, proyecto temporal, dos Bots «Aria» líder y «Bolt», tablero
  sembrado): en el primer tick del scheduler (`flush_proactivity_notices`) se
  entregaron `followup-demo-deadline` (Aria) y `followup-demo-reply` (Bolt):
  `notified: true` persistido en `proactivity-board`, filas `assistant` con el
  texto de cada propuesta en el hilo principal de cada Bot (`sessions` /
  `blocks_json`) y contadores no leídos visibles en la UI
  («Aria, idle, 1 new reply» y «Bolt, idle, 1 new reply»). La idea
  `followup-demo-idea` quedó pendiente con `notified: false` y sin mensaje.
- **Interacción real con la UI**: bajar «Send notices from» a 08:30, apagar la
  fuente Email y marcar hecha la fecha límite movieron el elemento a Historial;
  **Clear** mostró confirmación, se canceló una vez y al confirmar vació el
  historial. Todo persistió en `native-code.db.gpui.sqlite3`
  (`proactivity`, `proactivity-board`) y siguió igual tras cerrar y reabrir la
  instancia aislada; el cambio a tema Light persistió en `workspace`.
- **Bug de layout corregido durante la revisión visual**: el pie de privacidad
  desbordaba la columna sin hacer wrap; con `min_w_0().flex_1()` se ve completo
  y en dos líneas tanto a 1146 como a 815 px (ventana mínima que impone GPUI).
- **Notificaciones**: categoría `proactive` («Proactive suggestions») en las
  preferencias por proyecto; en el chat propio de un Bot (su workspace no suele
  ser un proyecto listado) se respeta la regla del proyecto si existe y, si no,
  deciden los ajustes globales de notificaciones, permiso del sistema, foco de
  ventana y sonido.

### Comprobaciones ejecutadas

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --all -- --check` | **OK** |
| `cargo check --locked --all-targets --profile native-dev` | **OK** |
| `cargo clippy --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** |
| Tests core dirigidos `--lib proactivity` (`--test-threads=1`) | **OK — 21 passed, 0 failed** (incluye 4 previos de `bot::proactivity` y 17 nuevos) |
| Tests core dirigidos `--lib bot::api` (`--test-threads=1`) | **OK — 5 passed, 0 failed** |
| Tests GPUI dirigidos `--bin native-code proactivity` (`--profile native-dev`, `--test-threads=1`) | **OK — 5 passed, 0 failed** (página/pestañas, tablero filtro/limpieza, búsqueda, entrega/persistencia de propuestas y flush) |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** |
| `npm run check:fast` | **OK — 23 passed, 2 skipped (25)** |

### Límites

- No se ejecutó un run real de proveedor para la comprobación de proactividad
  (sin credenciales/red en la instancia aislada): el smoke cubrió la entrega de
  seguimientos sembrados mediante el flush del scheduler y las acciones
  `proactivity.*`; el parseo JSON del modelo, la coordinación multiagente y el
  entrega de un run estructurado están cubiertos por tests core/GPUI. El camino
  `prepare_proactivity` con un proveedor real no se ejecutó.
- El toast nativo de Windows no se observó visualmente con permiso y
  notificaciones activadas (la preferencia global `notifications` está apagada
  por defecto en una instalación nueva); se verificó el estado no leído real en
  la UI y la ruta evento → `deliver_proactivity_notice` → `dispatch_notice` por
  código y tests.
- La ventana de GPUI no baja de ~815 px de ancho de contenido; el estado
  estrecho se verificó a ese ancho.
- No se ejecutó la suite GPUI completa; solo los tests dirigidos anteriores.

## Projects & threads rediseñado (2026-12-28)

Rama `nc/native-6289630738730968-1798457037247` sobre `dev` (`6754a57`), Windows 11 x64.
Compilado con un target temporal, sin reconstruir `native-dev` ni tocar la app
abierta. La app real se ejecutó en una instancia aislada (datos, perfil y
escritorio Win32 propios) con proyectos e hilos de prueba, antes y después del
cambio, con los mismos datos, tamaños y pasos.

### Cambios verificados

- Una columna de proyectos, proyectos sin hilos activos agrupados aparte y
  archivados tras un botón; comprobado en oscuro y claro a 860, 1400 y 1700 px,
  con la barra lateral abierta y cerrada.
- Teclado en la app real: flechas desde la búsqueda, anillo de foco, acciones
  de la fila enfocada y `Esc`. Antes, `Esc` con texto en la búsqueda cerraba la
  página (reproducido en el binario base); ahora la limpia.
- Un hilo que espera aprobación aparece como `Needs input`; antes, `Running`.
- Los tests nuevos cubren alineación y tamaños a 520, 860, 1200 y 1700 px,
  plegar y desplegar, filas construidas, búsqueda dentro de proyectos plegados,
  teclado entre proyectos, `/` con Mayús y archivar/restaurar desde la fila.

### Rendimiento

40 proyectos y unos 2000 hilos, binario `native-dev` sin optimizar, media de
dos pasadas alternadas. CPU del proceso, memoria privada:

| Paso | Antes | Después |
| --- | --- | --- |
| Abrir la página (2,5 s) | 3 547 ms | 2 625 ms |
| 5 s quieta, con la animación de prueba activa | 5 711 ms | 3 156 ms |
| 120 pasos de rueda abajo y 120 arriba | 10 016 ms | 8 227 ms |
| Cuatro cambios de ancho | 8 664 ms | 1 453 ms |
| Memoria con la página abierta | 537 MB | 223 MB |

Parte de la mejora viene de enseñar 6 hilos por proyecto y no todos de entrada;
con un proyecto desplegado, las filas lejanas tampoco se construyen (test con
600 hilos).

### Comprobaciones ejecutadas

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --all -- --check` | **OK** |
| `cargo check --locked --all-targets --profile native-dev` | **OK** |
| `cargo clippy --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** |
| Tests dirigidos `projects_threads::tests` (14) y `shell::projects_view_tests` (10), `--test-threads=1` | **OK — 24 passed, 0 failed** |
| Suite GPUI completa en 6 procesos, `--test-threads=1` | **1 363 passed, 7 failed** (ver abajo) |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** |
| `npm run check:fast` | **OK — 23 passed, 2 skipped (25)** |

De los 7 fallos, `the_environment_menu_binds_a_sandbox_to_the_thread` pasa al
repetirlo a solas. Los otros 6 fallan igual, en la misma línea, en `dev`
(`6754a57`) compilado aparte sin estos cambios, y no se han tocado:
`bot_chat_turns_send_their_images_as_native_blocks`,
`settings_replace_native_rail_and_tabs_and_return_to_the_same_session`,
`focused_new_button_starts_a_blank_thread_in_the_current_project`,
`a_login_shell_runs_and_its_output_reaches_the_grid`,
`a_failed_job_stands_out_once_and_routine_ones_join_the_phase` y
`banked_cards_require_confirmation_cancel_without_claiming_and_hide_when_empty`.

### Límites

- El atajo `/` y el resto de combinaciones con modificadores se probaron en
  tests, no con pulsaciones reales: la instancia aislada recibe mensajes de
  ventana sin estado de modificadores.
- `reduce_motion` se comprobó en tests y por código, no con la opción del
  sistema activada.

## Motores OpenAI con cabeceras y multiturno; onboarding con custom y free tiers (2026-12-28)

Rama `nc/native-2492092511783375-1798447409072` sobre `dev` (`93296ff`),
Windows 11 x64. Comprobaciones con target temporal
(`%TEMP%\nc-check-target`) para no reconstruir `native-dev` ni tocar la app
abierta. No se llamó a proveedores externos: las peticiones de cabeceras e
historial usan un servidor HTTP local simulado y secretos ficticios.

### Cambios verificados

- `engines.json` admite `headers` opcionales solo en OpenAI-compatible (retrocompatible: archivo antiguo sin `headers` carga vacío; mapa vacío no se serializa). Validación de nombre/valor, reservados del transporte, duplicados sin distinguir mayúsculas, conflicto `Authorization` + `api_key` y secretos solo como `vault:<entrada>`.
- Resolución `vault:<entrada>` al construir la petición (`resolved_headers`), sin filtrar valores en errores; enviada en `POST /chat/completions` y `GET /models` de test.
- Historial multiturno real en el transporte OpenAI-compatible: `system` + turnos `user`/`assistant` en orden mapeados desde el transcript interno, con tope de 256 KiB desde el turno más reciente y recorte del cuerpo a 512 KiB; streaming SSE/JSON, adjuntos y error explícito de `tool_calls` conservados.
- Onboarding: motores `custom:*` configurados, servidores locales gratuitos detectados y formulario **Free API tier** con cabeceras y clave Vault opcional; funciona sin CLI integrado instalado. `NewChatChoice` acepta harness ids `custom:*` como `String`.

### Comprobaciones ejecutadas

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK** |
| `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** |
| Tests core dirigidos (`--lib -- --test-threads=1`): `engines::tests` (11), `provider::openai::tests` (5), `transcript::tests` (6) | **OK — 22 passed, 0 failed** |
| Tests GPUI dirigidos (`-- --test-threads=1`): `shell::onboarding::tests` (6), `engine_form_tests` (4), `shell::new_chat_choice_tests` (9) | **OK — 19 passed, 0 failed** |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** |
| `npm run check:fast` | **OK — 23 passed, 2 skipped (25)** |

### Límites

- El transporte OpenAI-compatible sigue siendo solo de chat: no ejecuta herramientas/MCP ni edición de archivos; ante `tool_calls` falla explícitamente.
- Los motores custom siguen fuera de proyectos remotos, móvil y automatizaciones/subsessions de Bots; en móvil un `default_provider` custom cae al primer proveedor integrado.
- Las cabeceras personalizadas no pueden sobrescribir las del transporte (`Content-Type`, `Accept`, `Host`, `Content-Length`, …); valores con secretos deben ser `vault:<entrada>`.

## Contexto, memoria y tokens: gateway MCP perezoso, ACP sin repetición, memoria y bridges (2026-12-28)

Rama `nc/context-memory-token-savings-20261227` sobre `dev` (`29437a9`),
Windows 11 x64. Todo el trabajo Rust se compiló con target temporal
(`%TEMP%\nc-check-target`) para no bloquear ni reconstruir `native-dev` ni tocar
la app abierta. No se llamó a proveedores reales ni se publicó release.

### Baseline medido (datos reales de `%LOCALAPPDATA%\Native Code Development`)

- **Registro MCP**: 8 servidores activos. `initialize` + `tools/list` reales
  (script Node local, sin claves en logs) sobre 7 servidores (xstar-drive omitido
  por referencia `vault:`): **270 tools, 214 447 chars ≈ 53 612 tokens** con el
  estimador anterior `chars/4`. xstar-drive añade ~19 tools según la caché de
  salud, sin chars medidos (límite declarado).
- **Bridges internos** (10 bridges, `tools/list` real del binario existente):
  **93 tools, 81 526 chars ≈ 20 382 tokens**; `app-mcp` por sí solo:
  14 322 chars ≈ 3 581 tokens, casi todo `HELP` dentro de la descripción.
- **Instrucciones ACP**: el bloque `<native_code_control>` (12 714 chars en este
  repo para Cursor, sin gateway) se anteponía a **cada** `session/prompt`.
- **Memoria real de Bot** (`9c972c70…`): `MEMORY.md` 13 053 chars / 26 entradas,
  con una pareja duplicada exacta de 253 chars y 1 línea tachada; `fc483576…`:
  6 344 chars, similitud máxima 0,701 (< 0,85). `SOUL.md` reales: 80 chars.
  `DIARY.md` `fc483576…`: 1 582 chars en contexto.
- **Prompt de Operator**: 1 159 chars de plantilla aprox. (medido con el mismo
  CLI de ejemplo), antepuesto a **cada** mensaje de usuario.

### Después (misma metodología sobre el binario debug construido en target temporal)

`native-code.exe context audit` + `mcp-gateway --config <vacío>` +
`app-mcp tools/list` reales (sin proveedores ni servidores MCP remotos):

| Componente | Antes | Después | Diferencia |
| --- | --- | --- | --- |
| Registro MCP en Pi/omp/ACP/OpenCode v1 (7 servidores medidos) | 214 447 chars / 53 612 tok (`chars/4`) | Gateway: 2 meta-tools, **1 172 chars** (~293 tok) + nota 506 chars (~127 tok) [+ 163 chars init ~41 tok] | **−212 606 chars / ~−53 150 tok por turno** (~99,1 % del esquema medido); xstar-drive no medido |
| Claude / Codex / OpenCode v2 | inyección directa | igual (ToolSearch/tool_search/Code Mode nativos) | sin cambio de mecanismo; sin regresión |
| Tool MCP `app` (Bots/Operator) | 14 322 chars (~3 581 tok) | **935 chars** (~234 tok `chars/4`, 238 est. nuevo) | **−13 387 chars / ~−3 347 tok** (~93,5 %) |
| Bloque de control ACP | 12 714 chars (~3 179 tok) en cada prompt | 1 vez por sesión (o `systemPrompt`); se reenvía solo si cambia o tras compactar | **~3 179 tok por prompt posterior** (estimación `chars/4`); en 10 turnos ≈ 28,6k tok menos en historial |
| `MEMORY.md` Bot `9c972c70…` | 13 053 chars / 3 312 tok | 12 799 chars / 3 247 tok | −254 chars / −65 tok por turno (−2,0 %) |
| `MEMORY.md` Bot `fc483576…` | 6 344 chars / 1 618 tok | igual | 0 (sin duplicados ≥ 0,85) |
| Alma real | 80 chars | 80 chars | 0 (tope 12 000 chars solo actúa en almas grandes; test sintético) |
| Catálogo de skills real | 22 skills / 6 647 chars | igual (presupuesto 16 KiB; test sintético con 80 skills queda ≤ 16 KiB + aviso) | 0 en el caso real; acota el peor caso |
| Prompt Operator | 1 159 chars aprox. en cada mensaje | 728 chars aprox. en capa de control (system prompt/instrucciones preparadas) | −431 chars por plantilla y deja de repetirse en el historial de mensajes |
| Bridges (`interact`, `sandbox`, `vault`, `email`, `image`, `connectors`, `computer`) | puerto/token efímeros por turno | `TurnHub`: listener por proceso + token estable por sesión + puerta de turno + hook por generación | tests de token estable y rechazo tras drop en los 7; el entorno deja de invalidar `parked::key` por puerto/token |

Mediciones crudas del script temporal (no versionado) disponibles en la sesión;
el estimador nuevo es `context::estimate_tokens` (ASCII = 4 chars/token, con
recargo para Unicode y código denso; no sustituye al tokenizer del proveedor).

### Comprobaciones ejecutadas

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --all -- --check` | **OK** |
| `cargo clippy --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** |
| `cargo check --locked --all-targets --profile native-dev` (target temporal) | **OK** |
| Tests dirigidos core (`--lib -- --test-threads=1`: context_audit, mcp_gateway, mcp_registry, control, bot memoria/rotación/bridge, turn_hub, los 7 bridges, provider acp/pi/opencode/control) | **OK — 135 passed, 0 failed** |
| `cargo test -p native-code-core --lib -- --test-threads=1` (suite core completa, ejecutada antes de los últimos retoques menores) | **1 420 passed, 2 failed, 6 ignored** — los 2 fallos son `computer::integration_tests::real_driver_*` por el driver Cua real (`tool 'hover' has no reviewed risk classification`), ajenos a estos cambios |
| Tests dirigidos GPUI (`mcp_page_shows_registry_health_form_and_compact_cli_discovery`, `legacy_thread_notes_never_reach_the_turn_prompt_and_stay_in_storage`) | **2 passed, 0 failed** |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones de higiene** |
| `npm run check:fast` | **OK — 23 passed, 2 skipped (25)** |
| Smoke real con binario debug en target temporal | `context audit` contra registro real y 2 Bots reales; `mcp-gateway tools/list` (2 meta-tools, 1 172 chars); `app-mcp tools/list` (1 tool, 935 chars) |

### Límites y riesgos declarados

- No se ejecutaron turnos reales de Claude/Codex/ACP/OpenCode/Pi/omp contra
  proveedores: los ahorros son de composición/registro/auditoría, no de factura
  del proveedor. La deferral nativa de Claude/Codex/OpenCode v2 depende de la
  versión del harness y del modelo; no se añadió gateway ahí.
- `mcp_gateway` se validó extremo a extremo con servidores MCP falsos por stdio
  (búsqueda, esquema, invocación, ambigüedad, `isError`, credenciales) y el
  transporte subyacente con fakes HTTP/stdio; no se ejercitaron los 8 servidores
  reales del usuario a través del gateway en esta sesión. Cada `call_tool` stdio
  abre una sesión MCP nueva (sin pool de procesos upstream); el catálogo de
  `find_tools` se cachea 5 min (éxitos) / 30 s (errores) por proceso gateway.
- `context audit --probe` no puede resolver referencias `vault:` fuera de la app
  (las lista en `unresolvedServers` y, sin `probe`, las contabiliza con
  transporte placeholder). El estimador de tokens es heurístico.
- ACP sin `sessionCapabilities.systemPrompt`: el bloque se envía en el primer
  prompt de cada proceso/sesión y cuando cambia; si un agente compacta su
  historial internamente sin señal ACP de compactación, podría perder el bloque
  hasta el siguiente proceso (Grok sí resetea al compactar).
- `TurnHub` conserva el secreto estable de cada sesión en memoria del proceso
  (necesario para no romper la caché/pool); el mapa de sesiones crece con los
  ids de sesión usados, igual que el hub del navegador.
- Los dos fallos de la suite core completa corresponden al entorno del driver
  Cua real (`hover` sin clasificación de riesgo en el manifiesto), no a este
  cambio; no se tocaron.

## Marketplace unificado: Apps, Skills y Plantillas (2026-12-27)

Rama `nc/native-236558393470010-1798400490766` sobre `dev` (`29437a9`),
Windows 11 x64. Sin tocar `main`, el `native-dev` compartido ni los datos de la
app abierta: los checks usaron el target compartido solo para `check`/`clippy`/
tests y la instancia visual se compiló en `C:/tmp/nc-mk-target`, con
`NATIVE_CODE_DATA_DIR` y `USERPROFILE`/`HOME` aislados en
`C:/tmp/nc-marketplace-capturas/work`.

**Cambios.** Marketplace pasa a tener pestañas **Apps / Skills / Templates**
con cabecera compacta, búsqueda, filtros con contador, orden conmutable,
estados de carga/error/vacío y detalle con migas de pan y acción principal.
Apps conserva conectores, Composio/MCP directo, cuentas, backend y Connection
settings, y suma orden Curated / A–Z / Connected first, tarjeta con **Details**
y página de detalle con conexión, cuentas, backend, metadatos, uso y apps
relacionadas. Skills usa `native-code-core/src/skills/catalog.rs` (biblioteca
instalada + descubiertas de proyecto/personal, búsqueda, colecciones, orden,
secciones) con preview de importación, Enable/Disable persistido por el shell
en `disabled_skill_paths`, Uninstall con confirmación, instrucciones Markdown,
recursos y Settings → Skills. Templates usa
`native-code-core/src/automations/templates.rs` + `templates.json` (búsqueda,
categorías, Popular, orden, detalle con prompt/calendario) y **Use template**
abre el editor precargado (`open_template` → `Automations::use_template`).

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --all -- --check` | **OK** — sin diferencias. |
| `cargo check --locked --all-targets --profile native-dev` | **OK** — core + gpui, todos los targets; solo aviso no bloqueante preexistente de `imap-proto`. |
| `cargo clippy --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — 0 warnings/errores (mismo aviso de `imap-proto`). |
| Core `skills::catalog` | **OK — 9 passed**: combinación biblioteca/descubiertas, disabled paths (incluida normalización Windows), búsqueda por campos/etiquetas/fuente, filtros y contadores, secciones, orden Default/A–Z, colección futura, índice corrupto, lectura acotada UTF-8 y proyecto vacío. |
| Core `automations::` | **OK — 16 passed**: 4 nuevos de `automations::templates` (catálogo de 14, categorías/contadores, filtros+búsqueda+orden, secciones) y 12 existentes. |
| GPUI `marketplace::` | **OK — 20 passed**: 6 pruebas previas de Apps (todas conservadas) + 7 de `tests` + 7 nuevas GPUI de pestañas, catálogo Skills con acciones reales, loading/empty/error/import preview, filtros/detalle/Use template, orden+detalle/controles conectados de Apps, y layout responsive con temas claro/oscuro sin overflow. |
| GPUI `automations::` | **OK — 3 passed**: incluye `marketplace_template_opens_the_editor_prefilled` (nombre, prompt y trigger de `scan-vulnerabilities`; id desconocido no pisa el editor). |
| Shell/Ajustes relacionados | **OK — 4 passed**: `shell::icon_rail_tests::marketplace_lives_in_the_icon_rail_and_the_classic_sidebar`, `settings_connector_capability_opens_marketplace`, `skills_document_has_its_own_full_height_pane_and_compact_actions` y `skills_library_shows_installed_metadata_install_preview_and_cancel`. |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** (archivos, versión, includes, enlaces Markdown, sin secretos). |
| `npm run check:fast` | **OK** — higiene, bundles, fork GPUI y `node --test` (23 passed, 2 skipped macOS). |
| Instancia real aislada | **OK** — `C:/tmp/nc-mk-target/native-dev/native-code.exe --dev-data --cwd .../work/project --chat-fixture`; fixture con 3 skills instaladas, 2 de proyecto y 1 personal; navegación verificada con árbol AX (pestañas, filtros, detalles, acciones y `aria-label` únicos por skill/template). |
| Capturas reales | Guardadas en `C:/tmp/nc-marketplace-capturas` (no versionadas): `dark-apps-1280`, `dark-app-detail-1280`, `dark-skills-1280`, `dark-skill-detail-1280`, `dark-templates-1280`, `dark-template-detail-1280`, `dark-wide-templates-1440`; `light-apps-1280`, `light-skills-1280`, `light-template-detail-1280`; `light-narrow-apps-720`, `light-narrow-skills-720`, `light-narrow-templates-720`, `light-narrow-template-detail-720`. Revisadas con modelo de visión: sin overflow horizontal, solapes ni recortes fuera del pliegue vertical del scroll; en 1440 se ven 3 columnas, en 1280 dos y en ventana estrecha (mínimo real de GPUI 836×900) una. Se corrigieron durante la revisión: barra de pestañas estirada a todo el ancho, CTA duplicada en detalle de plantilla, falta de `aria-label` por tarjeta, contraste bajo en texto secundario claro/oscuro, «Direct MCP» duplicado en tarjeta conectada, card de instrucciones sobredimensionada y medida del prompt largo. |

Límites: no se ejecutó la suite completa de `native-code-core` ni de
`native-code-gpui`; la verificación es la dirigida anterior. La instancia
aislada se capturó con ventana mínima real de 836×900 (pedir 720 la limita a
836) y el tramo inferior de listas/detalles queda tras el pliegue del scroll
vertical de la página, no oculto por el pie de estado. No se añadieron
capturas ni artefactos al repositorio.

## Búsqueda web y lectura de páginas integradas (2026-12-27)

Rama `nc/native-8060387197612287-1798394972514` sobre `dev` (`29437a9`),
Windows 11 x64, perfil `native-dev`. No se tocó `main` ni se publicó release.

### Smoke real aislado de la app

Binario compilado en un target temporal (`C:\tmp\nc-web-target`, eliminado
después) para no recompilar el `native-dev` principal. El smoke usó
`NATIVE_CODE_DATA_DIR=C:\tmp\nc-web-appdata-3`, `--dev-data --cwd
C:\tmp\nc-web-project-1` y capturas locales en `docs/screenshots/web/`
(ignorado por git). La app abierta del usuario (PID 40544) y sus datos no se
tocaron ni se reiniciaron.

| Comprobación | Resultado |
| --- | --- |
| Arranque aislado | **OK** — log `Startup: web ready in 0 ms`; sin `web.json` previo, Settings → Web muestra **DuckDuckGo · No key** y **Built-in HTTP · No key**, ambos con badge `Ready · no key` |
| Settings → Web, tema oscuro | **OK** — `docs/screenshots/web/settings-dark.png` |
| Botón **Test** de búsqueda (DuckDuckGo real) | **OK** — aviso «DuckDuckGo responded in 744 ms (1 result).»; `settings-dark-test-search.png` |
| Botón **Test** de lectura (HTTP integrado real) | **OK** — aviso «Built-in HTTP read https://example.org/ in 58 ms (156 characters, title: Example Domain).»; `settings-dark-test-fetch.png`. `https://example.com/` es recortado por la red de esta máquina (reset TLS), por eso el probe y el test real usan `https://example.org/` |
| Cambio de proveedor y estado no disponible | **OK** — elegir **Brave Search · API key** persiste `web.json` con `"search_provider": "brave"`, muestra badge `Needs API key`, aviso naranja con **Use DuckDuckGo** y campo `Vault key` (`vault:brave-key`); `settings-light-brave-key.png` |
| Vuelta al gratuito | **OK** — **Use DuckDuckGo** persiste `"search_provider": "duckduckgo"` y oculta el campo de clave |
| Settings → Web, tema claro | **OK** — cambiado desde Appearance → Theme → Light; `settings-light.png` |
| Test real de red sin UI (ignorado por defecto) | **OK** — `web::tests::real_duckduckgo_search_and_public_fetch`: 1 passed en 0,75 s con `WebService::start` (política SSRF estricta, endpoints oficiales, directorio temporal sin claves): búsqueda real en DuckDuckGo + lectura de `https://example.org/` + bloqueo de `http://127.0.0.1/` |

### Pruebas dirigidas y checks

| Comprobación | Resultado |
| --- | --- |
| `cargo test … -p native-code-core --lib web::tests -- --test-threads=1` | **OK** — 14 passed, 0 failed, 1 ignored (el test real de red) |
| `cargo test … -p native-code-core --lib web::tests::real_duckduckgo_search_and_public_fetch -- --ignored --test-threads=1` | **OK** — 1 passed (el fallo previo con `example.com` era de la red; con `example.org` pasa) |
| `cargo test … -p native-code-core --lib web_bridge::tests -- --test-threads=1` | **OK** — 5 passed |
| `cargo test … -p native-code-core --lib tool::presentation::visual_tests::web_tools -- --test-threads=1` | **OK** — 1 passed |
| `cargo test … -p native-code-core --lib provider::tests::web_bridge -- --test-threads=1` | **OK** — 1 passed (Claude `--mcp-config`/`--allowedTools`/prompt diferido y Codex `-c mcp_servers.native_code_web` + developerInstructions) |
| `cargo test … -p native-code-core --lib provider::acp::tests::web_bridge -- --test-threads=1` | **OK** — 1 passed (ACP añade `native_code_web` con su entorno; sin entorno no se inyecta) |
| `cargo test … -p native-code-core --lib backup::tests -- --test-threads=1` | **OK** — 10 passed (`web.json` viaja y se restaura) |
| `cargo test … -p native-code-gpui --bin native-code --profile native-dev web -- --test-threads=1` | **OK** — 11 passed, 0 failed; incluye `settings::pages::web::tests` (1), `transcript::tools::web::tests` (4) y `settings::model::tests::web_section_is_searchable_by_provider_and_key_terms` (1) |
| `cargo test … -p native-code-gpui --bin native-code --profile native-dev settings::layout_tests -- --test-threads=1` | **OK** — 22 passed |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** |
| `cargo check --locked … -p native-code-gpui --all-targets --profile native-dev` | **OK** (55 s incrementales) |
| `cargo clippy --locked … -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (52 s incrementales) |
| `node scripts/check-repo.mjs` | **OK** — 6 comprobaciones (85 archivos obligatorios, 400 enlaces en 57 `.md`, 873 archivos escaneados) |
| `npm run check:fast` | **OK** — 23 passed, 2 skipped (25 tests) |

### Endpoints comprobados con `curl` antes de implementar (2026-12-27)

- DuckDuckGo HTML (`POST https://html.duckduckgo.com/html/` con `q` y
  `kl=wt-wt`, UA de navegador) y Lite (`POST https://lite.duckduckgo.com/lite/`);
  con UA propio de Native Code el endpoint HTML devuelve 202/challenge.
- Brave `GET /res/v1/web/search` (422 sin `X-Subscription-Token`), Serper
  `POST /search` (403 sin `X-API-KEY`), TinyFish `GET https://api.search.tinyfish.ai`
  (401 `MISSING_API_KEY`; `X-API-Key`, no Bearer), Tavily `POST /search` y
  `/extract` (401 sin Bearer).
- Exa REST `/search` y `/contents`; Exa MCP alojado
  `https://mcp.exa.ai/mcp` (initialize/tools/list/tools/call por SSE;
  `web_search_exa` requiere `query` + `objective`; `web_fetch_exa` acepta
  `urls`, `maxCharacters`; `isError` + `_meta.ai.exa/rateLimited` al agotar el
  tier gratuito; clave opcional por `x-api-key`).
- Firecrawl `/v2/search` y `/v2/scrape` responden 200 sin clave (tier gratuito)
  y aceptan `Authorization: Bearer`; Jina Reader `https://r.jina.ai/<url>`
  responde 200 sin clave con el bloque `Title:` / `URL Source:` / `Markdown
  Content:`.

Nota: las llamadas reales finales desde la app y los tests ignorados fueron
DuckDuckGo + lector HTTP integrado. Los adaptadores con clave (Brave, Serper,
Tavily, Exa REST, TinyFish, Firecrawl con clave y Jina con clave) se validaron
con mocks HTTP deterministas (peticiones, cabeceras, parseo, errores
401/402/403/429 y redacción de la clave); **no se ejecutaron llamadas reales
con claves de pago**.

### Límites

- No se probó el lector HTTP ante PDF/JavaScript/login reales: por diseño no
  ejecuta JavaScript y rechaza binarios; se sugiere navegador/Computer Use.
- No se ejecutó la suite GPUI completa, ni build release/NSIS, ni publicación.
- Las capturas `docs/screenshots/web/` son locales y no versionadas.
- Nota de proceso: una compilación de tests contra el target compartido del
  repo principal reemplazó temporalmente su hardlink `native-code.exe` por el
  binario de este worktree; se restauró el binario previo (build de las 18:46)
  antes de seguir. La app abierta (PID 40544) nunca se reinició y las
  comprobaciones posteriores usaron target temporal (`C:\tmp\nc-web-target`,
  ya borrado) o solo `check`/`clippy`; el `native-code.exe` final del repo
  principal no contiene `web-mcp`.

## Escritorios de Bot (energía y Automatic) y Cua Driver 0.87.0 (2026-12-27)

Rama `nc/native-5005332353554831-1798381796294` sobre `dev` (`e35f17e`),
Windows 11 x64, perfil `native-dev` con target temporal (`%TEMP%\nc-target`)
para no tocar el binario bloqueado de la app abierta (PID 24908 ni sus datos).
No se tocó `main` ni se publicó release.

### Cua Driver 0.87.0

| Comprobación | Resultado |
| --- | --- |
| Descarga oficial (`cua-driver-rs-v0.87.0`) | **OK** — `cua-driver-rs-0.87.0-windows-x86_64-binary.zip` 27 014 034 bytes, SHA-256 `5a0ceb799f8d7660f9479e47ade86c0c8b255886147d075bcec2581b87d63f78` (coincide con `checksums.txt`); `cua-driver.exe` extraído 30 275 408 bytes, SHA-256 `4b90fd6bd42090d3fe168d0f9831f43144c51302d6c60ddf6b0054be649f9d57`, junto a `cua-driver-uia.exe`, `cua_driver_sdk.dll`, `cua_driver_node_runtime.node` y `cua_driver_abi.h`. Linux CLI x86_64 `cfa4e008…` y arm64 `dd5edb53…` descargados y verificados contra `checksums.txt` |
| `cua-driver.exe --version` / `doctor --json` | **OK** — `cua-driver 0.87.0`; `doctor` exit 0, `ok=true`, `build.version=0.87.0`, `build.exe_sha256=4b90fd6b…`, `build.git_sha=58fd2cf726de…`; 10 probes (`binary`, `install dir`, `home dir`, `telemetry` desactivada para el proceso, `interactive session`, `UI Automation`, `EnumWindows visible`, `Browser: existing-profile grant` warn por un daemon de máquina ajeno, `Browser: Chromium binaries`, `Browser: DevToolsActivePort`) |
| `tools/list` real | **OK** — `mcp --direct` sin flag lista 3 tools packed (`apps`, `computer`, `browser`); con `--legacy-mcp` lista 38 tools individuales en Windows. `verify_state`, `zoom`, `move_cursor` y `hotkey` devuelven `-32602 unknown tool`; `list_windows`, `launch_app`, `get_window_state`, `type_text`, `press_key` (con `modifiers`), `run_steps`, `hover`, `get_desktop_state`, `list_apps` y `kill_app` funcionan contra el binario real |
| Revisión de cambios 0.81.1 → 0.87.0 | **OK** — releases `0.82.0`, `0.82.1`, `0.83.0`, `0.84.0`, `0.84.1`, `0.85.0`, `0.86.0` y `0.87.0` revisadas: retirada de tools deprecated/`hotkey`/`zoom`/`move_cursor`/`double_click`/`right_click` (0.82/0.86), motor browser legacy retirado (0.85), superficie packed por defecto y `--legacy-mcp` (0.82–0.87), consolidación de tools de escritorio (0.86), retirada de `verify_state` y búsqueda de destinos en `run_steps` (0.87), cambios Linux/X11/Wayland (X11 sin cambios; Wayland en Portals/ext/wlr), fixes Windows de DPI/PrintWindow, cursor, Explorer, foco y UIA (0.84–0.87). Adaptaciones aplicadas en `computer/tools.rs`, `computer/service.rs` y `desktops/image/nc-driver.sh` |
| Instalación gestionada real (`driver::install_pinned`, test `#[ignore]`) | **OK** — descarga real desde GitHub en un root temporal, verifica SHA-256 del ZIP y del `.exe`, extrae conservando los helpers, deja `cua-driver.exe` gestionado, `--version` = `0.87.0`, `run_doctor` `ok=true` con `version=0.87.0` y `exe_sha256=4b90fd…`, sin ZIP ni staging residuales |

### Windows Computer Use real (driver 0.87.0 descargado)

`NATIVE_CODE_TEST_CUA_DRIVER=%TEMP%\nc-cua87\exe87\cua-driver.exe cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --lib --profile native-dev computer -- --test-threads=1`: **31 passed, 0 failed** (unitarios de `computer::*`, `computer_bridge::*` e integración real). La integración en background sobre Notepad exercita `computer_windows`, `computer_snapshot` (UIA + PNG), `computer_zoom` local (JPEG adjunto sin invalidar tokens), `computer_type` con readback, `computer_click` UIA, `computer_move_cursor` (mapeado a `hover`), `computer_press_key` (tecla simple y error accionable de chord `ctrl+a` en background), `computer_steps` (type+key y traducción de `move_cursor`), `computer_verify` local (`window` + `Button` UIA satisfechos), foco preservado, preview en vivo y parada. El modo **Bounded** real con el manifiesto actualizado pasa: bloquea `cmd.exe` y permite Mapa de caracteres (el fallo preexistente con el manifiesto que nombraba tools retiradas queda corregido).

### Escritorio Linux del Bot (Docker real)

| Comprobación | Resultado |
| --- | --- |
| Imagen `native-code-cua:0.87.0-f9217fbe32` | **OK** — `desktops::real` construyó la imagen desde el contexto embebido con `DRIVER_VERSION=0.87.0` y los SHA-256 Linux nuevos en 8,6 s; `nc-driver.sh` arranca `serve` por sesión y conecta `mcp --socket … --legacy-mcp` |
| `cargo test … desktops::real -- --ignored --nocapture --test-threads=1` | **OK** — 1/1 en 86,8 s: escritorio privado listo en 7,2 s, Firefox abierto y captura de pantalla (720×506, píxel rojo esperado), visor VNC HTTP 200, `desktop_status` con `power: running`/`last used`/`idle limit`/`private desktops: 1 of 3`, `desktop_stop` (4,3 s; volumen y `/workspace/ada` conservados, `power: stopped` con motivo, segundo `desktop_stop` → «already stopped»), `desktop_start` (6,6 s), `desktop_restart` (9,9 s, `cat note.txt` sigue devolviendo `from-the-desktop`), escritorio compartido con rechazo claro de `desktop_stop`/`desktop_restart` de BOB mientras ADA lo usa (`in use by ADA…`, estado sigue `Running`) y stop/start/restart cuando BOB es el único usuario; auditoría con entradas de energía |

### Pruebas dirigidas y checks

| Comprobación | Resultado |
| --- | --- |
| `cargo test … desktops:: -- --test-threads=1` (Docker simulado) | **OK** — 36 passed, 2 ignored. Nuevos: `power_tools_start_stop_and_restart_keep_data`, `shared_power_tools_refuse_while_another_session_uses_it`, `power_tools_never_touch_this_pc`, `automatic_fallback_matrix_and_private_limit`, `place::tests::automatic_matrix_names_what_is_missing_and_never_widens_permissions`; cubren idempotencia, datos conservados, cola compartida, rechazo/estado sin tocar el PC, política Automatic sin Docker/privado lleno/permisos host/desatendidos y refresco de caché obsoleta |
| `cargo test … -p native-code-gpui --bin native-code bots::tests::workplace -- --test-threads=1` | **OK** — 7 passed: tarjetas de lugar, permisos `allowHost`/`hostUnattended`, estados de escritorio y notas de Docker tras añadir `HOST_NOT_ALLOWED`/`PRIVATE_FULL` |
| Core completo (`--lib -- --test-threads=1`) | **OK** — 1 393 passed, 0 failed, 5 ignored (ejecutado antes del último ajuste de `map_zoom_box`; después se repitieron `computer` 31/31 y `desktops::` 36/36) |
| `cargo fmt --all -- --check` | **OK** |
| `cargo check --locked … -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK** (50,9 s incrementales) |
| `cargo clippy --locked … -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** |
| `node scripts/check-repo.mjs` / `npm run check:fast` | **OK** — 6 comprobaciones de higiene; 23 passed, 2 skipped (25 tests) |

Límites:

- No se ejecutó la suite GPUI completa ni un build release; solo `bots::tests::workplace` y el `cargo check` de todos los targets.
- La prueba de integración real de Windows no activa primer plano (para no robar foco al usuario): el mapeo `press_key(modifiers)` en foreground está cubierto por tests unitarios y el rechazo accionable en background se verificó con el driver real.
- El escritorio de Bot usa X11/Xvfb; no se probó un compositor Wayland nativo (fuera del alcance de la imagen).
- La instalación gestionada se probó desde un root temporal limpio, no como actualización sobre una instalación 0.81.1 existente de la app; `install_pinned` reemplaza el directorio gestionado completo y el flujo de Settings no cambió.
- En esta máquina hay un daemon global de Cua Driver ajeno (detectado en `doctor`/`status`) y una instalación de sistema 0.86.0; Native Code no los usa ni los modifica (`--direct`/socket privado).

## Interacciones premium, background jobs y steering (2026-12-27)

Rama `nc/native-3963877332301650-1798366328575` sobre `dev` (`8404688`),
Windows 11 x64, perfil `native-dev`. La app del usuario (PID 24908) y sus datos
no se tocaron: el smoke usó `NATIVE_CODE_DATA_DIR` desechable y el binario
compilado en este worktree.

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** |
| `cargo check --locked … -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK** |
| `cargo clippy --locked … -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** |
| `node scripts/check-repo.mjs` y `npm run check:fast` | **OK** — 23 passed, 2 skipped (25 tests) |
| Core completo (`--lib`, `--test-threads=1`) | **1383 passed, 2 failed, 5 ignored**. `headless_cli::tests::removed_thread_notes_command_is_unknown` falló por una aserción propia sobre la salida JSON y pasó al corregirla y repetirlo. El otro fallo es el preexistente de `computer::integration_tests::real_driver_bounded_mode_only_allows_allowlisted_apps` (el Cua Driver rechaza `double_click`, ya anotado arriba) |
| GPUI dirigido (`--test-threads=1`) | **OK**: `transcript::follow_tests` 58, `transcript::activity_tests` 13, `transcript::scroll_tests` 25, `mobile::transcript::tests` 14, `conversation::interaction::tests` 4, `questions::tests` 3, `conversation::approvals::tests` 5, `conversation::plan::tests` 1, `shell::needs_you_tests` 6, `conversation::submission_tests` 10, `runtime::removed_notes_tests` 1, `conversation::background_tasks::tests` 4, `cli::tests` 4, `shell::app_commands::tests` 14, `shell::external_commands::tests` 7, `shell::notifications::tests` 3, `notifications::delivery::tests` 3 y `bots::tests::bot_launch_card_tracks_session_state` 1 |
| Tests nuevos de regresión | **OK**. Thread notes: no se pinta en hilo/Bot, el dato legado `thread-notes:<id>` sigue en SQLite tras abrir y borrar el hilo, y no entra en el prompt capturado del turno. Background jobs: tarjetas de resultado en hilo y Bot, tarjeta viva con tarea en curso, teclado (Tab+Enter), y el fallo reemplazado por un resultado posterior. Steering: unirse antes o después de hablar el Bot conserva pasos y actividad viva. Preguntas/Vault/NeedsYou/plan/lanzamiento: clic real, error, ventana estrecha y `reduce-motion` |
| App real aislada (`--dev-data --interactions-fixture`) | **OK** — `NATIVE_CODE_DATA_DIR` temporal, ventana 1900×1000 y 860×920, tema oscuro y claro. Superficies comprobadas: plan expandido/plegado, tarea viva y tarjetas de resultado (desplegada con comando/salida/copia), hilo lanzado con título/estado reales, bandeja del compositor, pregunta del proveedor, aprobación, petición Vault (nuevo y existente), `ask_user`, Needs you ancho y estrecho, y avisos de aprobación/pregunta |
| Capturas locales (no versionadas, `docs/screenshots/interactions/`) | `dark-main.png`, `dark-job-cards.png`, `dark-needs-you.png`, `dark-narrow-needs-you.png`, `dark-vault-new.png`, `dark-vault-existing.png`, `dark-ask-user.png`, `dark-question-card.png`, `dark-approval-shelf.png`; `light-main.png`, `light-needs-you.png`, `light-narrow-needs-you.png`, `light-vault-new.png`, `light-ask-user.png`, `light-question-card.png`, `light-approval-shelf.png` |

Límites:

- Las peticiones `ask_user`, Vault y pregunta del proveedor de las capturas son
  fixtures de depuración (`--interactions-fixture`, solo con
  `debug_assertions`); no se ejecutó un turno con un proveedor real. Las
  respuestas, persistencia y bloqueo de secretos se cubren con los tests de
  `conversation::interaction`, `shell::needs_you_tests` y el core.
- No se ejecutó la suite GPUI completa (más de 1300 tests) ni un build release;
  los módulos tocados se ejecutaron por filtros, con `--test-threads=1`.
- La captura estrecha de Needs you es a 860×920 con la sidebar abierta y los
  avisos de peticiones pendientes solapando la esquina superior derecha; el
  layout apilado (lista arriba, detalle abajo) se ve en
  `light-narrow-needs-you.png` y `dark-narrow-needs-you.png`.
- No se hizo una prueba con lector de pantalla nativo en Windows; los roles,
  etiquetas, foco visible, teclado y `reduce-motion` están cubiertos por tests
  dirigidos y por las capturas.

## Rendimiento y estabilidad (2026-12-27)

Rama `nc/native-5974124871516009-1798363981356` sobre `7125ba3` (v0.8.2),
Windows 11 x64, perfil `native-dev`. La app del usuario no se cerró ni se tocó
su binario; sus datos solo se consultaron en modo de solo lectura.

**Causas encontradas** en los logs y en el Visor de eventos: cuatro cierres por
pánico (`hover style already set` en Email, `cannot read Bots while it is
already being updated`, y dos `Duplicate a11y node id` al haber un cliente de
accesibilidad), 97 líneas de avisos de ventana descartados, y lecturas de la
base que recorrían todo el historial con el candado compartido.

Medidas con la misma base sintética (165 hilos, 266 MB, un hilo de 34 MB) y los
dos binarios intercalados:

| Medida | Antes | Después |
| --- | --- | --- |
| Primer frame, historial de 266 MB (mediana de 3) | 1897 ms | 818 ms |
| CPU de los primeros 6 s | 4,2 s | 2,8 s |
| Listar los hilos (SQL, mediana de 9) | 252,7 ms | 0,18 ms |
| Guardado durante el streaming, hilo de 5 MB | 105,3 ms | 76,2 ms |
| Intervalo mínimo entre esos guardados | 650 ms | unos 1,5 s |
| Primera apertura tras actualizar (crea el índice, una vez) | — | 2211 ms |
| Streaming: fps / draw / CPU de un núcleo | 33 / 4,57 ms / 20,6 % | 35 / 4,54 ms / 22,7 % |
| Scroll de 10 000 mensajes: draw / CPU de un núcleo | 2,56 ms / 13,3 % | 2,15 ms / 12,8 % |
| Recorrido de Settings con cliente UI Automation | el proceso muere | termina, 34 capturas |

El dibujo no cambia: ya iba bien y las diferencias son ruido.

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt … --all -- --check` | **OK** |
| `cargo check --locked … --all-targets --profile native-dev` | **OK** |
| `cargo clippy --locked … --all-targets --profile native-dev -- -D warnings` | **OK** |
| `npm run check:fast` y `node scripts/check-repo.mjs` | **OK** — 23 passed, 2 skipped |
| `node scripts/gpui-fork/sync.mjs verify` | **OK** — upstream 0.3.9 + parches reproduce `vendor/` |
| Core completo (`--lib`) | **1387 de 1389**. `cli_bridge_drives_the_shared_browser_like_a_provider_turn` es el intermitente ya conocido y pasa suelto; `real_driver_bounded_mode_only_allows_allowlisted_apps` falla porque el Cua Driver instalado rechaza `double_click` en su manifiesto |
| Suite GPUI completa en 36 lotes, cada uno con `--test-threads=1` | **1325 de 1332**. Los 7 fallos están entre los 9 conocidos de `dev`: 3 pasan sueltos y 4 fallan igual. `bot_automations_actions_respect_permissions_scope_cards_and_idempotency`, que fallaba en `dev`, ahora pasa |
| Tests nuevos | **OK**. Al quitar temporalmente los arreglos de Email, Bots (tres caminos) y avisos de ventana, falla el test de cada uno; el de ids repetidos falló en Inbox antes de corregirlo |
| App real con cliente UI Automation | **OK** — Settings completo y los fixtures de chat, actividad, artefactos y dock, sin cierres |

Límites:

- El guardado sigue reescribiendo la conversación completa en SQLite: en un hilo
  de 34 MB cada escritura costaría en torno a medio segundo (extrapolado, no
  medido). Ahora ocurre como mucho
  cada 5 s; evitarlo del todo exige guardar por bloques, como los Bots.
- No se midió con un proveedor real ni con una cuenta de Email real. Los avisos
  de ventana descartados se cubren con un test, no con la secuencia Win32
  original.
- Los tests internos de `vendor/gpui-pre` no compilan en este repositorio
  (faltan `util_macros` y fixtures que el vendor omite); lo que necesita la app
  se prueba en `gpui_fork_tests.rs`.
- La espera por la base y los cuelgues quedan en el log; Windows aún no guarda
  las pilas del bloqueo.

## Dock nuevo con el diseño de OpenBot (2026-12-27)

Rama `nc/native-694752707256110-1798327022180` sobre `dev` (`3b3c66b`),
Windows 11 x64, perfil `native-dev`, `CARGO_TARGET_DIR` temporal propio. La app
del usuario y sus datos no se tocaron.

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** |
| `cargo check --locked … --all-targets --profile native-dev` | **OK** |
| `cargo clippy --locked … -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** |
| `npm run check:fast` (incluye `scripts/check-repo.mjs`) | **OK** — 23 passed, 2 skipped |
| GPUI dirigido: `shell::dock` | **41/41 OK** — geometría, muelles, asientos, chat, menús, teclado, arrastre, shelf, ocultar y foco |
| GPUI dirigido: `ask_screen`, `thread_popup`, `needs_you`, `settings::layout`, `settings::preferences`, `theme::` | **72/72 OK** |
| Suite GPUI completa en 40 lotes, cada uno con `--test-threads=1` | **1315 de 1324**. Los 9 fallos son los mismos que en `dev`, listados en la entrada siguiente; los 3 que solo fallan en lote pasan sueltos |
| App real aislada | **OK** — `--dev-data --dock-fixture --cwd <temp>`, `NATIVE_CODE_DATA_DIR` desechable, en un escritorio Win32 aparte. Capturas locales no versionadas, en claro y oscuro: estados, chat de Bot y de hilo, permiso, menús, borrador de varias líneas, envío, shelf, foco, arrastre y franja |
| Interacción en la app real | **OK** — abrir, cambiar y cerrar chats; Escape devuelve el foco a la ventana anterior; pasar a otra app cierra el chat; Tab recorre todos los controles; reordenar arrastrando; mover el dock con las flechas; **Dock settings** llega a su fila; la franja sale en reposo y se retira al tocarla |

Límites:

- Arrastrar el dock por el asa con el ratón no se probó: necesita el cursor real.
  La colocación sí se comprobó con las flechas, que usan el mismo camino.
- Solo se vio a 1920×1080 y 100 % de escala. La pantalla baja y la conversión a
  píxeles tienen test, no captura. El ancho de la ventana principal no afecta al
  dock.
- No se ejecutó un turno real de un proveedor. Los estados son del fixture; el
  envío llegó al Bot y mostró el error de CLI no instalada.
- `reduce-motion` está cubierto por tests, no por captura. No se midió el tiempo
  por frame.
- Fallo preexistente, no corregido: un avatar vivo puede pintar una fila de
  píxeles vecinos del atlas en su borde inferior. El dock la recorta,
  salvo un instante al parpadear; en el resto de la app sigue igual.

## Actividad del agente y conectores en el chat (2026-12-26)

Rama `nc/native-7345221909101361-1798321187124` sobre `dev` (`783260c`),
Windows 11 x64, perfil `native-dev`, `CARGO_TARGET_DIR` temporal propio. La app
del usuario y sus datos no se tocaron.

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** |
| `cargo check --locked … --all-targets --profile native-dev` | **OK** — solo el aviso preexistente de `imap-proto` |
| `cargo clippy --locked … -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** |
| `npm run check:fast` (incluye `scripts/check-repo.mjs`) | **OK** — 23 passed, 2 skipped |
| Core dirigido (`tool::`, `transcript::`, `connectors::`, `--test-threads=1`) | **88/88 OK** |
| Suite GPUI completa en 10 lotes, cada uno con `--test-threads=1` | **1283 OK, 9 fallos**. Todos los tests de `transcript::` pasan, incluidos los 10 nuevos de `activity_tests` |
| Los 9 fallos, sueltos, en esta rama y en `dev` (`783260c`) | Mismo resultado en ambas. **6 fallan también en `dev`**: `a_login_shell_runs_and_its_output_reaches_the_grid`, `focused_new_button_starts_a_blank_thread_in_the_current_project`, `bot_automations_actions_respect_permissions_scope_cards_and_idempotency`, `banked_cards_require_confirmation_cancel_without_claiming_and_hide_when_empty`, `first_submit_moves_the_painted_composer_down_without_resizing_chat` y `bot_chat_turns_send_their_images_as_native_blocks`. **3 pasan sueltos en ambas** y solo fallaron dentro de un lote: dos de `marketplace::gpui_tests` y `the_environment_menu_binds_a_sandbox_to_the_thread` |
| App real aislada, antes y después | **OK** — binarios de `dev` y de esta rama con `--dev-data --activity-fixture --cwd <temp>` y `NATIVE_CODE_DATA_DIR` desechable. Capturas locales no versionadas de hilo normal, chat de Bot, tema claro y oscuro, layout Chat y Full width, y Marketplace |
| Interacción en la app real | **OK** — plegar y desplegar turno, fase, fila de app y background job; Tab llega a las filas y pinta el anillo de foco |

`--activity-fixture` añade tres hilos de muestra (conectores, background jobs y
todas las apps con logo) a los datos de desarrollo aislados.

Límites: los estados se vieron con datos de muestra; no se ejecutó un turno real
de un proveedor ni una llamada real a Gmail, Slack o GitHub. El chat de Bot se
vio copiando esa muestra a un Bot de los datos aislados. El paso de «en curso» a
«terminado» y `reduce-motion` están cubiertos por tests GPUI, no por captura. No
se midió el tiempo por frame. La app no tiene sistema de traducciones, así que
los textos nuevos están en inglés como el resto de la interfaz.

## Coordinación y steering entre Bots e hilos (2026-12-26)

Rama `feat/bot-thread-steering` sobre `dev` (`5c60942`), Windows 11 x64,
perfil `native-dev`. La app y los datos del usuario no se tocaron ni se
recompilaron: las pruebas GPUI usaron una copia hardlink del `target` en una
carpeta temporal fuera del repo, y el smoke lanzó el binario construido allí
con `NATIVE_CODE_DATA_DIR` desechable (PID propio detenido al terminar).

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK** |
| `npm run check:fast` (incluye `scripts/check-repo.mjs`) | **OK** — 23 passed, 2 skipped; 6 comprobaciones de higiene y 578 enlaces Markdown válidos |
| Core dirigido (`--test-threads=1`) | `delivery` (10, incluye receipts/store/webhooks), `bot::delegation` (1), `bot::room` (6), `external_bridge::tests` (13): **OK** |
| GPUI dirigido tras el último cambio (`--test-threads=1`) | **11/11 OK**: `bots_send_delegations_with_visible_attribution_cards_and_idempotence`, `delegation_chain_hops_are_bounded`, `delegation_follow_up_steers_same_chain_supersedes_and_retries_without_duplicates`, `delegation_replies_route_back_once_and_never_auto_loop`, `internal_completion_queue_stays_hidden_until_delivery_fails`, `room_replies_are_attributed_once_never_re_dispatch_and_can_be_stopped`, `room_steer_replaces_the_same_room_turn_and_queue_mode_waits`, `bot_composer_offers_steer_and_queue_affordances`, `external_send_steers_or_queues_idempotently_and_preserves_drafts`, `bot_queue_mode_and_non_steerable_harness_keep_messages_queued_visible`, `bot_pending_messages_show_thinking_and_keep_the_same_height_on_delivery` |
| GPUI regresión dirigida | `conversation::follow_up::tests` (15), `conversation::submission_tests` (9), `shell::app_commands::tests` (14), `shell::external_commands::tests` (7), `transcript::follow_tests` (55, incluida la pasada posterior al arreglo de altura), `transcript::scroll_tests` (25), `transcript::dates` (6), `mobile::transcript::tests` (14): **OK**. En la primera pasada amplia de `bots::tests::` se ejecutaron 206 OK y 2 fallos: el preexistente documentado `bot_automations_actions_respect_permissions_scope_cards_and_idempotency` (doble préstamo de `Bots` en `Shell::launch_automation`, ya listado en entradas anteriores) y una regresión propia de altura de la burbuja pendiente al añadir el estado; se corrigió colocando el estado inline en la burbuja y el test quedó verde en las pasadas posteriores |
| Smoke en app real aislada | **OK (arranque y bridge)** — binario `native-dev` construido en la copia temporal del target, lanzado con `--dev-data --fixture --cwd <temp>` y `NATIVE_CODE_DATA_DIR=<temp>/data`; el log registró `First frame presented 1057 ms after process start`, el proceso respondió y `native-code status --json --grant <temp>/external-access.json` devolvió `{"ok":true,"threads":[],"bots":[]}`. Solo se detuvo el PID propio; la app del usuario (PID distinto) siguió abierta |

Límites: no se ejecutó un turno real contra un proveedor ni se comprobó el
steering contra un harness real (la lógica de `turn/steer`/`session/steer` ya
tiene pruebas de proveedor y aquí se cubre con canales de control GPUI y
tarjetas/API); el smoke aislado no hizo clics interactivos en la UI nueva
(cubierta por los tests GPUI y de transcript), solo arranque, frame real y
bridge externo. No se ejecutó la suite GPUI completa ni la core completa; se
filtraron los módulos afectados y el fallo preexistente de automatizaciones se
deja fuera de este cambio. La copia temporal del target y los datos del smoke
se eliminaron después.

## Email en vivo con IDLE, icono de no leídos y cliente rediseñado (2026-12-26)

Entorno: Windows 11 x64 (10.0.26300), worktree
`NativeCode-worktrees/nc-native-4412815992359583-1798309674773`, rama
`feat/email-premium-live` (desde `dev`, `5c60942`), Rust 1.100.1, Node 24.22.3.
Se usó un `CARGO_TARGET_DIR` propio (`C:/tmp/nc-email-target`); el repo
principal, la app abierta del usuario y sus datos no se tocaron.

**Cambios.** El core añade `email/live.rs`: un worker por cuenta sincroniza al
arrancar la app, mantiene INBOX en IMAP IDLE (keepalive 25 min, reconexión con
backoff exponencial 15 s → 15 min y sonda TCP), cae a polling de 60 s si el
servidor no anuncia IDLE o lo rechaza (capturando el panic interno de la
librería `imap`), reintenta al volver foco/reanudar, comparte el flag `syncing`
con el refresco manual y publica `EmailEvent` (Mailbox/Local/Accounts/Status)
para que el Shell y la vista Email se actualicen solos. `imap_client` expone
`supports_idle`, `wait_idle` cancelable por shutdown del socket y `sync.rs`
reutiliza la sesión IDLE para las syncs disparadas por notificación. El Shell
arranca los workers en segundo plano, mantiene el total no leído en el badge
del rail Focused y de la navegación classic (99+, posición absoluta sin mover
el layout) y despierta la sync al activar la ventana; la vista Email se
suscribe a los eventos y se rediseñó (sidebar 232 px, lista 348 px, panel de
lectura con toolbar/adjuntos/estados, composer como hoja centrada, foco de
teclado visible y pie con estado real del worker).

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** — sin diferencias. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK** — core + GPUI, todos los targets; solo el aviso no bloqueante preexistente de `imap-proto`. |
| `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — 0 warnings/errores (mismo aviso de `imap-proto`). |
| Tests core `email::` (`cargo test --locked ... -p native-code-core --profile native-dev email:: -- --test-threads=1`) | **OK — 75 passed, 0 failed**: incluye los 12 tests nuevos de `email::live::tests` (IDLE + llegada sin refresco manual, polling sin IDLE, IDLE rechazado con fallback, backoff con outage y recuperación, wake por foco, vault bloqueado/idempotencia, alta de cuenta en caliente, evento Local al marcar leído/no leído, backoff, clasificación de errores, sonda TCP y detección de suspensión) y los 63 tests previos de email. |
| Tests GPUI dirigidos (`... -p native-code-gpui --profile native-dev --bin native-code -- <filtro> -- --test-threads=1`) | **OK**: `shell::email_live::tests` **3** (badge en rail y classic sin cambiar geometría y dentro del botón; tres paneles + hoja de compose dentro de la ventana), `email::model::tests` **2** (badge 99+, queries de vistas inteligentes), `sidebar_email_entry_opens_the_client_and_returns` **1**, `classic_surface_tests` **18**. |
| `npm run check:fast` | **OK** — higiene del repo, bundles del editor, fork GPUI y `node --test` (23 pass, 2 skip macOS); `node scripts/check-repo.mjs` 6/6. |
| Smoke real aislado con mock IMAP local | **OK** — binario `native-code.exe` compilado en `C:/tmp/nc-email-target`, datos en `C:/tmp/nc-email-smoke/data` (vault DPAPI + cuenta sembrados con un example temporal ya eliminado), mock IMAP en `127.0.0.1` efímero y app lanzada con `NATIVE_CODE_DATA_DIR` aislado, `--dev-data` y `--cwd` propio. El mock registró `PUSH uid=2 after IDLE active at 20:40:38`; en `email.db` del perfil aislado quedaron `INBOX` con `unread=2`, los mensajes uid 1 «Hello» y uid 2 «Live push from mock» con flags 0, `last_sync` y `last_error` vacío, sin ningún refresco manual ni tocar la app del usuario. El proceso aislado y el mock se cerraron al terminar. |

No se ejecutó la suite completa de core ni de GPUI fuera de los módulos
afectados; no se capturó visualmente el icono en la app real (el badge y la
geometría están cubiertos por los tests GPUI). El smoke real verifica el
worker, IDLE, SQLite y la ausencia de intervención manual, no clics en la UI.

Integración: rama rebasada sobre `dev` (`c6b1e0e`, tras #157). Los únicos
conflictos fueron `CHANGELOG.md` y `docs/VERIFICATION.md` (resueltos
conservando ambas entradas). Tras el rebase se repitieron `cargo fmt --check`,
`cargo check --all-targets --profile native-dev`, tests core `email::` (75 OK),
tests GPUI dirigidos (24 OK) y `npm run check:fast` (OK). `cargo clippy ...
-D warnings` falla por 5 avisos preexistentes de #157 en archivos ajenos a
Email (`delivery.rs:161`, `bots/mod.rs:1574/1766/1817`,
`conversation/follow_up.rs:202`); el código de Email no añade avisos.

## Settings: rediseño y rendimiento (2026-12-26)

Rama `feat/settings-premium` sobre `dev` (`dd36970`), Windows 11 x64, perfil
`native-dev`. La app y los datos del usuario no se tocaron: cada prueba usó
`NATIVE_CODE_DATA_DIR` y carpeta de usuario desechables y solo se detuvieron
procesos propios.

**Causa de la lentitud.** Settings recalculaba en cada frame todo su contexto
(tarjetas de red, base de datos, hilos y proyectos), construía completas las
listas largas y varias páginas leían disco al pintar. Ahora el contexto se
rehace solo cuando cambia el Shell, la página es una vista cacheada, las listas
largas solo construyen lo visible y la E/S va en segundo plano.

Medido con `scripts/perf/settings-run.ps1` (400 hilos, 120 skills), los dos
binarios seguidos en la misma sesión. Milisegundos de dibujo por paso:

| Recorrido | Antes (`dd36970`) | Después |
| --- | --- | --- |
| Abrir y cerrar | 20,8 | 11,6 |
| Primera visita a cada página | 18,7 (frame peor 33,6) | 7,0 (10,9) |
| Volver a cada página | 10,1 (19,8) | 5,0 (7,4) |
| Scroll en Skills | 35,2 (39,9) | 1,2 (1,5); en otra pasada, 5,3 (6,8) |
| Scroll en Keybindings | 10,7 | 2,9 |
| Scroll en General | 8,2 | 2,7 |
| Escribir en la búsqueda | 11,3 | 6,4 |
| Arrastrar un slider | 20,9 | 8,3 |
| Redimensionar | 8,7 | 3,5 |
| CPU total del proceso, arranque incluido | 30,4 s | 27,9 s |
| Memoria máxima | 141 MB | 120 MB |

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --all -- --check` | **OK** |
| `cargo check --locked --all-targets --profile native-dev` | **OK** |
| Clippy estricto (`-D warnings`, core y GPUI, `--all-targets`) | **OK**. Antes hubo que corregir dos avisos del core y una comparación errónea en `needs_you.rs`, los tres del cambio anterior |
| GPUI dirigido (`--test-threads=1`) | `shell::settings` **12**, `settings::layout_tests` **21**, `settings::pages` **25**, resto de `settings::` **20**, `needs_you` **7**, `mobile` **47**, `accounts` **19**, `notification` **21**, `classic_surface` **18**, `project_rail` **6**, `budgets` **4**, Computer Use del hub **1**: OK. `sidebar_list` **12 OK, 1 fallo** ya existente en la base (`focused_new_button_starts_a_blank_thread_in_the_current_project`). Core: `bot::` **106**, `needs_you::` **13**, `mobile::` **15**: OK |
| `npm run check:fast` (incluye `scripts/check-repo.mjs`) | **OK** — 23 passed, 2 skipped |
| Persistencia en la app real aislada | **OK** — se cambiaron Notifications, File tabs, Tab animations, To-dos y el permiso de Email con clics reales, se cerró la app a la fuerza y al reabrir seguían igual |
| Recorrido visual | **OK** — las 23 páginas en oscuro, claro, estrecho (836 px) y con todo desplegado; además General en ancho (1816 px), diálogo de webhook con texto, selectores, Escape y cambio de tema en vivo |
| Accesibilidad | **OK** — con UI Automation activa la página aparece en el árbol; al principio la vista cacheada la dejaba fuera y se corrigió (la caché se desactiva con tecnología de asistencia) |

Límites: no se ejecutó la suite completa, solo los módulos afectados; no se
probaron cuentas, sandboxes, correo ni emparejamiento de móvil reales; con un
lector de pantalla activo no se aplica la caché de la página, así que esa parte
de la mejora no llega ahí. Las demás vistas cacheadas de la app siguen
omitiéndose del árbol de accesibilidad, igual que antes. De 10
ejecuciones completas del perfilador con el binario final, una terminó a los
pocos segundos sin pánico en el registro ni fallo anotado por Windows; otras
cinco más cortas pasaron ese punto y no se pudo reproducir ni explicar.

## Terminología Bot y migración de datos legacy (2026-12-26)

Rama `chore/bot-terminology` sobre `dev` (`41b4b63`), worktree
`NativeCode-worktrees/chore-bot-terminology`, Windows 11 x64 y perfil
`native-dev` compartido. No se tocó la app ni los datos del usuario: el smoke
real usó `NATIVE_CODE_DATA_DIR` temporal y un PID propio detenido al terminar.
No existen archivos de locales/i18n en el repo (solo los READMEs traducidos y
la documentación); las cadenas de UI son inglesas y se renombraron en código.

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK** |
| Core completo (`--test-threads=4`; hooks globales de git desactivados para no ejecutar el hook local del usuario en los repos temporales de los tests) | **1363 passed, 0 failed, 5 ignored** |
| Core dirigido (`--test-threads=1`): `bot::` 106, `store::shared::settings::tests` 7, `store::shared::tests` 33, `store::bots::` 3, `automations::tests` 12, `app_events::tests` 6, `app_access::tests` 19, `external_bridge::tests` 12, `mobile::` 15, `headless_cli::tests` 14, `desktop_preferences::tests` 8 (1 ignored) | **OK**, 0 fallos. Incluye 7 tests nuevos de migración: settings legacy (sidecar, `.gpui.json` y lectura read-only), roster `mono-roster`/`monos`, carpetas `monos/`/`codex-monos/` y merge, tablas `mono_transcripts`/`mono_turns`/`mono_blocks`, bloques `monoCard`/`monoSpawnedSessions`/`monoHabit`/`monoSessionCompletion`, `monoId`, rutas `cwd` de sesiones/automatizaciones, workspace legacy y DB read-only con vistas temporales. |
| GPUI dirigido (`--test-threads=1`) | `settings::` **75 OK**; `transcript::` **187 OK**; `conversation::` **117 OK, 1 fallo** (`first_submit_moves_the_painted_composer_down_without_resizing_chat`); `bots::` **140 OK, 1 fallo** (`bot_automations_actions_respect_permissions_scope_cards_and_idempotency`). Ambos son fallos preexistentes ya documentados en la base (ver arriba). |
| `npm run check:fast` (incluye `scripts/check-repo.mjs`, bundles del editor, fork GPUI y pruebas Node) | **OK** — 6 comprobaciones de higiene, 24 fuentes/5 artefactos, 8 fuentes/194 archivos del fork, 23 tests Node passed, 2 skipped. |
| E2E MCP real aislado (`native-code mcp serve` contra la app real con `--dev-data`) | **OK — 13/13 checks**: tools `bots_*` (34 tools, ningún `monos_*`), `monos_list` rechazado como `Unknown tool`, `bots_list` devuelve `{count, bots, categories}` sin clave `monos`, `bots_create` idempotente por `requestId`, `bots_read`/`bots_update`, `bots_cards_list`, `bots_diary_read`, `bots_send` (`queued:true`), `bots_chat` con el mensaje enviado. |
| UI real aislada (AX + OCR de capturas locales no versionadas) | **OK** — sidebar **Bots** con **New bot**, **New room**, Smoke Bot (pinned) y BotCat; **New bot** creó BotCat y abrió **BotCat settings** (General/Soul/Memory/Skills, «Where BotCat works», «Bot desktops», «Model for sessions it starts»); chat de BotCat con composer «Send a message to BotCat», perfil, «Chat: Main chat», «Works in: Automatic»; se escribió y pulsó **Send** con «Hello from UI smoke» y `bots_chat` lo devolvió persistido; el chat mostró también «Hello from MCP smoke»; **New room** abrió el editor (Room name, What it does, Toggle Smoke Bot/BotCat, No leader, Save room); **Inbox** mostró su grupo y filtros; Settings mostró las secciones «Bot desktops» y «Bots». Sin etiquetas «Monos» en AX/OCR. El turno del proveedor falló con `Codex CLI not found` (esperado en este entorno; solo se verificó encolado, render y lectura). |
| Inspección de datos aislados | **OK** — el sidecar contiene `bot-roster` con clave `bots` (sin `monos`); existe `bots/` con los dos Bots y no existe `monos/`. |
| Límite | No se ejecutó la suite GPUI completa en esta pasada (solo los módulos dirigidos arriba); los dos fallos preexistentes de esos módulos constan en la base. El turno real de un proveedor no se ejecutó (Codex CLI ausente en el entorno aislado). |

## Dónde trabaja cada Bot (2026-12-25)

Entorno: Windows 11 Pro, Docker Desktop con motor 29.10.2 (linux/amd64), perfil
`native-dev`. Base de comparación: `6a1d038`. Las suites, Clippy, formato e
higiene se repitieron tras rebasar sobre `dev` (`f7b2269`); Docker real y la UI
real son de antes del rebase.

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --all -- --check` | **OK** |
| `cargo check --all-targets --profile native-dev --locked` | **OK** |
| Clippy estricto (`-D warnings`) en core y app | **OK** |
| Core completo, 4 procesos en paralelo | **1356 passed, 0 failed, 5 ignored** |
| Core dirigido: `desktops::` 31, `sandbox` 43, `computer` 28, `mono::` 103, `capabilities::` 5 | **OK**. `computer` incluye los dos tests con el Cua Driver real sobre Notepad. |
| App completa, 6 procesos en paralelo | **1263 passed, 5 failed**, los mismos que en la base (ver abajo) |
| `node scripts/check-repo.mjs` y `npm run check:fast` | **OK** |
| Docker real: `desktops::real -- --ignored` | **OK** en 42 s |
| UI real aislada, temas oscuro y claro | **OK** (ver abajo) |

**Los 5 fallos de la app** fallan igual en un worktree limpio de
`6a1d038`: `first_submit_moves_the_painted_composer_down_without_resizing_chat`,
`bot_automations_actions_respect_permissions_scope_cards_and_idempotency`,
`bot_chat_turns_send_their_images_as_native_blocks`,
`focused_new_button_starts_a_blank_thread_in_the_current_project` y
`banked_cards_require_confirmation_cancel_without_claiming_and_hide_when_empty`.
Lanzada desde Git Bash también falla
`a_login_shell_runs_and_its_output_reaches_the_grid`, porque cambia el shell por
defecto; sin `SHELL` ni `MSYSTEM` pasa.

**Docker real.** Contenedores `native-code-test-*`, borrados al terminar junto con
sus volúmenes. Escritorio privado listo en 7,2 s desde cero; Firefox abierto por
el driver con una página local; archivo creado con `desktop_exec` visible en este
equipo; miniatura con los colores correctos; visor en `127.0.0.1` con respuesta
200; parada y rearranque. En el compartido, el segundo Bot recibe "in use by",
puede usar `desktop_exec` y toma la pantalla en 0,6 s sin ver las ventanas del
primero.

Esta prueba destapó un error corregido: `docker info` tarda de 5 a 7 s en este
equipo y el límite de 6 s daba "Docker apagado" con el motor en marcha. Ahora se
usa `docker version`, con 25 s y un estado propio para "no responde".

**UI real.** Instancia con `NATIVE_CODE_DATA_DIR` y `NATIVE_CODE_DOCKER_PREFIX`
propios, sin tocar la app del usuario: crear un Bot, elegir lugar y comprobar que
persiste, ver la miniatura en vivo de un escritorio arrancado con el CLI, pararlo
con **Stop**, y abrir Settings → Bot desktops. Capturas locales, no versionadas.

**No verificado.** Un turno completo de un proveedor real contra el escritorio
(el recorrido se prueba desde el router por turno hacia abajo); `sandbox_desktop`
contra el servicio real de Instabox; Docker en macOS y Linux; la imagen arm64; el
botón **Open** en un navegador (sí la URL que abre).

## Rendimiento medido de UI, arranque y transcript grande (2026-12-25)

Rama `nc/native-1686641358590982-1798211856375` sobre `dev` (`c1ea429`),
worktree `NativeCode-worktrees/nc-native-1686641358590982-1798211856375`,
Windows 11 x64, Rust 1.100.1, Node 24.22.3, perfil `native-dev`. La caché de
compilación (`CARGO_TARGET_DIR`) se compartió desde el árbol principal; los
binarios y datos de prueba fueron temporales y no se tocó el perfil real.

**Nota de carga del host:** durante la sesión había otro proceso
`native-code.exe` ajeno al worktree consumiendo CPU. Para los números A/B se
compiló el binario base de `c1ea429` con el mismo toolchain y se ejecutaron
base y final **intercalados** con el mismo replay; los valores absolutos son de
`native-dev`, no de `release`.

**Cambios verificados.**
- **Medición**: `frame_log.rs` lee el hilo principal con `GetThreadTimes` en
  Windows (antes `main=?`), `main.rs` marca el inicio del proceso y registra
  `First frame started/presented … ms after process start`, y `frame_log` añade
  contadores de renders raíz (`render:shell/conversation/transcript/topdock`).
  `scripts/perf/frame-run.ps1` + `fake-claude-stream.rs` automatizan
  `stream`/`scroll`/`fixture`/`idle`/`startup` en Windows con RSS, CPU total y
  `WINDOW_CPU` de la ventana medida; `scripts/perf/README.md` los documenta.
- **Transcript grande/scroll**: `response_actions` calcula la prosa con
  `response_prose` sobre `&source[rango]` (sin clonar `source[..end]` por cada
  fila `Actions`), y `retention`/`same_row` retienen `Plain`, `Actions` y
  `WorkLine` clásico con firma de estado (prompt expandido/clampeado;
  `before_user`/`live_card` en Mono; búsqueda activa desactiva `Plain`).
- **Streaming**: `pulse::ride` avanza bucles/callbacks dentro del frame de
  contenido y pospone el timer (`CONTENT_GRACE`); `reflow_motion::Glide` usa
  `pulse::request` en vez de `request_animation_frame`; `conversation` llama a
  `ride` antes de `notify`. `TopDockView` cachea hilos/Bots/needs-you en campos
  planos refrescados fuera de `render` (observador de `Shell`, tick del dock y
  apertura) para no depender de cada `Conversation`/`TranscriptView`.
- **Arranque**: `connectors::direct::find_in_paths` hace una pasada de
  `read_dir` sobre PATH para `gh`/`uvx`/`gcloud` en vez de ~583 `is_file` con
  las 11 extensiones de `PATHEXT`; `ComputerService::start` usa
  `probe_engine_quick` y completa `driver_version` en el hilo
  `nc-computer-probe`. `shell.rs` registra tiempos `Startup: … ready in … ms`
  y `Shell constructed in … ms` en nivel debug.

**Arranque (logs de desarrollo, mismo perfil temporal).**

| Medida | Base frío | Final frío | Base caliente | Final caliente |
| --- | ---: | ---: | ---: | ---: |
| `connectors ready` | 79 ms | 9 ms | 60 ms | 9 ms |
| `computer ready` | 49 ms | 0 ms | 48 ms | 0 ms |
| `Shell constructed` | 181 ms | 53 ms | 141 ms | 38 ms |
| Primer frame iniciado | 985 ms | 755 ms | 857 ms | 715 ms |
| Primer frame presentado | 1042 ms | 797 ms | 902 ms | 757 ms |

El tramo de inicialización de GPUI anterior a `Shell::new` (~440–470 ms) y el
layout/pintado del primer frame (~250–330 ms) no cambiaron. `computer ready`
mide el descubrimiento rápido; la versión de `cua-driver` se sondea después en
segundo plano. Los hitos finales son de la ejecución `startup` tras el último
cambio (frío 17:54:22, caliente reutilizando `-DataDir` a las 17:54:26).

**A/B de scroll del fixture de 10 000 filas** (`-Mode fixture -Warmup 6
-Seconds 6`, `NATIVE_CODE_PERF_SCROLL=1500`, una ejecución por binario):

| Métrica | Base `c1ea429` | Final |
| --- | ---: | ---: |
| fps / layout | 146 / 145 | 146 / 146 |
| `draw` medio | 6,41 ms | 1,92 ms |
| `busy` (draw/s) | 93,2 % | 28,0 % |
| `WINDOW_CPU` (6 s) | 5,94 s (99,0 % de un núcleo) | 2,03 s (33,9 %) |
| CPU del proceso (acumulada) | 13,44 s | 6,45 s |
| RSS | 133,2 MB | 130,1 MB |

Los contadores `measure:actions`, `measure:plain` y `measure:workline` dejan de
aparecer en el log de scroll: las filas visibles reutilizan su altura.

**A/B de streaming** (`-Mode stream -Warmup 2 -Seconds 8`, replay a 25 Hz,
dos rondas intercaladas; promedio de ambas):

| Métrica | Base `c1ea429` | Final |
| --- | ---: | ---: |
| fps | 61,3 | 48,4 (−21 %) |
| frames `layout` / `paint` | 30,9 / 30,4 | 34,9 / 13,6 (−55 % paint) |
| `draw` medio | 2,07 ms | 2,76 ms |
| `busy` | 12,7 % | 13,9 % |
| `WINDOW_CPU` (8 s) | 1,51 s (18,9 %) | 1,50 s (18,8 %) |
| vistas renderizadas/s | 370 | 403 |

Los frames totales bajan al desaparecer los frames de animación que el timer
de `pulse` pintaba aparte y los redibujados del dock por cada token (en
segundos sin animaciones de follow, `render:shell` queda en ~26/s para 25
updates). La CPU de ventana queda igual dentro del ruido: el coste dominante es
el layout/pintado del contenido del transcript; el A/B no reclama una bajada de
CPU en streaming. El `draw` medio sube porque el promedio ya no diluye frames
baratos del dock. Los frames con `measure:actions/plain/workline` también
desaparecen del log de streaming.

**Probes acotados finales** (`--nocapture`): `transcript::patch` 0,94 ms/update
(1,16 ms en la medición base de la sesión; sobre 3 000 filas + 4 visuales),
`markdown::rows+word_count(13 148 B)` 72,7 µs, `markdown_stream(paragraphs)`
17,7 µs/delta, `markdown_stream(large-fenced)` 48,6 µs/delta,
`shared::load(120 bloques)` 0,49 ms, `shared::write_rows_streaming` 0,89 ms y
`shared::sessions(400)` 1454 µs, `session_sidebar_metadata(400)` 1418 µs,
`capabilities::batch_refresh(50)` 48,9 µs (`settings_context_loop`: 408,3 µs).
Los probes de Markdown/store se mantienen en su variación normal.

**Comprobaciones ejecutadas tras el último cambio de código:**

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK** (25 s incremental; solo aviso externo de `imap-proto`). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (26 s incremental, sin avisos). |
| Core dirigido | `connectors::direct::tests` **5/5**; `computer::service::tests` **4/4**; `store::perf_probes` **4/4**. | **OK**. |
| GPUI dirigido | `pulse::tests` **5/5**; `transcript::measurements::tests` **11/11**; `shell::top_dock::tests` **8/8**; `transcript::` **187 passed, 0 failed**; `response_prose_matches_cloned_rows_without_copying_them` **1/1**. | **OK**. |
| Benchmarks | `scripts/perf/frame-run.ps1` en `startup`, `fixture`, `stream`, `idle`; `store::perf_probes`; `transcript::perf_probes`. | **OK** — tablas arriba. |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK** (6 comprobaciones, 85 archivos obligatorios, 565 enlaces, 822 archivos). |

Tests nuevos: `prompt_and_action_rows_keep_their_heights_across_layout_epochs`,
`response_prose_matches_cloned_rows_without_copying_them`,
`content_frames_advance_loops_once_and_postpone_the_timer` y
`path_lookup_reads_each_directory_once_and_keeps_order`.

**No ejecutado / límites:** build `release` y suite GPUI/core completa (solo
módulos afectados y probes); macOS/Linux; inspección visual manual; el tick del
dock refresca su snapshot como mucho una vez por segundo mientras no cambie
`Shell` (el texto de actividad de una tool puede llegar con hasta ~1 s de
retraso frente al frame de streaming; las notificaciones de `Shell` lo
refrescan de inmediato). La rama no se fusiona.

## Presupuestos de gasto con aviso y pausa automática (2026-12-25)

Rama `nc/native-4520218560548629-1798197590247` sobre `dev` (`050ff28`,
fusionado después con `0389d64` y `355b604` para resolver los conflictos del
PR), worktree
`NativeCode-worktrees/nc-native-4520218560548629-1798197590247`, Windows 11
x64. Verificación repetida tras las fusiones.

**Cambios verificados** (`usage_ledger/budget.rs`, `store/usage_budget.rs`,
`store/usage_ledger.rs`, `app_access.rs`, `runtime/persistence.rs`,
`usage_footer.rs`, `usage_dashboard.rs`, `conversation.rs`,
`shell/{budgets,automation_runs,app_commands,mobile_host,notifications,settings}.rs`,
`monos/{budgets,scheduler,profile,delegation,external,rooms,host}.rs`,
`settings/{mod,model,pages/usage}.rs`, `budget_ui.rs` y documentación).
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --
  --check` y `cd crates/native-code-gpui && cargo fmt --all -- --check`: OK.
  (La raíz del worktree no tiene `Cargo.toml`; el workspace Cargo vive en
  `crates/native-code-gpui`, como documenta `ARCHITECTURE.md`.)
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK (solo el aviso externo de `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos.
- Tests dirigidos core (`-p native-code-core --profile native-dev --lib
  <filtro> -- --test-threads=1`):
  - `store::usage_budget`: **5/5** (persistencia/validación/versión, gasto
    global y por Bot con modelos desconocidos/sin precio y turnos sin tokens,
    aviso una vez por periodo, pausa/resume/periodo nuevo, subir/bajar tope y
    migración `agent_id` con filas antiguas por nombre).
  - `usage_ledger::budget`: **3/3** (límites diario/semanal lunes-domingo/
    mensual, JSON compatible y validación, umbral/pausa/reanudación).
  - `store::usage_ledger`: **3/3** (upsert, agregados y sidecar desktop sin
    tocar el esquema compartido).
  - `app_access::tests`: **19/19** (incluye validación de `budgets.list`/
    `budgets.set` y las acciones de logs/backup integradas desde `dev`).
- Tests dirigidos GPUI (`-p native-code-gpui --bin native-code --profile
  native-dev -- --test-threads=1`):
  - `conversation::submission_tests::budget_pause_refuses_send_keeps_draft_and_reports_clear_error`:
    **1/1** (el envío pausado no inicia turno, conserva el borrador y expone
    `Budget exceeded`).
  - `monos::tests::the_profile_shows_bot_budget_progress_banner_and_resumes_the_period`:
    **1/1** (barra/banner/resume en el perfil, `mobile_send` bloqueado,
    `blocked_bot_ids` excluye hábitos/heartbeats y vuelve tras reanudar).
  - `settings::pages::usage::tests::usage_page_renders_global_and_bot_budgets_and_resumes_globally`
    y `usage_page_empty_states_offer_creating_global_and_bot_budgets`:
    **2/2** (topes global/por Bot, estados vacíos, alta, edición y guardado de
    importe/umbral/periodo, resume en UI).
  - `usage_footer::tests::popover_shows_budget_progress_remaining_banner_and_empty_state`:
    **1/1** (barra/restante/aviso y estado vacío en el popover).
  - `shell::budgets::tests::threshold_warns_once_and_the_notice_opens_usage_settings`:
    **1/1** (toast único por periodo y apertura de Settings → Usage).
  - `shell::app_commands::tests::operator_budgets_api_lists_sets_gates_sends_and_resumes`:
    **1/1** (`budgets.list`/`budgets.set`, bloqueo de `sessions.send`/
    `sessions.start` y resume por API).
  - Regresión dirigida: `usage_footer::tests` **6/6**, `usage_dashboard::tests`
    **3/3**, `settings::layout_tests` **17/17**, `settings::model` **4/4**,
    `monos::tests::the_profile_opens_over_the_bots_chat_and_edits_name_and_role`
    **1/1** y
    `runtime::persistence::tests::turn_usage_ledger_records_tokens_messages_bot_model_cost_and_missing_providers`
    **1/1**.
- `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-gpui --bin native-code --profile native-dev`: OK (3m21s).
- `node scripts/check-repo.mjs`: OK (6/6).
- `npm run check:fast`: OK (23 pass, 2 skip, 0 fail; bundles y fork GPUI sin
  deriva).
- **Datos aislados (`--dev-data`)**: `NATIVE_CODE_DATA_DIR` apuntando a
  `%TEMP%\nc-budget-verify-12df948dd3e34f4db6e654c9e396cbb8`,
  `native-code.exe --dev-data --chat-fixture` arrancó y permaneció vivo 8 s
  (PID propio detenido después); creó `native-code.db`,
  `native-code.db.gpui.sqlite3` (sidecar de ledger/ajustes), vault, sandbox,
  webhooks y carpetas de datos solo dentro de ese temporal. No se tocó el
  perfil real ni se detuvieron procesos ajenos.

No ejecutado (fuera de alcance): suite completa de core/GPUI, build release,
empaquetado, prueba manual con proveedor real/CLI autenticado y juicio visual
píxel a píxel de la ventana aislada. Los tests GPUI cubren la semántica y los
selectores accesibles de las superficies nuevas; en algunos cierres de ventana
de prueba Windows imprime `ERROR: no se encontró el proceso …` sin afectar al
resultado. Límites funcionales: el ledger no captura turnos remotos/trabajos
internos; un turno ya iniciado termina al cruzar el tope; el aviso se evalúa
cada 30 s o al guardar Settings; los turnos sin precio no suman coste; filas
antiguas de un Bot renombrado sin `agent_id` solo se casan por su nombre actual.


## Tests preexistentes de GPUI corregidos: layout del transcript, Settings y flake paralelo (2026-12-25)

Rama `nc/native-5564753126678457-1798203203965` sobre `dev` (`355b604`, rebasada sobre `e9bb65a`),
Tras la fusión de #129 se añadió también `settings-nav-usage` a la aserción de secciones de Settings (22 secciones reales tras los presupuestos de #127).
worktree `NativeCode-worktrees/nc-native-5564753126678457-1798203203965`,
Windows 11 x64. Sin datos reales: los tests GPUI usan ventanas de test y los de
core stores en memoria/temporales.

**Fallos confirmados en la base (`355b604`) en aislamiento (`--test-threads=1`)**
- `transcript::follow_tests::mono_pending_messages_show_thinking_and_keep_the_same_height_on_delivery`:
  `78 -> 108` al entregar el prompt.
- `transcript::follow_tests::mono_steered_bubbles_align_and_stay_together_after_the_answer_and_reload`:
  burbujas en `380..416` y `450..486` (separación 34 en vez de 4).
- `shell::settings::tests::escape_closes_the_inner_settings_dialog_first`:
  fallaba en `settings-management-dialog` tras pulsar Add server.
- `shell::settings::tests::settings_replace_native_rail_and_tabs_and_return_to_the_same_session`:
  `Backup != Diagnostics` al recorrer `Section::ALL`.
- `shell::app_commands::tests` en paralelo: 6/13 y 7/13 fallos en dos
  ejecuciones, todos con `Detected activity on thread Some("...operator_todos...")
  ... test scheduler is running on Some("...otro test...")`; en serie 13/13.

**Causa raíz y cambio.**
- **Transcript (implementación rota por la fila de decoraciones de #109/#124).**
  `message_decorations` se montaba siempre bajo cada mensaje (`pt(6px)` +
  `min_h(30px)`, 30 px), aunque no hubiera reacciones, fijado ni hover. Eso
  añadía 30 px al prompt entregado respecto al pendiente (`78 -> 108`), separaba
  las burbujas steer 30 px de más (`4 -> 34`) y desplazaba los tests clásicos de
  notificación, clamp de mensajes largos y reemplazo de trabajo cerca del
  viewport. Ahora la fila solo se monta con chips/badge Pinned, paleta/menú
  abiertos o hover sobre la fila dueña de las decoraciones (`HoveredRow.decorated`,
  la última fila de prosa/prompt); sin contenido visible los controles se pintan
  en overlay absoluto, de modo que el hover no cambia alturas. Además,
  `closing_shrink` suma el slack nuevo absorbido por el viewport para no volver a
  animar el cierre de trabajo, y `hovered_decorations` mantiene el overlay
  mientras el puntero está sobre los controles. Se preservan los tests de hover
  de #124 y `mono_meta_line_reports_steps_memory_and_duration_and_opens_activity`
  (el hover de un WorkLine ya no monta controles en otra fila ni desplaza el
  mensaje a mitad de clic).
- **Settings (aserciones obsoletas).** El rediseño MCP sustituyó el modal
  `settings-management-dialog` por el formulario en línea actual
  (`settings-mcp-form-name`); el test de Escape se actualiza a ese contrato
  (Escape cierra primero el formulario y después Settings). La lista de
  selectores del test de navegación quedó desactualizada al añadirse
  `Section::Diagnostics` en el PR de logs/backup; se añade
  `settings-nav-diagnostics` para cubrir las 21 secciones de `Section::ALL`.
- **Flake paralelo de `shell::app_commands::tests` (estado global).** Los
  listeners de To-dos eran un `CHANGE_LISTENERS` global por proceso: cada test
  suscribía sus tareas GPUI y al completar un To-do en un test se despertaban
  tareas de otro test en otro hilo, lo que el `TestScheduler` de GPUI detecta
  como actividad no determinista. Ahora cada `Store` tiene su propio registro
  (`subscribe_todo_changes` / `notify_todo_changes`); `Store`, `session_plan` y
  `Conversation` usan el suyo y el test de `session_plan` verifica que otro
  store no recibe el ping.

**Verificación ejecutada.**
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check`:
  OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml
  --all-targets --profile native-dev`: OK (solo el aviso externo de
  `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml
  --all-targets --profile native-dev -- -D warnings`: OK, sin avisos.
- Tests dirigidos de GPUI (`-p native-code-gpui --bin native-code --profile
  native-dev -- <filtro>`), en serie (`--test-threads=1`) y en paralelo:
  - `transcript::`: **180/180** en serie y **180/180** en paralelo (incluye los
    54 `follow_tests` y las 17 pruebas `mono_*`).
  - `conversation::menu_tests`: **23/23** en serie y **23/23** en paralelo.
  - `shell::settings::tests`: **11/11** en serie y **11/11** en paralelo.
  - `shell::app_commands::tests`: **13/13** en serie y **13/13** en paralelo;
    3 repeticiones paralelas adicionales **13/13** cada una.
  - `transcript::follow_tests::closing_work_above_the_answer_moves_it_one_way`:
    **5/5** repeticiones aisladas OK.
- Tests dirigidos de core (`-p native-code-core --profile native-dev`):
  - `session_plan`: **4/4** en serie y **4/4** en paralelo (incluye el nuevo
    aislamiento entre stores).
  - `store::todos`: **5/5** en serie y **5/5** en paralelo.
- `node scripts/check-repo.mjs`: OK (6/6: archivos obligatorios, versión única,
  includes de `crates/`, enlaces Markdown y sin patrones de secretos).
- Suite GPUI completa (`cargo test --locked --manifest-path
  crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev`):
  **1230 passed, 3 failed** (162.63 s, en paralelo). Los 3 fallan también en
  aislamiento y son ajenos a estos cambios (no se tocaron sus módulos):
  `conversation::composer_motion_tests::first_submit_moves_the_painted_composer_down_without_resizing_chat`
  y `monos::tests::bot_automations_actions_respect_permissions_scope_cards_and_idempotency`
  ya estaban documentados como preexistentes en worktrees limpios
  (`650d3a3` y `9a7d8f3`); `shell::sidebar_list::tests::focused_new_button_starts_a_blank_thread_in_the_current_project`
  fija la creación inmediata de un hilo al pulsar New, pero
  `request_new_thread` abre `NewThreadDialog` desde `a94bd95`. Todos los tests
  de los módulos tocados (`transcript::`, `conversation::menu_tests`,
  `shell::settings::tests`, `shell::app_commands::tests`, `session_plan`,
  `store::todos`) pasan en serie y en paralelo.

## Logs de diagnóstico persistentes y Settings → Diagnostics (2026-12-25)

Rama `nc/native-4565048807043509-1798197586531` sobre `dev` (`050ff28`),
worktree `NativeCode-worktrees/nc-native-4565048807043509-1798197586531`,
Windows 11 x64.

**Cambios verificados** (`app_log.rs`, `main.rs`, `runtime.rs`,
`browser.rs`, `computer_pip.rs`, `email/mod.rs`,
`settings/{model,pages/diagnostics}.rs`,
`shell/{app_commands,external_commands,mobile_host,ask_screen,notifications}.rs`,
`monos/host.rs`, `crates/native-code-core/src/{app_access,mono/api,mono/bridge}.rs`).
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check`:
  OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK (solo el aviso externo de `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos.
- Tests dirigidos de GPUI (`-p native-code-gpui --bin native-code --profile
  native-dev -- <filtro> -- --test-threads=1`):
  - `app_log::tests`: **6/6** (directorio aislado vs. dev/instalada; formato
    fecha/hora/nivel/módulo/mensaje; redacción de `Authorization`, `Cookie`,
    API keys, passwords, credenciales en URL, JWT y token de GitHub; rotación
    acotada a 3 archivos de 100 B con poda de copias extra; resumen con cola
    redactada y estado; formato de pánico con hilo, ubicación y backtrace).
  - `diagnostics`: **4/4** (los 2 propios:
    `settings::layout_tests::diagnostics_page_exposes_log_actions` y
    `settings::model::tests::diagnostics_section_is_searchable_by_logs_and_support`;
    los otros 2 son tests preexistentes de editor que coinciden con el filtro).
- Tests dirigidos de core (`-p native-code-core --lib --profile native-dev --
  --test-threads=1`):
  - `app_access::tests::operator_rejects_unknown_fields_and_mono_only_capabilities`:
    **1/1** (incluye `logs.path` válido sin campos y rechazo de campos extra).
  - `mono::api::tests::validates_before_mutation`: **1/1** (incluye validación
    de `logs.path`).
- Prueba real aislada en Windows 11 con `NATIVE_CODE_DATA_DIR` temporal bajo
  `%TEMP%` y `--dev-data`, sin tocar el perfil real ni procesos ajenos:
  - Binario `native-dev` compilado con `cargo build --locked --manifest-path
    crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code
    --profile native-dev`: OK.
  - `--dev-data --check-data` sobre un directorio vacío: salida 1 por base
    inexistente; `<aislado>/logs/native-code.log` contiene la línea
    `INFO ... Native Code 0.7.0 starting ... data mode dev` y la línea
    `ERROR ... Cannot open ...` (error fatal persistido con flush).
  - Arranque real del binario aislado (`--dev-data --cwd <directorio aislado>`):
    el log aislado registró `Workspace ready with 1 saved sessions`, la ruta
    del log y un error real de UI (`Ask the screen shortcut unavailable...`).
    Se detuvo solo el PID de ese proceso aislado; el `native-code.exe` del
    usuario no se tocó.
  - Segunda ejecución `--dev-data --check-data` sobre la base creada por el
    arranque aislado: salida 0 y log con `Database checked ... (1 saved
    sessions)` y `Native Code exiting` (cierre y flush). El directorio temporal
    se eliminó al terminar.
- `node scripts/check-repo.mjs`: OK (6/6; 806 archivos escaneados sin
  patrones de secretos).
- `npm run check:fast`: OK (23 pass, 2 skip, 0 fail).

No verificado / límites: no se ejecutó la suite completa; no se probó el clic
real de los botones de Settings → Diagnostics en la ventana aislada (sí su
render/selectores en GPUI y la generación del resumen en tests unitarios); el
hook de pánico se probó con el formateador, no provocando un pánico real en el
proceso aislado; los fallos de email/browser/computer/sandbox se cubren por
instrumentación y compilación, no por inyección real de cada fallo.

## Copia de seguridad y restauración cifradas `.ncbak` (2026-12-25)

Rama `nc/native-283434254277815-1798197595490` sobre `dev` (`bba99a2`),
worktree `NativeCode-worktrees/nc-native-283434254277815-1798197595490`,
Windows 11 x64.

**Cambios verificados** (`crates/native-code-core/src/backup/{mod,format,collect,restore,tests}.rs`,
`settings/pages/backup.rs`, `settings/{model,mod,pages/mod}.rs`,
`settings/layout_tests.rs`, `shell/app_commands.rs` y sus tests,
`shell/settings.rs`, `main.rs`, `app_access.rs`, `mono/{api,bridge}.rs`,
`vault/mod.rs`, `docs/BACKUP.md`).

- `cargo fmt --all -- --check`: OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK (solo el aviso externo de `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos.
- Tests dirigidos de core (`-p native-code-core --profile native-dev --lib
  <filtro> -- --test-threads=1`):
  - `backup::`: **10/10** — ida y vuelta con `Store` abierto (WAL) y datos
    reales de hilos, Bots/roster, SOUL/MEMORY/DIARY/hábitos/heartbeat/temas,
    skills, ajustes, fondos/imágenes y artefactos; exclusión de `vault/`,
    `provider-accounts/`, `sandbox/`, grants, correo, navegador, checkpoints y
    `monos/<id>/workspace/` (sin centinelas en claro en el `.ncbak`);
    passphrase incorrecta sin tocar datos y conservando una restauración
    pendiente previa; archivo truncado, con bytes extra, ajeno, con cabecera
    manipulada o ciphertext alterado rechazados limpiamente; versión futura
    rechazada antes de descifrar; staging/aplicar/descartar; rollback ante un
    fallo del swap (con `connectors` bloqueando la ruta) y recuperación por
    journal de un swap interrumpido; manifiesto con rutas fuera de la
    allowlist y validación de `../`, absolutas, unidad Windows y workspace;
    límites de exportación y resumen JSON.
  - `app_access::tests::operator_backup_actions_require_absolute_paths_and_passphrases`:
    **1/1**.
- Tests dirigidos de GPUI (`-p native-code-gpui --bin native-code --profile
  native-dev -- <filtro> -- --test-threads=1`):
  - `settings::layout_tests::backup_page_creates_previews_stages_and_clears_passphrases`:
    **1/1** — página y grupos renderizados; diálogo de crear con error de
    confirmación; exportación real a temporal; inspector con previsualización;
    passphrase incorrecta con error y datos intactos; staging correcto con
    banner de reinicio; descarte de la pendiente; campos de passphrase
    vaciados tras cada operación; Escape cierra el diálogo.
  - `settings::model::tests::backup_section_is_searchable_by_backup_terms`:
    **1/1**.
  - `shell::app_commands::tests::operator_backup_actions_export_inspect_and_stage_a_restore`:
    **1/1** — hilo sin operador rechazado; `backup.export`/`backup.inspect`/
    `backup.restore` con datos y archivos en directorios temporales; passphrase
    incorrecta rechazada conservando la restauración pendiente.
- `node scripts/check-repo.mjs`: OK (6/6).
- `npm run check:fast`: OK (23 pass, 2 skip, 0 fail).
- Humo con binario real y datos aislados:
  `native-code.exe --dev-data --cwd <temp>` con `NATIVE_CODE_DATA_DIR=<temp>`
  arrancó y siguió vivo 6 s, creó `native-code.db`, sidecar
  `native-code.db.gpui.sqlite3`, `vault`, `sandbox`, `browser`, `computer`,
  `email`, `webhooks`, `connectors` y `generated` bajo el temporal; se detuvo
  solo ese PID hijo; después `--dev-data --check-data` salió 0 con «1 saved
  sessions; Native Code schema». Perfil real no tocado; no se tocaron procesos
  `native-code.exe` del usuario.

No ejecutado: suite completa, release/instalador e inspección visual manual de
la página en pantalla (la UI se cubre con los tests GPUI dirigidos). La
aplicación de una restauración pendiente mediante un reinicio real del binario
no se ejecutó de extremo a extremo: se cubre con los tests de core de
`apply_pending_restore`/journal y con el test GPUI del flujo de staging; el
arranque (`main.rs`) llama a `apply_pending_restore` antes de abrir el store.

## Reacciones y fijado del transcript: una pareja por mensaje y hover (2026-12-25)

Rama `nc/native-7316412686068554-1798198414640` sobre `dev` (`88aa1e1`,
rebasada desde `050ff28` para integrar los últimos cambios de `dev`),
worktree `NativeCode-worktrees/nc-native-7316412686068554-1798198414640`,
Windows 11 x64.

**Cambios verificados** (`transcript.rs`, `transcript/chat_actions.rs`,
`transcript/follow_tests.rs` y `conversation.rs`).
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check`:
  OK (el manifiesto está en `crates/native-code-gpui`; no hay `Cargo.toml` en la
  raíz del worktree).
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK (solo el aviso externo de `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos.
- Tests dirigidos de GPUI (`-p native-code-gpui --bin native-code --profile
  native-dev -- <filtro> -- --test-threads=1`):
  - `transcript::follow_tests::mono_hidden_comment_keeps_one_hover_revealed_decoration_pair`:
    **1/1**. Reproduce `mono-system` + comentario assistant oculto
    (`mono_prose_hidden`) + respuesta final: el `WorkLine` del comentario es su
    única fila (`last`) y no recibe decoraciones; sin hover no hay
    `message-reaction-add-*` ni `message-pin-toggle-*`; con hover sobre la
    respuesta hay exactamente un par bajo la respuesta (no bajo la cabecera);
    chips de reacción y badge `Pinned` siguen visibles en reposo y en hover; el
    puntero puede pasar a los botones y abrir la paleta sin ocultar el trigger;
    al cerrarla sin hover vuelven a ocultarse.
  - `conversation::menu_tests::message_reactions_and_pins_toggle_visibly_and_persist`:
    **1/1**. Chat clásico: controles ocultos en reposo, visibles al hacer hover
    sobre prompt y respuesta assistant, estables al pasar el puntero a los
    botones y con la paleta abierta; reacción/fijado persisten y el chip/badge
    siguen visibles.
  - `conversation::menu_tests::message_context_menu_branches_from_the_selected_message`:
    **1/1**. El clic derecho sigue abriendo `open_message_menu`, mantiene los
    controles del mensaje montados mientras el menú está abierto y la rama se
    crea igual.
  - `transcript::scroll_tests::mono_turn_actions_stay_while_moving_between_its_rows_in_any_event_order`:
    **1/1** (el mapa de filas hovered conserva el turno/acción sin parpadeo).
  - `transcript::scroll_tests::mono_turns_merge_follow_ups_hide_live_prose_and_queue_above_the_work`:
    **1/1**.
  - `transcript::scroll_tests::mono_messages_stack_past_a_reaction_and_queued_bubbles_hand_over`:
    **1/1**.
  - `transcript::follow_tests::mono`: **15 pasan, 2 fallan** de 17. Los dos
    fallos son los fallos de layout Mono ya documentados como preexistentes en
    este registro (`mono_pending_messages_show_thinking_and_keep_the_same_height_on_delivery`
    78→108 y `mono_steered_bubbles_align_and_stay_together_after_the_answer_and_reload`
    separación 34 en vez de 4); ambos difieren exactamente en los 30 px de la
    fila de decoraciones que ya existía antes de este cambio (el cambio solo
    conserva su altura con `min_h(30px)` y oculta los controles dentro).
- `node scripts/check-repo.mjs`: OK (6/6).

No ejecutado (fuera de alcance): suite completa, release y build `native-dev`.

## To-dos de planes de sesión en worktrees (2026-12-25)

Rama `nc/native-6640798244756208-1798159183581` sobre `dev` (`777dee1`),
worktree `NativeCode-worktrees/nc-native-6640798244756208-1798159183581`,
Windows 11 x64.

**Cambios verificados** (`project_scope.rs`, `worktree_management.rs`,
`app_access.rs`, `session_plan.rs`, `store.rs`/`store/shared.rs`,
`shell/settings.rs` y `monos/tests.rs`).
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check`: OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK (solo el aviso externo de `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos.
- Tests dirigidos de core (`-p native-code-core --profile native-dev --lib
  <filtro> -- --test-threads=1`):
  - `project_scope`: **2/2** (proyecto asignado, worktree registrado y
    eliminado por convención, worktree personalizado enlazado por sesión, otro
    proyecto/ruta arbitraria; resolución del proyecto raíz por sesión, registro
    Git y convención).
  - `todos`: **12/12** (CRUD y validación de To-dos, migración de notas,
    alcance CRUD con worktrees registrados/eliminados y rechazo de otro
    proyecto y rutas fuera).
  - `session_plan`: **4/4** (proyecto raíz estable para hilos en worktree,
    cwd sin raíz identificada, persistencia y `update_plan`/`get_plan`).
  - `app_access`: **19/19** (incluye el nuevo test de ámbito de worktrees y
    todos los tests previos de acciones de app).
  - `worktree`: **13/13** (incluye `worktree_management::tests::
    removing_a_worktree_completes_open_plans_of_its_sessions_only`, en store
    legacy y desktop: pasos `session-plan` quedan `done` con `completedAt`,
    `session_plan::load` da 2/2, To-do manual y plan de worktree vivo intactos).
  - `mono::api`: **5/5**.
- Tests dirigidos de GPUI (`-p native-code-gpui --bin native-code --profile
  native-dev -- <filtro> -- --test-threads=1`):
  - `monos::tests::mono_todo_actions_update_the_store_and_the_open_board`:
    **1/1** (incluye crear/listar/leer/completar un To-do con proyecto de
    worktree desde el host de Bots).
  - `conversation::plan::tests::plan_card_tracks_live_todos_and_hides_when_cleared`:
    **1/1**.
  - `shell::app_commands::tests::operator_todos_refresh_the_open_board_and_sidebar_live`:
    **1/1**.
  - `todos::tests`: **4/4**.
  - `worktree`: **21/21** (incluye `operator_creates_selects_and_validates_real_worktrees`,
    worktree switcher, sesiones, título y persistencia de worktrees).
- `node scripts/check-repo.mjs`: OK (6/6).
- `npm run check:fast`: OK (23 pass, 2 skip, 0 fail).

No ejecutado (fuera de alcance): suite completa, release y build `native-dev`.

## Notificaciones de un Bot: nombre actual y avatar en Windows (2026-12-24)

Rama `nc/native-321867755395699-1798134414223` sobre `dev` (`650d3a3`),
worktree `NativeCode-worktrees/nc-native-321867755395699-1798134414223`,
Windows 11 x64.

**Comprobaciones ejecutadas (worktree de la rama, posteriores al último
cambio de código).**
- `runtime` de Rust usado: `stable-x86_64-pc-windows-msvc`; los avisos
  externos de `imap-proto` se mantienen.
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check`:
  OK. `rustfmt --edition 2024 --check
  vendor/gpui-pre-windows/src/system_notifications.rs`: OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK.
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos.
- Tests del crate vendorizado (`cargo test --locked --manifest-path
  crates/native-code-gpui/Cargo.toml -p gpui-pre-windows --lib
  system_notifications --profile native-dev`): **2/2**. `file_uri` conserva
  los caracteres Unicode literales (`C:\Users\José\…` → `file:///C:/Users/José/…`)
  y escapa `%`, `#` y espacios ASCII; el toast añade `appLogoOverride` solo si
  hay imagen.
- Tests dirigidos de GPUI (`native-code-gpui --profile native-dev --
  --test-threads=1 --exact`): **11/11**.
  - `shell::notifications::tests::windows_completion_toast_routes_clicks_to_the_bot_and_session`:
    título actual del Bot ("Leader - NativeCode") pese al título guardado
    "MonoInvader", avatar PNG guardado y click que abre el chat/sesión; hilo
    normal sin cambio y reintentos/dedupe conservados.
  - `monos::avatar::tests::still_images_tint_the_body_and_keep_the_background_clear`:
    PNG 192×192 con fondo transparente para formas, personajes y expresiones.
  - `monos::tests::a_bots_chat_and_notices_go_by_its_current_name_not_the_stored_title`:
    cabecera y avisos usan el nombre actual tras renombrar sin tocar la base.
  - `notifications::platform::implementation::tests::the_app_logo_is_written_once_for_the_toast_header`:
    logo de Native Code escrito una vez para `IconUri`.
  - `notifications::platform::implementation::tests::toasts_use_the_platform_identity_dedupe_rate_limit_and_route_clicks`,
    `os_settings_decision_respects_master_and_per_app_switches`,
    `permission_reports_granted_and_denied_for_os_settings`, los 3 de
    `notifications::delivery::tests` y
    `conversation::title::tests::presentation_removes_only_the_sessions_own_canonical_provider_prefix`:
    regresión de identidad, permisos, dedupe, límite por ráfagas y título.
- Suite completa de `native-code-gpui` (`--test-threads=1`, ejecutada antes
  del ajuste de `file_uri`; el ajuste solo toca el vendor y sus dos pruebas,
  reejecutadas después): **1189 passed, 12 failed**. Los 12 también fallan en
  la base `650d3a3` sin este cambio (maquetación de transcript, settings,
  terminal, attachments y composer), así que son fallos preexistentes ajenos.
- Prueba real en Windows 11 con una notificación ToastGeneric y un AppUserModelID
  de prueba (capturas fuera del repo):
  - Ruta con acento codificada (`file:///…/Jos%C3%A9/…`): **sin avatar**;
    Windows no resuelve el UTF-8 percent-encoded. Origen del fallo corregido.
  - Ruta con acento literal y `%`, `#` y espacios ASCII escapados
    (`file:///…/prueba%20José%20%2541%20%231/avatar.png`): cabecera
    "Native Code (prueba)", avatar visible a la izquierda y texto del toast
    correctos.
  - Ruta con `%41` crudo (`…/a%41b/…`): **sin avatar**; confirma que `%` debe
    escaparse. Las variantes raw de acento y las escapadas de `#` y espacio
    también mostraron el avatar.
- `node scripts/check-repo.mjs`: OK (6/6). `npm run check:fast`: OK (23 pass,
  2 skip, 0 fail). `npm run gpui:check`: OK (8 fuentes y 194 archivos de vendor).
  `node scripts/gpui-fork/sync.mjs verify`: OK (upstream 0.3.9 + 5 parches
  reproducen `vendor/`).

## Bots conversacionales y proactivos sin ruido (2026-12-24)

Rama `nc/native-8224826784230731-1798133974282` sobre `dev` (`650d3a3`),
worktree `NativeCode-worktrees/nc-native-8224826784230731-1798133974282`,
Windows 11 x64.

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check`:
  OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK (solo el aviso externo de `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos.
- Tests dirigidos de core (`-p native-code-core --profile native-dev --lib
  <filtro> -- --test-threads=1`):
  - `mono::proactivity::tests`: **5/5** (niveles de proactividad y fallback,
    quiet hours que cruzan medianoche, tope de notas y rechazo tras cerrar el
    turno, notas de una línea redactadas, nombres citados sin markup).
  - `mono::api::tests`: **5/5**.
  - `mono::cards`: **3/3**.
  - `mono::template`: **7/7**.
  - `external_bridge::tests`: **11/11**.
- Tests dirigidos de GPUI (`-p native-code-gpui --bin native-code --profile
  native-dev -- <filtro> -- --test-threads=1`):
  - `runtime::note_tests::notes_queued_for_a_turn_are_saved_with_it_and_the_turn_then_refuses_more`:
    **1/1** (una nota encolada se escribe y persiste en la sesión del turno y el
    turno deja de aceptar notas al cerrarse).
  - `monos::tests::progress_notes_follow_the_bots_policy`: **1/1** (tope,
    proactividad `off`, quiet hours solo en turnos no pedidos, cierre).
  - `monos::tests::event_cards_arrive_with_a_message_when_the_bot_may_speak`:
    **1/1** (mensaje antes de la tarjeta, dedupe de estado y cooldown, `off` y
    quiet hours sin mensaje).
  - `monos::tests::automation_runs_speak_up_on_failure_and_on_success_only_when_narrating`:
    **1/1**.
  - `monos::tests::only_one_offer_of_replies_waits_at_a_time`: **1/1**.
  - `monos::tests::a_check_in_that_only_leaves_a_card_still_delivers_it`:
    **1/1** (tarjeta de heartbeat sin texto, con y sin línea del Bot).
  - `transcript::follow_tests::bot_progress_notes_show_while_working_and_fold_once_settled`:
    **1/1** (burbujas en vivo, plegado «N updates» al asentar, Enter/Espacio y
    ambas variantes de reduced motion).
  - `transcript::follow_tests::a_single_bot_note_stays_a_bubble_and_keeps_the_reply_actions`:
    **1/1**.
  - `transcript::follow_tests::the_live_step_card_follows_the_running_tool_and_opens_from_the_keyboard`:
    **1/1** (paso actual actualizado por tools, apertura al panel y sin spinner
    con reduced motion).
- `node scripts/check-repo.mjs`: OK (6 comprobaciones).
- `npm run check:fast`: OK (23 pruebas Node aprobadas, 2 omitidas de macOS).

No se ejecutó la suite completa de Rust: la verificación de este cambio es la
dirigida listada arriba, además de `cargo check`/`clippy` sobre todos los
 targets.

## Hilos de conversación por Bot y carpetas (2026-12-24)

Rama `nc/native-653457984978122-1798133989631` sobre `dev` (`9a7d8f3`),
worktree `NativeCode-worktrees/nc-native-653457984978122-1798133989631`,
Windows 11 x64.

**Comprobaciones ejecutadas (worktree de la rama, tras el último cambio de
código y el rebase sobre `dev`).**
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check`:
  OK (sin diferencias).
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK (solo el aviso externo de `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos.
- `node scripts/check-repo.mjs`: OK (6 comprobaciones).
- `npm run check:fast`: OK (23 pasan, 2 omitidos macOS de 25).
- Tests dirigidos de core (`cargo test --locked -p native-code-core --lib
  --profile native-dev -- mono::threads mono::work mono::proactivity mono::api
  mono::cards --test-threads=1`): **22/22** (5 de `mono::threads`, 4 de
  `mono::work`, 5 de `mono::proactivity`, 5 de `mono::api` y 3 de
  `mono::cards`). Los 5 de hilos:
  - `a_saved_single_chat_becomes_the_main_thread` (migración de un roster de un
    solo chat al hilo `main` conservando sesión, leídos y reportes).
  - `threads_keep_their_own_chat_state_and_survive_a_reload` (sesiones,
    claves `bot/thread`, outbox y reportes por hilo, round-trip al store).
  - `archiving_a_thread_reroutes_internal_work_to_the_main_thread` (archivado,
    reruteo de trabajo interno y conservación de mensajes del usuario).
  - `folders_are_per_bot_or_global_and_deleting_one_only_unfiles` (visibilidad,
    nombres únicos, mover/renombrar/borrar, carpetas propias al borrar un Bot).
  - `titles_and_targets_are_validated` (límites de título, Bot/carpeta
    inexistentes, títulos duplicados, renombrar main).
- Tests dirigidos de GPUI (`cargo test --locked --manifest-path
  crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code
  --profile native-dev monos::tests -- --test-threads=1`): **91 pasan, 1 falla**
  de 92. Los tres tests nuevos de hilos pasan:
  - `a_bot_keeps_several_chats_each_with_its_own_session` (chat principal +
    hilo en paralelo, sesión propia con los mismos permisos que el principal,
    outbox aislado por hilo, persistencia y reset de un hilo sin tocar otros).
  - `chat_actions_rename_file_archive_and_restore` (acciones
    `monos.threads.*` de crear/renombrar/mover/archivar/restaurar, carpetas,
    estado «Empty folder», plegado de carpeta con clic real, rechazo de
    archivar el hilo actual, archivado descarga el chat y borrar carpeta
    desfila sin archivar).
  - `delegations_go_to_the_chosen_chat_and_show_only_there` (`monos.send` con
    `botThread`, tarjetas solo en el hilo elegido, archivado reubica mensaje y
    registro en el principal y rechaza nuevos envíos al hilo archivado).
  - El único fallo (`monos::tests::bot_automations_actions_respect_permissions_scope_cards_and_idempotency`,
    `card["deleted"]` false tras `automations.delete`) se reproduce idéntico en
    un worktree limpio de `dev` (`9a7d8f3`, worktree temporal eliminado
    después, mismo target), por lo que es preexistente y ajeno a este cambio.
- Regresión dirigida de conversación/transcript (`conversation::submission_tests`,
  `conversation::mono::tests`, `conversation::composer_motion_tests`,
  `runtime::attachment_tests`, `transcript::follow_tests`,
  `transcript::scroll_tests`, `--test-threads=1`): **88 pasan, 7 fallan**.
  Los 7 fallos son de layout/animación preexistentes en esta máquina y
  reproducen los mismos casos (mismas aserciones) que en un worktree limpio
  en `650d3a3` (worktree temporal eliminado después, mismo target):
  `conversation::composer_motion_tests::first_submit_moves_the_painted_composer_down_without_resizing_chat`,
  `transcript::follow_tests::a_notification_continuing_a_turn_does_not_move_the_chat`,
  `transcript::follow_tests::long_user_messages_clamp_to_four_lines_until_shown_in_full`,
  `transcript::follow_tests::mono_pending_messages_show_thinking_and_keep_the_same_height_on_delivery`,
  `transcript::follow_tests::mono_steered_bubbles_align_and_stay_together_after_the_answer_and_reload`,
  `transcript::follow_tests::replacing_work_near_the_viewport_limit_keeps_the_prompt_anchored`
  y `transcript::scroll_tests::mono_chat_rests_on_the_composer_and_slides_sent_messages_in`.

**Qué no se ha ejecutado.**
- Suite GPUI completa ni suite core completa: se ejecutaron los módulos
  dirigidos anteriores y el módulo `monos::tests`; quedan los fallos
  preexistentes listados (y los documentados aparte por las ramas de
  notificaciones y proactividad).
- Prueba manual interactiva de la UI en Windows ni capturas nuevas: la UI de
  hilos se verificó con tests de superficie GPUI (`VisualTestContext`,
  selectores de depuración y un clic real sobre la cabecera de carpeta).
- Remoto/móvil (F4): sin cambios; no se ejecutaron sus builds ni pruebas.

## Memoria de Bots con revisiones/revert y notas por hilo (P2-5) (2026-12-23)

Rama `nc/native-860668815117602-1798053179314` sobre `dev` (`ea17873`),
worktree `NativeCode-worktrees/nc-native-860668815117602-1798053179314`,
## Disparadores de eventos de apps conectadas (Composio Triggers) (2026-12-23)

Rama `nc/native-6391997558206514-1798053176578` sobre `dev` (`ea17873`),
worktree `NativeCode-worktrees/nc-native-6391997558206514-1798053176578`,
## Salas de Bots / Rooms (2026-12-23)

Rama `nc/native-2266751281766120-1798053165256` sobre `dev` (`ea17873`),
worktree `NativeCode-worktrees/nc-native-2266751281766120-1798053165256`,
Windows 11 x64.

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check`:
  OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK (solo el aviso externo de `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos.
- Tests dirigidos de core (`native-code-core --lib`, `--test-threads=1`):
  - `mono::tests_memory::`: **12/12** (revisiones con acción/origen/diff y
    `show_revision`, revert/idempotencia y reversión de temas, rotación a 200
    conservando el estado vivo, y concurrencia básica de escrituras y
    reversiones sin corrupción).
  - `thread_notes`: **7/7** (CRUD de notas por sesión en store nativo y
    compartido, limpieza al borrar el hilo, límites 1–500/50, dedupe,
    redacción de secretos, neutralización de tags, contexto compacto,
    `sessions.notes.*` de `app_access` y CLI headless).
  - `external_bridge::tests`: **11/11** (validación de `sessions.notes.*` y
    mapping `thread_notes_list`/`thread_notes_add`, 27 tools MCP).
  - `headless_cli::tests::thread_notes`: **1/1**.
  - `mono::api::tests::validates_memory`: **1/1**.
  - `app_access::tests::thread_notes`: **1/1**.
- Tests dirigidos de GPUI (`native-code-gpui --bin native-code --profile
  native-dev -- <filtro> --test-threads=1`):
  - `monos::tests::memory_history_lists_revisions_and_reverts_with_confirmation`:
    **1/1** (pestañas Facts/History, diff visible, confirmación modal y revert
    que actualiza `MEMORY.md` y registra la revisión `revert`).
  - `conversation::thread_notes::tests::thread_notes_panel_adds_edits_and_deletes_notes`:
    **1/1** (panel plegable, alta con Enter, edición y borrado).
  - Regresión relacionada: `monos::tests::memory_actions_carry_metadata_pin_fit_and_ranked_search`
    **1/1**, `monos::tests::memory_editor_saves_with_enter_and_stays_open_for_the_next_fact`
    **1/1**, `shell::external_commands::tests` **7/7** y
    `shell::app_commands::tests` **12/12**.
## Acciones sociales y de conversación en el chat (P2-6) (2026-12-23)

Rama `nc/native-138354166778404-1798053182029` sobre `dev` (`ea17873`),
worktree `NativeCode-worktrees/nc-native-138354166778404-1798053182029`,
Windows 11 x64.

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --all --manifest-path crates/native-code-gpui/Cargo.toml --check`:
## Generación y edición de imágenes (P1-6) (2026-12-23)

Rama `nc/native-7493218185263052-1798053174131` sobre `dev` (`ea17873`),
worktree `NativeCode-worktrees/nc-native-7493218185263052-1798053174131`,
Windows 11 x64.

**Comprobaciones ejecutadas (worktree de la rama, posteriores al último
cambio de código).**
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check`:
  **OK**.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  **OK** (solo el aviso externo de `imap-proto` sobre futuras versiones de
  Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: **OK**, sin avisos.
- Tests dirigidos de core (`native-code-core --lib`):
  - `store::chat::tests::`: **4/4** (persistencia de reacciones/fijados y
    autores, reopen del store desktop en fichero, export Markdown/JSON con
    modelo/fechas/adjuntos/anotaciones, y rama con prefijo `(branch)`,
    ajustes saneados, `provider_id` nuevo, origen y anotaciones desplazadas).
  - `transcript::annotations::tests::`: **4/4** (toggle por autor, pins,
    `prefix(through, offset)`, títulos de rama sin prefijos duplicados y
    serde por defecto).
  - `transcript::export::tests::`: **1/1** (Markdown y JSON con modelo,
    fechas ISO, adjuntos por ruta, reacciones, fijados y sin payload de tool).
- Tests dirigidos de GPUI (`native-code-gpui --bin native-code`):
  - `conversation::menu_tests::`: **23/23**; incluyen
    `message_reactions_and_pins_toggle_visibly_and_persist` (chips, paleta,
    pin, barra de fijados, salto resaltado y persistencia en el store),
    `conversation_export_menu_copies_markdown_and_writes_json_and_markdown`
    (portapapeles, diálogo nativo simulado y ficheros Markdown/JSON) y
    `message_context_menu_branches_from_the_selected_message` (clic derecho,
    acción de menú, rama con título `(branch)`, origen y ajustes).
  - `quick_open::tests::` + `shell::quick_open::tests::`: **3/3**, incluida la
    presencia de las entradas de export/copia en la command palette.
- `node scripts/check-repo.mjs`: **OK** (6/6).
- Tests dirigidos de core (`cargo test --locked --manifest-path
  crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev
  --lib image -- --test-threads=1`): **33 passed, 0 failed**. Cubren:
  - motor `image::tests` (8/8): configuración versionada y rechazo de claves
    literales/límites fuera de rango, OpenAI Images generate (JSON/b64), OpenAI
    Images edit (multipart `image` y `image[]`, `response_format` para
    DALL-E), Gemini y OpenRouter generate/edit con `n` en bucle y pista de
    proporción, artifacts de imagen y fuentes locales válidas/ inválidas,
    límites por llamada y por turno con contador atómico, errores
    401/429/500/JSON inválido/sin imagen con la clave redactada, normalización
    BMP→PNG y límites de tamaño/dimensiones;
  - bridge `image_bridge::tests` (5/5): capability loopback con token/sesión,
    MCP `native_code_image` (initialize/list/call/docs/errores), entorno
    efímero + configuración Codex/ACP + instrucciones y `cli_hint`, `docs` sin
    capability, CLI con `--json`/flags y sin imprimir secretos;
  - presentación `tool::presentation` (incluido
    `image_tools_and_cli_fallback_read_as_image_steps_under_every_name`):
    prefijos MCP, estados y CLI de respaldo.
- Tests dirigidos de GPUI (`cargo test --locked --manifest-path
  crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev
  --bin native-code -- <filtro> -- --test-threads=1`):
  - `settings::pages::images::tests`: **1/1**, formulario real de Settings →
    Images con proveedor/select, guardado, rechazo de clave literal, toggle y
    límite por turno.
  - `transcript::tools::image::tests`: **4/4**, tarjeta con estados
    loading/error/cancelled/ok, botones Open/Download, apertura del
    `ImageLightbox` y tarjeta inline en el chat de un Bot.
  - `settings::model::tests`: **4/4**, incluida la búsqueda de Settings →
    Images por proveedor, Vault y límites.
- `node scripts/check-repo.mjs`: **OK** (6/6: archivos obligatorios, versión
  única 0.6.0, sin GitHub Actions, includes de crates, 554 enlaces Markdown y
  sin patrones de secretos).
- `npm run check:fast`: **OK** (higiene, bundles del editor, fork GPUI y 25
  tests de scripts: 23 pasan, 2 omitidos por plataforma).

**Limitaciones de verificación.**
- No se ejecutó prueba manual de la ventana ni un turno real con proveedor
  para observar el bloque `<thread_notes>` en el prompt: la inyección en
  `runtime.rs` se verificó por compilación y el formateo/presupuesto del bloque
  con tests unitarios de `thread_notes::context`.
- El servidor MCP externo y el CLI headless se verificaron con mocks/loopback
  en tests; no se hizo una prueba E2E contra una app real abierta.
- Solo Windows 11 x64; no se ejecutaron pruebas en macOS ni Linux.
- No se ejecutó la suite Rust completa; se ejecutaron `check`/`clippy`
  `--all-targets` y los tests dirigidos de core/GPUI anteriores.
- La UI se verificó con tests GPUI sobre el árbol renderizado y selectores
  `debug_selector`, sin captura manual interactiva de la ventana.
- Ramificar conversaciones remotas se rechaza explícitamente (`remote://`).
  En chats de Bot la rama es un hilo normal en el mismo proyecto con el
  transcript/contexto sembrado y sin outbox/efectos del Bot; el export
  incluye solo prosa usuario/asistente y adjuntos, omitiendo payloads de
  tools.
  **OK**.
- `cargo check --manifest-path crates/native-code-gpui/Cargo.toml --all-targets
  --profile native-dev`: **OK** (solo el aviso externo de `imap-proto` sobre
  futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: **OK**, sin avisos.
- Tests dirigidos de core (`native-code-core --profile native-dev`):
  - `app_events::tests`: **6/6** — reconciliación crear/pausar/reanudar/borrar
    idempotente, backoff con error persistido y reintento forzado/tardío,
    limpieza durable al quitar trigger y undo que la cancela, polling con
    solapamiento/dedupe/filtro/redacción/notificación, gramática de filtro,
    evento de prueba sintético y helpers con mutex.
  - `automations::tests::app_event_triggers_validate_persist_and_match_delivery_identity`:
    **1/1** — validación de app/slug/config/filtro, retrocompatibilidad y
    matching de `claim_event` por app/instancia/cuenta con dedupe.
  - `mono::automations::tests::app_event_triggers_are_parsed_validated_and_exposed`:
    **1/1**; `mono::api::tests::validates_bot_automations_actions`: **1/1**.
  - `connectors::composio::tests::trigger_types_paginate_and_normalize_config_schema`
    + `trigger_logs_parse_v3_payloads_and_failures`: **2/2**;
    `upsert_status_and_delete_trigger_are_idempotent`: **1/1**.
  - `connectors::service::tests::trigger_types_cache_and_stale_fallback_never_store_the_key`:
    **1/1**; `app_event_backend_methods_resolve_accounts_and_call_composio`:
    **1/1**.
  - `webhooks::tests`: **6/6** (1 ignorado: e2e manual aislado) tras añadir
    campos opcionales a `AutomationEventClaim`.
- Tests dirigidos de GPUI (`native-code-gpui --bin native-code --profile
  native-dev --test-threads=1`):
  - `automations::webhook_trigger_tests`: **2/2**, incluido
    `app_event_trigger_editor_renders_controls_status_and_collects_config`
    (selectores app/tipo/cuenta, config/filtro, estado, Test/Retry, edición y
    guardado con validación JSON).
  - `monos::tests::app_event_delivery_posts_an_untrusted_card_in_the_bot_chat`:
    **1/1** (tarjeta `app_event` en el chat del Bot, sin turno extra, errores
    para Bot ausente/archivado).
- `node scripts/check-repo.mjs`: **OK** (6/6: archivos obligatorios, versión
  0.6.0, sin GitHub Actions, includes, 556 enlaces Markdown locales y sin
  patrones de secretos).
- `npm run check:fast`: **OK** (higiene, bundles del editor, fork GPUI y 25
  tests de scripts: 23 pasan, 2 omitidos por plataforma).

**Límites de la verificación.**
- **Sin cambios reales en la cuenta Composio del usuario**: no se crearon,
  pausaron ni borraron triggers reales ni se llamó a `webhook_subscriptions`;
  toda la capa Composio se probó con `MockTransport` y un backend falso. Solo
  se consultaron la documentación pública y el `openapi.json` de Composio
  v3.1 para contrastar endpoints, payload V3 y límites.
- No se ejecutó la suite completa de `native-code-core` ni la de
  `native-code-gpui`; la cobertura es la dirigida listada arriba. No hubo
  prueba manual interactiva de la ventana; la UI se verificó con tests GPUI
  sobre el árbol renderizado y selectores `debug_selector`.
- No se verificó el push por webhook de Composio en tiempo real: el receptor
  local es loopback y la app usa el fallback documentado de polling de
  `/internal/trigger/logs` (endpoint `x-internal` del CLI oficial). Un túnel
  HTTPS público y la suscripción del proyecto quedan fuera de esta pasada.
- Tests dirigidos de core (`native-code-core --lib`):
  - `mono::`: **85/85** (incluye los 6 tests nuevos de `mono::room::tests`:
    modelo/validación de salas, límite de 8 miembros, rechazo de archivados,
    limpieza de borrados/líder huérfano, enrutado con/sin `@`, instrucciones
    compartidas, `hop_allowed`/anti-bucle, tarjeta de request y round-trip de
    `Roster.groups` + validación `monos.groups.*`).
  - `external_bridge::`: **11/11** (whitelist de `bots.groups.*`, tools MCP
    `bots_groups_*` — 30 tools — y mapeo de acciones).
- Tests dirigidos de GPUI (`native-code-gpui --bin native-code monos::tests::room
  -- --test-threads=1`): **4/4**:
  - `rooms_are_created_validated_persisted_and_deleted_through_the_api`:
    `monos.groups.list/read/create/update/delete`, validación de archivados,
    líder fuera de miembros, duplicados y bots inexistentes, persistencia en el
    roster y limpieza al borrar sin tocar Bots.
  - `rooms_route_without_mentions_to_the_leader_and_with_mentions_to_members`:
    mensaje sin `@` al líder; `@Marea`/`@marea`/`@Nube` solo a mencionados;
    `Message.room` con instrucciones compartidas y prompt `[Bot room: …]`;
    transcripción única con filas `user` y tarjetas por Bot; sala sin líder
    avisa sin encolar y conserva el composer.
  - `room_replies_are_attributed_once_never_re_dispatch_and_can_be_stopped`:
    respuestas de líder y miembro atribuidas en tarjetas `room-message`
    (`replied`), sin mensajes nuevos en outbox (anti-bucle), Stop por Bot sobre
    mensaje en cola (`stopped`), rechazo `hop > MAX_ROOM_HOPS = 4` como
    `failed` antes de despachar, y render visual (`room-view`, `room-transcript`,
    `room-message-user`, tarjetas de ambos Bots, `room-composer`, miembros).
  - `room_editor_sidebar_and_delete_flow_render_and_persist`: editor modal
    (`room-editor`) crea la sala con miembros/líder/instrucciones, vista de sala
    y estado vacío, sección **Rooms** del sidebar (`mono-room-row-<id>`,
    `mono-room-new`), clic en la fila reabre la sala, edición desde la cabecera
    persiste el nombre, y borrado con confirmación elimina sala, transcript y
    sesión oculta conservando los Bots.
- Tests GPUI de regresión relacionados: `monos::tests::delegation`: **2/2**,
  `monos::tests::sidebar_pins_and_categories_persist_and_offer_bot_and_category_actions`:
  **1/1**, `shell::classic_surface_tests`: **18/18** y
  `shell::unified_nav_tests`: **4/4** (sin cambios de comportamiento en
  delegación, sidebar/Bots y superficies clásicas).
- `node scripts/check-repo.mjs`: **OK** (6 comprobaciones de higiene; enlaces y
  versión 0.6.0 sin cambios).
- `npm run check:fast`: **OK** (higiene, bundles del editor y fork GPUI sin
  deriva, 23 tests de scripts OK y 2 skip esperados).

**Límites / no ejecutado.**
- No se ejecuta la suite GPUI completa ni pruebas manuales con proveedores
  reales: los tests de sala bloquean los Bots con `usage_limit` y simulan el
  turno/respuesta, como el resto de tests de delegación. El streaming en vivo
  de la sala se alimenta de las filas del chat del Bot (verificado por
  compilación y render con tarjetas/estados; el texto incremental depende del
  provider real).
- Las plantillas portables no exportan salas (documentado en `docs/BOTS.md`).
- No se hicieron llamadas reales de pago a OpenAI, OpenRouter ni Gemini: toda
  la capa HTTP se verificó contra servidores mock locales en `127.0.0.1:0` y
  las claves usadas son fixtures; no se imprimió ninguna clave del Vault.
- La UI se verificó con tests GPUI sobre el árbol renderizado y selectores
  `debug_selector`, no con una prueba manual interactiva de la ventana. El
  diálogo nativo de **Download** no se ejercita en el entorno headless: el
  test verifica que el botón se renderiza y el botón **Open** abre el visor;
  la copia con feedback del picker queda cubierta solo por compilación y
  clippy. El tamaño exacto solo aplica a OpenAI Images (OpenRouter/Gemini
  reciben una indicación de proporción en el prompt).

## Motores personalizados ACP/OpenAI-compatible y detección local (2026-12-23)

Rama `nc/native-8128971126136201-1798042863449` sobre `dev` (`98f78bb`),
worktree `NativeCode-worktrees/nc-native-8128971126136201-1798042863449`,
Windows 11 x64.

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check`:
  OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK (solo el aviso externo de `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos.
- Tests dirigidos de core (`native-code-core --lib`):
  - `engines::tests::`: **8/8** (validación estricta, rechazo de secretos
    literales, round-trip atómico de `engines.json`, resolución de binario y
    sondeo local de Ollama/LM Studio con mocks HTTP).
  - `provider::openai::tests::`: **3/3** (SSE con texto/razonamiento/uso,
    respuestas JSON, errores HTTP sin cabeceras, `tool_calls` rechazado y
    cancelación).
  - `provider::acp::tests::custom_acp_engines_use_generic_options_and_client_permissions`:
    **1/1** (opciones ACP genéricas y permisos de cliente).
  - `catalog::tests::custom_*`: **2/2** (catálogo OpenAI local y sesión ACP
    mock con streaming).
  - `app_access::tests::` y tests de `store::app_access` incluidos por el
    filtro: **15/15**.
  - Ejecución completa `native-code-core --lib`: **1172 pasan, 3 ignorados**;
    un fallo intermitente ajeno a este cambio en
    `browser::integration_tests::cli_bridge_drives_the_shared_browser_like_a_provider_turn`
    (`Invalid browser tool reply`) pasó al repetirlo aislado (**1/1**).
- Tests dirigidos de GPUI (`cargo test ... -p native-code-gpui --bin
  native-code -- <filtro> --test-threads=1`):
  - `pickers::`: **9/9**, incluido
    `model_label_tests::custom_engine_models_are_listed_favorited_and_picked_by_harness`.
  - `settings::pages::providers::engine_form_tests`: **3/3**, incluido
    `custom_engines_section_lists_and_saves_engines` (render real de la sección
    Custom engines, formulario y guardado en `engines.json`).
- `node scripts/check-repo.mjs`: **OK** (6/6).
- `npm run check:fast`: **OK** (higiene, bundles del editor, fork GPUI y 25
  tests de scripts: 23 pasan, 2 omitidos por plataforma).

**Limitaciones de verificación.**
- No se ejecutó una prueba real con `vibe-acp` ni contra Ollama/LM Studio:
  en esta máquina no estaban instalados `vibe-acp`/`vibe` ni había puertos
  `127.0.0.1:11434`/`127.0.0.1:1234` escuchando. Los transportes ACP y
  OpenAI-compatible se verificaron con fixtures/mocks locales (Python ACP y
  servidor HTTP en `127.0.0.1:0`).
- No se ejecutó prueba manual interactiva de la ventana; la UI se verificó con
  los tests GPUI sobre el árbol renderizado y selectores `debug_selector`.
- Los motores custom no cubren remoto, móvil, automatizaciones/subsessions ni
  compactación/rewind/btw; el transporte OpenAI-compatible es solo chat sin
  herramientas/MCP. Documentado en `docs/PROVIDERS.md`.




## Conectores: catálogo completo y multi-cuenta (2026-12-23)

Rama `nc/native-919366091500275-1798042860759` sobre `dev` (`98f78bb`),
worktree `NativeCode-worktrees/nc-native-919366091500275-1798042860759`,
Windows 11 x64.

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --all --manifest-path crates/native-code-gpui/Cargo.toml --check`:
  **OK**.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  **OK** (solo el aviso externo de `imap-proto` sobre futuras versiones de
  Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: **OK**, sin avisos.
- Tests dirigidos de core (`cargo test --locked --manifest-path
  crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev
  connectors -- --test-threads=1`): **50 passed, 0 failed**; cubren
  normalización de toolkits/categorías/logos/monograma/acento, caché y TTL,
  paginación/deduplicación de `GET /toolkits`, catálogo combinado
  curados+remotos, fallback offline/caché corrupta sin red, cuentas múltiples y
  selección activa persistida, `execute` con `account` por etiqueta/id y
  rechazo de inactivas/desconocidas, `alias` en Connect Link, app remota
  cacheada (search/execute/connect), bridge/CLI/MCP (`account`/`alias` en
  schemas y ayuda) y chip de cuenta en la presentación de tools.
- Tests dirigidos de GPUI (`cargo test --locked --manifest-path
  crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev
  marketplace -- --test-threads=1`): **16 passed, 0 failed**; incluyen búsqueda
  en el catálogo remoto con curados primero, estados de carga/error/vacío de
  catálogo, popover con cuentas/insignia **Active**/campo de etiqueta/Connect
  another y los tests previos de Marketplace/Connection settings.
- `node scripts/check-repo.mjs`: **OK** (6/6: archivos obligatorios, versión
  única, sin GitHub Actions, includes de `crates/`, enlaces Markdown y sin
  patrones de secretos).
- `npm run check:fast`: **OK** (higiene, bundles del editor, fork GPUI y 25
  tests de scripts: 23 pasan, 2 omitidos por plataforma).
- **Smoke real de lectura y catálogo** (ejemplo temporal no versionado,
  eliminado después de la prueba; usó el servicio global con el Vault DPAPI y
  el directo de datos de desarrollo, sin imprimir la API key ni valores de
  perfil): `service.refresh_catalog()` contra
  `https://backend.composio.dev/api/v3.1/toolkits` paginado devolvió
  `catalog_refresh_ok=true curated=34 remote=2568 total=2602 stale=false
  error=false`, con descripción/logo normalizados y caché persistida en
  `<datos>/connectors/catalog-cache.json`; después
  `service.execute_action("GMAIL_GET_PROFILE", {}, false, None)` devolvió
  `gmail_get_profile_ok=true data_keys=5`. No se imprimió la API key, tokens de
  cuenta ni datos del perfil.

**Limitaciones de verificación.**
- La UI se verificó con los tests GPUI sobre el árbol renderizado, no con una
  captura manual de la ventana.
- La prueba real de catálogo y lectura de Gmail usó la cuenta Gmail existente;
  no se completó un OAuth real de una segunda cuenta (el flujo `alias` +
  selección de cuenta se verifica con `MockTransport`), ni se cambió de cuenta
  activa entre dos cuentas reales de Composio.
- `disconnect` sigue eliminando todas las cuentas del toolkit (no hay borrado
  selectivo por cuenta); los logos remotos se normalizan y guardan, pero la UI
  no descarga imágenes remotas (usa SVG embebido o monograma).
- No se ejecutó la suite Rust completa ni `npm run check` completo; se
  ejecutaron las comprobaciones dirigidas de este cambio y `npm run
  check:fast`.


## CLIs de proveedor gestionados (P1-12) (2026-12-23)

Rama `nc/native-8788909633036159-1798042866168` sobre `dev` (`98f78bb`),
worktree `NativeCode-worktrees/nc-native-8788909633036159-1798042866168`,
Windows 11 x64.


**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --all --manifest-path crates/native-code-gpui/Cargo.toml --check`:
  OK.
- `cargo check --locked --offline --manifest-path
  crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui
  --all-targets --profile native-dev`: OK (solo el aviso externo de
  `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --offline --manifest-path
  crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui
  --all-targets --profile native-dev -- -D warnings`: OK, sin avisos.
- Tests dirigidos de core (`cargo test --locked --offline --manifest-path
  crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev`):
  - `runtimes::`: **7/7** — manifiesto embebido válido, descarga+zip con
    progreso, rechazo por SHA-256 incorrecto sin restos, zip malicioso con path
    traversal y symlink rechazados, binario raw, actualización con borrado de la
    versión anterior y caché diaria/offline.
  - `provider::tests::resolution_precedence_is_explicit_then_managed_then_system`:
    **1/1** — `binary_paths` > entorno > gestionado > sistema/ausente.
- Tests dirigidos GPUI (`cargo test --locked --offline --manifest-path
  crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev`):
  - `settings::layout_tests::providers_page_shows_managed_install_update_progress_and_errors`:
    **1/1** — `Check for updates`, `Install`, progreso, error/Retry y `Update`.
  - `shell::onboarding::tests::first_run_walks_steps_persists_and_returns_focus`:
    **1/1** — el paso de proveedor del onboarding muestra `Install` y
    `Check for updates` para un CLI ausente con pin verificado.
- Manifiesto real: descarga de los 5 artefactos oficiales de
  `runtime-lock.json` (Claude `165961008` B, Codex `207801519` B, OpenCode
  `131273528` B, Pi `62102743` B, omp `388273920` B) con SHA-256 y tamaño
  coincidentes al byte; zips inspeccionados sin cifrado, ZIP64, symlinks ni
  rutas inválidas. Los archivos se descargaron fuera del repo y no se
  versionaron. Tamaño máximo extraído del zip de Codex: 585 MiB (límite 2 GiB).
- `node scripts/check-repo.mjs`: **OK** (6/6: archivos obligatorios, versión
  única, sin GitHub Actions, includes de `crates/`, enlaces Markdown y sin
  patrones de secretos).
- `npm run check:fast`: **OK** (higiene, bundles del editor, fork GPUI y 25
  tests de scripts: 23 pasan, 2 omitidos por plataforma).

**Limitaciones de verificación.**
- No se ejecutó una prueba interactiva manual ni captura de la ventana; la UI se
  verificó con los tests GPUI sobre el árbol renderizado (selectores y bounds).
- No se ejecutaron los CLIs descargados (`--version`/login) para evitar consumo
  de cuota; la instalación se probó con servidor HTTP local y los hashes reales
  se comprobaron contra los artefactos oficiales.
- `runtime-lock.json` sólo fija `windows-x64`; otras plataformas y los
  proveedores sin artefacto fiable (Cursor, Grok, fx, Hermes, Devin, Mistral
  Vibe, Antigravity) mantienen la pista manual.


## CLI headless sobre el grant server (2026-12-23)

Rama `nc/native-4010637666266192-1798042869273` sobre `dev` (`98f78bb`),
worktree `NativeCode-worktrees/nc-native-4010637666266192-1798042869273`,
Windows x64.


**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --all --manifest-path crates/native-code-gpui/Cargo.toml --check`:
  OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core --all-targets --profile native-dev`: OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-gpui --all-targets --profile native-dev`: OK.
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos.
- Tests dirigidos (perfil `native-dev`):
  - `cargo test ... -p native-code-core --profile native-dev headless_cli`:
    **12/12** (parseo de args y `--help`, códigos 0/1/2/3/4, JSON estable,
    `run` de hilo y Bot con `--wait`, `status`, `stop`, `wait` vía
    `events.wait` y timeout, `export` paginado con mensajes largos y ficheros
    Markdown/JSON en un directorio temporal, `automations run` con espera,
    fallo y timeout, todo con cliente mock).
  - `cargo test ... -p native-code-core --profile native-dev
    external_bridge::tests`: **11/11** (incluye `validate` estricto de
    `automations.read`/`automations.run` y no regresión de tools MCP).
  - `cargo test ... -p native-code-gpui --profile native-dev cli::tests`:
    **4/4** (incluye dispatch de `run --help`/`automations` a
    `headless_cli::cli_main`).
  - `cargo test ... -p native-code-gpui --profile native-dev
    shell::external_commands::tests`: **7/7** (incluye dispatch de
    `automations.read`/`automations.run` con id rechazado/inexistente y
    `busy` en `bots.list`; no regresión de hilos ni Bots).
- `node scripts/check-repo.mjs`: **OK** (6/6, incluidos enlaces Markdown de
  `docs/CLI.md`).
- `npm run check:fast`: **OK** (higiene, bundles del editor, fork GPUI y 25
  tests de scripts: 23 pasan, 2 omitidos por plataforma).

**Limitaciones de verificación.**
- No se abrió la app de escritorio para una prueba manual end-to-end ni se
  lanzó un turno real de proveedor; el CLI se verificó con el cliente mock y
  el dispatch externo con los tests GPUI de la app. El grant real
  (`external-access.json`, `0600` en Unix) reutiliza el código ya cubierto por
  `external_bridge::tests`.
- `npm run check` completo (que repite fmt/clippy y toda la suite Rust) no se
  ejecutó por tiempo; se ejecutaron los mismos checks sobre los paquetes
  tocados y sus tests dirigidos.



## Fallback al agotar cuota y política `onLimit` (2026-12-23)

Rama `nc/native-2235750231080521-1798042858058` sobre `dev` (`1bfc4ae`,
rebasada desde `98f78bb`), worktree
`NativeCode-worktrees/nc-native-2235750231080521-1798042858058`, Windows 11 x64.

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --all --manifest-path crates/native-code-gpui/Cargo.toml --check`:
  OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK (solo el aviso externo de `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos (se corrigió un `cloned_ref_to_slice_refs` en el
  test nuevo de `agent.rs`).
- Tests dirigidos de core (`cargo test --locked -p native-code-core --profile
  native-dev --lib <filtro>`):
  - `agent::fallback_tests::`: **2/2** (normalización/validación contra
    catálogo y JSON snake/camel con rechazo de claves desconocidas).
  - `usage::tests::exhausted_accounts_wait_for_all_windows_and_resume_only_when_armed`:
    **1/1** (patrones nuevos `insufficient_balance`/`quota`/límites de plan y
    no-regresión de HTTP 429 transitorios).
  - `mono::template::tests::single_bot_roundtrip_redacts_secrets_drops_private_state_and_pauses_habits`:
    **1/1** (fallback exportado/importado en plantillas).
  - `mono::api::tests::`: **4/4** (validación de `fallback` y `onLimit` en APIs
    de Bots y automatizaciones).
  - `automations::tests::quota_policy_validates_defaults_and_reprograms_queued_runs`:
    **1/1** (default legacy `skip`, decisiones `skip`/`queue`/`fallback`, y
    reprogramación `next_run_at`/estado `queued` en el servicio).
  - `store::shared::tests::fresh_native_turn_receipts_persist_source_fields_without_changing_saved_provenance`
    y `store::shared::tests::desktop_turn_receipts_restore_exact_model_timing_metrics_and_projected_offsets`:
    **1/1** cada uno (proveniencia desktop intacta; el recibo del respaldo se
    actualiza con `responder_changed`).
  - `external_bridge::tests::`: **11/11** (validación combinada tras rebasar
    sobre #97, incluidas las tools de automations del CLI headless).
- Tests dirigidos de GPUI (`cargo test --locked --manifest-path
  crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev
  --bin native-code fallback -- --test-threads=1`): **6/6**, incluidos:
  - `runtime::fallback_tests::quota_fallback_retries_once_notes_the_transcript_and_attributes_the_reply`:
    dos intentos exactos (primario + respaldo), aviso `Interjection` en el
    transcript, modelo seleccionado intacto en store, recibo y ledger
    (`by_model = fallback-model`, tokens 3/2) atribuidos al respaldo.
  - `runtime::fallback_tests::fallback_also_failing_returns_the_normal_error_without_looping`:
    dos intentos y un solo aviso, error normal sin bucle.
  - `conversation::menu_tests::model_menu_saves_switches_and_clears_the_quota_fallback`:
    guardado/limpieza del fallback del hilo y persistencia en `agent_settings`.
  - `monos::tests::bot_quota_fallback_persists_from_settings_and_renders_its_controls`:
    persistencia en el roster y render del control en el panel del Bot.
  - El filtro también ejecutó dos tests preexistentes con `fallback` en el
    nombre (`mobile::transcript::tests::...` y
    `runtime::visual_discovery::tests::existing_fallback_contexts_...`), ambos
    OK.
  - Regresión tras el rebase sobre #97: `cli::tests` **4/4** y
    `shell::external_commands::tests` **7/7**.
- `node scripts/check-repo.mjs`: **OK** (6/6).
- `npm run check:fast`: **OK** (higiene, bundles, fork GPUI y 25 tests de
  scripts: 23 pasan, 2 omitidos por plataforma).

**Limitaciones de verificación.**
- No se ejecutó prueba interactiva manual de los pickers ni captura de ventana;
  la UI se verificó con los tests GPUI de estado/render anteriores.
- No se ejecutó la suite completa de Rust; se corrieron los filtros dirigidos
  listados arriba. No se probó un proveedor real con cuota agotada: los dos
  reintentos se cubrieron con fixtures locales de Codex (Python) sin red.
- La política `fallback` de automatizaciones se apoya en el mismo runtime ya
  cubierto y en la decisión pura `automations::limit_decision`; el runner GPUI
  no tiene un test de integración con proveedor mock en este cambio.

## Settings → MCP premium y botones con label (2026-12-23)

Rama `nc/native-7717162957592894-1798027477487` sobre `dev` (`c1c0436`),
worktree `NativeCode-worktrees/nc-native-7717162957592894-1798027477487`,
Windows 11 x64.

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --all --manifest-path crates/native-code-gpui/Cargo.toml --check`:
  OK (el worktree no tiene `Cargo.toml` en la raíz; el workspace vive en
  `crates/native-code-gpui/Cargo.toml`).
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK (solo el aviso externo de `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos.
- Tests dirigidos de GPUI (`cargo test --locked --manifest-path
  crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev`):
  - `settings::layout_tests::`: **16/16**, incluidos los nuevos
    `buttons_paint_their_visible_label_in_the_rendered_tree`,
    `mcp_page_shows_registry_health_form_and_compact_cli_discovery` (cabecera,
    toggle compacto, fila de registro, salud clicable, labels de botones,
    descubrimiento colapsado por defecto, apertura del disclosure, una fila
    `xkit` agrupada para Claude/Codex/OpenCode, menú `…` con
    `settings-mcp-remove-searxng`, formulario y `Save server`/`Cancel`) y
    `mcp_empty_states_offer_real_ctas` (`settings-mcp-empty-add` abre el
    formulario y `settings-mcp-empty-refresh` existe al expandir el
    descubrimiento vacío), además del resto de `layout_tests` existentes.
  - `settings::pages::mcp::tests::`: **2/2**
    (`cli_discovery_groups_one_row_per_server_name`,
    `failed_health_is_a_short_badge_with_error_detail`).
  - `settings::model::tests::`: **3/3**.
- `node scripts/check-repo.mjs`: **OK** (6/6: archivos obligatorios, versión
  única, sin GitHub Actions, includes de `crates/`, enlaces Markdown y sin
  patrones de secretos).
- `npm run check:fast`: **OK** (higiene, bundles del editor, fork GPUI y 25
  tests de scripts: 23 pasan, 2 omitidos por plataforma).

**Limitaciones de verificación.**
- No se ejecutó una prueba interactiva manual ni captura de la ventana de
  Settings → MCP; la verificación de UI es por los tests GPUI sobre el árbol
  renderizado (selectores, bounds, foco, visibilidad) y las pruebas unitarias
  de agrupado/salud.
- Una ejecución amplia con filtro `settings::` incluyó dos tests preexistentes
  de `shell::settings::tests` que fallan por expectativas ajenas a este cambio
  (el archivo `shell/settings.rs` no se modificó):
  `escape_closes_the_inner_settings_dialog_first` espera
  `settings-management-dialog` tras `settings-add-mcp` cuando el flujo MCP abre
  su propio formulario, y
  `settings_replace_native_rail_and_tabs_and_return_to_the_same_session` usa
  una lista de 16 selectores de navegación frente a las 18 secciones actuales.
  Los tests dirigidos de `settings::layout_tests`, `settings::pages::mcp::tests`
  y `settings::model::tests` pasan completos.


## Capa de control Native Code + Computer Use global (2026-12-23)

Rama `nc/native-5888045752340488-1798022712487` sobre `dev` (`64e8e3a`, v0.5.0),
worktree `NativeCode-worktrees/nc-native-5888045752340488-1798022712487`,
Windows 11 x64.

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --all --check --manifest-path crates/native-code-gpui/Cargo.toml`: OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK (solo el aviso externo de `imap-proto` sobre futuras versiones de Rust).
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-core -p native-code-gpui --all-targets --profile native-dev --
  -D warnings`: OK, sin avisos (se ajustó un `assert_eq!(…, false)` preexistente
  en `webhooks/tools.rs` para pasar el lint estricto).
- Tests dirigidos de core (`cargo test --locked -p native-code-core --lib`):
  - `control::tests`: **8/8** (payloads Claude/Codex/ACP/OpenCode/Pi/omp sin
    secretos en argv/JSON, bindings de entorno, catálogo de skills, composición
    de instrucciones con precedencia y dedupe por contenido, staging
    content-addressed fuera del proyecto, `prepare_turn` con refs de Vault
    rotas).
  - `mcp_registry::tests`: **9/9** (validación estricta, rechazo de secretos
    literales, round-trip, CRUD `mcp.*`, import desde configs crudas, **handshake
    real stdio** con servidor MCP de prueba implementado por el binario de test y
    **HTTP local** `initialize` + `tools/list` con `Mcp-Session-Id`).
  - `capabilities::tests`: **5/5** (precedencia hilo→Bot→global para las
    capacidades restantes; Computer Use global-only; datos legacy con
    `"computer":"on|off"` ignorados).
  - `provider::tests`: **20/20** (args de Claude con `--strict-mcp-config`,
    merge de servidores CLI sin colisión y Native Code ganando colisiones;
    args de Codex con `-c mcp_servers.*` y `env_http_headers`; developer
    instructions; `shared_service` de OpenCode desactivado con control activo).
  - `provider::acp::tests`: **16/16** (servidores en `mcpServers` y bloque de
    instrucciones antepuesto al prompt; `text_only` sin control).
  - `provider::pi::tests`: **5/5** (Pi: extensión `-e`, `--no-skills`,
    `--skill`, `--no-context-files`, `--append-system-prompt`; omp:
    `--plugin-dir` con `.mcp.json` + `--no-rules`).
  - `mono::api::tests`: **4/4** (validación de `mcp.*` añadida).
- Tests dirigidos de GPUI (`cargo test --locked -p native-code-gpui --bin native-code`):
  - `settings::layout_tests`: **14/14**, incluidos
    `mcp_page_shows_registry_health_form_and_compact_cli_discovery`,
    `agent_instructions_page_has_global_field_toggle_and_project_preview`,
    `connector_capability_stays_in_settings_without_thread_lists` (sin
    `capability-threads`/`capability-bots`) y el resto de páginas.
  - `conversation::menu_tests` (filtro `thread_tool`): **4/4** (Computer Use ya
    no tiene switch por hilo; el id legacy se ignora).
  - `shell::hub_tests`: **6/6** (Computer Use global-only; el override legacy
    por hilo se ignora y `computer_use_enabled` manda).
  - `monos::tests::bot_browser_surface_follows_capability_and_persists_override`:
    **1/1**.
  - `settings::model` tests: **3/3**.
  - `shell::app_commands::tests`: **12/12** con `--test-threads=1`; en paralelo
    6 tests agotaron el timeout del scheduler de GPUI (`test_scheduler.rs:194`)
    por contención de la máquina, y cada uno pasa aislado.
- Suite completa de core (dos ejecuciones): **1157 passed, 1 failed** y
  **1156 passed, 2 failed** (3 ignorados). Los fallos fueron únicamente
  `browser::integration_tests::cli_bridge_drives_the_shared_browser_like_a_provider_turn`
  (`Invalid browser tool reply`) y
  `browser::integration_tests::real_browser_end_to_end_fixture_workflow`; ambos
  pasan aislados (**1/1** cada uno) y no tocan ningún módulo modificado por esta
  entrega (fallos intermitentes preexistentes bajo carga paralela).
- `node scripts/check-repo.mjs`: **OK** (6/6: archivos obligatorios, versión
  única, sin GitHub Actions, includes de `crates/`, enlaces Markdown y sin
  patrones de secretos).
- `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p
  native-code-gpui --profile native-dev`: **OK** (`target/native-dev/native-code.exe`).
- Verificación manual del mecanismo de plugin de omp (binario omp 19.8.9 local,
  `PI_CODING_AGENT_DIR` aislado y MCP de prueba stdio local): `omp --plugin-dir
  <carpeta>` con `package.json` + `.mcp.json` descubrió el servidor y listó su
  tool en `render-system`; `--skill`/`--no-skills` confirmados por `--help`.

**Limitaciones de verificación.**
- No se lanzaron sesiones reales de Claude/Codex/ACP/OpenCode/Pi/omp contra
  modelos o cuentas externas; la inyección se verificó con los tests de
  payload/args por harness y con servidores MCP locales reales (stdio y HTTP).
- El CRUD del registro se probó vía `mcp_registry::app_action` y la validación
  de `mono::api`; no se ejecutó una llamada end-to-end de un Bot real a un
  servidor MCP externo (SearxNG/Crawl4AI en Docker).

## Webhooks entrantes (2026-12-22/23)

Rama `nc/native-7394668189818545-1797976557509` sobre `dev` (`a94bd95`),
worktree `NativeCode-worktrees/nc-native-7394668189818545-1797976557509`,
Windows 11 x64.

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --all -- --check`: OK.
- `cargo check --locked --all-targets --profile native-dev`: OK.
- `cargo clippy --locked --all-targets --profile native-dev -- -D warnings`:
  OK, sin avisos.
- Tests dirigidos de core (`cargo test -p native-code-core --profile native-dev --locked`):
  - `webhooks`: **OK — 34/34** (HMAC vector RFC 4231 y cabeceras
    GitHub/genérica/token, comparación en tiempo constante, validación,
    persistencia y cifrado del secreto en Vault real con passphrase (ni el
    SQLite ni `vault.ncv` contienen el secreto en claro), preview redactado,
    plantilla, envoltorio no confiable, rate limit, dedupe, receptor real en
    loopback: 202/200 duplicado/400/401 uniforme/413/429/fallback de puerto,
    self-test firmado, `curl` real firmado contra el receptor, evento a Bot con
    envoltorio y a automation con `claim_webhook_automations` sin dobles
    ejecuciones, trigger `webhook` en `automations`, validación de
    `mono::api` y creación del trigger por un Bot vía `mono::automations`).
  - `automations`: **OK — 11/11** (incluye los tests existentes).
  - `app_access`: **OK — 16/16**.
  - `mono::api`: **OK — 4/4**.
- Tests dirigidos de GPUI (`cargo test -p native-code-gpui --profile native-dev --locked --bin native-code`):
  - filtro `webhook`: **OK — 3/3**:
    `automations::webhook_trigger_tests::webhook_trigger_editor_renders_event_field_and_collects_its_value`
    (fila `automation-trigger-webhook`, campo de evento, `collected` con
    `event: "release"` y persistencia del trigger), `settings::layout_tests::webhooks_page_lists_registry_masks_secrets_and_creates_from_the_dialog`
    (receiver, lista, toggles/acciones, modal, crear webhook de automation,
    Escape y recuento final) y
    `monos::tests::incoming_webhook_wakes_the_bot_chat_with_an_untrusted_card`
    (mensaje interno con envoltorio, tarjeta `webhook` en el chat, errores de
    Bot ausente/archivado).
  - `settings::model`: **OK — 3/3** (incluye `Section::ALL`/navegación con la
    nueva sección Webhooks).
  - `settings::layout_tests`: **OK — 12/12**.
  - `shell::app_commands::tests` con `--test-threads=1`: **OK — 12/12**. Una
    primera ejecución en paralelo con el resto de tests de GPUI tuvo 8 fallos
    por contención/timeouts del entorno (261 s); repetida en serie pasó
    completa (386 s), igual que el resto de la suite GPUI en Windows.
  - `monos::tests::bot_automations_actions_respect_permissions_scope_cards_and_idempotency`:
    **OK — 1/1**.
- `node scripts/check-repo.mjs`: **OK — 6 comprobaciones** (incluye
  `docs/WEBHOOKS.md` en archivos obligatorios y 545 enlaces Markdown válidos).
- `npm run check:fast`: **OK** (higiene, fork GPUI y 25 tests de scripts: 23
  pasan, 2 omitidos por plataforma).
- CLI real: `target/native-dev/native-code.exe webhooks docs` imprime la guía
  con ejemplos `curl` y verificación HMAC en Python/Node.
- **Prueba real aislada (`--dev-data` + `NATIVE_CODE_DATA_DIR`)**:
  1. Se sembró un directorio temporal con el esquema completo
     (`Store::open_desktop`), una automation `e2e-webhook-automation` con
     trigger `{kind:"webhook",event:"deploy"}` y un webhook
     `destination:"automation"` usando el test manual ignorado
     `manual_isolated_webhook_e2e_seed_and_verify` (`NC_WEBHOOKS_SEED_DIR`),
     con Vault DPAPI real.
  2. Se arrancó `native-code.exe --dev-data --cwd <temp>/project`: el receptor
     escuchó en `127.0.0.1:38471` (~1 s tras abrir).
  3. `curl` firmado con HMAC-SHA256 (`X-Hub-Signature-256`, `X-GitHub-Delivery:
     e2e-1`, `X-GitHub-Event: push`) → **HTTP 202**
     `{"ok":true,"accepted":true,"deliveryId":"9902c6c181d03fdcbbbb2debce0c6380"}`.
  4. Reenvío del mismo `e2e-1` → **HTTP 200**
     `{"ok":true,"duplicate":true,...}`. Firma inválida → **HTTP 401**.
  5. Se detuvo la app y el test de verificación (`NC_WEBHOOKS_VERIFY_DIR`)
     comprobó en disco: entrega `delivered` (`durationMs: 5`), entrega
     `duplicate`, `lastDeliveryStatus = "delivered"`, y un run reclamado con
     `eventKind: "webhook"`, `event: "deploy"`,
     `eventKey: "webhook:cc584ef…:9902c6c…"`. El run lanzó una sesión real y
     terminó en `failed` solo porque `Codex CLI not found` en esta máquina
     (limitación del entorno, no del webhook); el claim y el despacho se
     completaron.

**No ejecutado / límites.**
- No se capturó una captura local de Settings → Webhooks en la ventana
  aislada: este modelo no tiene visión y el rail de navegación de Settings no
  se expone en el árbol de accesibilidad de la ventana; la página, estados,
  modal, foco y creación se verifican con los tests GPUI listados.
- No se ejecutó la suite completa de `native-code-core` ni de
  `native-code-gpui` (tests lentos de checkpoint/superficie en Windows); la
  cobertura es la dirigida listada arriba.
- El run de automation de la prueba real no llegó a responder con un agente
  porque el CLI de Codex no está instalado en la máquina de verificación.

## Bots: permisos de hábitos, automatizaciones conversacionales y notificaciones Windows (2026-12-22)

Rama `nc/native-8548393702908746-1797947623763` sobre `dev` (`83c2593`),
worktree `NativeCode-worktrees/nc-native-8548393702908746-1797947623763`,
Windows 11 x64.

> Rebase sobre `dev` (`5de15df`, con #81/#82 integrados) y verificación conjunta: `cargo fmt --check`, `cargo check --all-targets`, Clippy estricto OK; core dirigido 52/52; GPUI dirigido 37/37.

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check`:
  OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK.
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings`:
  OK, sin avisos.
- Tests Rust dirigidos de core:
  - `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev automations -- --test-threads=1`:
    **OK — 10 passed, 0 failed** (5 de `automations::tests`, 4 nuevos de
    `mono::automations::tests` y 1 de `mono::api::tests::validates_bot_automations_actions`).
  - Tras el último ajuste de validación (`automations.update` exige `id`):
    `... -p native-code-core --profile native-dev -- --test-threads=1 mono::automations validates_bot_automations_actions`:
    **OK — 5 passed, 0 failed**.
- Tests Rust dirigidos de GPUI (cada uno con `--exact --test-threads=1`):
  **OK — 13 passed, 0 failed**:
  - `transcript::scroll_tests::automation_card_renders_live_state_and_emits_real_controls`
    (render de la tarjeta viva/pausada/eliminada, controles toggle/run/pause/resume/edit/undo
    y emisión de `CardAction`).
  - `monos::tests::bot_automations_actions_respect_permissions_scope_cards_and_idempotency`
    (acciones `automations.*` con scoping, permisos, tarjeta en chat, idempotencia,
    run/delete/undo y controles de tarjeta).
  - `monos::tests::habit_runs_keep_the_monos_selected_permissions` y
    `monos::tests::a_closed_bots_habit_reads_its_saved_restricted_permissions`
    (hábitos sin elevación implícita a FullAccess, incluso con el chat sin cargar).
  - `monos::tests::heartbeat_runs_keep_the_monos_selected_permissions`
    (heartbeats sin cambios).
  - `shell::classic_surface_tests::opening_an_automation_from_a_bot_card_selects_it_in_the_automations_view`
    (el botón Edit abre Automations con la automatización seleccionada).
  - `notifications::delivery::tests::{targets_round_trip_tags_and_keys,gate_dedupes_identical_notifications_and_rate_limits_bursts,gate_caps_bursts_per_minute}`.
  - `notifications::platform::implementation::tests::{os_settings_decision_respects_master_and_per_app_switches,permission_reports_granted_and_denied_for_os_settings,toasts_use_the_platform_identity_dedupe_rate_limit_and_route_clicks}`
    (mock de plataforma GPUI en Windows: identidad AUMID, dedupe/rate-limit,
    permiso y clic).
  - `shell::notifications::tests::windows_completion_toast_routes_clicks_to_the_bot_and_session`
    (completados con ventana desenfocada/oculta en bandeja: toast para Bot e hilo,
    sin toast con ventana enfocada, clic restaura y abre Bot o hilo).
- `node scripts/check-repo.mjs`: **OK (6 comprobaciones)**.
- Suite completa de core: intento con `--test-threads=1` agotó el límite de
  1200 s en este entorno sin completar; no se reporta como pasada. La suite
  completa de GPUI no se ejecutó (se usaron los 13 tests dirigidos anteriores).

**Cobertura específica.**
- **Hábitos**: `scheduler.rs::start_run` hereda los ajustes efectivos del chat
  del Bot (o `agent_settings` persistidos de su sesión si el chat aún no está
  cargado) y eliminó el override `settings.access = AccessMode::FullAccess`.
  Hay test para los cinco modos (`ReadOnly`, `Supervised`, `AutoAcceptEdits`,
  `Auto`, `FullAccess`) y para un Bot restringido con el chat cerrado; el test
  existente de heartbeats sigue verde.
- **Automatizaciones**: validación en `mono::api` (campos, `schedule`,
  `triggers`, `runtimeMode`, `workspaceMode`, `reuseSession`,
  `missedRunGraceMinutes`, id obligatorio en acciones por id); acciones
  `automations.list/read/create/update/pause/resume/run/delete/undo` con
  scoping a proyectos asignados/workspace, techo de permisos (`runtimeMode`
  nunca supera el permiso efectivo; automatizaciones superiores solo se
  listan/leen), id determinista idempotente, dedupe de `run` pendiente/en
  curso, `delete` con snapshot y `undo` (tabla `automation_undo`), bloqueo de
  mutaciones desde runs programados; tarjeta `mono-card` tipo `automation`
  viva con toggle/run/pausar-reanudar/editar/undo y refresco desde el motor.
- **Notificaciones Windows**: `platform_windows.rs` usa el puente WinRT de
  GPUI (`set_app_identity` + `show_system_notification` +
  `on_system_notification_response`), comprueba `ToastEnabled` y el permiso
  por app en el registro, aplica `NotificationGate` (dedupe 15 s por
  destino+cuerpo, intervalo mínimo 1,5 s, 5/minuto), restaura la ventana
  oculta en bandeja al hacer clic y suprime el globo heredado cuando las
  notificaciones nativas están activas.

**Limitaciones / no verificado en esta pasada.**
- El toast WinRT real no se comprobó visualmente en una sesión de escritorio
  interactiva; se verificó la compilación Windows y el flujo completo contra el
  mock de plataforma de GPUI. Focus Assist / No molestar y el centro de
  notificaciones los aplica Windows; si los switches de registro están a 0,
  `permission()` devuelve `Denied` y `show` falla con error limpio.
- `automations.undo` restaura la definición y rearma la próxima ejecución, pero
  el historial de ejecuciones anterior no se conserva (borrado en cascada).
- Los toasts de Windows son silenciosos (el puente de GPUI fija audio
  silencioso); los cues de sonido de la app siguen siendo de macOS.
- El globo heredado de bandeja (`tray_finish_notifications`) solo se emite si
  las notificaciones nativas no están activas (o en builds de test).


## Plantillas portables de Bots y biblioteca de skills versionadas (2026-12-22)

Rama `nc/native-4971239890366526-1797947624114` sobre `dev` (`83c2593`),
worktree `NativeCode-worktrees/nc-native-4971239890366526-1797947624114`,
Windows 11 x64. Los tests usan SQLite/archivos temporales o en memoria; los
tests GPUI renderizan las superficies reales y simulan clics sobre los
controles nuevos. No se tocaron datos del perfil real ni se ejecutaron
diálogos nativos de archivo en una ventana interactiva (la UI se verificó con
tests GPUI de layout/interacción; los selectores usan
`prompt_for_paths`/`prompt_for_new_path` ya usados por la app).

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check`:
  OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK.
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings`:
  OK.
- Tests Rust dirigidos (`--profile native-dev`):
  - core `skills::` (descubrimiento existente + biblioteca): 32 pasan.
  - core `mono::template::tests`: 7 pasan.
  - core `composer::tests::skills_and_text_attachments_reach_the_prompt`: 1 pasa.
  - core `mono::api::tests`: 3 pasan.
  - GPUI `settings::layout_tests`: 11 pasan (incluye
    `skills_library_shows_installed_metadata_install_preview_and_cancel` y el
    test previo de layout del visor de skills).
  - GPUI `template_` (monos): 2 pasan
    (`template_and_skill_actions_round_trip_and_assign_per_bot`,
    `template_import_modal_previews_conflict_toggles_overwrite_and_cancels`).
- `node scripts/check-repo.mjs`: OK (6 comprobaciones; 84 archivos
  obligatorios, versión `0.4.0`, 241 includes literales en 657 `.rs`, 540
  enlaces en 46 Markdown y 726 archivos escaneados sin patrones de secretos).

**Cobertura específica.**
- Plantillas: roundtrip Bot y equipo (JSON + Markdown), SOUL, seeds curados con
  redacción y omisión de secretos, ausencia de proyectos/chats/sesiones/outbox/
  claves, hábitos importados pausados, conflicto por nombre con renombrado
  (`Nombre 2`, `Nombre 3`) y reemplazo solo con `overwrite` explícito
  conservando `id`, proyectos, sesión y documentos; dedupe de nombres repetidos
  dentro de la plantilla; rechazo de esquema inválido, versión futura, campos
  desconocidos (`apiKey`, `projects`, `sessionId`, `outbox`, tokens de
  conector), rangos inválidos y secretos en texto importado.
- Skills: validación de nombre/versión/entry/tags/rutas, frontera de tamaño y
  binarios/NUL/symlinks; parseo de `SKILL.md` (frontmatter mínimo y folded);
  preview sin escritura; instalación, actualización por versión, no
  sobrescritura con misma versión y desinstalación; importación desde `.md`,
  bundle JSON, carpeta con recursos y catálogo local; índice portable y
  recarga; descubrimiento con `source: "library"` sin pisar skills de
  proyecto/personal/harness; ruta deshabilitada oculta la entrada; asignación
  por Bot normalizada y persistida en el roster (compatibilidad con rosters
  sin `disabledSkills`); prompt `/skill` expandido y filtrado por Bot;
  validación de acciones `monos.export_template`, `monos.import_template` y
  `skills.*`; roundtrip de acciones app/CLI y asignación por Bot en GPUI.
- UI GPUI: Settings → Skills muestra biblioteca instalada (nombre, versión,
  estado, fuente/etiquetas), preview de instalación con instrucciones y avisos,
  cancelación del preview, confirmación inline de desinstalación y estados
  vacío/error; modal de importación de plantillas con preview por Bot, switch
  de overwrite que recalcula acciones y cancelación sin aplicar; perfil/Ajustes
  del Bot y acciones de menú/Settings cableadas al mismo servicio.

**Limitaciones conocidas.**
- No hay catálogo remoto ni descarga automática; la instalación es desde
  archivo/carpeta/catálogo local elegido por el usuario.
- Los recursos binarios se omiten con aviso y solo se admiten recursos de
  texto; las skills no se editan desde la UI (se importan desde archivo o se
  editan en el editor de archivos).
- La verificación visual fue por tests GPUI de render/clic; no se abrieron los
  diálogos nativos Windows de archivo/guardado de forma interactiva en esta
  pasada.
- No se ejecutó la suite completa de core/GPUI, solo los filtros dirigidos
  anteriores más `--all-targets` y clippy estricto.

## Ask the screen: atajo global de Windows + overlay (2026-12-22)

Rama `nc/native-5344671376097875-1797947624112` sobre `dev` (`83c2593`),
worktree `NativeCode-worktrees/nc-native-5344671376097875-1797947624112`,
Windows 11 x64, Rust/Cargo 1.100.1, Node 24.22.3. Datos de prueba aislados en
`%TEMP%\nc-ask-screen-verify` (eliminado al terminar); el perfil y la app reales
del usuario no se tocaron.

**Comprobaciones ejecutadas (worktree de la rama, tras el último cambio de
código).**
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check`:
  OK (sin diferencias).
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK.
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings`:
  OK.
- Tests Rust dirigidos (`cargo test --locked … -p native-code-gpui --profile native-dev --bin native-code -- --test-threads=1 ask_screen global_hotkey keybindings_page_lists_the_live_shortcut_table bot_chat_turns_send_their_images_as_native_blocks`):
  **25 pasan, 0 fallan**. Incluyen:
  - `ask_screen::geometry`: normalización/clamp, DPI mixto (1920×1080 a 1.0,
    2560×1440 a 1.5, 1920×1080 a 1.25), drag/move/resize/redo, selección mínima
    de 4×4 y tiradores.
  - `ask_screen::capture`: recorte exacto con contenido de píxeles y
    dimensiones, rechazo fuera de límites, PNG solo de la región (firma PNG,
    tamaño y píxeles), validación con `composer::validate_attachments`,
    `image_payload` `image/png` y adopción con `Store::adopt_attachments` en
    `<db>.threads/<id>/attachments/ask-screen-<id>.png`; limpieza de staging en
    cancelación y poda.
  - `ask_screen::chooser`: default hilo activo → Bot activo → hilo más reciente
    → primer Bot, filtros de archivados/ocultos/chats de Bot/remotos/duplicados,
    límites 6+6, selección/resaltado con wrap y cierre al elegir.
  - `ask_screen::tests`: `shortcut_from_prefs` (`alt-q` por defecto, `None`
    desactiva, override persiste), reconfiguración solo al cambiar y limpieza
    de error; cancelación GPUI (solo emite `Cancel`, nunca `Confirm`, borra
    staging); mapeo de monitores por `DisplayId`.
  - `conversation::submission_tests::ask_screen_submit_sends_the_crop_and_refuses_to_overwrite_a_draft`:
    el hilo lanza el turno con el adjunto en el manifiesto y rechaza un
    borrador sin sobrescribirlo.
  - `global_hotkey`: parser de atajos (`alt-q`, modificadores, rechazo de
    entradas inválidas), mensajes de conflicto con `Retry`/Settings y prueba
    real de Windows: segundo `RegisterHotKey` del mismo atajo devuelve
    `HotkeyError::Conflict` y al soltar el primero se puede registrar de nuevo.
  - `runtime::attachment_tests::bot_chat_turns_send_their_images_as_native_blocks`:
    OK (el pipeline de imágenes de Bots sigue enviando bloques nativos).
  - `settings::layout_tests::keybindings_page_lists_the_live_shortcut_table`:
    OK.
- `node scripts/check-repo.mjs`: OK (6 comprobaciones; 84 obligatorios,
  versión `0.4.0`, 539 enlaces locales válidos en 46 archivos Markdown, 728
  archivos sin secretos).

**Verificación manual interactiva (Windows real, dos monitores).**
- Entorno: monitores LG Ultrawide 2560×1080 en `(-2560, 0)` y ASUS 1920×1080
  primario en `(0, 0)`, ambos escala 100 %; app `native-dev` del worktree con
  `NATIVE_CODE_DATA_DIR=%TEMP%\nc-ask-screen-verify\data`,
  `--dev-data --dock-fixture --cwd …\project`.
- **Registro y conflicto:** con la app abierta, `RegisterHotKey(Alt+Q)` desde
  otro proceso devolvió `false`/error 1409 (el atajo pertenecía a Native Code);
  tras cerrar la instancia de prueba volvió a devolver `true` (registro
  liberado). El conflicto de UI se cubre con el test real de `global_hotkey` +
  el aviso/Retry de Settings; no se forzó manualmente el conflicto en la
  sesión gráfica.
- **Disparo en segundo plano:** con el juego `ROB RUN` en primer plano, un
  `SendInput` de `Alt+Q` entregó `WM_HOTKEY` a la ventana oculta
  `NativeCode::Hotkeys`; la captura devolvió `bounds=(-2560,0,4480,1080)` y dos
  monitores; se abrieron dos ventanas overlay visibles, una en
  `0,0..1920,1080` y otra en `-2560,0..0,1080`, y el foco pasó a la ventana de
  control.
- **Overlay congelado:** la captura de pantalla mostró el escritorio congelado
  y oscurecido, la píldora superior «Drag to select a region · Enter sends ·
  Esc cancels» y el panel inferior con vista previa vacía, chip de destino
  (`Dock composer · Bots y estado`, Thread), campo de nota con foco, `Cancel` y
  `Send`.
- **Selección:** arrastre real por `SendInput` de `(400,250)` a `(900,600)`
  (monitor primario, ventana overlay no activante): la captura posterior mostró
  la región de 500×350 sin oscurecer, recortada exactamente al rectángulo, con
  borde azul y 8 tiradores; el resto del escritorio permaneció oscurecido y la
  imagen congelada no cambió. El panel se renderizó en la ventana de control
  (monitor donde estaba el puntero al disparar).
- **Envío a hilo:** se escribió `What is this?` con `SendInput` Unicode y se
  pulsó `Enter`: el overlay se cerró con `restore_focus=false`, la ventana
  principal salió a primer plano y abrió/enfocó el hilo
  `Dock composer · Bots y estado`; el transcript mostró la burbuja del usuario
  `What is this?` con miniatura/adjunto y acción `Steer` (el hilo estaba
  trabajando). El PNG quedó adoptado en
  `data\native-code.db.threads\<uuid>\attachments\ask-screen-<id>.png`
  (252 886 bytes, copia también en `composer-messages` del turno) y
  `%TEMP%\native-code-ask-screen\` quedó vacío; no se creó ningún PNG de
  pantalla completa.
- **Cancelación:** se observó el cierre con `Esc` real: `OverlayView::key_down`
  emitió `Cancel`, `close_ask_screen(restore_focus=true)` eliminó ambas
  ventanas y el foreground volvió a la app anterior (el juego).
- **No ejecutado manualmente:** resize/redo con ratón real (cubierto por tests
  de geometría), envío real a un Bot desde el overlay (cubierto por chooser +
  `Monos::ask_screen_send` + test de imágenes de Bot; el `--dock-fixture`
  ofreció Bots en el chooser), DPI mixto en monitores físicos (cubierto por
  tests de geometría) y el diálogo de conflicto en Settings (cubierto por
  parser/mensajes/tests de `RegisterHotKey` y por compilación de la página).

## Projects & threads: pulido visual y acciones por hilo (2026-12-22)

Rama `nc/native-6004937258540135-1797934327019` sobre `dev` (`554d1de`,
v0.4.0 + #77/#78), worktree
`NativeCode-worktrees/nc-native-6004937258540135-1797934327019`, Windows 11
x64. Los tests usan SQLite en memoria y ventanas/entornos temporales; la
verificación visual usó `NATIVE_CODE_DATA_DIR` aislado en
`%TEMP%\opencode\nc-projects-verify`.

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check`:
  OK.
- `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev`:
  OK.
- `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings`:
  OK.
- Tests Rust dirigidos:
  - core: `store::session_metadata` (3 pasan; `effort` en esquema compartido y
    de escritorio, fallback desde `model_settings`, JSON inválido ignorado) y
    suite completa con `--test-threads=1` (1069 pasan, 2 ignorados; en una
    pasada paralela falló una vez
    `browser::integration_tests::cli_bridge_drives_the_shared_browser_like_a_provider_turn`
    por interferencia entre tests, que pasa aislado y en serie).
  - GPUI: `projects_` (28 pasan: 4 unitarios de `projects_threads` y 10 de
    `shell::projects_view_tests`, más los demás tests que mencionan projects),
    `shell::session_groups::` (11), `shell::sidebar_list::` (12),
    `shell::unified_nav_tests::` (4), `shell::icon_rail_tests::` (8),
    `shell::thread_popup::` (3), `shell::session_shortcuts::` (3),
    `shell::notifications::` (3), `shell::classic_surface_tests::` (17).
  - Suite GPUI completa: PENDING_FULL_SUITE.
- `node scripts/check-repo.mjs`: OK (6 comprobaciones).
- `npm run check:fast`: OK (23 pasan, 2 omitidos macOS).

**Cobertura específica.**
- Vista: skeleton antes del primer snapshot, estado sin proyectos con CTA
  `Open project`, proyecto vacío con `New thread`, proyecto solo con
  archivados que enlaza a Archived, filtros/búsqueda/contadores, estados
  vacíos por filtro, rejilla 2→1, colapso persistente y prefijo verbatim
  oculto.
- Acciones por hilo: menú con Abrir/Abrir en ventana/Renombrar/Parar/Copiar
  ID/carpeta/enlace/Archivar-Restaurar/Borrar; apertura del popup sin salir de
  Projects; rename inline con Enter y cancelación con Escape; stop actualiza
  estado y contadores; borrado con confirmación (Cancelar conserva, Borrar
  elimina de store y listas); archivar hilo corriendo o con worktree pide
  confirmación; Archived permite restaurar y borrar definitivamente; undo toast
  restaura y refresca; clic derecho y teclado (`F10`, `F2`, `Supr`, `Enter`);
  menú de proyecto con acciones reales y `Collapse/Expand project`; navegación
  desde rail Focused y rail clásico.

**Verificación visual interactiva (ventana aislada + fixture).**
- Binario `native-dev` del worktree con
  `NATIVE_CODE_DATA_DIR=%TEMP%\opencode\nc-projects-verify\data`,
  `--dev-data --cwd ...\atlas-app` y SQLite sembrado con 3 proyectos
  (`atlas-app`, `native-code`, `nova-legends`), 5 hilos con PR #78, rama,
  effort, worktree/cambios, pinned y archivado.
- Comprobado en la UI real: cabecera/buscador/chips con contadores
  (`All 5`, `Running 0`, `With changes 1`, `Archived 1`), tarjetas con chips
  de resumen, rejilla de 2 columnas al maximizar y 1 columna en 1182 px,
  chip-enlace PR #78, chips `Changed`/`Archived`, rama/worktree/effort/hora;
  menú `…` con todos los ítems; Archivar desde el menú actualizó contadores
  (`All 4`, `Archived 2`), tarjeta y mostró el toast `Archived “…” [Undo]`; la
  pestaña Archived lista solo los archivados con chip `Archived`.
- La prueba visual detectó y se corrigió un anillo de foco blanco sobre chips
  translúcidos (el shadow exterior se transparentaba con `bg(content(0.11))`):
  se sustituyó por `view_focus_ring` con shadow interior; también se añadió
  `occlude` y margen superior al toast para no tapar ni dejar pasar clics a
  los controles de ventana. Capturas locales no versionadas (rutas del
  equipo).

**Rebase sobre `dev` (`554d1de`, con #77/#78) y re-verificación (2026-12-22).**
- Tras rebasar sobre `#77` (que quitó los pills de modelo/effort de la topbar
  y con ellos `Conversation::mono_effort_label`), se restauró ese helper en
  `conversation/mono.rs` para que la meta del sidebar siga mostrando el effort
  de sesiones vivas (y caiga al effort guardado en `session_metadata` cuando
  no hay vista viva).
- `cargo fmt --all -- --check`: OK.
- `cargo check --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev`: OK.
- `cargo clippy --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings`: OK.
- `node scripts/check-repo.mjs`: OK (6 comprobaciones; 84 obligatorios, versión
  `0.4.0`, 538 enlaces, 721 archivos sin secretos).
- Tests dirigidos re-ejecutados: core `store::session_metadata` 3/3; GPUI
  `projects_view` 10/10, `notifications` 12/12, `session_groups` 11/11,
  `icon_rail_tests` 8/8, `worktrees` 14/14, `monos::` 107/107.
- Suite GPUI completa: no re-ejecutada tras el rebase en esta pasada; la del
  turno previo sobre la rama quedó en 932/1110 sin fallos cuando se cortó.


## Ajustes visuales de Bots: sidebar, topbar y delegación (2026-12-22)

Rama `nc/native-704641586604848-1797934632404` sobre `dev` (`f4e1b64`),
worktree `nc-native-704641586604848-1797934632404`, Windows 11 x64. Los tests
usan SQLite en memoria y ventanas/entornos temporales; no tocan el perfil real
del usuario. Cambios de UI GPUI y tests: no modifican esquemas persistentes ni
contratos de proveedor.

**Cambios cubiertos.**
- **Sidebar Focused de Bots**: se elimina el pie `sidebar-settings` que
  duplicaba el icono `icon-rail-settings` del rail; siguen disponibles el
  atajo `Ctrl+,`/`Cmd+,`, Settings dentro del perfil del Bot
  (`mono-profile-settings`) y el pie `rail-settings` del layout clásico.
- **Topbar del chat de Bot**: desaparecen los pills `mono-topbar-model` y
  `mono-topbar-effort`; quedan identidad + New thread a la izquierda y pin +
  panel/herramientas a la derecha. El composer conserva `mono-model` y
  `mono-model-effort`; se retiran anchors, pickers y helpers que solo usaban
  las pills del topbar (`topbar_model_anchor`, `topbar_effort_anchor`,
  `open_topbar_model_picker`, `open_topbar_effort_picker`,
  `mono_effort_label`, `mono_effort_options`).
- **Tarjetas de delegación Bot→Bot**: `mono_card_spacing` deja 12 px antes del
  siguiente mensaje/bloque y entre tarjetas contiguas (sin dobles márgenes; el
  layout sin chat conserva el leading propio del prose); cabecera con avatares
  Bloub, chip de estado (`✓ Replied`), cita con límite y
  `Show more`/`Show less`, tiempo relativo y acción `Open <Bot> ›`; tonos AA en
  claro/oscuro; entrada con fade/slide/elevación y transición de estado con
  reloj por id de tarjeta, desactivadas por `reduce_motion` y sin re-animarse
  en repintados ni parches de streaming.

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check`
  y `cargo fmt --manifest-path crates/native-code-core/Cargo.toml -- --check`:
  OK.
- `cargo check --all-targets` en core y gpui: OK.
- `cargo clippy --all-targets -- -D warnings` en core y gpui: OK.
- `node scripts/check-repo.mjs`: OK (6 comprobaciones, versión 0.4.0).
- `npm run check:fast`: OK (23 pasan, 2 omitidos macOS; bundles del editor y
  fork GPUI sin deriva).
- Tests GPUI dirigidos: `monos::` (107 pasan), `delegation` (6 pasan:
  animación determinista, espaciado, AA, atribución y ruteo), `shell::icon_rail_tests`
  (8 pasan), `project_menu_drops_settings_and_the_rail_entry_opens_it`,
  `collapsed_sidebar_peeks_from_the_edge_and_the_toggle`,
  `boxy_collapsed_sidebar_peeks_too`,
  `a_notification_continuing_a_turn_does_not_move_the_chat` y
  `mono_topbar_*`: OK.
- Suite GPUI completa (`cargo test --bin native-code`): **1099 pasan, 3 fallan**
  fuera de los módulos tocados: `editor_analysis::parity_tests::tokens_and_folds_cover_files_past_the_initial_parse_viewport`
  y `editor_analysis::parity_tests::large_tsx_analysis_highlights_the_end_of_the_current_and_original_file`
  (`Error blocking on a promise resulted in a dead lock`; el primero pasa
  aislado) y `runtime::attachment_tests::bot_chat_turns_send_their_images_as_native_blocks`
  (`lone leading surrogate in hex escape` al parsear el log del mock Python).
  El resto de la suite, incluidos todos los tests nuevos/actualizados, pasa.

**Verificación visual interactiva.** No ejecutada en esta sesión; la
geometría, ausencia de controles duplicados, estados Replied/expandido y
opacidad/animación se comprobaron con tests GPUI deterministas y pintura de
quads. No se añadieron capturas a `docs/`.

## Release v0.4.0 (2026-12-22)

- Integrados tras `v0.3.0`: **P6** (onboarding de primer arranque, estados
  vacíos accionables, foco/teclado en modales, tabla de atajos; #68/#69,
  `de38789`), **Bots fijados y categorías + Projects & threads + tarjeta viva
  de hilo** (#70/#71, `fc2b981`), **refactor y optimización** (#72/#73,
  `ae592f2`) y **evolución visual estilo Dot para Bots, chat y rail**
  (#74/#75, `878ca8c`).
- Versión `0.4.0` sincronizada (`package.json`, Cargo, `mobile-link`,
  `Cargo.lock`) con `npm run version:set -- 0.4.0` y `npm run version:check`
  OK.
- `CHANGELOG.md`: `[Unreleased]` pasa a `[0.4.0] - 2026-12-22` y queda vacío
  para la siguiente versión.
- `npm run check:fast` OK (23 pasan, 2 omitidos macOS) y
  `node scripts/check-repo.mjs` OK (6 comprobaciones, versión 0.4.0).
- `npm run release` (build `release`, `makensis` NSIS y clave privada
  `~/.native-code/update-key.json`): release `v0.4.0` con portable, instalador
  NSIS, `SHA256SUMS.txt` y `latest.json` firmado (verificado por el verificador
  Rust offline). `native-dev` recompilado en el commit de release.

## Evolución visual Dot de Bots, chat y rail (2026-12-22)

Rama `feat/ui-dot-evolution` sobre `dev` (`ae592f2`), worktree
`NativeCode-ui-dot-evolution`, Windows 11 x64. Los tests usan SQLite en
memoria y ventanas/entornos temporales; no tocan el perfil real del usuario.
El cambio es de UI/UX GPUI y tokens de tema: no modifica esquemas persistentes
ni contratos de proveedor.

**Comprobaciones ejecutadas (worktree de la rama).**
- `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml` y
  `cargo fmt --manifest-path crates/native-code-core/Cargo.toml`: aplicados y
  verificados con `--check` (sin diferencias).
- `cargo check --manifest-path crates/native-code-core/Cargo.toml --all-targets`:
  OK.
- `cargo check --manifest-path crates/native-code-gpui/Cargo.toml --all-targets`:
  OK.
- `cargo clippy --manifest-path crates/native-code-core/Cargo.toml --all-targets -- -D warnings`:
  OK.
- `cargo clippy --manifest-path crates/native-code-gpui/Cargo.toml --all-targets -- -D warnings`:
  OK.
- Tests Rust dirigidos:
  - core: `bloub` (38 pasan) y `usage_ledger` (10 pasan).
  - GPUI: `monos::` (106), `transcript::` (169), `conversation::` (106),
    `theme::` (13), `markdown::` (21), `input::` (22), `send_morph::` (2),
    `shell::icon_rail_tests::` (8), `shell::sidebar_list::` (12),
    `shell::session_groups::` (11), `shell::unified_nav_tests::` (4),
    `shell::title_tabs::` (8), más los tests de geometría classic/compacta,
    `main_pane_covers_a_fixed_sidebar_with_a_clipped_fade` y
    `panes_split_resize_and_take_drops_from_panes_tabs_and_the_sidebar`.
    Todos pasan.
- `npm run check:fast`: OK (higiene de repo, bundles de editor, fork GPUI y
  tests de scripts: 23 pasan, 2 omitidos).
- `node scripts/check-repo.mjs`: OK (6 comprobaciones de higiene).

**Cobertura específica de la evolución.**
- Avatares vivos (`monos/avatar.rs`): mapeo estado→animación (`idle`,
  `thinking/working`, `waiting`, `blocked`, `error`, `done`, `unread`),
  `gaze_offset` con signo y clamp radial, `smooth_gaze` sin sobrepasar,
  transiciones de `done`/`error` y pausa total con `reduce_motion`.
- Superficies: hero card de Bot fijado (tile 112 px + pin + nombre/rol),
  fila de Bot (chip de rol truncado, fecha, preview), topbar (identidad,
  modelo, effort, pin y panel), línea meta (pasos + memoria + duración +
  apertura de actividad), separador NEW, burbuja de usuario con color de
  identidad del Bot (contraste AA para la paleta) y anillos de uso del rail.

**Verificación visual interactiva.** No ejecutada en esta sesión; la
verificación de layout se hizo con los tests GPUI de geometría/bounds y
pintura de quads descritos arriba. No se añadieron capturas a `docs/`.

## Refactor y rendimiento de deuda interna (2026-12-22)

Rama `refactor/perf-debt-0.3` sobre `dev` (`fc2b981`), worktree
`NativeCode-refactor`, Windows 11 x64, Rust 1.100.1, Cargo 1.100.1, Node
24.22.3. Todo el trabajo y las pruebas se ejecutaron en el worktree; el árbol
principal (`NativeCode`) no se modificó. Los probes y tests usan SQLite en
memoria, ventanas y directorios temporales, y no tocan el perfil real del
usuario. La caché de compilación (`CARGO_TARGET_DIR`) se compartió desde el
árbol principal para no recompilar dependencias; los artefactos no se
versionan.

**Auditoría priorizada.**
- **Hilo de UI / almacén**: `runtime.rs` y `runtime/persistence.rs` llamaban a
  `Store::sessions()` (carga de todas las sesiones, remotas y ordenación) solo
  para comprobar el proveedor de una sesión; `Shell::settings_context` (en cada
  frame con Settings abierto) hacía hasta 50 × (dos lecturas de ajustes +
  `Roster::load`) y `sync_settings` clonaba los mapas de `Preferences` por
  frame.
- **Transcript / streaming**: `patch_view` re-escaneaba todo `source` con
  `visuals::latest_publications` en cada delta; `rebuild_rows` reconstruía
  `index_messages` sobre todas las filas/mensajes, escaneaba todas las filas
  para paneles de actividad (solo existen en chats de Bot) y para tools
  `Agent`; `mend_stream`/`mend_prose` asignaban y recorrían todo el bloque en
  cada delta; `split_runs` hacía dos pasadas sobre el texto y `word_count`
  decodificaba Unicode incluso en texto ASCII.
- **Arranque / almacén**: `main.rs` duplicaba ~250 líneas de despacho CLI por
  bridge y repetía `db.sessions()` para recuperar proyecto/cwd;
  `session_sidebar_metadata` recorría sesiones+ajustes dos veces
  (`session_worktrees` + `mobile_session_metadata`); `blocks::merge`
  proyectaba todos los bloques dos veces y clonaba el historial completo en
  cada guardado de escritorio.
- **Panics evitables**: faltar el argumento de `--cwd`, `--native-code-db` o
  `--legacy-db` entraba en pánico por `expect` en `main.rs`.
- **Medido y descartado**: `Transcript::append` (core) tarda 0,43 ms por 2000
  deltas (0,22 µs/delta), así que no se cambió. Los archivos gigantes
  (`shell.rs` 14k, `transcript.rs` 8,4k, `conversation.rs` 6k) se revisaron sin
  rewrite: el refactor se concentró en módulos/helpers extraíbles y puntos
  calientes medibles.

**Cambios.**
- `crates/native-code-gpui/src/cli.rs` + `main.rs`: despacho de bridges/MCP en
  `run_bridge` con tabla única y helpers `text_client`/`json_client`;
  `parse_launch_args` testeable devuelve error (código 2) si faltan rutas;
  `Store::sessions()` se lee una vez al arranque (se refresca tras fixtures).
- `crates/native-code-core`: `session_provider_matches`;
  `session_sidebar_metadata` deriva `worktrees` de `mobile_session_metadata`;
  `session_capabilities_many` + uso en `Shell::capability_threads` y en el
  bucle de Bots de `settings_context`; `blocks::merge` consume los bloques
  propios, los proyecta una vez y solo reconstruye los grupos cambiados;
  probes en `store/perf_probes.rs` y `transcript.rs`.
- `crates/native-code-gpui`: `latest_visuals` cacheado en `TranscriptView` e
  invalidado en `patch_view`/historial/`refresh_activity`;
  `index_messages_from` incremental; escaneos de actividad omitidos fuera de
  chats de Bot; búsqueda de `Agent` acotada al turno; `mend_stream`/`mend_prose`
  con `Cow` y escaneo ASCII rápido; `split_runs` en una pasada y `word_count`
  ASCII; `sync_settings` sin clonar `Preferences`; probes en
  `transcript/perf_probes.rs`.
- Bug corregido con test: `cli::tests::launch_flags_parse_and_missing_paths_are_errors`
  cubre el error limpio (antes `expect`) para `--cwd`/`--native-code-db`.

**Micro-benchmarks** (`--profile native-dev`, `--nocapture`, mismos fixtures y
máquina; `store::perf_probes`, `transcript::perf_probes`,
`capabilities::tests`/probe y `transcript::tests::perf_probe_streaming_append`):

| Probe | Antes | Después |
| --- | --- | --- |
| `native::sessions(600)` | 1189,9 µs | 1245,5 µs (sin cambio; 1 sola llamada al arrancar) |
| `native::session_sidebar_metadata(600)` | 2360,7 µs | 1619,1 µs (−31 %) |
| `shared::session_sidebar_metadata(400)` | 1666,2 µs | 1213,8 µs (−27 %) |
| `shared::write_rows_streaming(120 bloques)` | 1,19 ms/guardado | 0,90 ms/guardado (−24 %) |
| `shared::load(120 bloques)` | 0,47 ms | 0,53 ms (sin cambio) |
| `capabilities::settings_context_loop(50)` → `batch_refresh(50)` | 380,5 µs | 57,8 µs (≈6,6×) |
| `session_provider_matches(600)` vs `sessions()+any(600)` | 1209,9–1292,7 µs | 4,2 µs (≈290×) |
| `markdown::rows+word_count` (párrafo 13 148 B) | 243,1 µs | 76,9 µs (−68 %) |
| `markdown_stream(paragraphs, 2 335 B, 145 deltas)` | 30,3 µs/delta | 17,9 µs/delta (−41 %) |
| `markdown_stream(paragraphs+fence, 2 385 B)` | 31,3 µs/delta | 19,6 µs/delta (−37 %) |
| `markdown_stream(single-paragraph, 13 148 B, 821 deltas)` | 245,7 µs/delta | 208,4 µs/delta (−15 %) |
| `markdown_stream(large-fenced, 6 802 B, 425 deltas)` | — (probe nuevo) | 49,3 µs/delta |
| `transcript::patch` (200 deltas, 3000 filas + 4 visuals) | 1,17–1,28 ms/actualización | 0,86 ms/actualización (−30 %) |
| `visuals::latest_publications` (4004 filas, 4 visuals) | 4,7 µs | 4,2 µs (solo si el parche toca filas `visual`) |
| `transcript::append(2000 deltas)` (core) | 0,43 ms total | 0,43 ms (medido, sin cambios) |

Nota: el probe de `transcript::patch` incluye ~0,33 ms de `cx.notify()` del
`TestAppContext` (`DIAG notify_only`); `rebuild_rows` sin texto nuevo tarda
0,02 ms y el antiguo `index_messages` completo 126 µs sobre 3000 filas.

**Comprobaciones ejecutadas (worktree `NativeCode-refactor`, tras el último
cambio de código):**

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (sin diferencias). |
| Compilación | `cargo check --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK** (45,81 s; re-ejecutado tras el último cambio: 1m 00s). |
| Clippy estricto | `cargo clippy --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0, sin avisos; 43,11 s). |
| Core dirigido | `store::` (139 passed), `capabilities::tests` (incl. `session_capabilities_many_matches_per_session_reads`), `transcript::tests` (incl. `perf_probe_streaming_append`) | **OK** |
| GPUI dirigido | `cli::tests` (3), `markdown::` (21, incl. `split_tests`), `markdown_model::` (3, fuzz byte a byte), `transcript::follow_tests` (47), `transcript::history::tests` (9), `runtime::persistence` (8), `shell::settings::tests` (11), `transcript::perf_probes` (5) | **OK** |
| Suite core completa | `cargo test --locked -p native-code-core --profile native-dev -- --skip browser::integration_tests::cli_bridge_drives_the_shared_browser_like_a_provider_turn` | **OK** — 1068 passed, 0 failed, 2 ignored, 1 filtered (77,70 s; mismo skip documentado en P6b). |
| Suite GPUI completa | `cargo test --locked -p native-code-gpui --profile native-dev -- --test-threads=4` | **OK** — 1084 passed, 0 failed (317,37 s) + `tests/review_wheel_tmp.rs` 3 passed (0,57 s). |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK** — 6 comprobaciones (84 archivos obligatorios, versión 0.3.0, sin workflows, 241 includes en 611 `.rs`, 538 enlaces en 45 Markdown, sin secretos en 721 archivos). |

**No ejecutado:** inspección visual manual con capturas de la ventana real; los
cambios de transcript/Markdown se verificaron con `VisualTestContext`, tests de
streaming byte a byte/fuzz y probes acotados. No se probaron proveedores en
vivo ni red real.

## P6 — Onboarding, estados vacíos y foco de modales (2026-12-21)

Rama `nc/p6-polish` sobre `dev` (`23ec731`), worktree
`NativeCode-worktrees/nc-p6-polish`, Windows 11 x64, Rust 1.100.1, Node
24.22.3. Todo el trabajo y las pruebas se ejecutaron en el worktree; el árbol
principal quedó limpio.

**Cambios.**
- **Onboarding de primer arranque** (`crates/native-code-gpui/src/onboarding.rs`,
  `shell/onboarding.rs`, `main.rs`, `shell.rs`): modal GPUI centrado de tres
  pasos (proveedor/modelo, conectar apps en Marketplace → Apps, crear primer
  hilo o Bot), persistido con el ajuste `onboarding-v1` del store. No aparece
  si ya hay estado de UI guardado, preferencias no por defecto, hilos con
  mensajes o Bots; saltar/cerrar/completar lo marca como visto. Proveedor y
  modelo actualizan `default_provider`/`default_models`; “Load models” consulta
  `catalog::models_for` en background solo bajo demanda. Respeta tema y reduced
  motion, foco inicial y restauración al cerrar; `onboarding_if_first_run` se
  invoca desde `main.rs`.
- **Estados vacíos** (`primitives.rs` con `EmptyState`/`action_button`,
  `shell/sidebar_list.rs`, `monos/mod.rs`, `artifacts/viewer.rs`, `email/mod.rs`,
  `email/ui.rs`, `marketplace/mod.rs`, `search.rs`, `quick_open.rs`,
  `project_search.rs`, `todos/ui.rs`): paneles monocromos con icono, copy
  accionable y CTA reales para hilos, Bots, To-dos, Artifacts, Emails,
  Connectors y búsquedas sin resultados (global, rápida, sidebar, proyecto,
  email, artifacts y connectors). `Monos` emite `ClearSearch`; `Email` emite
  `Event::OpenSettings` para abrir Settings → Email; Artifacts cambia de ámbito,
  cierra o vuelve al chat; las búsquedas limpian la consulta.
- **Foco y teclado en modales** (`primitives::focus_ring`, `modal.rs`,
  `settings/mod.rs`, `settings/widgets.rs`, `theme.rs`, `shell/settings.rs`,
  `vault_requests.rs`, `monos/mod.rs`, `monos/profile.rs`): anillo de foco
  visible en ambos temas; Settings guarda el foco previo y lo restaura al
  cerrar, con nav/botones/toggles/segmentados/selects como tab stops; `Prompt`
  añade tab stops por botón, Tab/Shift+Tab, Enter/Espacio sobre el botón
  enfocado y mantiene Escape + restauración; Vault request añade checkbox/TTL
  enfocables; el perfil de Bot es `Role::Dialog`, cierra con Escape o clic
  fuera y devuelve el foco (`profile_restore`); botones `modal::*` focusables y
  deshabilitados fuera del orden de tabulación.
- **Settings → Keybindings** (`settings/pages/keybindings.rs`,
  `settings/keymap.rs`): se sustituye la fila obsoleta «App: New Window» por
  «Tab: New Claude» y se añaden/mapean `App: Find in Files`,
  `View: Toggle Layout`, `View: Toggle Workspace Style`,
  `View: Toggle Floating Browser` y `Terminal: Split Right`. Ctrl/Cmd+K sigue
  siendo Search y Ctrl/Cmd+Shift+P Command Palette; no se añadió alias Ctrl+K
  porque Search ya ocupa ese atajo.
- **Docs:** `CHANGELOG.md` (`[Unreleased]`), `docs/ARCHITECTURE.md` (sección
  «Onboarding, estados vacíos y foco») y esta entrada.

**Comprobaciones ejecutadas (worktree `nc-p6-polish`, todas tras el último
cambio de código):**

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (sin diferencias). |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK** (24,11 s). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0, sin avisos; 1m 04s de compilación). |
| Onboarding (nuevo) | ejecutable de tests: `shell::onboarding::tests --test-threads=1` | **OK** — 5 passed, 0 failed (primera vez/pasos/foco, Escape, supresión por uso previo, supresión por preferencia marcada, CTA Marketplace). |
| Estados vacíos sidebar (nuevo) | `shell::sidebar_list::tests::empty_sidebar --test-threads=1` | **OK** — 2 passed, 0 failed (Nuevo hilo y Clear search). |
| Confirmaciones/foco (nuevo) | `modal::tests --test-threads=1` | **OK** — 2 passed, 0 failed (Tab+Enter activa Cancel y devuelve foco; orden de teclas existente). |
| Settings foco (nuevo) | `shell::settings::tests::closing_settings_restores_focus_to_the_previous_control --exact` | **OK** — 1 passed. |
| Settings Keybindings (nuevo) | `settings::layout_tests::keybindings_page_lists_the_live_shortcut_table --exact` | **OK** — 1 passed. |
| Sidebar completa | `shell::sidebar_list::tests --test-threads=1` | **OK** — 14 passed, 0 failed. |
| Navegación unificada | `shell::unified_nav_tests --test-threads=1` | **OK** — 10 passed, 0 failed. |
| Settings | `settings::layout_tests --test-threads=1` | **OK** — 10 passed, 0 failed. |
| Settings shell | `shell::settings::tests --test-threads=1` | **OK** — 11 passed, 0 failed. |
| Marketplace / Connectors | ejecutable: `marketplace --test-threads=1` | **OK** — 13 passed, 0 failed (incluye vacío con filtros y CTA). |
| Artifacts | `artifacts::viewer::tests --test-threads=1` | **OK** — 2 passed, 0 failed. |
| Search | `search::tests --test-threads=1` | **OK** — 6 passed, 0 failed. |
| Quick Open | `shell::quick_open --test-threads=1` | **OK** — 2 passed, 0 failed. |
| Email | ejecutable: `email --test-threads=1` | **OK** — 1 passed, 0 failed. |
| To-dos | ejecutable: `todos --test-threads=1` | **OK** — 8 passed, 0 failed. |
| Bots (subconjunto afectado) | perfil, creación, tarjeta/sidebar y menú del rail (`--exact`) | **OK** — 5 passed, 0 failed. |
| Atajos / foco | `shell::shortcuts::tests::lost_focus_shortcuts_follow_live_remaps_and_disabled_bindings --exact`; `accounts::signin::tests::footer_signin_never_opens_a_modal_or_steals_window_focus --exact` | **OK** — 2 passed, 0 failed. |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK** — 6 comprobaciones (84 archivos obligatorios, versión 0.3.0, sin workflows, 241 includes en 621 `.rs`, 538 enlaces en 45 Markdown, sin secretos en 714 archivos). |
| Check rápido | `npm run check:fast` | **OK** — higiene + bundles del editor (24 fuentes/5 artefactos) + fork GPUI (8 fuentes/194 archivos) + 23 tests de scripts passed, 2 skipped. |

**Totales de tests dirigidos:** 91 passed, 0 failed (5 onboarding + 14
sidebar_list + 2 modal + 13 marketplace + 2 artifacts + 6 search + 2 quick_open
+ 10 layout_tests + 11 shell::settings + 1 email + 8 todos + 10 unified_nav +
5 monos + 1 shell::shortcuts + 1 accounts::signin).

**No ejecutado:** suite GPUI completa (1074 tests del binario; se ejecutaron
los 91 tests dirigidos anteriores y Clippy compiló todos los targets, pero no
se lanzó la suite entera). No se hizo inspección visual manual con capturas de
la ventana real; las superficies nuevas se verificaron con `VisualTestContext`
de GPUI (bounds, clics, teclado y foco).

## P6b — Bots (pin/categorías), Projects & threads y tarjeta viva (2026-12-21)

Rama `nc/p6b-bots-nav-livecard`, worktree
`NativeCode-worktrees/nc-p6b-bots-nav-livecard`, Windows 11 x64, Rust 1.100.1,
Cargo 1.100.1, Node 24.22.3. Base inicial `dev` `23ec731`; rebasada sobre
`dev` `de38789` (P6 onboarding/estados vacíos/foco) antes del PR, conservando
ambas tandas de cambios y tests. Todos los tests usan ventanas y datos
temporales; no se tocó el árbol principal ni se mató ningún `native-code.exe`
por nombre.

**Cambios.**
- **Bots: fijados y categorías** (`crates/native-code-core/src/mono.rs`,
  `mono/api.rs`, `mono/bridge.rs`, `mono/work.rs`, `store/monos.rs`,
  `external_bridge.rs`, `crates/native-code-gpui/src/monos/categories.rs`,
  `monos/{mod,host,external,panels,cards}.rs`): modelo persistente
  `Mono.pinned`/`Mono.category` + `Roster.categories` ordenadas y colapsables,
  normalización compatible con rosters antiguos; `monos.update`/`create`
  aceptan `pinned` y `category`; `monos.list/read` los exponen; nuevas acciones
  `monos.categories.list/create/rename/delete/reorder` (alias externo
  `bots.categories.*`) con validación de `newName`; UI de Pinned, categorías
  colapsables con contador y Uncategorized, menús de Bot/categoría, renombrado
  en línea y acciones por teclado.
- **Sidebar de Bots y destino Projects & threads**
  (`crates/native-code-gpui/src/projects_threads.rs`, `preview_text.rs`,
  `monos/mod.rs`, `shell/{app_views,icon_rail,project_rail,sidebar_list,title_tabs,quick_open}.rs`,
  `shell/{projects_view_tests,icon_rail_tests,unified_nav_tests}.rs`,
  `workspace.rs`, `app_menu.rs`, `settings/keymap.rs`, `shell.rs`): columna
  Focused solo de Bots con tarjeta de 60 px/avatar 38 px, segunda línea con
  `plain_preview`, hora relativa, pin y acciones al hover; sin sección Projects
  & threads. Nuevo `AppView::Projects` con icono, tooltip, atajo
  `Ctrl/Cmd+Shift+T`, búsqueda, filtros (All/Running/With changes/Archived),
  tarjetas por proyecto, hilos con estado/modelo/rama/worktree/actividad/snippet,
  acciones de hilo/proyecto, colapso persistido, rejilla 2→1 y estados vacíos.
  El layout clásico conserva Pinned/Folders/renombrado/arrastre/Compact view
  (`classic_session_card_at_depth`, `change_sidebar_option`).
- **Tarjeta viva de hilo lanzado** (`transcript.rs`, `monos/cards.rs`,
  `shell/monos.rs`, `conversation/mono.rs`, `mono/work.rs`): detección de
  `sessions.start`/`sessions.send` por CLI/shell/MCP, `LaunchView` derivado de
  sesión viva + resumen + `Mono::Launch` persistido, estados working/done/
  failed, ticker de tiempo, reduced-motion, dedupe en `set_launches`, clic/
  teclado que emite `CardAction` y refresco en `SessionChanged`/recargas
  (`mono_track_sessions` + `refresh_launch_cards_for`).
- **Docs:** `CHANGELOG.md` (`[Unreleased]`), `docs/ARCHITECTURE.md` (sidebar,
  destino Projects y tarjetas vivas) y esta sección.

**Comprobaciones ejecutadas (worktree P6b; la tabla principal es tras el
rebase sobre `dev` `de38789` y tras el último cambio de código):**

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --all -- --check` (en `crates/native-code-gpui`) | **OK** (sin diferencias). |
| Compilación | `cargo check --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK** (40.12 s). |
| Clippy estricto | `cargo clippy --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0, sin avisos; 43.74 s). |
| Core (mono, pre-rebase) | `cargo test --locked -p native-code-core --profile native-dev mono::` | **OK** — 66 passed, 0 failed. |
| Core (suite, post-rebase) | `cargo test --locked -p native-code-core --profile native-dev -- --skip browser::integration_tests::cli_bridge_drives_the_shared_browser_like_a_provider_turn` | **OK** — 1061 passed, 0 failed, 2 ignored, 1 filtered. |
| Core (browser aislado) | `cargo test --locked -p native-code-core --profile native-dev browser::integration_tests::cli_bridge_drives_the_shared_browser_like_a_provider_turn` | **OK** — 1 passed, 0 failed (en paralelo con la suite completa falla de forma intermitente por el fixture compartido; no relacionado con este cambio). |
| GPUI (suite completa, post-rebase) | ejecutable de tests: `--test-threads=4` | **OK** — 1075 passed, 0 failed, 0 ignored (incluye los tests de P6 onboarding/estados vacíos/foco); 263.12 s. |
| GPUI integración | `cargo test --locked -p native-code-gpui --profile native-dev --test review_wheel_tmp` | **OK** — 3 passed, 0 failed. |
| Project view (dirigido) | ejecutable: `projects_view_tests` | **OK** — 3 passed, 0 failed (rail/atajo/apertura de hilo, filtros/búsqueda/estado vacío/menú/nuevo hilo, colapso + una columna en estrecho). |
| Bots pin/categorías (dirigido) | ejecutable: `sidebar_pins_and_categories` | **OK** — 1 passed (pin, persistencia, submenú de categoría, colapso, reordenar, renombrar con teclado, crear y eliminar preservando Bots). |
| Launch card (dirigido) | ejecutable: `launch_card_tracks_live`, `bot_launch_card_tracks` | **OK** — 2 passed (running→completed→failed, dedupe, clic/acción, persistencia y reload). |
| Sidebar/legacy/empty state (dirigido) | ejecutable: `session_groups::tests`, `classic_session_cards_switch`, `orchestrator_threads_hang`, `main_pane_covers`, `sidebar_highlights_only`, `empty_bots_column_offers` | **OK** — 11 + 1 + 1 + 1 + 1 + 1 passed. |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK** — 6 comprobaciones (84 archivos obligatorios, versión 0.3.0, sin workflows, 241 includes en 627 `.rs`, 538 enlaces en 45 Markdown, sin secretos en 718 archivos). |
| Check rápido | `npm run check:fast` | **OK** — higiene + bundles del editor (24 fuentes/5 artefactos) + fork GPUI (8 fuentes/194 archivos) + 23 tests de scripts passed, 2 skipped. |

**No ejecutado / avisos:** no se tomó captura de la ventana real ni se hizo
inspección manual con proveedores en vivo; las superficies se verificaron con
`VisualTestContext` (bounds, clics, teclado, persistencia y apertura). La suite
completa de core en paralelo (`--test-threads` por defecto) falla solo en
`browser::integration_tests::cli_bridge_drives_the_shared_browser_like_a_provider_turn`
por `"Invalid browser tool reply"`; el test aislado pasa (1/1) y la misma suite
con `--skip` pasa 1061/1061. `cargo test --test-threads=1` de todo core excede
5 min en esta máquina y se cortó por timeout.

## Integración v0.3.0 y release (2026-12-21)

- Integrados en `main`/`dev` (`6d27e6f`): **Marketplace + Settings** (#61/#62, `82e308e`), **Adjuntos de imagen** (#63/#64, `34ac32d`) y **Uso/coste** (#65/#66, `6d27e6f`), sobre **Cua Driver 0.81.1** (`88c9a37`).
- La rama de uso (`nc/usage-dashboard`) se rebasó sobre `34ac32d`; únicos conflictos en `CHANGELOG.md`, `docs/ARCHITECTURE.md` y `docs/VERIFICATION.md`, resueltos conservando ambas secciones.
- Verificación en la rama rebasada: `cargo fmt --all -- --check` OK; `node scripts/check-repo.mjs` OK (6 comprobaciones); core `usage_ledger` 10/10; GPUI `usage` 21/21; `cargo build --bin native-code --profile native-dev` OK (1m 49s). No se repitió la suite completa tras el rebase.
- Versión `0.3.0` sincronizada (`package.json`, Cargo, `mobile-link`) y release publicada con `npm run release` (instalador NSIS, portable, `SHA256SUMS.txt`, `latest.json` firmado).

## Marketplace en el rail y Settings simplificado (2026-12-21)

Rama `nc/native-5409465112856602-1797804214065` (base inicial `dev` `a56a849`;
integrada después con `origin/dev` `88c9a37`), worktree
`NativeCode-worktrees/nc-native-5409465112856602-1797804214065`, Windows 11
x64, Rust 1.100.1. Todos los tests usan ventanas/directorios temporales y no
tocan el perfil real del usuario.

**Cambios.**
- **Marketplace (`crates/native-code-gpui/src/marketplace/`,
  `shell/icon_rail.rs`, `shell/project_rail.rs`, `shell/app_views.rs`,
  `shell/title_tabs.rs`, `workspace.rs`, `assets/marketplace.svg`):**
  `AppView::Marketplace` con icono `marketplace` propio, tooltip, estado activo
  monocromo, pestaña de workspace, atajo `Ctrl/Cmd+Shift+M`, menú View, command
  palette y entrada en el rail Focused, en la navegación del sidebar clásico y
  en el rail compacto colapsado. La página tiene cabecera propia y sección
  **Apps** con contador, catálogo de 34 apps (búsqueda en vivo, chips/secciones
  con contador y See all, rejilla 2→1, logos/monogramas, Connect/Connected,
  popover por app con Test/Disconnect/backend, skeleton, vacío, error y
  busy/error por tarjeta) y el disclosure **Connection settings** en la
  cabecera de Apps con la API key de Composio (Vault, Save/Test/Forget) y la
  detección MCP directa; **Add custom** enlaza a Settings → MCP y los avisos
  accionables abren Settings → Vault/MCP. Estructura preparada para futuras
  secciones sin añadir stubs.
- **Settings (`settings/widgets.rs`, `settings/mod.rs`, `settings/model.rs`,
  `settings/pages/*`):** cabecera de página con caption de una línea, grupos y
  filas más compactos, navegación sobria y primitiva `disclosure` con
  `aria-expanded`; **Advanced** colapsado por defecto en General, Chat,
  Appearance, Computer Use, Bots, Providers y Vault. La búsqueda de Settings
  abre automáticamente el disclosure que contiene el resultado
  (`disclosure_for`). La página Settings → Connectors se retiró de
  `Section`/`GROUPS`/`INDEX`; la capacidad global **Connector tools** y el
  enlace **Open Marketplace** viven en Settings → Computer Use junto a los
  overrides por hilo/Bot (`Capability::Connectors`). Se acortaron textos y
  notas en Connections, Mobile, Sandbox, MCP, Skills, Keybindings,
  Archive, Worktrees e Inbox, conservando avisos y persistencia.
- **Docs:** `CHANGELOG.md` [Unreleased], `docs/ARCHITECTURE.md` y
  `docs/CONNECTORS.md`.

**Comprobaciones ejecutadas (Windows, Rust 1.100.1, Node 24.22.3):**

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (sin diferencias). |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --all-targets --profile native-dev` | **OK**. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0, sin avisos). |
| Marketplace dirigido (árbol final rebasado) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev marketplace -- --test-threads=1` | **OK** — 12 passed, 0 failed (4 GPUI de Marketplace: catálogo, panel de conexión desde la cabecera, estados/acciones, rejilla; 6 unitarios de catálogo/marcas/búsqueda; 2 de rail/atajo/Settings → Marketplace). |
| Settings dirigido (árbol final rebasado) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev settings::layout_tests -- --test-threads=1` | **OK** — 9 passed, 0 failed (disclosures General/Appearance/Bots, capacidad Connectors en Computer Use, ausencia de Connectors en la navegación, Skills, Sandbox, Monos y layout). |
| Shell Settings (árbol final rebasado) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev shell::settings:: -- --test-threads=1` | **OK** — 10 passed, 0 failed (incluye nav, recorder, persistencia, `settings_replace...` con el padding compacto y `settings_search_opens_an_advanced_disclosure`). |
| Navegación clásica (árbol final rebasado) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev shell::classic_surface_tests -- --test-threads=1` | **OK** — 17 passed, 0 failed (incluye Marketplace en el rail clásico, compacto, pestañas y ambos estilos). |
| Rail de iconos (árbol final rebasado) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev shell::icon_rail_tests -- --test-threads=1` | **OK** — 7 passed, 0 failed (incluye `icon-rail-marketplace`, sidebar clásico, rail compacto, atajo y enlace Settings → Marketplace). |
| Hub / Computer Use (árbol final rebasado) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev shell::hub_tests -- --test-threads=1` | **OK** — 6 passed, 0 failed. |
| Suite GPUI completa (base `a56a849`, antes de rebasar sobre `88c9a37`) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- --test-threads=1` | **OK** — 1052 passed, 0 failed, 0 ignored (1160 s) + `tests/review_wheel_tmp.rs` 3 passed. |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK** — 6 comprobaciones (84 archivos obligatorios, versión 0.2.0, sin workflows, 241 includes literales, 532 enlaces Markdown y sin secretos en 706 archivos). |

**No ejecutado:** inspección visual manual con capturas de la ventana real; las
superficies de Marketplace, rail, sidebar clásico y Settings se renderizaron y
accionaron en ventanas aisladas de tests GPUI (bounds, clics, teclado, foco y
estados). Tras integrar `origin/dev` (`88c9a37`, Cua Driver 0.81.1) se
repitieron formato, compilación, Clippy y los tests dirigidos de Marketplace,
Settings, rail y hub sobre el árbol final; no se repitió la suite completa de
1052 pruebas.

## Imágenes adjuntas en todos los transportes (2026-12-21)

Sobre `dev` (`82e308e`, rebasado; base inicial `a56a849`) en la rama
`nc/chat-image-attachments`, Windows x64, Rust 1.100.1. Reproducción y
verificación sin credenciales del usuario: los frames de proveedor se
capturaron con mocks Python locales (stdin/stdout NDJSON, HTTP parts de
OpenCode) y el pool `parked` se aisló en un subproceso. Las comprobaciones
siguientes se repitieron sobre el árbol rebasado con `origin/dev` (`82e308e`).

**Causa raíz.**
- `composer::image_mime` solo reconocía `png/jpg/jpeg/gif/webp`. En Windows el
  portapapeles entrega las capturas/recortes como `CF_DIB` → `ImageFormat::Bmp`
  (`.bmp`), y en macOS/Linux pueden llegar TIFF/ICO. `prepare_prompt` los
  trataba como archivos binarios (solo bloque `Attached file: <ruta>`) y los
  transportes filtraban `image_mime(...).is_some()`, por lo que Claude, ACP,
  Pi/omp, OpenCode y Codex nunca recibían el bloque nativo de imagen. El fallo
  afectaba por igual a mensaje nuevo, follow-up/steer, chats de Bot y turnos
  tras `parked`.
- Hallazgos adicionales corregidos: el quick composer llamaba a `send()` antes
  de que terminara la validación asíncrona de sus adjuntos (se perdía el primer
  envío con archivos); `mono_dispatch` dejaba `settings.attachments` sucio y
  `launch_prompt` podía robar los adjuntos borrador del composer para un turno
  de Bot/delegación; un handoff fallido antes de `Ready` conservaba el texto del
  mensaje pero no sus imágenes; `sessions.send`/`draft` podían heredar adjuntos
  obsoletos de `settings`.

**Cambios.**
- **Core (`composer.rs`, `provider/attachments.rs`, `provider.rs`,
  `provider/follow_up.rs`, `provider/opencode/client.rs`, `agent.rs`,
  `Cargo.toml`):** `image_mime` reconoce también `bmp`, `tif/tiff` e `ico`;
  `image_payload` devuelve `(mime, base64)` con `image/png` y base64 estándar
  sin prefijo `data:` para formatos convertidos (BMP/TIFF/ICO), y deja intactos
  `png/jpg/gif/webp`; `image_path` cachea por SHA-256 el PNG convertido para
  Codex `localImage`; se valida el límite de 20 MB/20 adjuntos; todos los
  transportes usan el payload normalizado. OpenCode envía `file:` para formatos
  nativos y `data:image/png;base64,...` para convertidos. `Handoff.attachments`
  transporta imágenes de un mensaje no aceptado hasta el siguiente turno.
- **GPUI (`runtime.rs`, `runtime/remote.rs`, `conversation.rs`,
  `conversation/mono.rs`, `shell/app_commands.rs`, `shell/external_commands.rs`):**
  quick composer instala adjuntos ya validados síncronamente; `mono_dispatch`
  conserva los adjuntos borrador del usuario y limpia el snapshot de
  transporte; los envíos externos de sesión limpian adjuntos heredados; el
  handoff fusiona `Handoff.attachments` antes de `prepare_prompt` y los adjunta
  al brief cuando el proveedor no acepta el turno; `attachment_type` remoto usa
  la misma detección de imágenes.
- **Docs:** `CHANGELOG.md` `[Unreleased]` y `docs/ARCHITECTURE.md`
  (Proveedores y transporte).

**Comprobaciones ejecutadas.**
| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (exit 0). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** tras rebase (exit 0). |
| Build nativo | `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev` | **OK** tras rebase (1m 35s; la instancia dev en ejecución conservaba el binario anterior, se renombró su enlace y el build generó uno nuevo sin detenerla). |
| Core dirigido | `cargo test … -p native-code-core --profile native-dev -- provider::attachments::tests composer:: provider::opencode::client::tests provider::follow_up::tests provider::commands::tests` | **OK** — 21 passed, 0 failed: 6 de adjuntos (frames mock Codex/Claude/ACP/Pi/omp con BMP, steer/reintento Codex, fallback de resume, parked reuse en subproceso), 6 de composer (límites 20 MB/20 adjuntos, base64 sin `data:`, mime), 1 de OpenCode parts, 2 de follow-up y 6 de comandos. |
| GPUI dirigido | ejecutable de tests `--test-threads=1` | **OK** — 39 passed, 0 failed: `runtime::attachment_tests` 2 (chat de Bot con imagen nativa; handoff fallido → siguiente turno con imagen y handoff limpiado), `conversation::submission_tests` 6 (quick composer con adjunto lanza el turno; Bot conserva adjunto borrador y limpia snapshot), `conversation::follow_up::tests` 14, `runtime::remote::tests` 11 y `shell::external_commands` 6. |

**Límites.** No se ejecutó la suite completa ni se lanzaron proveedores reales
con credenciales del usuario; los frames se verifican con mocks locales. HEIC,
SVG rasterizado y PDF como imagen no se convierten (siguen enviándose como
archivo/texto si el composer los acepta). La instancia dev que estaba en
ejecución mantiene el binario anterior en memoria hasta reiniciarla.

## Uso, cuotas y dashboard local de tokens/coste (2026-12-21)

Sobre `dev` (`a56a849`) en `nc/usage-dashboard`, Windows x64, Rust 1.100.1.
Implementación y verificación sin tocar el perfil real del usuario: tests con
SQLite en memoria y ventanas GPUI de prueba; el humo real usó un
`NATIVE_CODE_DATA_DIR` temporal y un PID propio detenido al terminar.

**Cambios.**
- **Core (`crates/native-code-core/src/usage_ledger/`,
  `store/usage_ledger.rs`, `usage.rs`, `provider.rs`,
  `provider/opencode/events.rs`, `provider/pi.rs`, `store.rs`,
  `store/shared.rs`, `lib.rs`):** ledger `usage_ledger` en el SQLite sidecar
  nativo (esquema de escritorio intacto), idempotente por
  `(session_id, turn_key)`, con sesión, proyecto, Bot/agente, modelo, harness,
  día local, tokens (input/output/cache read/cache creation), mensajes,
  `has_token_data` y `cost_usd`. `PricingTable` con precios oficiales
  documentados (Anthropic, OpenAI, xAI, OpenCode Go, Gemini 4 Argon; consulta
  2026-12-20), tarifas estándar de contexto corto, `None` sin precio conocido
  y override JSON validado en el ajuste `usage-pricing`
  (`Store::save_usage_pricing_override`). `Store::usage_summary[_between]`
  agrega por SQL indexado (día/modelo/agente/harness, serie diaria, totales,
  tasa de caché, proveedores sin datos y modelos sin precio). `usage.rs` añade
  `WindowKind` (Session/Daily/Weekly/Monthly), `remaining_percent`,
  `human_duration` (`19 min`, `1 h 37 min`, `30 d 2 h`) y
  `human_reset_label`.
- **Captura y runtime (`runtime.rs`, `runtime/persistence.rs`):**
  `Event::Model` actualiza el `model_id` del recibo del turno;
  `record_turn_usage` captura al cerrar cada turno local el modelo normalizado,
  harness, proyecto, Bot propietario (`MonoContext` o
  `Roster::owner_of_session`), día local, mensajes de usuario/asistente del
  turno, tokens de `Event::Metrics` y coste estimado. Los turnos sin métricas
  se guardan con `has_token_data = false` para la nota dinámica.
- **GPUI (`usage_footer.rs`, `usage_footer/resets.rs` sin cambios de lógica,
  `usage_dashboard.rs`, `shell.rs`, `main.rs`):** chip con porcentaje restante
  y cuenta atrás humanizada o `Connect <proveedor>` (sin `not connected` seco);
  popover rediseñado con cabecera de proveedor, refrescar y botón de
  dashboard, filas grandes de cuota con barra y `Resets in …`, estados de
  carga/conectado/sin conexión con CTA/error, y conservación de cuentas,
  resets bancarizados, saldo extra y sugerencias. Dashboard global montado por
  `Shell`: modal accesible (Diálogo, foco diferido, Escape/cierre, botones
  focusables), rango Today/7d/30d, gráfico de coste diario, tarjetas de
  totales, desglose ordenable Model/Agent/Day/Harness, vacío «No token data
  yet» y notas de proveedores sin datos/modelos sin precio.
- **Docs:** [`USAGE.md`](USAGE.md) nuevo, [`ARCHITECTURE.md`](ARCHITECTURE.md),
  [`CHANGELOG.md`](../CHANGELOG.md) `[Unreleased]` y esta sección.

**Comprobaciones ejecutadas** (Windows, Rust 1.100.1; comandos con
`--manifest-path crates/native-code-gpui/Cargo.toml`):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --all -- --check` | **OK** (exit 0). |
| Compilación | `cargo check --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK** (exit 0). |
| Clippy estricto | `cargo clippy --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0, sin warnings). |
| Core uso/ledger | `cargo test --locked -p native-code-core usage --lib --profile native-dev` | **OK** — 46 passed, 0 failed (incluye precios, coste, agregados, rangos, idempotencia, sidecar, notas y formato). |
| Core parsing extra | binario de test core: `assistant_messages_aggregate_real_tokens_reasoning_and_cache_once` y `codex_and_claude_result_frames_expose_real_token_metrics` | **OK** — 1 passed cada uno (OpenCode agrega reasoning/cache y no duplica snapshots; Codex/Claude exponen input/output/cache read/cache creation). |
| GPUI uso/footer/dashboard | `cargo test --locked -p native-code-gpui usage --profile native-dev -- --test-threads=1` | **OK** — 21 passed, 0 failed (incluye `usage_footer` 5, `usage_footer::resets` 1, `usage_dashboard` 3, persistencia del ledger por turno y filtros existentes de uso/cuentas). |
| GPUI cuentas | `cargo test --locked -p native-code-gpui accounts:: --profile native-dev -- --test-threads=1` | **OK** — 17 passed, 0 failed. |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK** — 6 comprobaciones. |
| Build de desarrollo | `cargo build --locked -p native-code-gpui --bin native-code --profile native-dev` | **OK** — binario `Native Code 0.2.0` actualizado. |
| Humo real aislado + visual | `native-code.exe --dev-data --fixture --cwd <temp>` con `NATIVE_CODE_DATA_DIR` temporal propio y ledger sembrado en su sidecar; PID propio detenido y temporales eliminados | **OK** — el pie mostró `Connect Codex` (no `not connected`); el popover mostró cabecera Codex, botones refrescar/gráfico y estado sin conexión con explicación y CTAs `Connect Codex` / `Open dashboard`; el botón de gráfico abrió el dashboard con Today (`$19.20`, 2 turns, gráfico, totales 4M/64.5%/10M/6M/300K/3M/700K/8/6 y desglose Claude Sonnet 5 $10.30 53.6% 2.7M 64.5%, Claude Opus 5.5 $8.90 46.4% 1.3M 64.5%, nota «Some turns with Mistral Vibe have no token data. These totals do not include them.») y 7 days (`$28.25`, 4 turns, gráfico de 3 barras y totales 6.6M/59.7%/15M/8M/400K/5M/1.2M/11/8). El humo detectó que los botones CTA de `connect_button` quedaban sin texto por no añadir el hijo de la etiqueta; se corrigió y se revalidó. |

**No ejecutado / límites.**
- No se ejecutaron las suites completas de `native-code-core` ni
  `native-code-gpui` (solo los filtros dirigidos anteriores); los cambios
  ajenos a uso no se tocaron.
- El humo visual usó el tema oscuro y una base de fixture aislada; no se
  capturó el tema claro ni se probó una conexión OAuth real de proveedor.
- No se backfillan recibos de turnos anteriores a esta versión; las sesiones
  remotas y trabajos de texto internos no pasan por el hook local de captura.
- La UI no edita precios todavía: se configuran con el ajuste `usage-pricing` o
  `Store::save_usage_pricing_override`.

## Bots: workspace propio y delegación visible entre Bots (2026-12-20)

Sobre `dev` (`e6c4a88`, rebasado) en `nc/native-5902039478491282-1797796109007`,
Windows x64, Rust 1.100.1. Implementación y verificación sin tocar el perfil real
del usuario: todos los tests usan directorios temporales y bases SQLite
aisladas.

**Cambios.**
- **Core (`crates/native-code-core/src/mono.rs`, `mono/delegation.rs`):**
  `mono::workspace(root, id)` / `mono::ensure_workspace` crean el workspace
  persistente del Bot en `<datos>/monos/<id>/workspace`; `Mono::project(None)`
  lo devuelve sin proyectos, `works_on` lo acepta y `session_project` resuelve
  sesiones en él. `instructions`/`context` reciben el root y explican el
  workspace. `Mono.delegations` y `Message.delegation` (serde con defaults para
  rosters/mensajes antiguos) persisten hilos, remitente/destinatario, estado
  `sent`/`working`/`replied`/`failed`, saltos, respuestas y timestamps;
  `MAX_DELEGATION_HOPS = 4`. `mono/bridge.rs` y `mono/api.rs` documentan y
  validan `monos.send {id|name, text, threadId?}`.
- **GPUI (`monos/delegation.rs`, `monos/host.rs`, `monos/cards.rs`,
  `monos/mod.rs`, `monos/profile.rs`, `monos/panels.rs`,
  `conversation/mono.rs`):** los Bots nuevos nacen sin proyectos (también en
  `bots.create` externo y en los `+` de rail/sidebar/flotante) y su chat nuevo
  usa el workspace; los chats existentes conservan su cwd. `monos.send` resuelve
  el destino por id o nombre único sin distinguir mayúsculas, rechaza el propio
  Bot y archivados, encola un mensaje interno con atribución y es idempotente.
  Tarjetas premium `mono-card` `delegation`/`delegation-reply` con avatares
  Bloub, chip de estado, texto citado y apertura del chat del otro Bot; la
  respuesta se enruta de vuelta con tarjeta y mensaje interno de integración,
  sin re-delegar automáticamente (anti-bucle) y con límite de saltos. El perfil
  muestra el workspace (copiar/abrir), la cabecera pinta el estado del Bot, el
  rail resume delegaciones y la cola interna etiqueta mensajes de otro Bot.
  `dispatch_guard` evita reentradas síncronas del dispatch al reconciliar
  tarjetas.
- **Docs:** `docs/BOTS.md`, `docs/ARCHITECTURE.md` y `CHANGELOG.md`.

**Comprobaciones ejecutadas** (Windows, Rust 1.100.1):
| Comprobación | Resultado |
| --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` — OK. |
| Compilación | `cargo check --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev` — OK. |
| Clippy estricto | `cargo clippy --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` — OK (exit 0). |
| Core `mono::` | 64 passed, 0 failed (incluye workspace, `Mono::project/works_on/session_project`, contexto y delegación serde). |
| Core suite completa | `cargo test --locked -p native-code-core --profile native-dev` — 1036 passed, 1 failed, 2 ignored (65.97 s). Fallo ajeno y preexistente: `browser::integration_tests::cli_bridge_drives_the_shared_browser_like_a_provider_turn` («Invalid browser tool reply»), que pasa en aislamiento (1 passed). |
| GPUI `monos::tests::` | 65 passed, 0 failed (126.30 s tras rebase; incluye la prueba de actividad inline de la base, creación UI sin proyectos/workspace, atribución y tarjetas de delegación renderizadas, apertura del otro Bot desde la tarjeta, perfil/workspace, enrutado de respuesta, anti-bucle, límite de saltos, idempotencia y persistencia en roster/transcript). |
| GPUI `conversation::mono` | 3 passed, 0 failed. |
| GPUI `external_bot_actions` | 1 passed, 0 failed (incluye `bots.create` sin proyectos → `[]`). |
| GPUI suite completa | `cargo test --locked -p native-code-gpui --profile native-dev` — 1044 passed, 2 failed, 0 ignored (159.69 s). Fallos ajenos y flaky de Settings/Connectors de la base bajo la suite en paralelo: `settings::layout_tests::connectors_page_shows_toggle_key_field_detection_and_app_cards` y `settings::layout_tests::connectors_cards_cover_loading_busy_error_and_grid_columns` (`settings-connectors-connect-github` no renderizado); ambos pasan en aislamiento (`settings::layout_tests::connectors`: 4 passed). |
| Scripts | `node scripts/check-repo.mjs` — OK (6 comprobaciones); `npm run check:fast` — OK (23 passed, 0 failed, 2 skipped). |
| Humo real aislado | Binario `crates/native-code-gpui/target/native-dev/native-code.exe` con `--dev-data --cwd <temp>` y `NATIVE_CODE_DATA_DIR` temporal: arrancó y permaneció vivo 8 s creando su SQLite y carpetas aisladas; se detuvo solo su PID. No se tocó la app ni los datos del usuario. |

**No ejecutado:** la interacción manual con la ventana real (crear Bots o pulsar
tarjetas con ratón) no se realizó; esa parte queda cubierta por las pruebas GPUI
anteriores, que renderizan y accionan las vistas reales (tarjetas, perfil y
apertura de chat) en ventanas de test aisladas.


## Revamp visual y UX de Settings → Connectors (2026-12-20)

Sobre `dev` (`565213b`) en `nc/native-7757769107275308-1797793570434`, Windows
10/11 x64, Rust 1.100.1, Node 24.22.3. Sin tocar el perfil real del usuario:
todos los tests usan directorios temporales y la verificación visual usó una
instancia aislada con `NATIVE_CODE_DATA_DIR` temporal y un PID propio detenido
al terminar.

**Cambios.**
- **UI (`crates/native-code-gpui/src/settings/pages/connectors.rs`,
  `settings/widgets.rs`, `settings/mod.rs`):** cabecera hero; catálogo con
  búsqueda redondeada en vivo y botón **Add custom** → Settings → MCP; chips y
  secciones por categoría con contador real y **See all ›**; vista previa de 4
  tarjetas por categoría y rejilla responsive 2 columnas / 1 columna medida con
  sonda de layout; tarjetas con logos de marca embebidos o monograma neutro con
  inicial, descripción truncada, CTA **+ Connect** / **✓ Connected** con cuenta
  y backend, estados busy/error, popover por app con Test, Disconnect y backend
  Auto/Direct MCP/Composio, skeleton inicial, vacío por búsqueda, error de
  snapshot con reintento, foco/teclado accesible (Enter/Espacio, roles, aria,
  tooltips) y animaciones con reduced motion (`pulse`/`cx.reduce_motion()`).
- **Composio y detección directa:** botón **Forget key** y estado Validated /
  Validated · N toolkits tras Probar, aviso de Vault con acceso directo a
  Settings → Vault y explicación breve de Auto / Direct MCP / Composio.
- **Core (`crates/native-code-core/src/connectors/service.rs`):**
  `ConnectorsService::forget_composio_key` borra la entrada del Vault y limpia
  la referencia local sin red; tests de idempotencia y Vault bloqueado.
- **Assets y docs:** 34 SVG de marca en
  `crates/native-code-gpui/assets/connectors/` registrados en `assets.rs`;
  [`CONNECTORS.md`](CONNECTORS.md) (nota práctica de `GMAIL_FETCH_EMAILS` con
  `verbose: false`, `include_payload: false` y `max_results` 5–10 para no
  superar el límite de 64 KiB del bridge, y nueva sección de Settings),
  [`ARCHITECTURE.md`](ARCHITECTURE.md) y `CHANGELOG.md`.

**Comprobaciones ejecutadas** (Windows, Rust 1.100.1, Node 24.22.3; comandos
con `--manifest-path crates/native-code-gpui/Cargo.toml`):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --all -- --check` | **OK** (exit 0). |
| Compilación | `cargo check --locked -p native-code-core -p native-code-gpui --all-targets` | **OK** (core + gpui, todos los targets). |
| Clippy estricto | `cargo clippy --locked -p native-code-core -p native-code-gpui --all-targets -- -D warnings` | **OK** (exit 0, sin avisos). |
| Tests core conectores | `cargo test --locked -p native-code-core connectors` | **OK** — 31 passed, 0 failed (incluye `forget_composio_key`: borra Vault y referencia, no deja rastro en `connectors.json`, idempotente y error accionable con Vault bloqueado). |
| Tests unitarios de la página | `cargo test --locked -p native-code-gpui settings::pages::connectors -- --test-threads=1` | **OK** — 6 passed: logos de marca para las 34 apps y fallback desconocido, agrupación en orden de catálogo con contadores reales, categorías futuras al final, búsqueda/filtro por campos y categoría, normalización de categoría y lectura de `toolkits` desde el mensaje de validación. |
| Tests GPUI de Settings | `cargo test --locked -p native-code-gpui settings::layout_tests -- --test-threads=1` | **OK** — 9 passed. 4 de Connectors: toggle/clave/detección/tarjetas y popover de acciones; estados conectado/desconectado, backend y OAuth; agrupación, contadores, chips, See all, filtro en vivo, vacío y limpieza; skeleton inicial, busy/error por tarjeta, error de snapshot con reintento, rejilla 2→1 columnas y Add custom → MCP. |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK** — 6 comprobaciones (84 archivos obligatorios, versión, sin workflows, 240 includes, 532 enlaces Markdown y sin secretos en 699 archivos). |
| Build de desarrollo | `cargo build --locked -p native-code-gpui --bin native-code --profile native-dev` | **OK** — binario del worktree actualizado. |
| Verificación visual aislada | `native-code.exe --dev-data --fixture` con `NATIVE_CODE_DATA_DIR` temporal propio; PID propio detenido y directorio temporal eliminado; perfil real y app del usuario intactos | **OK** — Settings → Connectors mostró la cabecera hero, toggle global, tarjeta de Composio con aviso de Vault/Open Vault y campo enmascarado con Save/Test/Forget, detección directa con GitHub `Ready` (vía `gh auth token` local, sin mostrar secretos) y Google `Not detected` más las tarjetas Auto/Direct MCP/Composio, barra de búsqueda redondeada + Add custom, chips con contadores reales, secciones con contador/See all › y rejilla de 2 columnas con logos de marca renderizados y CTAs + Connect. Capturas locales no versionadas (tema oscuro). No se abrió OAuth ni se ejecutaron acciones reales. |

**No ejecutado / límites.**
- No se ejecutó la suite GPUI completa ni `npm run check` completo; se
  ejecutaron los checks estáticos, los tests dirigidos anteriores y el
  build/UI real aislada.
- No se repitieron llamadas reales a Composio, GitHub ni Gmail en esta pasada:
  la nota de `GMAIL_FETCH_EMAILS` en `CONNECTORS.md` documenta la observación
  de un smoke test real previo; la UI se verificó con `--fixture` y detección
  directa local sin credenciales de Composio.
- La verificación visual real se hizo en tema oscuro; el tema claro usa los
  mismos tokens semánticos y el contraste de las etiquetas verdes propias
  (`ok_ink`) se eligió para AA, pero no se capturó en vivo.

## Actividad de Bots inline y tarjetas de conectores (2026-12-20)

Sobre `dev` (`565213b`) en `nc/native-7319524515934566-1797794617599`, Windows
10/11 x64, Rust 1.100.1, Node 24.22.3. Sin credenciales reales ni perfil real
del usuario: los tests usan ventanas GPUI de prueba y un chat de Bot temporal.
No se tocaron `email/`, `vault/`, `sandbox/`, `provider/`,
`settings/pages/connectors.rs`, `settings/widgets.rs`, `assets.rs` ni
`connectors/service.rs`; no se creó `assets/connectors/`.

**Cambios.**
- **Actividad inline de Bots (`transcript/activity_panel.rs`,
  `transcript.rs`, `monos/mod.rs`, `monos/panels.rs`):** cada turno puede
  abrir/cerrar su propia tarjeta `Body::Activity` inline (ticker de trabajo,
  acción «Show activity» del turno o cabecera de la tarjeta). La cabecera
  `Activity · N steps` muestra estado general y duración; el cuerpo acotado
  (máx. 280 px) con scroll propio hospeda una `TranscriptView::activity` hija
  que reutiliza `phases.rs`/`tools.rs` (incluidas las tarjetas de conectores)
  y se refresca en vivo sin tocar la virtualización del transcript padre. Se
  añadieron estados por paso (running/completed/failed/cancelled), foco,
  Enter/Espacio, ARIA y `Motion`/`Disclosure` respetando `reduce_motion`. Se
  eliminaron `OverviewTab::Activity`, `activity_view`, `mono-activity`,
  `overview_previous`, `activity` y `activity_turn`; quedan Overview, Sessions,
  Habits, Documents, Changes y Browser.
- **Preferencia `show_bot_activity` (`settings/preferences.rs`,
  `settings/pages/chat.rs`, `settings/model.rs`):** default `true`, toggle en
  Settings → Chat → «Bot activity», persistida en `Workspace.preferences` y
  propagada por `Monos::set_preferences` a los transcripts de los Bots. Al
  desactivarla se ocultan botón y panel inline, se cierran los paneles abiertos
  y el ticker sigue indicando trabajo.
- **Tools de conectores premium (`native-code-core/src/tool/connectors.rs`,
  `tool/presentation.rs`, `transcript/tools/connector.rs`,
  `transcript/tools/brands.rs`, `activity.rs`):** resolución de
  `connectors_execute` por `tool_slug` de Composio y de tools MCP directas
  (`mcp__github__*`, `github__*`, `google_workspace_*`) a app/monograma/acento
  y título humano por estado; tarjeta con logo/monograma, spinner/shimmer,
  check/error, duración y detalle colapsable con slug, argumentos y salida
  resumidos/redactados (sin JSON gigante ni secretos); fallback neutral para
  apps desconocidas; resumen de fase `Using/Used <app>`. La tabla de marcas es
  autocontenida y usa solo assets ya existentes.

**Comprobaciones ejecutadas.**

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (exit 0). |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets` | **OK** (core + gpui, todos los targets). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0, sin warnings). |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK** - 6 comprobaciones (incluye 703 archivos escaneados sin secretos). |
| Tests core conectores | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core tool::connectors --lib` | **OK** - 7 passed (Gmail/Slack/GitHub/MCP directo, 4 estados, fallback neutral, redacción/límites y salida JSON gigante). |
| Tests core completos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev` | **1035 passed, 1 failed, 2 ignored** - el fallo (`browser::integration_tests::cli_bridge_drives_the_shared_browser_like_a_provider_turn`, «Invalid browser tool reply») es ajeno y pasa en aislamiento (1 passed). |
| Tests GPUI transcript | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui transcript:: -- --test-threads=1` | **OK** - 160 passed, 0 failed (incluye actividad inline por turno, vivo, preferencia, estados, acción «Show activity», tarjeta de conector, fases y regresiones existentes). |
| Tests GPUI Settings | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui settings:: -- --test-threads=1` | **OK** - 46 passed, 0 failed (37 de `settings::` + 9 de `shell::settings::`; incluye default/toggle/persistencia de `show_bot_activity` y Connectors). |
| Tests GPUI Bots | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui monos::tests:: -- --test-threads=1` | **OK** - 61 passed, 0 failed (incluye propagación de la preferencia al chat del Bot y ausencia de la pestaña Activity en el overview). |
| Tests fase de actividad | `cargo test ... activity::summary_tests` | **OK** - 1 passed (`Using/Used Gmail`). |
| Suite GPUI completa | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- --test-threads=1` | **No completada por tiempo** - el comando se cortó a los 600 s tras 553 pruebas OK; en esa pasada `settings::layout_tests::connectors_page_shows_toggle_key_field_detection_and_app_cards` marcó FAILED (flaky ajeno a estos cambios), pero pasa en la pasada dirigida `settings::` (46/46). |

**No ejecutado / límites.**
- Sin credenciales reales de Composio, GitHub ni Google: no se ejecutaron
  acciones reales contra apps externas; la presentación y redacción se verifican
  con tests unitarios y de UI.
- No se tocó el perfil real ni el Vault del usuario; los paneles se probaron con
  ventanas de test y chats de Bot temporales.

## Conectores (apps conectadas) (2026-12-20)

Sobre `dev` (`f88965c`) en `nc/native-7136910797608742-1797790445857`, Windows
10/11 x64, Rust 1.100.1, Node 24.22.3. Implementación nueva sin tocar el perfil
real del usuario: los tests usan directorios temporales, Vault con passphrase de
fixture, transporte Composio simulado y binarios/entorno falsos; no se usaron
credenciales reales de Composio, GitHub ni Google y no se abrió ningún
navegador.

**Cambios.**
- **Core (`crates/native-code-core/src/connectors/`):** catálogo curado (34
  apps), `ComposioClient` REST v3.1 aislado tras `HttpTransport` (`ureq` real +
  `MockTransport` + test loopback), flujo OAuth `POST /tool_router/session` +
  `POST /tool_router/session/{id}/link`, listado/borrado de connected accounts,
  búsqueda acotada (`GET /tools`) y ejecución (`POST /tools/execute/{slug}` con
  `version: latest`), errores accionables y redacción de la API key. Detección
  directa inyectable: GitHub por entorno o `gh auth token`; Google Workspace
  por `GOOGLE_OAUTH_CLIENT_ID/SECRET`, `GOOGLE_CLIENT_SECRET_PATH` o
  `~/.config/workspace-mcp/client_secret.json` + `uvx`, con ADC/`gcloud`
  informados. `ConnectorsService` global guarda la API key en el Vault
  (`Composio API key`), persiste solo preferencias de backend y resuelve
  fallback Auto/Direct/Composio. Tools `connectors_docs/list/search/execute/
  connect/test/set_backend` con confirmación obligatoria (`confirm: true`) para
  acciones de escritura/envío/borrado y bloqueo de ejecución Composio en apps
  servidas por MCP directo.
- **Bridge e inyección (`connectors_bridge.rs`, `provider.rs`,
  `provider/acp.rs`, `runtime.rs`, `main.rs`):** MCP stdio `connectors-mcp`
  (`native_code_connectors`), CLI `native-code connectors ...`, entorno efímero
  con descriptores directos sin secretos + variables referenciadas, helpers
  Claude (`${VAR}` en `--mcp-config`), Codex (`bearer_token_env_var`/
  `env_vars`) y ACP (HTTP/stdio), `cli_hint` para Pi/Omp/OpenCode. Capacidad
  `Connectors` opt-in en `capabilities.rs` (global/hilo/Bot) y preferencia
  `connectors_enabled`.
- **UI (`settings/pages/connectors.rs`, `settings/model.rs`):** Settings →
  Connectors con interruptor, campo de API key enmascarado y guardado en Vault,
  detección directa, buscador, filtro por categoría, tarjetas con estado y
  backend, selector Auto/Direct MCP/Composio y acciones Conectar/Desconectar/
  Probar; icono `share`; `connectors` añadido a la búsqueda de Settings.
- **Docs:** `docs/CONNECTORS.md` (APIs y fuentes web consultadas, seguridad,
  límites), `ARCHITECTURE.md`, `CHANGELOG.md` y esta sección.

**Comprobaciones ejecutadas** (Windows, Rust 1.100.1, Node 24.22.3):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (exit 0). |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets` | **OK** (core + gpui, todos los targets). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets -- -D warnings` | **OK** (exit 0). |
| Tests core conectores | `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core connectors` | **OK** — 31 passed, 0 failed (catálogo, HTTP mock + loopback, Composio, detección directa con `gh`/`uvx`/`gcloud` falsos, Vault, servicio/fallback, bridge/inyección, tools e integración). |
| Tests capacidades | `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core capabilities` | **OK** — 5 passed, 0 failed (incluye precedencia hilo → Bot → global con `Connectors`). |
| Menú de herramientas del hilo | `cargo test --manifest-path crates/native-code-gpui/Cargo.toml thread_tools` | **OK** — 3 passed, 0 failed (interruptor de Connectors incluido). |
| Tests UI Settings | `cargo test --manifest-path crates/native-code-gpui/Cargo.toml settings::layout_tests` | **OK** — 7 passed, 0 failed (2 nuevos de Connectors: página, toggle, campo clave, detección, tarjetas, filtro, estados, backend y acciones). |
| Suite core completa | `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core` | **1024 passed, 1 failed, 2 ignored** — el fallo (`browser_bridge::tests::capability_routes_tools_and_rejects_wrong_session_or_token`, «expression is required») es ajeno y preexistente; en aislamiento pasa (1 passed). |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK** — 6 comprobaciones (archivos obligatorios, versión, sin workflows, includes, enlaces Markdown y secretos). |
| Verificación visual / arranque aislado | `native-code.exe --dev-data --fixture` con `NATIVE_CODE_DATA_DIR` temporal propio (PID propio, detenido tras 5 s) y después `--dev-data --check-data` | **Parcial** — el proceso arrancó y permaneció vivo 5 s, creó `<data>/connectors`, `<data>/vault`, `<data>/sandbox`, `<data>/browser`, `<data>/computer` y `<data>/email`; `--check-data` salió 0 con 1 sesión de fixture. No se inspeccionó visualmente la página en pantalla; la UI se cubre con los tests GPUI dirigidos. Perfil real no tocado. |

**No ejecutado / límites.**
- Sin credenciales reales de Composio, GitHub ni Google: no se validó el flujo
  OAuth real ni la ejecución real de acciones contra las APIs externas; todo se
  probó con mocks HTTP, loopback y binarios/entorno falsos.
- `workspace-mcp` directo requiere `uvx` y cliente OAuth de Google Cloud; ADC
  solo se detecta e informa.
- La confirmación de acciones destructivas/envío es de dos pasos
  (`CONFIRMATION REQUIRED` → `confirm: true`), no un formulario modal nativo.
- La suite GPUI completa no se ejecutó por tiempo; se ejecutaron los módulos
  dirigidos tocados (Settings y menú de herramientas del hilo).

## F5 — Releases, instalador NSIS y auto-update propio (2026-12-20)

Sobre `dev` (`c81b61c`) en `nc/native-4808703632506515-1797777330782`, Windows
10/11 x64, Rust 1.100.1, Node 24.22.3, NSIS 3.13 (instalado con
`winget install --id NSIS.NSIS --exact` y añadido al `PATH` para la prueba).

**Cambios.**
- **Versión única:** `package.json` es la fuente (`0.2.0`, sincronizado con
  `crates/native-code-gpui/Cargo.toml`, `crates/mobile-link/Cargo.toml` y
  `Cargo.lock` mediante `scripts/version.mjs`; `check-repo` rechaza derivas).
  `build.rs` lee `package.json`, valida contra Cargo y expone
  `NATIVE_CODE_VERSION`.
- **Empaquetado Windows:** `scripts/package-native.mjs` acepta versiones
  estables y preview, renderiza la plantilla NSIS escapando `$`/comillas
  correctamente y ejecuta `makensis`; `scripts/native-installer.nsi` instala por
  usuario en `%LOCALAPPDATA%\Programs\Native Code` con accesos directos,
  desinstalador, registro, actualización con rollback/relanzamiento y
  conservación de datos salvo `/DELETEUSERDATA=1` o confirmación interactiva.
  Metadatos `VERSIONINFO`/icono en el `.exe` y en el instalador; Authenticode
  opcional con `signtool`.
- **Feed y firmas propias:** `scripts/native-update-lib.mjs` (Node cripto
  nativo) y `crates/native-code-core/src/app_update` implementan el feed
  `latest.json` versionado (`schema: 1`, `app_id`, `channel`, `targets` con URL,
  archivo, SHA-256, tamaño y firma) con firma Ed25519/Minisign prehashed sobre
  JSON canónico y firma independiente del instalador. Clave pública incrustada
  con `NATIVE_CODE_UPDATER_PUBKEY`; clave privada fuera del repo
  (`scripts/update-key.mjs`). Se eliminan las claves/feed heredados de Tauri y
  los tests cubren aceptación y rechazo de manipulación de feed, firma, hash,
  tamaño, identidad, canal, esquema, URL y nombre.
- **Updater GPUI:** estados y acciones en Ajustes para todas las fases, aviso
  discreto existente en el pie, comprobación al arrancar/cada 4 h/bajo demanda,
  descarga y verificación en segundo plano, instalación NSIS silenciosa con
  `/UPDATEPID`, marcador «Updated to X» y parser de CHANGELOG con tests nuevos.
- **Release local:** `scripts/release-native.mjs` (`npm run release`) y helpers
  de checksums/notas/gh; `docs/RELEASES.md` y actualizaciones en INSTALL,
  DEVELOPMENT, ARCHITECTURE, LIMITATIONS, ROADMAP, README y CHANGELOG.

**Comprobaciones ejecutadas** (Windows, Rust 1.100.1, `native-dev`):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (exit 0). |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK** (2m 10s con `CARGO_BUILD_JOBS=8`). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0; corregido `type_complexity` en tests). |
| Tests core dirigidos | `cargo test --locked … -p native-code-core --profile native-dev -- app_update` | **OK** — 9 passed, 0 failed (feed/firma/hash/tamaño/identidad/versión + swap/rollback). |
| Tests GPUI dirigidos | `cargo test --locked … -p native-code-gpui --profile native-dev -- --test-threads=1 notifications::updater notifications::app_update::tests` | **OK** — 6 passed, 0 failed (parser CHANGELOG, aviso instalado, estados/acciones, versión, gate). |
| Tests Node nuevos | `node --test scripts/native-update.test.mjs` | **OK** — 9 passed, 0 failed (versiones, sincronía, CHANGELOG, canonicalización, firma/feed/manipulación, metadata, checksums, NSIS, Authenticode, gh args). |
| Higiene + scripts | `node scripts/check.mjs --fast` | **OK** — 23 passed, 2 skipped (pruebas exclusivas de macOS), incluidas derivas de editor/GPUI, versión y `check-repo`. |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK** — 6 comprobaciones. |
| Tests core completos | `cargo test --locked … -p native-code-core --profile native-dev` | **993 passed, 1 failed, 2 ignored** — el fallo (`browser_bridge::tests::capability_routes_tools_and_rejects_wrong_session_or_token`, «expression is required») es ajeno y pasa en aislamiento (1 passed, 0.00 s). |
| Suite GPUI completa | `cargo test --locked … -p native-code-gpui --profile native-dev -- --test-threads=1` | **Parcial** — 735 tests en verde, 0 fallos, antes de detener la ejecución por tiempo (la suite completa tarda ~25 min en este entorno); los módulos tocados quedan cubiertos por los 6 tests dirigidos. |
| Release en seco con clave de prueba | `NATIVE_CODE_UPDATE_SIGNING_KEY=%TEMP%\native-code-test-update-key.json node scripts/release-native.mjs --dry-run` | **OK** — build release + NSIS 3.13 + `SHA256SUMS.txt` + `latest.json` firmado + `RELEASE_NOTES.md`; verificador Rust offline: «Verified signed feed and package NativeCode_0.2.0_x64-setup.exe (Native Code 0.2.0) for windows-x86_64-nsis». Portable `03906338…0bf70ab` (110 304 768 bytes), instalador `cb92a320…cbba274` (24 213 318 bytes tras corregir el chequeo `$1`/`$2` de `.onInit`). El binario `--version` devuelve `Native Code 0.2.0` y PowerShell `VersionInfo` muestra ProductName/FileDescription `Native Code`, FileVersion/ProductVersion `0.2.0`, CompanyName `Native Code`, OriginalFilename `native-code.exe`; el instalador muestra los mismos metadatos y `Get-AuthenticodeSignature` = `NotSigned` (sin certificado configurado). Sin tag ni release publicados. |
| Release en seco sin clave | `npm run release -- --dry-run --skip-build --out-dir %TEMP%\native-code-release-ephemeral` | **OK** — usa clave efímera de prueba, avisa de que no es publicable y verifica feed/instalador con el ejemplo Rust. |
| Instalación silenciosa | `NativeCode_0.2.0_x64-setup.exe /S /D=%TEMP%\Native Code Install Test` | **OK** (exit 0) — `native-code.exe`, `native-install.json`, `Uninstall.exe`, licencias; accesos directos en Inicio y escritorio; registro `DisplayName=Native Code`, `DisplayVersion=0.2.0`, `Publisher=Native Code`, `QuietUninstallString=…\Uninstall.exe /S`, `InstallLocation`; el ejecutable instalado responde `Native Code 0.2.0`. |
| Actualización con espera y relanzamiento | instalador `/S /UPDATEPID=<pid de un proceso de 3 s> /D=…` | **OK** (exit 0) — espera al proceso, intercambia el ejecutable sin dejar `.previous`/`.next`, relanza la app instalada (proceso observado y detenido por la prueba; `Start-Process -Wait` esperó a que terminara el proceso relanzado). |
| Desinstalación silenciosa conserva datos | `Uninstall.exe /S` con marcador de prueba en `%APPDATA%\ai.esagra.nativecode` | **OK** (exit 0) — elimina carpeta de instalación, accesos directos y claves de registro; el marcador de datos sigue presente. |
| Desinstalación con borrado explícito | `Uninstall.exe /S /DELETEUSERDATA=1` | **OK** (exit 0) — elimina el directorio de datos de prueba creado para el test (no existía antes) además de archivos/registro. |

**No ejecutado / límites:** no hay certificado Authenticode real, por lo que la
firma `signtool` solo está cubierta por tests con configuración/runner
simulados y el flujo real queda `NotSigned`; no se ejecutó `gh release create`
ni se creó tag/release (prohibido en esta tarea); no hubo actualización contra
un feed HTTPS publicado real (se verificó el feed firmado offline con el
verificador Rust del cliente y la instalación/actualización NSIS local); no se
probaron paquetes macOS/Linux (puertos futuros). La suite GPUI completa se
detuvo por tiempo tras 735 tests en verde sin fallos; los módulos modificados
pasan sus tests dirigidos.

## Bots — conversación de primera clase y perfil (2026-12-20)

Sobre `main` (`78f169d`) en `nc/native-3158682883181696-…` (el hilo se cortó
por timeout del proveedor; la verificación y el cierre del PR se hicieron a
mano).

**Cambios.**
- **Aterrizar en la conversación** (`monos/mod.rs`): `Monos::open` oculta el
  panel flotante si lo hubiera y abre el chat del workspace; chat de carga /
  error con avatar + nombre, skeletons y «Try again» (`Monos::chat_pending`);
  historial completo tras reiniciar.
- **Dock**: `Shell::dock_send_bot` encola y llama a `Shell::dock_land_bot`
  (trae la ventana al frente y abre la conversación del Bot); `Monos::dock_send`
  ya no abre el flotante.
- **Trabajo del Bot**: `Monos::owns_session` (chat propio, runs de hábitos y
  sesiones lanzadas) saca esas sesiones de `Shell::live_agents`; el estado se
  lee en `bot_state` (dock/tarjeta), no como «1 thread working».
- **Perfil del Bot** (`monos/profile.rs`, `mono-profile`): avatar Bloub con
  estado, nombre y rol editables en vivo, proyectos con quitar, modelo/harness,
  memoria, actividad y acciones; se abre con `mono-profile-button` en la barra
  del chat o desde el menú de la tarjeta y se cierra con `Escape`.
- **Rol** (`Mono.role`, `MAX_ROLE_CHARS = 120`, `monos.create`/`monos.update`,
  `mono_view`): visible en chat, tarjeta del rail y saludo vacío.
- **Chat vacío**: chips de sugerencias por proyectos (`greeting_suggestions`)
  que rellenan y enfocan el composer.

**Comprobaciones ejecutadas** (Windows, `native-dev`):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** |
| Compilación | `cargo check --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK** |
| Clippy estricto | `cargo clippy --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** |
| Core `mono` | `cargo test --locked -p native-code-core --profile native-dev -- mono` | **74/74** |
| GPUI dirigidos | `cargo test --locked -p native-code-gpui --profile native-dev -- monos:: conversation::mono top_dock` | **103/103** |
| Suite GPUI completa | `cargo test --locked -p native-code-gpui --profile native-dev` | **1015 + 3 passed, 0 failed** (169,67 s) |
| Repo | `node scripts/check-repo.mjs` | **OK** |

No se ejecutó `npm run check` completo. Sin capturas nuevas (cambio de
comportamiento cubierto por los tests de UI GPUI); no se lanzó la app con
fixture para prueba visual.

## GenUI — visuales interactivos ampliados (2026-12-20)

Sobre `main` (`7566d3d`) en `nc/native-4601147708568017-…`.

**Cambios.**
- **Catálogo de componentes** (`visual/model.rs`, `sdk.js`, `visuals.rs` y
  `visuals/charts.rs`): `section`, `collapsible`, `markdown`, `sparkline`,
  `scatter`, `timeline`, `flow`, `image` (data URL), `mockup`
  (app/browser/mobile/terminal), `terminal`, `diff`, `checkbox`, `radio` y
  `send`; `table` con `sortable`/`filterable`; `chart` admite `stacked-bar`.
- **Herramientas** (`visual_bridge.rs`): `visual_update` (exige `id`) y
  `visual_remove` (tombstone); `check` devuelve un resumen compacto.
- **Host** (`transcript.rs`, `transcript/visuals.rs`, visuales GPUI): solo se
  renderiza la publicación más reciente de cada `id` (ninguna si hay
  tombstone), reconstruyendo desde la fila más antigua afectada; el estado de
  los controles se guarda por conversación en memoria y se reproduce al
  recrear la vista (`VisualRuntime::replay` devuelve los eventos aplicados y
  solo ese prefijo se reaplica); `VisualSend` llega a la conversación como
  `ResponseRequest::SendText` y se envía como mensaje de seguimiento.
- **Docs**: `docs/VISUALS.md` actualizado (nuevos componentes, actualizar y
  retirar, estado de controles y `visual.send`).

**Comprobaciones ejecutadas** (Windows, Rust 1.100.0):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (exit 0). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0). |
| Tests core de visuales | `cargo test … -p native-code-core --profile native-dev -- visual` | **OK** — 38 passed, 0 failed. |
| Tests GPUI de visuales | `cargo test … -p native-code-gpui --profile native-dev -- visual` | **OK** — 32 passed, 0 failed. |
| Tests GPUI completos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK** — 1009 passed + 3 passed, 0 failed (162,51 s). |

No se ejecutó la suite completa de `native-code-core` en esta pasada ni una
prueba visual de la ventana real del catálogo nuevo.

## Sidebar OpenBot — tarjetas de Bot grandes y «Projects & threads» aparte (2026-12-20)

Sobre `main` (`7566d3d`) en `nc/native-5163387381740477-…`.

**Cambios.**
- **Tarjetas de Bot** (`Monos::rail_card` en `monos/mod.rs`): la fila de 32 px
  con avatar de 16 px pasa a una tarjeta de 60 px con avatar Bloub de 38 px,
  nombre en negrita, línea de contexto (estado, última actividad, proyecto o
  `No activity yet`), tiempo relativo, insignia de no leídos que el hover
  intercambia por la acción de opciones, punto de estado y fila activa con
  superficie destacada.
- **Sección «Projects & threads»** separada y colapsable bajo los Bots
  (`Workspace::sidebar_projects_collapsed`, visible por defecto); buscar
  expande siempre la sección y, con ella colapsada, el stepping de teclado no
  recorre hilos.
- **Consistencia**: el rail clásico conserva sus filas compactas
  (`Monos::rail_row`) y el modo compacto de rail de iconos queda intacto.
- **Test de peek ajustado**: al cruzar al panel, el test aterriza ahora en el
  pie (botón Settings) en lugar de una tarjeta de Bot; una tarjeta abre un
  preview de sesión, que por diseño mantiene el peek abierto.
- Tests nuevos en `shell/unified_nav_tests.rs` y `monos/tests.rs`: tarjetas de
  Bot por encima de proyectos, subtítulo por prioridad y colapso persistente
  de «Projects & threads».

**Comprobaciones ejecutadas** (Windows, Rust 1.100.0):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (exit 0). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0). |
| Tests dirigidos | `cargo test … -p native-code-gpui --profile native-dev -- collapsed_sidebar_peeks`, `shell::unified_nav_tests`, `monos::tests::sidebar_bot_card`, `monos::tests::bot_card_subtitle`, `monos::tests::sidebar_mono_only_marks` | **OK** — 2/2, 10/10, 1/1, 1/1 y 1/1 passed. |
| Tests GPUI completos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK** — 1005 passed + 3 passed, 0 failed (201,45 s). |

No se ejecutó la suite completa de `native-code-core` (la rama no modifica
`native-code-core`) ni una prueba visual de la ventana real.

## Chat — marcador de compactación, ancla del steer y estado de las tools (2026-12-20)

Sobre `main` (`e9ab9b4`) en `nc/chat-ux-fixes`.

**Causas y cambios.**
- **`Idle compaction marker` en el chat**: OMP entrega la compactación en
  reposo como un mensaje `custom` visible (`customType:
  "idle-compaction-marker"`). `provider/pi.rs` lo convertía en
  `Event::Interjection` y `interpreter` lo pintaba como tarjeta `Notice`
  («Idle compaction marker · Shaken [cold] · 243K → 233K tokens»), repitiéndose
  en cada sesión compactada. Ahora `transcript::hidden_marker` lo filtra en el
  proveedor (no genera evento), en `runtime.rs` (no se persiste) y al leer
  transcripts ya guardados en escritorio y móvil.
- **Steer anclado arriba**: al aceptar un steer, `patch_view` trataba cualquier
  prompt nuevo como el inicio de un turno y movía `anchor_turn` a ese prompt,
  clavándolo arriba mientras la respuesta seguía debajo. Ahora un prompt
  unido al turno activo (`joined_turn`, vía `turns`) no sustituye el ancla;
  se lee en su sitio, debajo de lo ya dicho, y se mantiene el seguimiento del
  final.
- **Estado de las tools**: `Body::Phase` lleva `done`/`failed`; la cabecera
  de un grupo muestra `hechos/total` mientras trabaja y un chip `Failed`/`N
  failed` si alguna herramienta falló; cada fila de tool en marcha añade el
  chip `Running` con spinner; y el indicador de streaming nombra la tool en
  curso (`running_tool_label` → p. ej. «Reading file…») en vez de «Working…».
- Tests nuevos/actualizados: `idle_compaction_markers_are_provider_bookkeeping_not_notices`
  (core), caso `idle-compaction-marker` en
  `omp_displayed_custom_messages_become_interjections_and_hidden_ones_are_ignored`,
  `idle_compaction_markers_never_render_as_notices` y
  `steered_prompts_read_in_flow_without_stealing_the_top_anchor` (GPUI).

**Comprobaciones ejecutadas** (Windows, Rust 1.100.0):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (exit 0). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0). |
| Tests core dirigidos | `cargo test … -p native-code-core --profile native-dev -- idle_compaction_markers_are_provider_bookkeeping_not_notices omp_displayed_custom_messages_become_interjections_and_hidden_ones_are_ignored` | **OK** — 2 passed, 0 failed. |
| Tests core completos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev` | 987 passed, 1 failed (`browser::integration_tests::cli_bridge_drives_the_shared_browser_like_a_provider_turn`, «Invalid browser tool reply», fallo intermitente preexistente bajo la suite en paralelo); **en aislamiento pasa** (1 passed en 2,02 s). |
| Tests GPUI completos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK** — 1001 passed + 3 passed, 0 failed (137,78 s). |
| Prueba visual real | `native-code.exe --dev-data --chat-fixture` con `NATIVE_CODE_DATA_DIR` temporal | **OK** — expandido el fold «Worked» y su grupo: cabecera con chip `Failed` y `6 steps`; fila `Search fn simulate_click…` con chip `Running`; sin tarjeta de `idle-compaction-marker`. |

No se ejecutó `npm run check` completo ni una prueba real de un steer contra un
proveedor vivo; el ancla del steer queda cubierta por el test GPUI actualizado.

## Email — fix del deadlock que colgaba la app al seleccionar un mensaje (2026-12-20)

Sobre `main` (`78dd4c1`).

**Causa raíz.** `EmailService::should_auto_show_images` tomaba el `Mutex` del
store y, con el guard vivo, llamaba a `images_allowed_for_message`,
`images_allowed_for_account` e `images_allowed_for_sender`; cada una intenta
bloquear el mismo `Mutex` (`std::sync::Mutex` no es reentrante). La vista
Email invoca `should_auto_show_images` en el hilo de UI al seleccionar un
mensaje (`Email::select` / `fetch_body`), así que pulsar cualquier mensaje
dejaba la ventana colgada (el evento de Windows registró `AppHangB1` sobre
`native-code.exe` a las 10:39:59).

**Cambios.**
- `crates/native-code-core/src/email/service.rs`: `should_auto_show_images`
  lee el resumen y las tres claves de preferencia con un único guard (sin
  llamadas reentrantes). `fetch_remote_images` toma los datos necesarios
  (cuenta, carpeta, UID) bajo el guard y lo suelta antes de `with_session`
  (red). Test nuevo `auto_show_images_reads_preferences_without_deadlocking`
  (antes del fix se quedaba colgado; ahora comprueba mensaje, remitente y
  cuenta).
- `crates/native-code-gpui/src/email/mod.rs`: `select` y `fetch_body` leen
  las preferencias de imágenes y el mensaje dentro de la tarea de fondo, sin
  bloquear el hilo de UI si hay un sync/carga en curso.

**Comprobaciones ejecutadas** (Windows, Rust 1.100.0):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (exit 0). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0). |
| Tests core email | `cargo test … -p native-code-core --profile native-dev -- email::` | **OK** — 62 passed, 0 failed (incluye el test de regresión). |
| Tests GPUI email | `cargo test … -p native-code-gpui --profile native-dev -- email` | **OK** — 1 passed, 0 failed (999 filtered). |

No se ejecutó la suite GPUI completa ni prueba manual de la pantalla; la
causa raíz (re-bloqueo del mutex no reentrante) queda cubierta por el test
unitario de core que antes se colgaba.

## UI/UX OpenBot — fase P4: rediseño del dock superior (2026-12-20)

Sobre `dev` (`ec7b855`, con P1–P3 integradas): el dock superior flotante se
rediseña con la estética OpenBot (dark-first, chrome monocromo, color solo en
los avatares Bloub) manteniendo todo su comportamiento (hot zone de 12 px,
auto-hide con gracia de 350 ms, siempre-encima sin robar foco, parar hilo,
popup de hilo, abrir en app, chat de Bot, bandeja y ajustes).

**Cambios.**
- `crates/native-code-gpui/src/shell/top_dock.rs` (único archivo de código):
  escala OpenBot (ancho máx. 740, radio 28, cabecera 56, filas de hilo 60,
  píldora 460×56), cabecera limpia con titular en lenguaje natural y sublínea
  (`dock_subline`, sin chips LIVE/no-leídos), tarjetas de hilo con tile de 34 px,
  punto de estado pulsante (`dock_working_dot` sobre el reloj `pulse`, fijo
  bajo `reduce_motion`; ámbar fijo si necesita aprobación), chip de tiempo con
  números tabulares y acciones circulares que se iluminan al hover
  (`group_hover` por hilo); rail de Bots con chips de 46 px y avatares Bloub de
  36 px; composer tipo píldora (radio 22, fila TO con avatar de 30 px, botón
  circular de 38 px que es enviar o **stop** mientras el Bot genera, vía el
  nuevo `Shell::dock_stop_bot`); píldora colapsada de 56 px con hasta 4
  mascotas de 34 px; superficie con elevación en capas.
- Tests nuevos en `top_dock.rs`: sublínea de cabecera, coherencia de las
  métricas OpenBot y stop del Bot desde el composer (gpui::test).
- `docs/DOCK_TRAY.md` y `CHANGELOG.md` actualizados.

**Comprobaciones ejecutadas** (Windows, Rust 1.100.1, profile `native-dev`):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --check` | **OK**. |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK** (44 s, caché compartida del repo principal). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0; una primera pasada detectó `clippy::assertions_on_constants` en el test de métricas, corregido pasando los asserts por un helper no-const). |
| Tests dirigidos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- top_dock tray --test-threads=1` | **OK** — 10 passed, 0 failed (8 de `top_dock` —5 previos + 3 nuevos— y 2 de `tray`). |
| Verificación visual real | Binario del worktree (`cargo build --profile native-dev --bin native-code`) lanzado con `NATIVE_CODE_DATA_DIR=<temp> --dev-data --dock-fixture` (base aislada) + capturas reales de la zona superior central con `CopyFromScreen` | **OK** — tres capturas locales (no versionadas, en `%TEMP%\dock-shots`): tarjeta expandida (cabecera «2 threads · 1 Bot working» + sublínea «3 Bots · 1 new reply», dos tarjetas de hilo de 60 px con punto de estado, chip tabular «45s»→«1m 22s» en vivo y tres acciones circulares; rail BOTS con avatares Bloub de 36 px, anillo de selección y badge; composer píldora con fila TO, «Ask Atlas…» y botón circular en modo **stop** porque Atlas trabaja), píldora colapsada de 56 px (marca, «2 working», detalle, 3 mascotas de 34 px y chevron) y re-expansión al clic en la píldora (ida y vuelta verificada con clics reales por `mouse_event`). |

La suite GPUI completa no se ejecutó en esta pasada (varias sesiones
compartían la caché de build de la máquina); los checks dirigidos cubren el
archivo modificado y la bandeja. La expansión de la píldora es el
redimensionado instantáneo de la ventana GPUI (no hay animación de ventana);
las animaciones decorativas (avatares Bloub, punto de trabajo) respetan
`reduce_motion` a través del reloj `pulse`.

## UI/UX OpenBot/MausBot-grade — fase P3: avatares Bloub (2026-12-20)

Sobre `dev` (`fe68f3f`, con P0–P2 integradas): los avatares de Bots pasan a
ser un port nativo de Bloub (6 personajes plush con texturas WebP reales + 14
formas planas vectoriales, 16 expresiones y estados animados).

**Cambios.**
- `crates/native-code-core/src/bloub.rs`: port sin dependencias de la
  matemática de Bloub (formas, perfiles radiales de 64 muestras, morphing,
  expresiones, mirada 3D→2D, estados planos y plush, tinte gris→color,
  resolución de ids heredados y mapeo de estado del Bot). 38 tests unitarios.
- `crates/native-code-gpui/src/monos/avatar.rs` + `bloub_assets.rs` +
  `assets/bloub/` (45 WebP, 3 MB): render nativo (contornos SVG, ojos en
  cápsulas, texturas plush decodificadas y tintadas con `image` + `webp`,
  insignia, dots/Z, animación con `pulse`), selector con vista previa en
  `monos/panels.rs`, `resolve_mascot_id` en `project_appearance.rs` y
  `Mono::normalize`. Retirados `bot_assets.rs`, `assets/bots/`,
  `scripts/bot-avatars/` y `LICENSE-OPEN-BOT-AVATAR-MIT`; `check-repo.mjs`,
  `package.json`, `NOTICE`, `ATTRIBUTION.md` y `BRANDING.md` actualizados
  (nueva licencia `docs/licenses/LICENSE-BLOUB-MIT`).

**Correcciones de la revisión (cierre del hilo tras timeout de Mistral Vibe).**
- Eliminados recursos y generador obsoletos de open-bot-avatar (117 SVG,
  script `npm run bots` y licencia) al quedar sin referencias tras el port.
- Clippy estricto en core/GPUI: `as_chunks_mut::<4>()` en `apply_tint` y en el
  swap BGRA de `avatar.rs`, closure redundante y `?` en `resolve_mascot_id`,
  `*expression` en lugar de `clone()` (Copy).
- `docs/ATTRIBUTION.md` / `NOTICE` / `BRANDING.md` / `ARCHITECTURE.md` y
  `scripts/check-repo.mjs` alineados con Bloub; `check-repo` exige
  `monos/bloub_assets.rs`, `assets/bloub/nexo-body.webp` y `LICENSE-BLOUB-MIT`.

**Comprobaciones ejecutadas** (Windows, Rust 1.100.0):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK**. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0). |
| Tests core dirigidos | `cargo test … -p native-code-core --profile native-dev -- bloub` | **OK** — 38 passed, 0 failed. |
| Tests GPUI dirigidos | `cargo test … -p native-code-gpui --profile native-dev -- bloub avatar mono` | **OK** — 144 passed, 0 failed. |
| Suite GPUI completa (P2 + P3 tras rebase sobre `main`) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK** — 997 passed, 0 failed (+ 3 passed del segundo binario). |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK**. |

No se ejecutó `npm run check` completo ni prueba visual interactiva de la
pantalla; la verificación es por tests de matemática, SVG y assets embebidos.

## UI/UX OpenBot/MausBot-grade — fase P2: delight visual (2026-12-20)

Sobre `dev` (`a6a42c5`, con P0 y P1 integradas): backdrops ambientales
procedurales, escala de texto del chat, temas JSON exportables/importables y
velo configurable para el fondo del chat.

**Cambios.**
- `crates/native-code-core/src/backdrop.rs` + `backdrops.rs` (GPUI): seis
  backdrops deterministas (`None`, `Grain`, `Starfield`, `Halftone`,
  `Topography`, `Mesh`), geometría generada una vez y cacheada por variante,
  seed y tamaño cuantizado (16 entradas, `thread_local`), pintada con el token
  de contenido del tema; override por hilo persistido en la base y elegido en
  Thread tools (`inherit` o una variante); visionado previo en Settings.
- `settings/preferences.rs` + `pages/appearance.rs`: `chat_backdrop`,
  `chat_backdrop_intensity` (0..100), `chat_text_scale` (90..130 en pasos de
  5, normalizado) y `chat_background_dim` (0..100) con sus controles.
- `crates/native-code-core/src/theme_file.rs` + `settings/theme_file.rs` +
  `shell/settings.rs`: tema JSON versionado con validación campo a campo,
  Export/Import por diálogos nativos, rechazo legible sin mutar preferencias
  y round-trip cubierto.
- `transcript/measurements.rs`, `transcript/tasks.rs` y `markdown.rs` aplican
  la escala de texto del chat (solo transcript/contenido).

**Correcciones de la revisión (cierre del hilo tras timeout de Mistral Vibe).**
- Eliminado código muerto (`code_lines_scaled` en `markdown.rs`,
  `mesh_center_alpha` pasa a `#[cfg(test)]` en `backdrops.rs`) que rompía
  Clippy estricto por `dead_code`.
- Clippy estricto: `is_multiple_of` en `theme_file.rs` (core), alias de tipo
  para el mapa de la caché en `backdrops.rs`, `.into()` redundante en
  `settings/theme_file.rs` y literales `Preferences { ..Default::default() }`
  en tres tests en lugar de `Default` + asignaciones.

**Comprobaciones ejecutadas** (Windows, Rust 1.100.0):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK** (tras quitar el código muerto). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0). |
| Tests core dirigidos | `cargo test … -p native-code-core --profile native-dev -- backdrop theme_file` | **OK** — 10 passed, 0 failed. |
| Tests GPUI dirigidos | `cargo test … -p native-code-gpui --profile native-dev -- backdrop chat_delight_tests theme_file` | **OK** — 13 passed, 0 failed. |
| Suite GPUI completa | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK** — 986 passed, 0 failed (+ 3 passed del segundo binario de tests). |

No se ejecutaron `npm run check` completo ni prueba visual interactiva; los
atajos `Ctrl+=/-/0` para la escala de texto no se implementaron en esta fase
(la escala se cambia en Settings → Appearance). No se tocaron backend de
email/vault/sandbox ni la navegación.

## UI/UX OpenBot/MausBot-grade — fase P1: chat premium (2026-12-20)

Sobre `dev` (`5699ddd`, con P0 ya integrada): el chat aplica la fundación visual
a los transcripts clásicos y pule aprobaciones, historial y composer.

**Cambios.**
- `transcript/dates.rs` + `transcript.rs`: la píldora del día (`day-separator`)
  marca cada día nuevo sobre el primer prompt que lo abre en transcripts
  clásicos (antes solo en Mono); documentos no llevan insignias.
- `transcript.rs`: `Body::Phase` lleva el conteo de pasos plegados
  (`steps`) y la cabecera muestra un chip `N steps` solo cuando hay más de
  uno (un paso suelto no muestra conteo); `same_row` compara también `steps`.
- `conversation/approvals.rs`: las tarjetas de aprobación llevan keycap por
  botón (A permitir una vez, S permitir en la sesión, D denegar), toman el
  foco del teclado solo cuando el composer está libre y lo devuelven al
  resolverse; Escape vuelve al composer sin decidir; icono en `status_warn`;
  alturas/radios/espaciados por tokens.
- `conversation.rs` + `send_morph.rs`: feedback de pulsación del botón de envío
  con `tokens::motion::PRESS_SCALE` sobre la superficie pintada.
- `transcript.rs` + `transcript/history.rs`: skeletons al cargar páginas
  antiguas (quietos con reduced-motion y sin capturar el puntero).
- `shell.rs`: la cabecera de pane de un Bot Mono muestra la mascota plush +
  nombre en píldora (`pane_mark`).

**Correcciones de la revisión (cierre del hilo tras timeout de Mistral Vibe).**
- `ink_field.rs::resize`: se garantizan ≥2 celdas por eje; un pane colapsado
  (ancho/alto 0, p.ej. al redimensionar a 300 px) producía `cols = 1` y
  `clamp(0., cols - 1.001)` con máximo negativo → pánico en `sample`.
- Tests actualizados a P1: `follow_tests` mide prompts del mismo día usando un
  prompt inicial que toma la píldora de día; el test del chip de la URL de PR
  suma la altura de la píldora (~68 px); el test nuevo de `phase-steps` parte
  de un `TranscriptView` limpio porque `patch` actualiza en sitio y no trunca.
- Clippy: `.into()` redundante en `debug_selector` de `approvals.rs`.

**Comprobaciones ejecutadas** (Windows, Rust 1.100.0):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK**. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (exit 0). |
| Tests GPUI dirigidos | `cargo test … -p native-code-gpui --profile native-dev -- transcript:: conversation:: approvals send_morph` | **OK** tras corregir los 3 fallos descritos — 252 passed, 0 failed en los módulos filtrados. |
| Suite GPUI completa | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK** — 973 passed, 0 failed (+ 3 passed del segundo binario de tests). |

No se ejecutaron `npm run check` completo, la suite de core (sin cambios en
core) ni captura visual interactiva en esta pasada.

## Rendimiento: turn hub, arranque en caliente y autocompact (2026-12-20)

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK**. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (eliminado código muerto de `test_support.rs`). |
| Tests de autocompact y compactación | `cargo test … -p native-code-core --profile native-dev -- provider::compaction context::` | **OK** — 9 passed. |
| Tests de navegador y bridge | `cargo test … -p native-code-core --profile native-dev -- browser::` | **OK** — 17 passed, incluidos los dos de integración con Edge real. |
| Suite core completa | `cargo test … -p native-code-core --profile native-dev` | **917 passed, 1–2 failed** — fallos intermitentes solo en los tests live-Edge bajo carga paralela (`cli_bridge_drives_the_shared_browser_like_a_provider_turn`, `real_browser_end_to_end_fixture_workflow`), ambos en verde en aislamiento y en el filtro `browser::`; no bloquea la verificación funcional pero queda anotado. |

## Memoria de Bots: estructura e índice FTS5 (2026-12-20)

Memoria local-first con Markdown + metadatos, búsqueda híbrida derivada en
SQLite FTS5, guardas de escritura y tools de memoria ampliadas.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** tras formatear. |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK**. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** (corregidos `collapsible_match`, `manual_range_contains`, y `importance`/`pin` en la validación de `api.rs`). |
| Tests core completos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev` | **OK** — 921 passed, 0 failed, 2 ignored. |
| Tests GPUI dirigidos | `cargo test … -p native-code-gpui --profile native-dev -- monos::` y `memory_actions_carry_metadata_pin_fit_and_ranked_search` | **OK** — 70 passed en el filtro; el test de memoria (validación numérica/booleana) corregido y en verde (1 passed). |

No se reejecutó la suite completa de GPUI en esta pasada tras los ajustes de
validación.

## UI/UX OpenBot/MausBot-grade — fase P0 (2026-12-20)

Fundación visual y personalidades para el chat de Bots en la rama
`nc/native-1111977377332999-1797729807830`, sobre `dev` (7f4da5d, sin avanzar).
Decisión de diseño aprobada: chrome estrictamente monocromo negro/gris/blanco
(la paleta no cambia); el color y la vida se concentran en las mascotas de los
Bots. No se tocó sidebar/rail (otro hilo), ni email, vault o sandbox.

**Cambios.**
- `crates/native-code-gpui/src/tokens.rs` (nuevo): tokens tipados — espaciado
  2–32, radios 4–30 + pill, alturas de control 24/28/32/36/40, escala
  tipográfica 12–24 con line-heights, duraciones 120/160/200/240/300 ms,
  `PRESS_SCALE` 0.97 y easings `cubic-bezier(0.23,1,0.32,1)` /
  `cubic-bezier(0.77,0,0.175,1)` sobre `reveal::bezier`. Las escalas son el
  vocabulario compartido (pasos no adoptados llevan `#[allow(dead_code)]`
  documentado, el mismo patrón que `mobile/mod.rs`); ya se usan en el composer
  (`COMPOSER_RADIUS` = `radius::XL`), la tarjeta de pregunta (`RADIUS` =
  `radius::LG`, `FADE` = `motion::SLOW`) y las primitivas.
- `crates/native-code-gpui/src/primitives.rs` (nuevo): `keycap` estilo MausBot
  (hairline + canto inferior + label semibold), `chip` de rol (usado en el
  countdown de la tarjeta de pregunta), `skeleton` de carga (usado en el
  greeting mono mientras carga el historial) y `working_dots` — tres bolitas
  plush que saltan en secuencia (960 ms, stagger 135 ms) en el color del bot,
  quietas con reduced-motion vía el reloj compartido de `pulse.rs`.
- Mascotas plush procedural (`monos/avatar.rs` + `native-code-core`
  `project_appearance.rs`): seis siluetas orgánicas nuevas (`blob`, `mochi`,
  `bean`, `sprout`, `pebble`, `puff`) generadas como SVG en runtime — contorno
  Catmull-Rom con wobble determinista por kind, panza más clara y cara por
  estado (idle, thinking, working, waiting, blocked con ojos X, done con arcos
  felices) — animadas con el mismo reloj de pulso que los avatares SVG
  (respiración, bounce, tilt, shake, blink) y quietas con reduced-motion.
  `MASCOTS` pasa de 10 a 16; `resolve_mascot` acepta los nuevos nombres;
  `BOT_COLORS` + `bot_color(seed)` dan color vivo determinista por bot como
  fallback cuando el color es 0. Los pickers de avatar (MonoMenu, Settings →
  Bots, Appearance de proyecto) muestran los 16 en filas de 8.
- `questions.rs`: keycaps con letra A–Z en las opciones (antes cuadrado
  numérico); el teclado acepta letras además de los dígitos 1–9; el pie dice
  «Press A–D to choose».
- Composer: placeholder `Message <Bot>` en los chats mono (`render_mono`); el
  composer clásico conserva «Ask, build, @ for references…» ahora como
  `input::SESSION_PLACEHOLDER`.
- `transcript.rs`: los `working_dots` en el color del bot acompañan al ticker
  de actividad en la cabecera de turno mono mientras streamea.

**Tests añadidos.** `tokens::tests` (4: órdenes/rangos, type scale, duraciones,
endpoints y monotonicidad de easings), `primitives::tests` (3: keycaps A–Z,
mapeo de teclas letras+dígitos, hops escalonados y reposo en fase 0),
`monos::avatar::tests` (familia blob = roster core, contornos cerrados
deterministas y distintos entre kinds, una cara por estado), core
`project_appearance::tests` (blobs resuelven y conservan su nombre; colores
deterministas, presets y con croma visible), `questions::tests`
(`letter_keys_choose_their_keycap_option_and_numbers_still_work`) y
`conversation::mono::tests` (`the_mono_composer_addresses_the_bot_by_name`).
Expectativa actualizada: el test del MonoMenu ahora verifica dos filas de ocho
mascots (antes una fila de diez).

**Comprobaciones ejecutadas** (Windows, Rust 1.100.1):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | OK |
| Check | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --profile native-dev` | OK |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | OK (exit 0) |
| Tests core | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev -- project_appearance` | **OK** — 8 passed, 0 failed. |
| Tests GPUI dirigidos | `cargo test ... -p native-code-gpui --profile native-dev -- tokens:: primitives:: monos::avatar questions:: the_mono_composer` | **OK** — 15 passed, 0 failed (ajustado el test de la easing a su valor real ≈0.596 en x=0.5). |
| Suite GPUI completa | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK** — 958 passed, 0 failed (+ 3 passed del segundo binario de tests). |

Prueba visual con instancia aislada/captura: **no ejecutada** en esta sesión
(entorno sin ventana interactiva); queda pendiente para revisión humana.

## Sidebar: rail de iconos + columna Bots/Hilos (2026-12-20)

El layout Focused estrena un rail primario de 52 px con la marca, los destinos
reales como iconos (Bots/Hilos, Search, Inbox, Email, To-dos, Artifacts,
Automations y Settings al pie) y la columna secundaria con búsqueda, botón
**New** y pestañas **All / Unread**, manteniendo la lista unificada de Bots y
proyectos con sus hilos. El layout clásico conserva su rail de proyectos.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK**. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos (corregido `single_match` en `shell/icon_rail.rs`). |
| Tests dirigidos del rail | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- icon_rail` | **OK** — 7 passed, 0 failed. |
| Tests de sidebar/shell relacionados | `cargo test … -- sidebar` y `main_pane_covers_a_fixed_sidebar_with_a_clipped_fade` | **OK** — 50 passed en el filtro y el fallo detectado corregido: la rama redondeada contaba dos veces el ancho del rail (`shell/layout.rs`), el test vuelve a verde (1 passed). |

No se ejecutó la suite completa de GPUI ni prueba visual en esta pasada.

## Email: rendimiento, imágenes, avatares y diseño (2026-12-20)

Optimización a fondo del módulo de Email (`crates/native-code-core/src/email/`
+ `crates/native-code-gpui/src/email/`) en la rama `nc/email-perf-images-avatars-design`.

**Cambios de rendimiento.** Pool de conexiones IMAP en `EmailService`
(`with_session`): la primera operación por cuenta paga TCP+TLS+LOGIN; las
siguientes reutilizan la sesión (verificada con NOOP, reap a los 5 min idle).
`fetch_body`, `set_flags`, `move_message`, `delete_message` y
`download_attachment` pasan por el pool. `account_statuses` batched: 3 queries
totales (cuentas + unread agrupado + meta) en lugar de 3N+1. `get_detail` en
una query JOINada + caché del `RenderDoc` parseado (RefCell acotado a 256
entradas, invalidado en `set_body`/`set_body_doc`/`delete_message`).
`show_remote_images` parcha el doc local con el mapping url→path sin re-leer de
SQLite. Prefetch de avatares al cargar la lista.

**Benchmark** (`email::store::tests::perf_probe_hot_paths`, 5 cuentas × 8
carpetas × 200 mensajes = 8000 filas, `-- --nocapture`):

| Operación | Tiempo |
| --- | --- |
| `account_statuses` (5 cuentas) | 69 µs / llamada |
| `get_detail` primera lectura | 121 µs |
| `get_detail` lectura cacheada | 35 µs (≈3.5× más rápido) |
| `list_messages` página de 50 | 1.2 ms |

**Imágenes.** `cid:` resueltas contra adjuntos inline (antes fallaban: iban a
`remote_images()` pero `download_image` rechazaba el scheme). Data URIs raster
seguros (png/jpeg/gif/webp) decodados a caché; svg y text/html siguen
bloqueados. Preferencia «Mostrar imágenes» persistida en `email_meta` por
mensaje (`show_images:msg:<id>`), por remitente
(`show_images:sender:<account>:<addr>`) y por cuenta (`images_allowed:<account>`),
con `should_auto_show_images` que las combina al abrir. Botones «Show images»,
«Always for this sender» y «Hide images».

**Avatares.** Nuevo `email/avatar.rs`: gravatar (MD5 del email en minúsculas),
favicon de dominio vía Google S2 como fallback, y avatar generado determinista
(iniciales + gris derivado de SHA-256, saturación ≤ 4%). Caché en
`<data>/email/avatar-cache/` keyed por hash MD5 del email. Las fotos remotas
solo se piden cuando la cuenta permite imágenes remotas.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** — sin diferencias. |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK** — 35,08 s. (Nota: el árbol externo `imap-proto 0.10.2` emite un aviso `future-incompat`, no bloqueante.) |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Tests core email | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev -- email` | **OK** — 68 passed, 0 failed (incluye `avatar.rs` y el benchmark `perf_probe_hot_paths`). |
| Tests GPUI dirigidos | `cargo test --locked ... -p native-code-gpui --profile native-dev -- shell::sidebar_list` y `-- email` | **OK** — 11 passed + 1 passed, 0 failed. |
| Suite completa GPUI | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK** — 946 passed, 0 failed (112,71 s) + 3 passed del segundo binario. |

Límites: la verificación de la UI (avatares renderizados, skeletons, botones de
imágenes) es por compilación + tests existentes; no hay capturas nuevas. La
descarga real de gravatar/favicon y de imágenes remotas/cid:/data: no se ejerció
contra red real (los tests usan mocks TCP locales y cachés en `tempdir`).

## Tests preexistentes de GPUI corregidos (2026-12-20)

Se corrigieron los seis fallos deterministas que quedaban documentados en la
sección «Sidebar principal unificado». Uno de ellos destapó un fallo real: la
pestaña **Browser** no se contaba en el ancho de la cabecera
(`right_tab_count`) ni se pintaba en el layout boxy (`classic_corner`), por lo
que no era accesible en ese layout; ahora se incluye en ambos con aserción de
regresión. El séptimo fallo (deadlock de `editor_analysis` bajo carga) era el
interrupt de rquickjs (`WouldBlock`) al agotarse el presupuesto de 1 s por
64 KiB en builds de test; se amplió a 2 s por 64 KiB (tope 30 s) y la suite
completa pasa.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --all-targets --profile native-dev` | **OK**. |
| Clippy estricto (ambos crates) | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Tests corregidos (dirigidos) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- <filtro>` | **OK** — los 6 en verde: `thread_tools_menu…`, `todo_fixture…`, `project_tabs_abbreviate…`, `terminal_dock…`, `multiline_sends…`, `retained_row_measurements…`. |
| Suite completa GPUI | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK** — 946 passed, 0 failed (+ 3 passed del segundo binario de tests), 112 s. |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK** — 5 comprobaciones, 482 enlaces, 676 archivos sin secretos. |
| Checks rápidos | `npm run check:fast` | **OK** — 14 pass, 2 skip (macOS). |

Límites: solo se ejecutaron los checks y tests Rust/Node anteriores; sin
capturas nuevas de la UI. El layout clásico y móvil no cambian; la pestaña
Browser añadida al layout boxy usa el mismo `RightPanel::tabs()` que el
redondeado y el test de anchos ajusta el régimen abreviado a 340 px porque
cuatro pestañas necesitan más sitio.

## Sidebar principal unificado — Bots globales + proyectos e hilos (2026-12-19)

Rediseño de la navegación izquierda del layout Focused
(`crates/native-code-gpui/src/shell/sidebar_list.rs`): sección **Bots** global
de primer nivel (todos los Bots no archivados, sin filtro por proyecto activo,
con avatar, estado, no leídos, acceso directo al chat, colapso persistido y
contador) y sección **Projects** con un grupo colapsable por proyecto que lista
sus propios hilos (recordatorios, carpetas, fijados y fechas) todos visibles a
la vez. El selector de proyecto de la cabecera (botón `#workspace-project` y
`MenuTarget::Header` con Switch worktree / Switch project / Project settings)
desaparece; las acciones de proyecto (nuevo hilo, abrir proyecto, cambiar
worktree, apariencia, tema, fondo, mover, revelar, editor externo,
notificaciones, archivar, borrar) viven en la cabecera de cada grupo
(`MenuTarget::Project { rail: false }`, con `worktree_flyout_for(path)`).
Abrir un hilo de otro proyecto cambia el proyecto activo automáticamente
(`activate_session`). La navegación por teclado (Ctrl+Shift+↑/↓) recorre los
hilos de todos los proyectos en orden de visualización. Detalle en
[`ARCHITECTURE.md`](ARCHITECTURE.md#sidebar-principal-unificado) y tests de
superficie nuevos en `shell/unified_nav_tests.rs`.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Compilación (todos los targets) | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --all-targets --profile native-dev` | **OK** — sin avisos. |
| Clippy estricto (ambos crates) | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos (re-lint forzado con `touch` sobre los archivos modificados). |
| Tests nuevos de navegación unificada | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- --test-threads=1 unified_nav` | **OK** — 8 passed, 0 failed (`shell::unified_nav_tests`): Bots globales tras cambiar de proyecto, colapso/expansión de la sección Bots, grupos de proyecto con sus hilos visibles sin entrar, apertura de hilo de otro proyecto (cambia el activo), colapso por proyecto persistido en el workspace, botón de hilo nuevo por proyecto, menú del grupo con sus acciones y stepping de teclado unificado. |
| Tests dirigidos de sidebar/shell | `cargo test ... -- --test-threads=1 shell::sidebar_list:: shell::session_groups:: shell::classic_surface_tests:: shell::project_rail::` y `shell::tests:: shell::worktrees::` y `monos::tests:: shell::rails::` | **OK** — 44 + 53 passed, 0 failed, más todo `shell::tests` y `shell::worktrees` en verde; incluye los tests reescritos contra el menú de grupo (`project_group_menu_switches_projects_without_a_modal_selector`, `project_appearance_menu_edits_and_background_dialog_persist_per_project`, `project_menu_drops_settings_and_the_sidebar_footer_opens_it`, `project_folder_selection_keeps_subfolder_sessions_and_new_session_cwd`, `sidebar_header_controls_share_the_trailing_alignment`) y los de virtualización (`large_project_only_lays_out_nearby_session_cards`, `sidebar_hover_updates_labels_without_rebuilding_the_chat`). Barridos dirigidos adicionales del agente verificador: sidebar 52/52, session_groups 11/11, worktrees 14/14, monos 77/77. |
| Suite completa de GPUI | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- --test-threads=1` | **939 passed, 7 failed** — los 6 fallos deterministas se reprodujeron idénticos en `main` limpio (9a59b8c), por lo que son **preexistentes**, no de este cambio: `thread_tools_menu` (Email activado por defecto), `todo_fixture` (8 vs 7), `project_tabs` layout a 320px, `terminal_dock` (espera 3 tabs sin Browser), `multiline bubble follow_tests`, `retained_row_measurements` (254 vs 253px). El séptimo (`editor_analysis` parity) es flaky por deadlock bajo carga y **pasó en aislamiento**. |
| `npm run check:fast` | `npm run check:fast` | **OK** — 14 pass, 2 skip (verificación del agente verificador). |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK** — 5 comprobaciones (archivos obligatorios, sin workflows de Actions, includes literales, 481 enlaces locales válidos, sin patrones de secretos). |

**Límites documentados (no simulados):** no hay capturas nuevas de la UI; la
verificación de la navegación nueva es por tests de superficie GPUI
(`VisualTestContext` + selectores de depuración). El layout clásico conserva su
rail de proyectos con picker compacto y su sidebar de sesiones del proyecto
activo (no se rediseñó); la app móvil (`shell/mobile_host.rs`) no cambia y
sigue listando su catálogo con el scope del proyecto activo; la
multiselección contextual del sidebar (`session_menu_ids`) sigue acotada al
proyecto activo; el contador y el punto «en marcha» de cada grupo se calculan
al reconstruir la estructura de la lista (invalidaciones de datos + refresco
por minuto), no en cada frame; los tests de `native-code-core` no se
reejecutaron porque no hay cambios en core; los 6 fallos preexistentes de la
suite completa quedan pendientes de corrección aparte (ver arriba).

## Cliente de correo nativo — Email (2026-12-19)

Cliente IMAP/SMTP completo como sección **Email** del sidebar/rail
(`AppView::Email`), con layout de tres paneles (carpetas y vistas
inteligentes, lista de mensajes, lectura con HTML sanitizado y toggle de
imágenes remotas), compose con borradores y envío solo tras confirmación
explícita, Settings → Email (cuentas, autodetección por dominio, test de
conexión, reglas) y tools de agente que nunca envían correo. Las credenciales
viven en el vault cifrado; la caché local es SQLite. Detalle en
[`EMAIL.md`](EMAIL.md).

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK** — core + GPUI compilan. |
| Clippy estricto (ambos crates) | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Tests de core (dirigidos) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev -- email` | **OK** — 61 passed, 0 failed: autodetección/validación de cuentas, MIME (multipart, charsets, quoted-printable, adjuntos), sanitización HTML, store SQLite, threading, reglas, construcción SMTP y flujo de integración contra servidores IMAP4rev1/SMTP mock TCP locales (login, LIST, FETCH, flags, COPY, APPEND, sync incremental, UIDVALIDITY, envío, tools que nunca envían). |
| Tests de GPUI (superficies) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- classic_surface_tests` | **OK** — 17 passed, 0 failed (incluye `AppView::Email` en rail, tabs y apertura/cierre de superficies). |
| Tests de GPUI (Settings) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- settings` | **OK** — 49 passed, 0 failed (incluye `settings-nav-email` en la navegación de secciones). |
| Test de sidebar (Email) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- sidebar_email_entry` | **OK** — 1 passed: clic en la fila Email abre la vista y `app_view_label() == "Email"`; cerrar vuelve a la sesión. |
| Higiene del repo | `node scripts/check-repo.mjs` | **OK** — 5 comprobaciones, 480 enlaces válidos, 675 archivos sin secretos. |

**Límites documentados (no simulados):** no se probó contra un servidor
IMAP/SMTP real (solo mocks TCP locales); no hay capturas de la vista; la
página Settings → Email y el compose no tienen test de interacción GPUI
automatizado (solo navegación, apertura/cierre y tests de estado del core); la
sincronización es por polling/refresco manual (sin IDLE); sin OAuth2 (requiere
app-password o relay local).

## Vault cifrado nativo (2026-12-19)

Vault por usuario con cifrado real en reposo (AES-256-GCM, nonce único por
escritura, cabecera ligada como AAD), clave maestra envuelta con DPAPI de
Windows o passphrase maestra (PBKDF2-HMAC-SHA256, 600 000 iteraciones),
escritura atómica, zeroización, auto-bloqueo, detección de manipulación,
tools de agente que nunca devuelven valores (`vault_request` con formulario
nativo y handle con TTL; `vault_exec` con inyección y redacción), capacidad
`Vault` opt-in con override hilo → Bot → global, Settings → Vault y modal de
solicitud de secreto. Detalle en [`VAULT.md`](VAULT.md).

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Clippy estricto (ambos crates) | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos (5 lints detectados y corregidos durante la pasada: `large_enum_variant`, `unnecessary_sort_by`, `derivable_impls` ×2 en core y `redundant_closure` en gpui). |
| Suite completa de core | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev` | **OK** — 837 passed, 0 failed, 2 ignored (incluye los 32 tests del vault y los 6 del bridge). |
| Tests del vault (dirigidos) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev vault` | **OK** — 32 passed, 0 failed: round-trip y manipulación de ciphertext/cabecera, nonce único, passphrase incorrecta, **DPAPI real en Windows** (`dpapi_wrap_round_trip` contra `CryptProtectData`/`CryptUnprotectData`), atomicidad y permisos del fichero, ciclo de vida lock/unlock/CRUD, auto-bloqueo por inactividad, flujo de solicitud aprobado/denegado/expirado, redacción de `vault_exec` en modos env y file, aislamiento de handles por sesión, export/import cifrado, generador de contraseñas, cambio de passphrase y **flujo completo de agente sobre el wire loopback real** (socket TCP + token + tramas JSON + crypto en disco en tempdir aislado, con un hilo que simula el formulario). |
| Tests dirigidos de gpui | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev --bin native-code -- --test-threads=1 vault settings:: capability menu_tests` | **OK** — 55 passed, 0 failed (página Settings → Vault, navegación de las 15 secciones incluida la nueva, menú de capacidades del hilo con la switch de Vault y su estado efectivo, overrides por hilo). |
| Check de scripts | `npm run check:fast` | **OK** — higiene del repo (enlaces de docs incluidos), bundles, fork GPUI y tests Node: 14 pass, 0 fail, 2 skip. |
| Humo con binario real y datos aislados | `NATIVE_CODE_DATA_DIR=<temp> target/native-dev/native-code.exe vault docs \| --help \| status \| bogus` y `vault-mcp` con frames JSON-RPC | **OK** — `vault docs` imprime la guía; `--help` el uso; `vault status` sin capability sale con código 1 y error accionable que lista las variables `NATIVE_CODE_VAULT_*` ausentes; `vault bogus` error de tool desconocida; `vault-mcp` responde `initialize` (`serverInfo.name = native_code_vault`) y `tools/list` con las 6 tools. El data dir aislado queda intacto: no hay fallback local fuera de un turno. |

**Límites documentados (no simulados):** no se ejecutó un turno real con un
provider (Claude/Codex/ACP) de extremo a extremo; el flujo de agente está
cubierto por el test end-to-end sobre el wire real con un resolvedor que
simula el formulario nativo. El modal de solicitud (`vault_requests.rs`) y la
página Settings → Vault no tienen test automatizado de interacción GPUI
(verificación por `cargo check` + Clippy + tests de estado de la página); su
comportamiento en vivo queda **pendiente de verificación manual**. No se
tomaron capturas. La redacción de `vault_exec` cubre ocurrencias literales del
valor, no transformaciones (base64, hashes) que el comando haga por su cuenta.

## Tema oscuro monocromo (negro, gris y blanco) (2026-12-19)

El tema `default` (oscuro y claro) pasa a una escala neutra real: superficies
grafito, tinta clara, acento blanco en oscuro y tinta casi negra en claro, sin
acentos cian/azul ni tintes por color de Bot en el chrome. La jerarquía viene
de luminancia, contraste, elevación y tipografía; los colores semánticos
(estado, diff, sintaxis, destructivo) se conservan y las paletas de color
elegidas siguen siendo cromáticas.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev --all-targets -- -D warnings` | **OK** — sin avisos. |
| Tests dirigidos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- theme::` | **OK** — 9 passed, 0 failed (acromaticidad estricta del tema default en oscuro y claro, contraste AA, lienzo grafito neutro, tarjeta de respuesta sobre el lienzo, burbuja de usuario sólida, paridad de chrome Bot vs hilo normal y paletas de color funcionales). |

## Chat premium, lienzo atmosférico y Settings al pie del sidebar (2026-12-19)

Pasada de evolución visual del chat y navegación: lienzo oliva-verde
atmosférico (papel cálido en claro), mensajes de usuario sólidos con tinta AA,
respuestas del asistente como tarjetas continuas, adjuntos como tarjetas
multimedia, composer píldora y shimmer en el estado de streaming; Settings sale
del menú del proyecto y pasa a un botón al pie del sidebar izquierdo.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev --all-targets -- -D warnings` | **OK** — sin avisos. |
| Tests dirigidos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- chat_surface_tests assistant_prose_runs header_menu_drops_settings` | **OK** — 5 passed, 0 failed (contraste AA de la burbuja en ambos temas y acentos, tarjeta de respuesta sobre el lienzo, colores del lienzo oscuro/claro, tarjeta continua de prosa y apertura de Settings desde el pie del sidebar sin entrada en el menú del proyecto). |

## Menú Thread tools solo On/Off (2026-12-19)

El menú de capacidades del composer deja de duplicar los defaults de Bot y
globales: muestra una fila por capacidad (Browser, Computer Use, Cloud
Sandboxes) con un interruptor On/Off para el hilo y el estado efectivo con su
origen. Los popovers altos se limitan a la sala disponible junto a su ancla y
hacen scroll interno.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev --all-targets -- -D warnings` | **OK** — sin avisos. |
| Tests dirigidos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- thread_tools_ tall_cards_cap a_long_menu_fits` | **OK** — 4 passed, 0 failed (menú con un switch por capacidad y estado efectivo, persistencia y refresco al pulsar, menú largo con scroll sobre ancla inferior, capping al espacio junto al ancla). |

## Servidor MCP externo (`native-code mcp serve`) (2026-12-17)

Pasada sobre el servidor MCP externo para clientes de fuera (hilos y Bots). Se
ejecutó la suite completa de core, la suite completa de GPUI, clippy estricto,
fmt y un end-to-end real contra la app arrancada en datos aislados. Guía de uso
en [`MCP.md`](MCP.md).

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --manifest-path crates/native-code-gpui/Cargo.toml --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Suite completa de core | `cargo test --locked -p native-code-core --profile native-dev` | **OK** — 805 passed, 0 failed, 2 ignored. Incluye los 11 tests nuevos de `external_bridge` (auth por token en tiempo constante, rechazo de peticiones sobredimensionadas, `validate`, mapeo tool→acción, máquina de estados de `events.wait`, grant con permisos de propietario y limpieza solo del grant propio, descubrimiento de grant y stack completo MCP→TCP→app) y los 3 de `mono::cards` (helpers compartidos `list_from_rows`/`dismiss_row`). Una pasada anterior mostró 2 fallos flaky de `sandbox::integration_tests::instabox_*` por puertos en paralelo; en repetición y en aislamiento pasan. |
| Tests GPUI nuevos | `cargo test --locked -p native-code-gpui --profile native-dev external_commands` | **OK** — 6/6: listar proyectos/hilos, leer transcript, crear (borrador, reintento idempotente por `requestId`)/enviar (camino de aceptación con provider sintético `fixture`, sin I/O real de CLI)/parar/archivar/borrar un hilo, gestión de Bots dentro de proyectos conocidos (crear idempotente, actualizar, archivar/restaurar, `bots.send` encolado, rechazo de chats de Bot desde las tools de hilos) y errores accionables. |
| Suite completa de GPUI | `cargo test --locked -p native-code-gpui --profile native-dev -- --test-threads=1` | **917 passed, 4 failed** — los 4 fallos (`fixtures::tests::todo_fixture_seeds_every_lane_and_links_a_thread`, `shell::layout::tests::project_tabs_abbreviate_then_become_icons_without_losing_header_controls`, `shell::settings::tests::settings_replace_native_rail_and_tabs_and_return_to_the_same_session`, `shell::terminal_dock::tests::the_new_layout_can_host_the_terminal_as_a_right_panel_tab`) **se reproducen idénticos en la base limpia** (verificado con `git stash` de todos los cambios de esta rama y re-ejecución): son preexistentes en esta máquina, no causados por este cambio. |
| Build | `cargo build --locked --bin native-code --profile native-dev` | **OK** — `target/native-dev/native-code.exe`. |
| E2E real con cliente MCP stdio | App real arrancada con `NATIVE_CODE_DATA_DIR` temporal + `--dev-data` (ventana real en el escritorio); cliente Node que habla JSON-RPC MCP por stdio contra `native-code mcp serve` | **OK — 26/26 checks PASS**: `initialize` (serverInfo `native_code`) → `tools/list` (20 tools) → `projects_list` → `threads_create` en borrador con `requestId` (reintento idempotente devuelve el mismo hilo) → `threads_list` (aparece con `hasDraft`) → `threads_read` → `threads_send` sobre sesión inexistente (error accionable) → `threads_stop` → `threads_archive` → visible con `includeArchived` → `bots_list`/`bots_create` (idempotente) /`bots_read`/`bots_update`/`bots_cards_list`/`bots_diary_read`/`bots_chat` → `bots_archive` (oculto por defecto, visible con `includeArchived`) → `bots_restore` → `worktrees_list` → `threads_delete` (desaparece). Sin tocar los datos del usuario: directorio de datos aislado borrado al terminar. |
| Camino de error sin app abierta | `printf '{initialize}{tools/call threads_list}' \| NATIVE_CODE_DATA_DIR=<vacío> native-code.exe mcp serve` | **OK** — `initialize` responde y `tools/call` devuelve `isError` con «Native Code is not running (no external-access.json found). Open Native Code and try again. Looked in: …», listando las rutas buscadas. |
| CLI | `native-code.exe mcp help` | **OK** — imprime el uso. |
| Limpieza | Proceso de la app aislada terminado por su `processId` propio (nunca por nombre de proceso); directorios temporales borrados | **OK** — no se tocó ningún `native-code.exe` del usuario. |

**Límites documentados (no simulados):**

- `notifyOnComplete` de punta a punta con un turno real **no ejecutado**:
  completarlo exigiría una llamada real al proveedor (gasto y efectos del
  usuario). La máquina de estados de `events.wait` (armado busy/idle,
  transición busy→idle, rearmado) está cubierta por tests core y el mapeo
  `threads_create`→watcher por tests de `tool_action`; el cableado
  app→waiter→notificación MCP queda pendiente de una pasada con proveedor real.
- `bots_send` en el E2E **no ejecutado** por la misma razón (enviaría un turno
  real del Bot); su camino está cubierto por el test GPUI con provider
  sintético `fixture` y `usage_limit`.
- Transporte **HTTP/SSE no implementado**: stdio es el transporte (requisito
  imprescindible cumplido); HTTP queda como trabajo futuro si hace falta.
- El grant file sobrevive a un cierre forzado del proceso (kill no ejecuta
  `Drop`); es inofensivo: el siguiente arranque lo sobrescribe con un token
  nuevo y el descubrimiento falla con error accionable mientras tanto.

## Renombrado Bots, prefijo `nc/` y rediseño de Settings (2026-12-17)

Pasada sobre tres frentes: (1) terminar el renombrado visible «Monos» → «Bots»
(app móvil, ayuda de `native-code app help`, docs; `docs/MONOS.md` pasa a
`docs/BOTS.md`), (2) prefijo por defecto de ramas automáticas `mc/…` → `nc/…`
con compatibilidad de lectura para worktrees legados, y (3) rediseño de
**Settings → Computer Use** (Status/Controls + secciones colapsadas) y
**Settings → Providers** (tarjetas por proveedor con badges de estado), con
tokens semánticos `status_ok/status_warn/status_fail` en `theme.rs` y un
`status_badge` compartido en `settings/widgets.rs` que también adopta Sandbox
Providers. No se tocó la marca «Monocode» (rebranding F0/F1, ADR 0005) ni los
identificadores internos (`monos.*`, `mono-roster`, `<datos>/monos/`).

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Tests core (git + monos) | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev --lib -- git:: mono::` | **OK** — 53/53, incluidos los tests de `git::naming` con los casos nuevos `nc/` y los legados `mc-native-…`/`mc/…`. |
| Tests GPUI (settings, worktree_naming, hub computer) | `cargo test … -p native-code-gpui --profile native-dev --bin native-code -- settings:: worktree_naming hub_tests::settings_computer` | **OK** — 34/34. Incluye `settings_replace_native_rail_and_tabs_and_return_to_the_same_session`, que fallaba **ya en HEAD** (la PR #38 añadió la sección Sandbox sin actualizar la lista de selectores del test); se reparó añadiendo `settings-nav-sandbox`. |
| Tests GPUI (sandbox) | `cargo test … --bin native-code -- sandbox` | **OK** — 7/7, incluido `sandbox_page_lists_every_provider_with_its_connection_form` y los tints de estado migrados a los tokens semánticos. |
| Build | `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml --bin native-code --profile native-dev` | **OK** — binario `crates/native-code-gpui/target/native-dev/native-code.exe`. |
| Renombrado visible | `grep` de control sobre `mobile/src` y literales de `crates/` | **OK** — no queda ninguna cadena visible con «Mono(s)»; los restantes son identificadores, comentarios, fixtures de tests y la marca «Monocode» (fuera de alcance). `node scripts/check-repo.mjs` **OK** — 4/4, incluidos los 287 enlaces Markdown tras el renombrado a `docs/BOTS.md`. |
| UI real (oscuro/claro) | Instancia aislada con `NATIVE_CODE_DATA_DIR` temporal + `--dev-data --cwd` sobre un repo Git de demostración, controlada con las tools Computer Use en modo background-only | **OK** — **Computer Use** muestra la nueva jerarquía (tarjeta **Status** con badge de salud + toggle, **Controls**, overrides por hilo/Bot y secciones avanzadas colapsadas) y **Providers** las tarjetas por proveedor con badge **Available**/**Not installed**, en oscuro y en claro (tema cambiado desde Settings → Appearance). Capturas locales no versionadas; las capturas de la sección Computer Use se retiraron al publicar el repo porque mostraban rutas locales del equipo de verificación. |
| Tests host (vitest) | `npx -y vitest run host/git-worktrees.test.ts` | **No ejecutado** — el worktree no tiene `node_modules` ni el árbol `src/` que importan `host/engine.ts` y `host/providers.ts` (imports colgados heredados del repo original, preexistente). Los regex `/^(mc\|nc)\/[a-z0-9]{8}$/` se verificaron manualmente con `node` (aceptan `nc/12345678` y el legado `mc/12345678`, rechazan el resto). Si el árbol `src/` externo se reintegra, `namedWorktreeBranch` debe emitir también el prefijo `nc/`. |
| Límite de UI | Scroll y atajos de teclado sobre `Zed::Window` en background-only | **No ejecutado** — el driver no entrega rueda ni chords en background sobre ventanas GPUI (limitación ya documentada); para las capturas se redimensionó la ventana aislada por PowerShell (`SetWindowPos`) en lugar de hacer scroll. |
| Limpieza | `Stop-Process` sobre el PID propio de la instancia aislada + borrado del directorio temporal | **OK** — no se tocó ningún proceso `native-code.exe` del usuario (los del checkout principal siguieron vivos). |

## Revisión de Bots (Monos) (2026-12-17)

Pasada sobre el sistema de orquestación, herramientas y UI de los Bots. No se
ejecutó la suite completa `npm run check`; se corrieron checks dirigidos y el
binario se compiló en `native-dev`.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Tests core de Bots | `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev --lib mono -- --test-threads=1` | **OK** — 52/52 (incluye diario, archivo/restore, límites, memoria reciente y contexto). |
| Tests core de app access | `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev --lib app_access -- --test-threads=1` | **OK** — 16/16. |
| Tests GPUI de Bots | `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev --bin native-code monos::tests:: -- --test-threads=1` | **OK** — 52/52, incluidos los tres tests nuevos de `monos.*`/diario/tarjetas, límite de sub-agentes y alcance multi-proyecto. |
| Test UI de Settings | `cargo test ... --bin native-code settings::layout_tests::mono_mascot_is_beside_name_and_sidebar_switch_stays_visible` y `settings::layout_tests::archived_bots_list_in_their_own_settings_group_with_restore` | **OK** — 1/1 y 1/1. |
| Build | `cargo build --manifest-path crates/native-code-gpui/Cargo.toml --bin native-code --profile native-dev` | **OK**. |
| UI real (oscuro/claro) | Instancia aislada con `NATIVE_CODE_DATA_DIR` temporal y `--dev-data`; bot creado desde **New bot**, menú contextual del Bot | **OK** — el menú muestra **Archive bot** en oscuro y claro; al pulsarlo el Bot sale del rail y su pestaña deja de estar activa. Capturas reales locales no versionadas. |
| Límite de UI | Scroll del modal de ajustes del Bot | **No ejecutado en desktop** — el driver en modo background-only no entrega rueda sobre `Zed::Window`; la sección **Tools** y el selector de sub-agentes se verificaron por accesibilidad (AX) y por tests GPUI. |
| Limpieza | Procesos de la instancia aislada terminados por PID propio y directorio temporal borrado | **OK** — no se tocó el proceso `native-code.exe` del usuario. |

## Resultados de Cloud Sandboxes / Instabox (2026-12-17)

Pasada sobre un worktree aislado (desde `main`
`a08d7dd`) con la API real de Instabox y la conexión ya guardada por el usuario
en Settings (la API key no se leyó, mostró ni pidió; el smoke usó una copia
temporal de `providers.json` y se borró al terminar). El template por defecto
del usuario, `sn_ejemplo0000000000000000`, es un snapshot propio: el
adaptador lo envía ahora como `snapshotId` en lugar de `templateId`.

Causa raíz del fallo reportado: el adaptador hacía `POST /v1/machines` sin
`Idempotency-Key` y esperaba una máquina síncrona, pero la API exige la cabecera
en los POST/DELETE que mutan y responde `202` con una `Operation` asíncrona que
hay que sondear en `GET /v1/operations/{id}?wait=25s`. Parar y borrar tenían el
mismo problema (y el borrado exige además `X-Confirm-Delete`). Tampoco
distinguía snapshots (`sn_…`/`im_…`) de plantillas, de modo que el snapshot del
usuario se enviaba como `templateId` y la API respondía `unknown template`.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Tests de sandbox (núcleo) | `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --lib sandbox -- --test-threads=1` | **OK** — 47/47. Incluye los nuevos mocks de Instabox: `Idempotency-Key` distinta por acción en crear/parar/borrar, `X-Confirm-Delete`, creación `202` con polling `op_create` (running→succeeded + `GET` de la máquina), fallo de operación `no_capacity`, paginación `nextCursor`, snapshot `sn_…` como `snapshotId` y error de plantilla con lista de `GET /v1/templates`. |
| Tests de sandbox (UI) | `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- sandbox --test-threads=1` | **OK** — 7/7, incluido `conversation::menu_tests::sandbox_offer_follows_connected_and_enabled_providers` (el selector Environment refleja proveedores conectados/desconectados sin reabrir el hilo) y el test de asociación de sandbox al hilo. |
| Build | `cargo build --manifest-path crates/native-code-gpui/Cargo.toml --bin native-code --profile native-dev` | **OK** — binario `crates/native-code-gpui/target/native-dev/native-code.exe`. |
| Smoke real: crear | CLI `sandbox create --json '{"provider":"instabox","name":"native-code-smoke"}'` (sin `template`: usa el snapshot guardado en Settings) | **OK** — salida exacta: `{"created":{"provider":"instabox","id":"m_ejemplo00000000000000000","state":"running","name":"native-code-smoke","template":"agent-browser","size":"4 vCPU · 8 GiB"}}`. Un único sandbox creado, desde el snapshot `sn_ejemplo0000000000000000` (el `template` devuelto por la API es la plantilla base del snapshot). |
| Smoke real: listar | `sandbox list --json '{}'` | **OK** — `{"count":1,"sandboxes":[{"provider":"instabox","id":"m_ejemplo00000000000000000","state":"running","name":"native-code-smoke","template":"agent-browser","size":"4 vCPU · 8 GiB"}]}` (antes de crear: `count: 0`). |
| Smoke real: estado | `sandbox status --json '{"provider":"instabox","id":"m_ejemplo00000000000000000"}'` | **OK** — `{"sandbox":{"provider":"instabox","id":"m_ejemplo00000000000000000","state":"running","name":"native-code-smoke","template":"agent-browser","size":"4 vCPU · 8 GiB"}}`. |
| Smoke real: exec | `sandbox exec --json '{"provider":"instabox","id":"m_ejemplo00000000000000000","command":"echo native-code-smoke && uname -a"}'` | **OK** — `{"provider":"instabox","id":"m_ejemplo00000000000000000","exit":0,"stdout":"native-code-smoke\nLinux instabox-native-code-smoke 6.18.60-instabox #1 SMP PREEMPT_DYNAMIC 2026-10-30 00:00:00 UTC x86_64 GNU/Linux\n","stderr":"","truncated":false}`. |
| Smoke real: subir | `sandbox upload --json '{"provider":"instabox","id":"m_ejemplo00000000000000000","path":"/data/home/native-code-smoke.txt","content":"hola desde Native Code\n"}'` | **OK** — `{"provider":"instabox","id":"m_ejemplo00000000000000000","path":"/data/home/native-code-smoke.txt","bytes":23}`. |
| Smoke real: descargar | `sandbox download --json '{"provider":"instabox","id":"m_ejemplo00000000000000000","path":"/data/home/native-code-smoke.txt"}'` | **OK** — `{"provider":"instabox","id":"m_ejemplo00000000000000000","path":"/data/home/native-code-smoke.txt","bytes":23,"truncated":false,"content":"hola desde Native Code\n"}`. |
| Smoke real: parar | `sandbox stop --json '{"provider":"instabox","id":"m_ejemplo00000000000000000"}'` y después `status` | **OK** — `{"stopped":{"provider":"instabox","id":"m_ejemplo00000000000000000","state":"stopped","name":"native-code-smoke","template":"agent-browser","size":"4 vCPU · 8 GiB"}}`; `status` confirma `"state":"stopped"`. |
| Smoke real: borrar | `sandbox delete --json '{"provider":"instabox","id":"m_ejemplo00000000000000000"}'` y `list` posterior | **OK** — `{"provider":"instabox","id":"m_ejemplo00000000000000000","deleted":true,"note":"The sandbox and its disk were removed at the provider."}`; `list` devuelve `{"count":0,"sandboxes":[],"next":"No sandboxes yet: sandbox_create needs a connected provider."}`. |
| Plantilla inválida | CLI `sandbox create --json '{"provider":"instabox","template":"unknown-template"}'` tras borrar el sandbox | **OK** — rechazado sin crear nada (`exit=1`): `Instabox (400): unknown template "unknown-template"; templates your plan can create from: agent-browser, android, ci, omarchy (GET /v1/templates lists every template this server offers) Creatable templates on this server: agent-browser, android, base, ci, dev, gpu, gpu-inference, gpu-metal, gpu-metal-inference, herdr, macos, mini, minimal, omarchy, orca, t3, universal, windows. Change Default template in Settings -> Sandbox Providers, or pass template.` El `list` posterior sigue en `count: 0`. |
| CLI sin capability de turno | binario del worktree con `NATIVE_CODE_DATA_DIR=<tmp>` y `NATIVE_CODE_SANDBOX_*` sin definir | **OK** — `sandbox providers/list/create/status/exec/upload/download/stop/delete` funcionan desde terminal leyendo la copia temporal de `providers.json`; nunca se imprimió la API key. |
| Limpieza | `sandbox delete` + `list` vacío + borrado de `$TEMP/nc-sandbox-smoke` y ficheros temporales de la API | **OK** — sin sandbox de prueba en Instabox y sin copias de `providers.json` en temporales; no se tocó el proceso `native-code.exe` del usuario ni se cerró ningún hilo. |

Notas de la pasada: el smoke real corrió con el binario `native-dev` del
worktree; el `list` vacío y el error de plantilla inválida se repitieron con el
binario reconstruido tras el último cambio (redacción del hint y helper del
selector Environment). No se ejecutó la suite completa `npm run check` ni se
reabrió la UI para capturas nuevas; la visibilidad del selector Environment se
cubrió con el test dirigido de GPUI. No se creó más de un sandbox y el creado
quedó borrado.

## Retirada de proveedores no validados (2026-12-17)

Tras el smoke real de Instabox se retiraron **Boat, Agent37, E2B, Daytona y
Runloop**: no hay cuentas con las que probar sus APIs reales y sus adaptadores
eran deuda sin validar. `ProviderId::ALL` queda en Instabox; esos proveedores ya
no aparecen en Settings ni en las tools. Las entradas antiguas de otros
proveedores en `providers.json` se ignoran y se conservan sin tocar.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all` | **OK**. |
| Clippy estricto | `cargo clippy --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Tests de sandbox (núcleo) | `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --lib sandbox -- --test-threads=1` | **OK** — 37/37 (solo Instabox; se eliminaron los mocks de los cinco proveedores retirados y se añadió `legacy_provider_entries_are_ignored_but_preserved`). |
| Tests de sandbox (UI) | `cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- sandbox --test-threads=1` | **OK** — 7/7, incluidos los tests del selector Environment y la página con el formulario de Instabox. |
| Check rápido | `npm run check:fast` | **OK** — 14 pasados, 2 omitidos (macOS), 0 fallos. |
| Docs | `docs/SANDBOXES.md`, `ARCHITECTURE.md` y `CHANGELOG.md` | Actualizados a Instabox como único proveedor soportado y con cómo añadir futuros proveedores validados. |

No se ejecutó la suite completa `npm run check` ni el build release. La UI no
se volvió a capturar (la página queda con una sola tarjeta de proveedor); el
binomio página/selector se cubrió con tests dirigidos de GPUI.

## Resultados de Sandbox Providers (2026-12-17) — pasada histórica

Pasada anterior a la retirada de los cinco proveedores no validados. Se conserva
como registro histórico. Pasada sobre `mc/native-5322987193978130-1797489652540`
(desde `main`
`7bd2029`): núcleo `sandbox/`, puente MCP/CLI, capacidad por hilo/Bot y página
**Settings → Sandbox Providers**. Sin credenciales de proveedor en la máquina,
no se contactó ninguna API real ni se gastó cuota: los adaptadores se prueban
contra un servidor HTTP local que reproduce las respuestas documentadas.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Tests de core | `cargo test -p native-code-core --lib -- --test-threads=4` | **OK** — 793 pasados, 0 fallos, 2 ignorados (129 s). Con el paralelismo por defecto y la máquina muy cargada falló un test sensible al tiempo por ejecución (`browser::…fixture_workflow` y `sandbox::…daytona_toolbox…`); ambos pasan en aislamiento y el subconjunto `sandbox` pasó 43/43 en tres ejecuciones seguidas. |
| Tests de sandbox (núcleo) | `cargo test -p native-code-core --lib sandbox` | **OK** — 43/43: registro, configuración atómica `0600`, adaptadores de los seis proveedores, herramientas, `Binding` del hilo, `id` por defecto en el puente y mock HTTP (auth, cuerpos, 401 redactado, Connect de E2B, toolbox de Daytona, UUIDv7 y polling de Runloop). |
| Tests de UI | `cargo test -p native-code-gpui --profile native-dev sandbox` | **OK** — 6/6: búsqueda de la sección, ciclo de vida (`watch_sandbox`/`leave_sandbox`), layout de la página con los seis proveedores y sus formularios, capacidad global y el selector Environment (visibilidad, menú, asociación y vuelta a Local). |
| Build | `cargo build --bin native-code --profile native-dev` | **OK** — binario actualizado tras el último cambio de UI. |
| Check rápido | `npm run check:fast` | **OK** — higiene/scripts: 14 pasados, 2 omitidos (macOS), 0 fallos. |
| Instancia aislada + capturas | `NATIVE_CODE_DATA_DIR=<tmp> native-code --dev-data --cwd <repo>`, `Ctrl+,`, clic real en la fila **Sandbox Providers**, tema cambiado desde **Appearance** | **OK** — la página pinta cabecera única, estado vacío, los seis proveedores con monograma, badge «Not connected», formulario de conexión y botones **Docs**/**Connect**; sin botones vacíos ni cabeceras duplicadas. Capturas guardadas en `docs/screenshots/sandbox-dark.png` y `sandbox-light.png` (1280×900). |
| Selector Environment (composer) | instancia aislada con `providers.json` apuntando a un mock local de Boat + clics reales en la pill y en el menú | **OK** — la pill aparece junto a Access con «Local»; el menú lista **Local default** (marcado), **Cloud sandboxes** y las dos máquinas del mock con su estado, más **Refresh sandboxes**; al elegir `Boat · api-debug` la pill pasa a `Boat · bx_api01` y la elección se guarda en los ajustes del hilo (`agent:{id}`); al reabrir la app la asociación sigue ahí. |
| Capturas del selector | `docs/screenshots/sandbox-environment-dark.png` y `sandbox-environment-light.png` | **OK** — menú abierto en oscuro (Local default) y en claro (sandbox asociado, marcado a la derecha). |
| Limpieza | proceso de captura terminado por PID, mock local y directorios temporales eliminados | **OK** — sin instancias de prueba abiertas; no se tocaron las instancias ajenas del escritorio. |

Notas de la pasada: las capturas muestran el estado sin conexión (no había
claves); la validación de conexión se comprobó en los tests contra el mock, no
contra proveedores reales. Los errores de red y de autenticación se verificaron
con respuestas simuladas 401/404/500. No se ejecutó la suite completa
`npm run check` ni el build release.

## Resultados de foco, auto-hide y bandeja del dock (2026-12-17)

Pasada sobre `feat/dock-focus-idle` (desde `dev`/`main` `c3dbc58`, tras PR #35):
pérdida de foco, auto-hide idle real, marco negro y bandeja. Verificación real
en Windows 11 x64 con instancias aisladas (`NATIVE_CODE_DATA_DIR=<tmp>
--dev-data --dock-fixture` o datos fixture sin el flag para auto-hide con Bots),
`EnumWindows`/`GetWindowLongPtr`/`GetWindowRect`/`GetForegroundWindow`,
capturas de escritorio sobre un fondo sólido `#dbe4ee` y clics/teclado reales.
No se enviaron mensajes reales a proveedores ni se tocaron datos del usuario.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias; también `rustfmt --edition 2024 --check` sobre los archivos tocados del fork. |
| Fork GPUI | `node scripts/gpui-fork/check.mjs` y `node scripts/gpui-fork/sync.mjs verify` | **OK** — 8 fuentes y 194 archivos coinciden con `local.lock.json`; upstream 0.3.9 + 5 parches reproducen `vendor/` (parches nuevos de `gpui-pre/src/window.rs` y `gpui-pre-windows/src/{window,events}.rs`). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Tests dirigidos | `cargo test --locked ... -p native-code-gpui --profile native-dev -- <filtro> --test-threads=1` | **OK** — `top_dock` 5/5, `thread_popup` 3/3, `dock_bot_unread` 1/1, `floating_chat_opens` 1/1, `tray::tests` 2/2. |
| Build y check rápido | `cargo build --locked ... --bin native-code --profile native-dev` y `npm run check:fast` | **OK** — binario actualizado; higiene/scripts 14 correctos, 2 omitidos (macOS), 0 fallos. |
| Reproducción del fallo (antes) | build de `main` (`c3dbc58`) aislado + `GetWindowLongPtr`/`GetForegroundWindow` + hover real | **Reproducido** — el dock (`640×12`, `style=0x94000000`, `exstyle=0x00200088`, sin `WS_EX_NOACTIVATE`) era la ventana foreground al arrancar; al entrar el cursor en la zona de 12 px crecía a `640×90` y robaba el foreground a la ventana principal. Causa: `WindowsWindow::resize` llamaba a `SetWindowPos(..., SWP_NOMOVE)` sin `SWP_NOACTIVATE`/`SWP_NOZORDER`, y `WM_MOUSELEAVE` no emitía `MouseExited` (el `on_hover(false)` nunca llegaba). |
| Arranque tras el arreglo | instancia idle aislada + `EnumWindows`/`GetWindowLongPtr`/`GetForegroundWindow` | **OK** — dock `rect=640,8,1280,20` (640×12, cliente=ventana), `style=0x94000000` (`WS_POPUP`, sin `WS_CAPTION`), `exstyle=0x08200088` (`WS_EX_NOACTIVATE`, `WS_EX_TOPMOST`, `WS_EX_TOOLWINDOW`, `WS_EX_NOREDIRECTIONBITMAP`); `GetForegroundWindow` = ventana principal. |
| Zona oculta sin píxeles ni marco | captura de escritorio sobre fondo `#dbe4ee` + dock elevado temporalmente para la captura | **OK** — los 7680 píxeles del rect `640,8..1280,20` son exactamente `(219,228,238)` (1 color); no se pinta nada ni hay banda/recuadro. |
| Auto-hide con reloj | script de un proceso con `SetCursorPos` + muestreo de `GetWindowRect` cada ~50 ms | **OK** — idle 12 px → hover 640×256 en ≤6 ms, estable 950 ms con foreground en la app principal; al salir permanece 640×256 durante ~350–370 ms y baja una sola vez a 640×12 (sin alturas intermedias ni parpadeo). Reentrada a los ~120 ms cancela el ocultado: sigue en 640×256 durante 660 ms y, al salir de nuevo, oculta a los ~350–370 ms. `GetForegroundWindow` permanece en la app principal todo el ciclo. |
| Clics no-composer no roban foco | fixture expandido (`640×322`) + clics reales en colapsar (1254,40) y píldora (960,30) | **OK** — colapsar deja la píldora `640×46` y el foreground sigue en la ventana principal; clic en la píldora vuelve a `640×322` y el foreground sigue en la principal. |
| Composer enfoca y escribe | clic real en el composer del dock + `SendKeys("Hola equipo")` + captura | **OK** — `GetForegroundWindow` pasa a la ventana del dock; el texto aparece en el campo, con borde/glow de foco y botón de envío activo. |
| Auto-hide con composer enfocado y cambio a la app | instancia idle con Bots y `top_dock_autohide=true` + hover → clic composer → teclado → cursor fuera → clic en la app | **OK** — con el composer enfocado el dock sigue en `640×256` aunque el cursor esté fuera (0,9 s). Al hacer clic en la app principal: foreground = principal, dock pasa a `640×12` y sigue en `640×12`/foreground principal 1,5 s después (sin bucle de reactivación). |
| Colapsar con composer enfocado | hover `640×256` → clic composer (foreground dock) → clic colapsar → cursor fuera 1,3 s | **OK** — píldora `640×46` durante hover; al salir, dock `640×12` y `GetForegroundWindow` vuelve a la ventana principal (el foco no se queda en la ventana oculta). Expandir la píldora después deja el foreground en la principal. |
| Settings sincroniza la ventana | Settings → General, toggle «Hide the dock when idle» con clics reales | **OK** — idle: OFF revela el dock `640×256`, ON lo oculta a `640×12`; con trabajo activo (fixture) y autohide activado en Settings, el dock permanece en `640×322` con el cursor lejos 1,5 s y el foreground en la principal. |
| Popup de hilo | fixture + clic en `maximize-2` + captura + clics de foco + cerrar | **OK** — ventana única `614×687` (cliente 600×680), `style=0x94040000` (`WS_POPUP`, `WS_THICKFRAME`), foreground = popup; sin banda negra (esquinas sobre fondo claro); clic en principal → foreground principal; clic en composer del popup → foreground popup; cerrar → ventana eliminada y foreground en la principal. |
| Chat flotante de Bot | clic en **Open chat** + `EnumWindows` + clics de foco | **OK** — ventana `534×647` (cliente 520×640) a la derecha, foreground = chat; clic en principal → foreground principal; clic en composer del chat → foreground chat; clic en principal → foreground principal. |
| Bandeja: clic izquierdo | `WM_TRAY` + `WM_LBUTTONUP` dos veces, incluida la restauración con otra app en foreground | **OK** — primer clic oculta la principal (el foreground pasa a otra ventana visible, no al dock ni a la bandeja oculta); segundo clic la muestra y `GetForegroundWindow` = ventana principal incluso si otra app tenía el foreground (`tray::show` llama a `ShowWindow`, toma el foreground con `AttachThreadInput` y activa la ventana). |
| Bandeja: menú y restauración de foco | `WM_TRAY` + `WM_RBUTTONUP`, `SendKeys("{ESC}")` | **OK** — menú `#32768` visible con la ventana oculta de bandeja como owner foreground durante el menú; tras ESC el foreground vuelve a la ventana que lo tenía (principal), nunca queda en `NativeCode::Tray`. |
| Bandeja: menú con otra app en foreground | formulario de fondo (otra app) en foreground + `WM_RBUTTONUP` + ESC | **OK** — el menú abre igualmente (`AttachThreadInput` + `SetForegroundWindow`); tras ESC el foreground vuelve a la otra app. |
| Bandeja: sin menú duplicado | `WM_RBUTTONUP` + `WM_CONTEXTMENU` seguidos + ESC | **OK** — 1 menú mientras está abierto; 0 menús 0,9 s después de ESC. |
| Bandeja: mostrar desde el menú | principal oculta, otra app en foreground, menú + `Up`/`Up`/`Enter` sobre «Show Native Code» | **OK** — la principal pasa a visible y a foreground con foco de teclado; menú cerrado. |
| Bandeja: salir desde el menú | menú + `Up`/`Enter` sobre «Quit Native Code» | **OK** — el proceso termina y no quedan ventanas ni icono de prueba. |
| Capturas nuevas | `docs/screenshots/dock-idle-hover-dark.png` (640×256) y `docs/screenshots/dock-focus-dark.png` (640×322) | **OK** — capturas reales sobre fondo claro sólido; dock idle revelado por hover y dock expandido con hilos/Bots, sin marco negro. |
| Limpieza | proceso de prueba terminado, ventana de fondo cerrada, cursor restaurado | **OK** — sin instancias de prueba abiertas; solo quedan las instancias preexistentes ajenas a esta pasada (no se tocaron). |

Notas de la pasada: el escritorio compartido tenía otra instancia de otro
worktree con su propio dock topmost en la misma zona superior central; para las
capturas de píxeles se usó una ventana de fondo sólida y se elevó temporalmente
el dock de la instancia aislada solo durante la captura (sin activarlo). No se
ejecutó la suite completa `npm run check` (~15–19 min) ni el build release; se
cubrieron formato, fork GPUI, Clippy estricto, tests dirigidos, build
`native-dev`, `check:fast` y la verificación real arriba.

## Resultados de Dock superior, popups y Bots (2026-12-17)

Pasada sobre `feat/dock-polish-popups` (marco negro, popup de hilo, composer y
conversación de Bots):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Fork GPUI | `node scripts/gpui-fork/check.mjs` | **OK** — 8 fuentes y 194 archivos de vendor coinciden con `local.lock.json` (parche nuevo de `window.rs` para `WindowKind::PopUp`). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Tests dirigidos | `cargo test ... --profile native-dev -- top_dock`, `thread_popup`, `dock_bot_unread`, `floating_chat_opens`, `tray::tests` | **OK** — `top_dock` 5/5, `thread_popup` 3/3, `dock_bot_unread` 1/1, `floating_chat_opens` 1/1, `tray` 2/2. |
| Build | `cargo build ... -p native-code-gpui --bin native-code --profile native-dev` | **OK**. |
| Marco negro (antes) | build `f47c257` + `EnumWindows` + `PrintWindow` | **Reproducido** — la ventana del dock tenía `style=0x14C00000` (`WS_CAPTION`), rect exterior 656×258 y cliente 640×250: el marco no cliente de 8 px se pintaba negro alrededor de la tarjeta. Causa: `WindowKind::PopUp` se creaba con estilo `0` en `gpui-pre-windows`, que Windows interpreta como ventana solapada. |
| Marco negro (después) | instancia aislada `NATIVE_CODE_DATA_DIR=<tmp> --dev-data --dock-fixture` + `EnumWindows`/`GetClientRect` + captura de escritorio sobre fondo claro | **OK** — dock `rect=640,8,1280,330` (640×322), `style=0x94000000` (`WS_POPUP|WS_VISIBLE|WS_CLIPSIBLINGS`, sin `WS_CAPTION`), cliente 640×322 == ventana; esquinas redondeadas y alrededores transparentes sobre fondo `#dbe4ee`, sin banda ni marco negro. La tarjeta mide su contenido con `on_children_prepainted` y la ventana lo sigue (322 px reales). |
| Píldora | clic en colapsar + captura de escritorio | **OK** — ventana 640×46 con píldora de 420×46 centrada, fondo transparente sin marco; texto «2 working · 1 Bot working · 3 bots» sin truncar. |
| Composer | foco + texto `Hola equipo` + captura | **OK** — borde/glow de foco, placeholder `Ask Atlas…`, fila `TO` con avatar/estado/`1 new` y **Open chat**, botón de envío en acento al haber texto. |
| Popup de hilo | clic en `maximize-2` de una fila + `EnumWindows` + `MoveWindow` + captura | **OK** — ventana única 614×687 (`style=0x94040000`, `WS_POPUP|WS_THICKFRAME`), cliente 600×680; movida/redimensionada a `480,400,780,640` y capturada con la conversación real (transcript, estado `Working · 3m 36s`, stop, abrir en workspace, cerrar y composer). El botón de abrir en workspace cerró el popup y trajo la ventana principal; el de cerrar eliminó la ventana y la entrada (cubierto también por `thread_popup` tests). |
| Conversación de Bot | **Open chat** en el dock + `EnumWindows` + `MoveWindow` + captura | **OK** — ventana 534×647 (`style=0x94040000`) con rail de Bots, cabecera `Atlas · Working`, mensajes usuario/asistente, estado y composer/stop; movida/redimensionada a `1340,200,560,700`. El badge `1` del dock desapareció tras abrirla (`mark_seen`); un segundo clic en **Open chat** no duplicó la ventana. |
| Tema claro | preferencia `theme=light` en la BD aislada + captura | **OK** — dock 640×322 y chat de Bot en claro, con contraste y transparencia correctos sobre fondo oscuro `#202632`. |
| Zona oculta / auto-hide | instancia aislada sin fixture + `EnumWindows` | **OK** — dock en reposo 640×12 (`WS_POPUP`, `640,8,1280,20`) como zona invisible; la transición hover/idle está cubierta por `an_idle_autohidden_dock_wakes_on_hover_or_focus` (no se movió el puntero real para no interrumpir el escritorio del usuario). |
| Capturas | `docs/screenshots/dock-dark.png`, `dock-light.png`, `dock-pill-dark.png`, `dock-composer-dark.png`, `thread-popup-dark.png`, `bot-chat-dark.png`, `bot-chat-light.png` | **OK** — capturas reales de escritorio con instancia aislada; fondo claro/oscuro para demostrar la transparencia. |

Notas de la pasada: las capturas se tomaron con una ventana de fondo lisa y la
instancia aislada; no se enviaron mensajes reales a proveedores (el fixture
`--dock-fixture` siembra dos hilos en marcha, tres Bots y la conversación de
Atlas con respuesta sin leer). No se ejecutó la suite completa.

## Resultados de Dock superior y bandeja (2026-12-17)

Pasada sobre `feat/top-dock-tray` (dock como ventana flotante independiente y
bandeja de Windows):

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Compilación | `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK** — sin errores ni avisos. |
| Tests dirigidos | `cargo test ... -p native-code-gpui --profile native-dev -- top_dock` y `-- tray::tests` | **OK** — `top_dock` 3/3 (incluye la visibilidad hover/idle) y `tray` 2/2. |
| Build | `cargo build ... -p native-code-gpui --bin native-code --profile native-dev` | **OK**. |
| Dock idle + hover | instancia aislada + `WM_MOUSEMOVE` simulado + log de `TopDockView` | **OK** — en reposo la ventana queda en 640×31 px (mínimo de Windows) sin pintar nada (`PrintWindow` vacío); al entrar el puntero `hovered=true` y `visible=true`, y al salir vuelve a la zona oculta. |
| Borde DWM | `DwmSetWindowAttribute(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE)` | **OK** — desaparece el marco del popup; la zona oculta queda totalmente transparente. |
| Ventana flotante real | `NATIVE_CODE_DATA_DIR=<tmp> native-code.exe --dev-data --dock-fixture --cwd <worktree>` + `EnumWindows` | **OK** — ventana `Zed::Window` sin título a `632,4` de 656×258 px, visible y separada de la ventana principal (1182×799); rediseño final con marca, LIVE, hilos, Bots circulares y composer. |
| Cerrar → bandeja | `PostMessage(WM_CLOSE)` a la ventana principal | **OK** — la ventana principal queda oculta (`vis=False`) y el dock sigue visible (`vis=True`); el icono `NativeCode::Tray` permanece. |
| Restaurar | clic izquierdo en el icono de bandeja (`WM_TRAY` + `WM_LBUTTONUP`) | **OK** — la ventana principal vuelve a ser visible. Corregido `tray::set_shown` para que el menú/estado no quede obsoleto al cerrar a bandeja sin render. |
| Icono de bandeja | `Shell_NotifyIconGetRect` sobre `NativeCode::Tray` | **OK** — `hr=0x0` con rect `1646,1032,1678,1080`; el icono se carga desde `GetModuleHandleW(None)` + recurso 1 (antes `LoadImageW(None, …)` no resolvía el icono del ejecutable). |
| Clippy estricto | `cargo clippy ... --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Captura | `docs/screenshots/dock-dark.png` | **OK** — dock expandido con cabecera, fila de hilo, Bots y composer. |

No se ejecutó la suite completa `npm run check` en esta pasada; la verificación
de plataforma se limitó a Windows 11 x64 con datos aislados.

## Entorno

| Elemento | Valor |
| --- | --- |
| Sistema operativo | Windows 11 Pro 10.0.26300 (x64) |
| Toolchain Rust | `rustup` default `stable-x86_64-pc-windows-msvc` |
| `cargo` / `rustc` | 1.100.1 (2026-11-05 / 2026-11-25) |
| `rustfmt` / `clippy` | 1.11.0-stable / 0.1.100 |
| Visual Studio Build Tools | MSVC 14.44.35207 |
| Node.js / npm | v24.22.3 / 11.19.1 |
| Git / GitHub CLI | 2.56.1.windows.1 / 2.106.0 |
| Datos | Perfil de desarrollo aislado; sin proveedores en vivo ni dispositivos |

`cargo` está instalado en `%USERPROFILE%\.cargo\bin`, que no está en el `PATH`
del sistema en esta máquina. Los scripts lo detectan con
`scripts/cargo-env.mjs`; para ejecutar Rust a mano se añade al `PATH`.

## Resultados de F0 (2026-12-15)

Ejecución completa sobre la rama `feat/f0-rebranding-interno` (rebranding
interno, ADR 0007). Duración total de `npm run check`: **1.136 s (~18,9 min)**,
con salida final `[check] Comprobación completa: OK` y código de salida `0`.
La ejecución anterior de la base (22 min, estado de `dev` sin F0) quedó
sustituida por esta pasada.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Higiene del repositorio | `npm run check:repo` | **OK** — 47 archivos obligatorios presentes, sin workflows de GitHub Actions, 197 includes literales en 477 `.rs` y 183 enlaces locales válidos en 30 Markdown. |
| Pruebas de scripts Node.js | `npm run check:scripts` | **OK** — 16 tests: 14 correctos, 2 omitidos (solo macOS), 0 fallos. Incluye `native-dependencies.test.mjs` con `cargo`/`rustc` reales. |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos de `rustc`/Clippy. |
| Tests de `native-code-core` | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev` | **OK** — 665 correctos, 0 fallos, 2 ignorados (52,24 s). Incluye la separación de rutas nativas/heredadas y el corte limpio de preferencias web. |
| Tests de `native-code-gpui` | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- --test-threads=1` | **OK** — 860 correctos, 0 fallos, 0 ignorados (785,75 s) más 3 correctos de la integración `review_wheel_tmp.rs` (0,58 s). |
| `npm run check` completo | `npm run check` | **OK** — exit `0`, `[check] Comprobación completa: OK` (1.136,01 s). |
| Binario y versión | `cargo build --profile native-dev --bin native-code` + `native-code.exe --version` | **OK** — salida `Native Code 0.16.0`; `--help` documenta `--dev-data`, `--native-code-data`, `--native-code-db`, `--legacy-data` y `--legacy-db`. |
| Arranque aislado | `NATIVE_CODE_DATA_DIR=<tmp> native-code.exe --dev-data --cwd .` | **OK** — el proceso siguió vivo tras 6 s y creó `native-code.db` y `native-code.db.gpui.sqlite3` en el directorio temporal; se cerró el proceso. |

### Correcciones de F0 incluidas en esta verificación

- Rebranding completo de crates, binario, variables, app id, rutas, textos,
  scripts, empaquetado NSIS/Linux/macOS y pruebas de scripts.
- Separación de datos: base de escritorio nueva
  `ai.esagra.nativecode/native-code.db`, base de desarrollo
  `Native Code Development/native-code.db`, y acceso explícito a la heredada
  con `--legacy-data` / `--legacy-db`.
- Preferencias web de la app original restringidas al modo de base heredada.
- Fixture firmado del updater regenerado con app id `ai.esagra.nativecode` y
  firmas prehashed para `verify_stream`.
- Correcciones previas de Windows (`secondary-`, rutas nativas, terminal,
  limpieza de temporales y gates de plataforma) conservadas.

## Resultados de F1 (2026-12-15)

Pasada de identidad visual sobre la rama `feat/f1-identidad-visual`, con la
versión reiniciada a `0.1.0`. Resultados observados:

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Generador de marca | `npm run branding` | **OK** — regenera `icon.png` 1024, `icon.ico` con 9 resoluciones (16–256), `icon.icns` con 7 (16–1024), `native-code-menubar.png` 64 y `crates/native-code-gpui/assets/native-code.png`. |
| Metadatos de iconos | `file assets/branding/icon.*` + `PIL.Image` | **OK** — ICO/ICNS/PNG válidos; 0 píxeles semitransparentes claros en el borde tras recortar el borde interior al cuadrado redondeado. |
| SVG fuente | `xml.etree.ElementTree` | **OK** — los 5 SVG de `assets/branding/` parsean sin errores. |
| Compilación de desarrollo | `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev` | **OK** — binario `native-code.exe` actualizado; `--version` devuelve `Native Code 0.1.0`. |
| Icono incrustado en el `.exe` | `ExtractAssociatedIcon` de Windows sobre `native-code.exe` | **OK** — extrae 32×32 RGBA con el símbolo `N_` nuevo; sin halo claro en las esquinas. |
| Arranque y pantalla vacía | `NATIVE_CODE_DATA_DIR=<tmp> native-code.exe --dev-data --cwd .` | **OK** — ventana titulada `Native Code`, icono `N_` de 52 px centrado sobre la pregunta de inicio; capturas en tema oscuro y claro. |
| Ajustes de apariencia | UI real (Settings → Appearance) | **OK** — tema por defecto muestrado como grafito frío (hue 220°, saturación 18 %, luminosidad 8 %); cambio a claro reversible y legible. |
| Contraste de paleta | Cálculo WCAG | **OK** — acento oscuro `#4DA3F5` sobre `#111318` = 6,97:1; acento claro `#0F6FCB` sobre `#F4F6F9` = 4,67:1; texto claro `#1B2432` sobre `#F4F6F9` = 14,42:1. |
| Higiene del repositorio | `npm run check:repo` | **OK** — 53 archivos obligatorios, 197 includes literales en 477 `.rs`, 201 enlaces locales en 31 Markdown. |
| Suite completa | `npm run check` | **OK** — 1.046,18 s; `native-code-core` 665 correctos (2 ignorados), `native-code-gpui` 860 + 3 de integración, scripts 14 correctos + 2 omitidos (macOS), `cargo fmt --check` y Clippy estricto sin avisos. |

### Capturas de la UI

Se verificó la pantalla vacía con la marca nueva en tema oscuro
(`empty-session-brand`) y en tema claro tras cambiar el tema en
Settings → Appearance. En ambas capturas se comprueba que el icono `N_`
mantiene contraste sobre las dos superficies, que el acento claro no pierde
legibilidad y que el layout de la pantalla vacía sigue centrando título y
composer sin recortes. Las capturas son locales y no se versionan.

### Corrección del halo de esquinas

La primera versión del icono dibujaba el borde interior blanco sobre el mismo
límite del cuadrado redondeado; el antialias dejaba píxeles blancos de alpha 1
fuera del borde (visibles en la barra de tareas como un halo en las esquinas).
Los SVG ahora recortan el fondo y el borde con `clip-path` al cuadrado
redondeado y el borde interior queda 8 px dentro del límite. Tras regenerar,
`icon.png` y los 9 frames de `icon.ico` tienen 0 píxeles semitransparentes
claros en el borde, y el icono extraído del `.exe` se muestra limpio en oscuro y
claro.

## Resultados de F2 (2026-12-15)

Pasada de tooling del editor sobre la rama `feat/f2-tooling-editor`:

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Dependencias de herramientas | `npm ci --prefix scripts/editor-tools` | **OK** — 49 paquetes fijados por `package-lock.json` en el proyecto separado (no en la raíz de runtime). |
| Regeneración de bundles | `npm run editor:build` | **OK** — 5 artefactos desde 24 fuentes; comprobaciones de humo en QuickJS de análisis, resaltado de TSX grande, autocompletado, búsqueda, formateo y arcade. |
| Reproducibilidad byte a byte | `node scripts/editor-tools/build.mjs --check` | **OK** — los 5 artefactos regenerados en memoria coinciden byte a byte con los versionados. |
| Deriva y licencia | `npm run editor:check` | **OK** — 24 fuentes y 5 artefactos coinciden con `sources.lock.json`; falla al modificar una fuente sin regenerar (probado modificando `fs.ts` y restaurándolo) y si falta un artefacto/licencia. |
| Compilación de desarrollo | `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev` | **OK** — binario `Native Code 0.1.0` con los bundles regenerados. |
| Resaltado en la UI real (Windows) | abrir `scripts/editor-tools/src/platform/tauri/fs.ts` en el editor | **OK** — resaltado TS/JS de CodeMirror/Lezer con colores de sintaxis del tema; sin errores en el puente QuickJS. |
| Formateo manual (Windows) | archivo TS temporal sin formatear + `Alt+Shift+F` en el editor | **OK** — `const value={a:1,b:[2,3]}` pasó a `const value = { a: 1, b: [2, 3] };`; archivo temporal eliminado. |
| Ajustes y arcade (Windows) | Settings → Chat → Empty session → Games | **OK** — el motor `NativeArcade` dibujó la rejilla de Pac-Man y el mensaje `take control · pac-man`; ajustes de Chat cargados sin errores. |
| Corrección durante la integración | test `editor_analysis::parity_tests::large_tsx_analysis_highlights_the_end_of_the_current_and_original_file` | **OK** — la primera reconstrucción omitía la directiva de modo estricto del IIFE y QuickJS bloqueaba el análisis grande; el generador ahora antepone `"use strict";` y el test pasa (9,94 s). |
| Higiene del repositorio | `npm run check:repo` | **OK** — 64 archivos obligatorios, 197 includes literales en 477 `.rs`, 203 enlaces locales en 32 Markdown. |
| Suite completa | `npm run check` | **OK** — 864,03 s; higiene (64 archivos, 203 enlaces), deriva de bundles (24 fuentes/5 artefactos), scripts 14 correctos + 2 omitidos (macOS), `native-code-core` 665 correctos (2 ignorados), `native-code-gpui` 860 + 3 de integración, `cargo fmt --check` y Clippy estricto sin avisos. |

Los bundles `native-editor.js` y `native-format.js` regenerados son funcionalmente
idénticos a los heredados salvo los globals renombrados
(`nativeCodeAnalyze`, `nativeCodeComplete`, `nativeCodeSearch`,
`nativeCodeChunkAction`, `nativeCodeEmmet` y `nativeCodeFormat`), la directiva
estricta y el orden de resolución fijado del proyecto de herramientas. Las
dependencias del bundle siguen siendo las mismas versiones fijadas por el
lockfile original (CodeMirror/Lezer/Replit MIT, Prettier 3.9.6 MIT); la licencia
generada se versiona en `crates/native-code-gpui/assets/native-editor.LICENSE.txt`.

## Resultados de F3 (2026-12-15)

Pasada de gestión del fork GPUI sobre la rama `feat/f3-fork-gpui`, con
upstream fijado en los crates `gpui-pre*` 0.3.9 de crates.io:

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Materialización reproducible | `node scripts/gpui-fork/sync.mjs verify` | **OK** — descarga los 5 `.crate` verificando SHA-256, aplica `patches/*.patch` y reproduce los 5 crates de `vendor/gpui-pre*` (37 archivos parcheados; política de ejemplos/`Cargo.lock`/fixture EXIF incluida). |
| Extracción y materialización | `node scripts/gpui-fork/sync.mjs extract <tmp>` + `materialize <tmp>` | **OK** — extrae los crates y aplica los parches locales en un directorio temporal sin tocar el repositorio. |
| Comprobación offline | `npm run gpui:check` | **OK** — 8 fuentes (upstream lock, parches, scripts) y 194 archivos de vendor coinciden con `local.lock.json`. |
| Detección de deriva | edición temporal de `vendor/gpui-pre-windows/build.rs` | **OK** — `npm run gpui:check` falla con `vendor editado sin parche`; restaurado el archivo y vuelto a verde. |
| Guardas de seguridad | `scripts/native-dependencies.test.mjs` (incluido en `npm run check`) | **OK** — `dependency_guard` rechaza `zed-scap` incluso opcional/no usado y `vendor/gpui-pre/build.rs` rechaza `feature="screen-capture"`. |
| Suite completa | `npm run check` | **OK** — 787,46 s; higiene (74 archivos obligatorios, 215 enlaces en 33 Markdown), deriva de editor y fork GPUI, scripts 14 correctos + 2 omitidos (macOS), `native-code-core` 665 correctos (2 ignorados), `native-code-gpui` 860 + 3 de integración, `cargo fmt --check` y Clippy estricto sin avisos. |

El inventario por archivo y su motivo están en [`GPUI_FORK.md`](GPUI_FORK.md).
La prueba manual de Windows de la instantánea actual cubre título de ventana,
entrada de teclado/ratón, resaltado/edición, formateo y ajustes/arcade
(ver resultados de F1/F2); la lista completa para futuras actualizaciones
(IME, portapapeles, escalado/zoom y renderizado) queda en `GPUI_FORK.md`.

## Resultados de bots, avatares, marca y barra inferior (2026-12-15)

Pasada de rebranding visible de Monos a Bots, avatares open-bot-avatar con seis
estados, retoque del logo de la pantalla vacía y retirada de la barra inferior
de proyectos:

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Generación de avatares | `npm ci --prefix scripts/bot-avatars` + `npm run bots` | **OK** — 10 avatares × 6 estados, 117 SVG en `crates/native-code-gpui/assets/bots/` y tabla `monos/bot_assets.rs`; cada avatar conserva cuerpo y ojos (y cintas cuando aplica). |
| Migración de avatares | test `project_appearance::tests::legacy_mascots_map_to_new_avatars` | **OK** — los identificadores heredados (`invader`, `robot`, `skull`, `crab`, `mushroom`, `dino`, `frog`) se normalizan a los nuevos. |
| Estados de bot | test `monos::avatar::tests::every_bot_state_and_avatar_has_its_layers` | **OK** — `idle`, `thinking`, `working`, `waiting`, `blocked` y `done` existen y tienen capas para los 10 avatares; `needs-you` se mapea a `waiting`. |
| Marca regenerada | `npm run branding` | **OK** — sin borde interior blanco; `icon.png`, `icon.ico`, `icon.icns`, barra de menú e icono embebido actualizados. |
| Formato y Clippy | `cargo fmt --check` y `cargo clippy --locked … --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Tests de `native-code-core` | `cargo test --locked … -p native-code-core --profile native-dev` | **OK** — 666 correctos, 0 fallos, 2 ignorados. |
| Tests GPUI dirigidos | `monos::avatar::tests`, `settings::layout_tests`, `settings::`, `sidebar_list`, `shell::classic_surface_tests` (`--test-threads=1`) | **OK** — 1 + 3 + 26 + 9 + 17 correctos, 0 fallos. |
| Arranque y UI real (Windows) | binario `native-dev` con datos aislados; captura de la pantalla vacía y del chat de Bot | **OK** — sidebar y ajustes muestran «Bots», «New bot», «Avatar»; el avatar vectorial se dibuja con color propio; la barra inferior de proyectos ya no aparece; el logo de la pantalla vacía no muestra líneas blancas arriba. Captura local no versionada. |
| Suite completa | `npm run check` | **OK** — ~640 s; higiene (80 archivos obligatorios, 218 enlaces en 33 Markdown), deriva de editor y fork GPUI, scripts 14 correctos + 2 omitidos (macOS), `native-code-core` 666 correctos (2 ignorados), `native-code-gpui` 857 correctos + 3 de integración, `cargo fmt --check` y Clippy estricto sin avisos. La primera pasada detectó una expectativa obsoleta del índice de avatar (`project-mascot-3`, ahora `brain`); corregida y reintentada en verde. |

La captura final (`docs/screenshots/bots-empty-dark.png`) corresponde al chat
nuevo tras la retirada de la barra inferior. Las pruebas de `space_reorder`
ligadas a esa barra se eliminaron junto con el módulo.

## Resultados de la evolución visual UI (2026-12-15)

Pasada de diseño «Tinta luminosa» sobre la rama
`feat/ui-evolucion-visual`, creada desde `main` (`eed78f8`, que incluye `dev` y
las integraciones F0–F6) porque el `dev` local (`6834258`) aún no contenía
`crates/native-code-gpui` ni `docs/BRANDING.md`.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Higiene + scripts | `npm run check:fast` | **OK** — 80 archivos obligatorios, 313 includes literales en 476 `.rs`, 218 enlaces locales en 33 Markdown; deriva de editor (24 fuentes/5 artefactos) y fork GPUI (8 fuentes/194 archivos) OK; scripts 16 tests (14 correctos, 2 omitidos macOS, 0 fallos). |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias (también ejecutado tras el último ajuste). |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos, reejecutado tras el ajuste final de contraste. |
| Compilación de desarrollo | `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev` | **OK** — binario actualizado; la app arrancó con `NATIVE_CODE_DATA_DIR` aislado y `--dev-data`. |
| UI real en Windows (oscuro y claro) | app con datos aislados, tema oscuro por defecto y cambio a claro desde Settings → Appearance | **OK** — atmósfera cian/azul y reflejo superior en la tarjeta, marca `N_` con anillo orbital y rótulo `LOCAL AGENT WORKSPACE`, composer con halo de foco y botón de envío en acento con texto oscuro; en claro, el rótulo usa el acento oscurecido para AA. Capturas locales no versionadas. |
| Contraste AA | cálculo WCAG de los pares nuevos | **OK** — acento oscuro `#4DA3F5` sobre tarjeta (6,63:1); acento claro `#0F6FCB` sobre papel (4,67:1); tinta negra sobre acento oscuro (7,87:1); tinta blanca sobre acento claro (5,05:1); rótulo azul/cian oscuro sobre tinta (≈6,6:1) y acento oscurecido en claro sobre la tarjeta (6,07:1). |
| Tests GPUI dirigidos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- --test-threads=1 <filtro>` | **OK** — `theme::` (2), `composer_uses_react_surface` (1), `first_submit_moves_the_painted_composer` (1), `ink_field::` (4), `session_mark::` (1), `expanded_user_chunks_paint_one_aligned_bubble` (1), `btw::` (3), `classic_surface_tests` (17), `queue_entrances_slide_above` (1), `combined_picker_paints_effort` (1), `composer_placeholder_stays_still_at_fractional_scale` (1), `focused_navigation_trailing_items` (1) y `title_tabs_draw_their_own_session_marks` (1). |
| Suite completa | `npm run check` | **OK** — 882,69 s, exit 0 (`[check] Comprobación completa: OK`); `native-code-core` 666 correctos (2 ignorados), `native-code-gpui` 857 correctos + 3 de integración, scripts 14 correctos + 2 omitidos, formato y Clippy sin avisos. Se ejecutó antes del último ajuste cromático del rótulo (`accent_text`); tras ese ajuste se repitieron formato, Clippy estricto, `theme::` (2), `composer_uses_react_surface` (1) y `npm run check:fast`. |

## Resultados de la segunda pasada visual UI (2026-12-15)

Pulido «Tinta serena» sobre la misma rama `feat/ui-evolucion-visual`, tras la
revisión crítica de las capturas de la primera pasada.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Higiene + scripts | `npm run check:fast` | **OK** — higiene, enlaces y deriva de editor/fork GPUI; scripts 14 correctos + 2 omitidos. |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias tras el último cambio. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Compilación de desarrollo | `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev` | **OK** — binario actualizado en el worktree. |
| Tests GPUI dirigidos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- --test-threads=1 <filtro>` | **OK** — `theme::` (2), `composer_motion_tests` (5), `follow_up::` (12/12 de la ejecución completa: 43 correctos + 1 test de shell corregido y reverificado), `btw::` (3) y `shell::tests::new_boxy_layout_runs_the_sidebar_and_workspace_full_height` (1). Se actualizaron los tests que fijaban el radio 12 y el borde antiguo del composer para leer `COMPOSER_RADIUS` y `composer_border(true)`; `btw` comparte ahora el mismo radio. Los filtros `send_morph` y `empty-session` no tienen tests propios. |
| UI real en Windows (oscuro y claro) | app del worktree con `NATIVE_CODE_DATA_DIR` aislado y `--dev-data`, temas oscuro y claro | **OK** — campo de puntos difuminado tras el hero, anillo único con resplandor y subtítulo, composer con borde neutro en reposo y acento al enfocar, controles fantasma. Capturas actualizadas locales no versionadas. |

## Resultados del hub del sidebar derecho (2026-12-16)

Pasada del hub de herramientas del sidebar derecho de los hilos sobre la rama
`feat/sidebar-hub`, creada desde `dev` (`af1e20f`). El layout clásico y el
sidebar de Bots no cambian de flujo.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Higiene + scripts | `npm run check:fast` | **OK** — 80 archivos obligatorios, 313 includes en 478 `.rs`, 222 enlaces en 33 Markdown; deriva de editor (24 fuentes/5 artefactos) y fork GPUI (8 fuentes/194 archivos) OK; scripts 14 correctos, 2 omitidos (macOS), 0 fallos. |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias tras formatear los módulos tocados. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Compilación de desarrollo | `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev` | **OK** — binario `native-code.exe` actualizado en el worktree. |
| Tests unitarios y de UI del hub | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev hub -- --test-threads=1` | **OK** — 5 correctos: registro/filtrado del terminal y acciones de pestaña en `hub::tests`; apertura en hub, ida y vuelta con Files/Changes/History, Threads/Terminal/Agent Settings y ausencia de hub en clásico en `shell::hub_tests`. |
| Tests de módulos tocados | `cargo test ... "shell::"` y `cargo test ... "right_panel::"` | **OK** — `shell::` 243 correctos, 0 fallos (incluye layout rounded/boxy, sidebar clásico, paneles, terminal en panel, atajos, Mono y tabs); `right_panel::` 1 correcto. Se actualizó el umbral de etiqueta de pestaña (nuevo botón Hub de 26px) y la posición del primer control en el corner boxy. |
| UI real en Windows (oscuro y claro) | app del worktree con `NATIVE_CODE_DATA_DIR` temporal y `--dev-data --cwd` sobre un proyecto Git de demostración | **OK** — el toggle `Ctrl+Shift+B` abre el hub centrado con el rótulo `Workspace tools` y seis acciones (`Open Files`, `Open Changes`, `Open History`, `Open Threads`, `Open Terminal`, `Open Agent Settings`); `Open Files` abre Explorer y el botón de inicio de la barra superior devuelve al hub; tema claro cambiado desde Settings → Appearance. Capturas locales no versionadas. |
| No ejecutado en esta pasada | `npm run check` completo y `npm run build` (release) | **No ejecutado** — se cubrieron formato, Clippy estricto, `check:fast` y los tests dirigidos de shell/panel/hub; la suite completa y el build release quedan como verificación de integración. |
## Resultados del pulido del chat y avisos OMP (2026-12-16)

Pasada «chat polish» sobre la rama `feat/chat-polish`: interpretación semántica
de avisos de proveedor en `native-code-core` y tarjetas nativas en el
transcript GPUI, con foco en el proveedor OMP (`omp` CLI por RPC) y
compatibilidad con el resto de proveedores.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Higiene + scripts | `npm run check:fast` | **OK** — higiene del repositorio y enlaces Markdown, deriva de bundles del editor y fork GPUI; scripts Node 16 tests (14 correctos, 2 omitidos macOS, 0 fallos). |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Tests unitarios de avisos OMP | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev transcript::notice` y `... omp_displayed` | **OK** — 6/6 de `transcript::notice` (`system-notice` con XML, `async-result`, comando multilínea, `async-notify`, `launch-completion` con exit code 0/255/127, texto plano intacto y aviso envuelto) y 1/1 de `provider::pi::tests::omp_displayed_custom_messages_become_interjections_and_hidden_ones_are_ignored`. |
| Tests GPUI dirigidos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev transcript:: -- --test-threads=1` y `... transcript::notices:: -- --test-threads=1` | **OK** — 141 tests del módulo `transcript` (incluye tarjetas de aviso, despliegue animado, panel de error de herramientas, indicador de streaming, mensajes largos, scroll y selección) y 2 tests extra de contraste WCAG AA de los tonos de estado en oscuro y claro. |
| Compilación de desarrollo | `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev` | **OK** — binario actualizado tras el último cambio. |
| UI real en Windows (oscuro y claro) | app del worktree con `NATIVE_CODE_DATA_DIR` aislado y `--chat-fixture`; tema oscuro por defecto y cambio a claro desde Settings → Appearance | **OK** — las tarjetas OMP muestran título, chip de estado (`Completed`/`Failed`/`Running`), comando y detalle plegables, sin XML `<system-notice>` literal ni líneas horizontales de log; `launch-completion` con exit 255 muestra chip `Failed`, `exit 255` y pista `Process exited with an error`; el tema claro mantiene contraste AA. |
| Tests `transcript` tras el último cambio | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev transcript:: -- --test-threads=1` | **OK** — 141 correctos, 0 fallos. |

No se ejecutó `npm run check` completo en esta pasada (la suite GPUI tarda
~15 min); se ejecutaron los 141 tests del módulo tocado, los tests dirigidos de
core/GPUI y las comprobaciones estáticas completas (`fmt`, `clippy` y
`check:fast`).

### Capturas de la UI

Se comparó el transcript OMP crudo (fixture `--chat-fixture` en el binario de
`main` sobre los mismos datos aislados) con las tarjetas semánticas en tema
oscuro, el detalle desplegado (comando multilínea y salida) y la misma vista en
tema claro. Las capturas son locales y no se versionan.

## Resultados de Artifacts nativos (2026-12-16)

Rama `feat/artifacts-claude` rebasada sobre `origin/dev` (`8f4f0cc`, hub del
sidebar derecho incluido). La navegación de Artifacts vive en el sidebar
principal izquierdo y en el riel clásico, no en el hub derecho.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Higiene + scripts | `npm run check:fast` | **OK** — higiene del repositorio, deriva de bundles del editor y fork GPUI; scripts Node 16 tests (14 correctos, 2 omitidos macOS, 0 fallos). |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos tras corregir `bool_assert_comparison`, `arc_with_non_send_sync`, `too_many_arguments` y `unnecessary_lazy_evaluations` en el código de tests y runtime de artifacts. |
| Tests de core | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev artifacts -- --test-threads=1` | **OK** — 10 correctos, 0 fallos (modelo/validación de artifacts, versionado, streaming, migración sobre base heredada, exclusión de notes y prompts). |
| Tests GPUI dirigidos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev artifact -- --test-threads=1` | **OK** — 12 correctos, 0 fallos (cuerpo Markdown/código/Mermaid/visual/imagen, tarjeta del chat con actualización/copia/apertura, contraste AA de tipos, visor con búsqueda/alcance/versiones/renombrado/borrado/exportación, comando `/artifact`, fixture, entrada `Artifacts` del sidebar principal y filas del transcript). |
| Superficies de app clásicas y nuevas | `... original_app_surfaces -- --test-threads=1` y `... new_layout_app_tabs -- --test-threads=1` | **OK** — 8/8 y 1/1; incluye abrir/cerrar Artifacts como pestaña de app y conservar la conversación subyacente. |
| Compilación de desarrollo | `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev` | **OK** — binario actualizado tras el último cambio de vista. |
| UI real en Windows (oscuro y claro) | app del worktree con `NATIVE_CODE_DATA_DIR` aislado y `--artifact-fixture`; cambio a claro desde Settings → Appearance | **OK** — el sidebar izquierdo muestra `Artifacts` con icono, contador `5` y selección activa junto a New/Inbox/Notes/Automations; abre la biblioteca con alcance Project, cabecera `Back` y pestaña `Artifacts`; el visor muestra lista, preview real, versiones, selector Preview/Source, acciones y metadatos sin truncar el título; ambos temas mantienen contraste AA. |

Capturas reales locales (no versionadas) con el fixture aislado, en tema oscuro
y claro.

No se ejecutó `npm run check` completo en esta pasada (la suite GPUI tarda
~15 min); se ejecutaron los tests dirigidos de core/GPUI, `fmt`, `clippy`
estricto y `check:fast`.

## Resultados del navegador integrado (2026-12-16)

Rama `feat/embedded-browser` (base `dev` en `8f4f0cc`), perfil `native-dev` y
datos aislados en `%TEMP%\nc-browser-ui-data`. El motor usa Microsoft Edge
headless (Chromium) con perfil propio dentro del directorio de datos y una
página fixture servida en `http://127.0.0.1:8765/index.html`.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --locked --offline -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos (21,88 s incremental). |
| Tests del navegador (core) | `cargo test --locked --offline -p native-code-core --profile native-dev browser::` | **OK** — 17 correctos, 0 fallos (5,49 s). Incluye `real_browser_end_to_end_fixture_workflow` (navegación, snapshot con refs, click, teclado, pestañas, subida, descarga, screenshot, anotación y eval con Edge real) y `cli_bridge_drives_the_shared_browser_like_a_provider_turn`. |
| Tests dirigidos GPUI | `cargo test --locked --offline -p native-code-gpui --profile native-dev browser` + filtros `hub::` y `right_panel::` | **OK** — 6 + 2 + 1 correctos, 0 fallos. Cubren filtrado del hub, pestañas del panel, deltas de rueda, geocercas de la vista flotante y serialización de su geometría. |
| `npm run check:fast` | `npm run check:fast` | **OK** — higiene (80 archivos, 313 includes, enlaces Markdown válidos), deriva de bundles y fork GPUI, scripts Node 14 correctos + 2 omitidos (solo macOS). |
| Arranque aislado | `NATIVE_CODE_DATA_DIR=%TEMP%\nc-browser-ui-data native-code.exe --dev-data --cwd <worktree>` | **OK** — hub con `Open Browser`, navegador en el sidebar y vista flotante; ambos comparten pestañas, página, perfil y descargas. |
| Navegación y render | UI real: hub → `Open Browser` → historial → fixture local | **OK** — render screencast real en el sidebar, título/URL/favicon, historial y marcadores persistentes, búsqueda en página, zoom 50–250 %, inspector y consola. |
| Escritura en página | UI real: clic en `<input>` + texto `Native Code 123` + clic en `Greet` | **OK** — el texto entra por el `EntityInputHandler` de la vista (sin robar foco al composer ni duplicar caracteres) y el botón actualiza el resultado a `Hello Native Code 123`. |
| Scroll | UI real: rueda sobre la página + test `wheel_deltas_flip_gpui_direction_into_cdp_direction` | **OK** — la dirección GPUI se invierte a convención CDP y la página baja en el sentido de la rueda. |
| Anotaciones | UI real: botón de recorte → arrastrar región 392×180 → `Send to chat` | **OK** — el overlay dibuja la selección, el panel muestra dimensiones y nota, y el hilo actual recibe la captura recortada + texto/elemento/selector en el composer con chip, foco y aviso `Annotation added to the chat composer.` (sin abrir un hilo nuevo). |
| Vista flotante en vivo (PiP) | UI real: abrir, arrastrar cabecera, redimensionar esquina, abrir en sidebar, cerrar, reabrir, cambiar de pestaña en el sidebar, reiniciar la app | **OK** — posición/tamaño se guardan en el workspace y se restauran tras reiniciar; el recorte a la ventana mantiene la tarjeta accesible; el screencast sigue vivo con el sidebar oculto o en otra pestaña; pulsar la vista la abre en el sidebar. |
| Descargas | UI real + test de integración | **OK** — `sample.txt` aparece con progreso/estado y acciones `Open`/`Folder`/`Cancel`; las tools `browser_downloads` y `browser_upload` se ejercitan contra Edge real en el test de integración. |
| Tema claro y oscuro | UI real; workspace aislado en `dark` y `light` | **OK** — chrome, overlays y tarjeta flotante respetan los tokens de `theme.rs`; la página conserva sus colores. |

### Capturas reales

Se verificaron en capturas locales (no versionadas): sidebar con la fixture
renderizada y una interacción completada (oscuro), escritura real en el campo
de la página (`Native Code 123`), vista flotante en vivo compartiendo el mismo
navegador (oscuro), navegador en sidebar y vista flotante restaurada tras
reiniciar (claro), sidebar en claro, selección de región para anotar y anotación
enviada al composer del hilo actual (chip + contexto + foco).

## Resultados de To-dos nativos (2026-12-16)

Rama `feat/todos` creada desde `dev` (`d240e2e`), sin tocar la app abierta en
`main`. Datos aislados en `%TEMP%\nc-todos-ui-data` y proyecto de demo en
`%TEMP%\nc-todos-demo\atlas-app`.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Higiene + scripts | `npm run check:fast` | **OK** — 80 archivos obligatorios, 314 includes literales en 509 `.rs`, 252 enlaces locales en 36 Markdown (incluidos `docs/todos-*.png`), deriva de editor y fork GPUI OK; scripts Node 16 tests (14 correctos, 2 omitidos macOS, 0 fallos). |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos tras corregir `large_enum_variant` (evento `StartThread` con `Box<Todo>`), `collapsible_if`, `bool_assert_comparison` y `let_unit_value`. |
| Tests core de To-dos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev todos -- --test-threads=1` | **OK** — 11 correctos: modelo/validación/aliases, preview y prompt de hilo, CRUD/orden/completado/vinculación, migración única de Notes a Backlog con exclusión de artifacts y reapertura idempotente, solo lectura y acciones `todos.*` con alcance, paginación, validación estricta y compatibilidad `notes.*`. |
| Tests GPUI de To-dos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev todos -- --test-threads=1` | **OK** — 8 correctos: quick-add + edición/estado/prioridad + refresco en vivo, borrado con confirmación, drag & drop entre carriles (con píldora de estado como ruta equivalente), contraste AA de tonos de estado/prioridad en oscuro/claro, `operator_todos_refresh_the_open_board_and_sidebar_live`, superficie clásica `To-dos`, visibilidad/restauración del sidebar y `working_on_a_todo_opens_a_linked_thread_with_a_preloaded_prompt`. |
| Tests GPUI afectados | binario de test dirigido con filtros `shell::sidebar_list::tests::`, `shell::classic_surface_tests::`, `shell::tests::sidebar_hover`, `title_tabs`, `settings::`, `monos::tests::mono_todo_actions`, `monos::tests::note_actions`, `shell::project_rail`, `shell::tests::tab_lifecycle`, `shell::tests::backgrounds_survive`, `transcript::tests::`, `shell::app_commands::tests::operator_notes_and_conversation` | **OK** — sidebar 10/10, superficies clásicas 17/17, hover 1/1, title tabs 11/11, settings 26/26, Mono To-dos 1/1 y Notes 1/1, project rail 5/5, tab lifecycle 11/11, backgrounds 1/1, transcript 14/14, operator notes 1/1. |
| Tests core completos | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev` | **715 correctos, 3 fallos, 2 ignorados**. Fallos no introducidos por esta rama: dos tests de navegador/CDP (`browser::integration_tests::cli_bridge_drives_the_shared_browser_like_a_provider_turn`, `browser_bridge::tests::mcp_exposes_definitions_and_routes_tool_calls_with_errors`, dependientes del motor/entorno) y `store::shared::tests::original_desktop_schema_opens_without_schema_or_history_migration` (en `dev` `artifacts::ensure` ya crea tablas al abrir una base heredada y cambia `schema_version`; esta rama añade `todos::ensure` en el mismo punto, de modo que el test ya fallaba en la base y no se corrigió por ser ajeno). Los 11 tests de To-dos pasan. |
| Compilación de desarrollo | `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev` | **OK** — binario `native-code.exe` actualizado en el worktree. |
| UI real en Windows (oscuro y claro) | binario del worktree con `NATIVE_CODE_DATA_DIR` temporal, `--dev-data --todo-fixture --cwd %TEMP%\nc-todos-demo\atlas-app`, ventana redimensionada a ~1479×933; tema claro fijado en el snapshot de preferencias aislado (misma UI real, `theme:"light"`) | **OK** — tablero con 4 carriles visibles, contadores `5 open · 1 in progress · 2 done`, sidebar `To-dos 5`, chips de proyecto/prioridad/estado, hilo vinculado con `Open thread`, drawer de detalle completo con `Work on this` visible y temas claro/oscuro con contraste AA. En la UI real: quick-add con Enter creó `Review release notes`, el contador pasó a `6 open`/sidebar `6` y `Work on this` abrió la pestaña `Review release notes` con el composer pre-cargado (`Work on this to-do: Review release notes`, `Project: …`, `To-do ID: todo-…`) sin enviar el turno. Capturas en `docs/screenshots/todos-dark.png` y `docs/screenshots/todos-light.png`. |

No se ejecutó la suite GPUI completa (`889` tests) ni `npm run check`
completo; se ejecutaron los tests dirigidos anteriores, los checks estáticos y
el build/UI real. El fixture `--todo-fixture` crea 8 To-dos en los cuatro
carriles, dos proyectos, tags, prioridades y un hilo vinculado real.

### Capturas de la UI

Capturas locales (no versionadas) del tablero de To-dos en tema oscuro y claro.

## Resultados de Computer Use y capacidades (2026-12-16)

Ejecución sobre la rama `feat/computer-use` (worktree
`mc-native-4255499322286965-1797395493990`), Windows 11 Pro 10.0.26300 x64,
sin tocar la app abierta en `main`. Motor: **Cua Driver 0.76.3** (release
`cua-driver-rs-v0.76.3`, licencia MIT verificada en `trycua/cua` y en su
`LICENSE.md`; el ZIP oficial Windows x64 tiene SHA-256
`be2aee04a0cb2b9167910f1a34e5a42c7d01d6493dd3123de315cd63ad0899a4` y el
`cua-driver.exe` extraído
`6227d4965e0abb8efde049f2df1e4adf1bc4cd83fde6cd81ddd0f965bf76149a`). La UI real
se probó con `NATIVE_CODE_DATA_DIR=.scratch/ui-data` y el binario
`crates/native-code-gpui/target/native-dev/native-code.exe`, automatizando la
ventana con una instancia privada de Cua Driver 0.76.3 (`mcp --direct`).

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --all --check` | **OK** — sin diferencias. |
| Clippy estricto (`-p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings`) | **OK** — sin avisos. |
| Tests de `native-code-core` dirigidos (`computer::`, `capabilities::`, `computer_bridge::`) | **OK** — 17 tests de `computer::` (incluida la integración real con Cua Driver 0.76.3 y Notepad en background), 3 de `capabilities::` y 5 de `computer_bridge::`; 25/25 correctos. |
| Tests GPUI dirigidos (`shell::hub_tests`, `bot_browser_surface`, `titlebar_details_tabs`, `settings_replace_native_rail`) | **OK** — 6 + 1 + 1 + 1 correctos: Settings, PiP (apertura/arrastre/cierre/preferencia), capacidades por hilo, panel Browser del Bot y pestañas del Bot. |
| `npm run check:fast` | **OK** — higiene del repo, bundles del editor, fork GPUI y pruebas de scripts. |
| Build `native-dev` + `native-code.exe --version` | **OK** — binario reconstruido tras el último cambio (`Native Code 0.1.0`); `computer docs` imprime la guía de herramientas. |
| Integración real `computer::integration_tests` con `NATIVE_CODE_TEST_CUA_DRIVER=<cua-driver 0.76.3>` | **OK** — `real_driver_background_workflow_preserves_focus_and_streams_preview` (Notepad en background: snapshot UIA + PNG, type con readback, click UIA, verify, screenshot, foco intacto, preview en vivo y descarte de frame en vuelo al cerrar el PiP/terminar el turno) y `real_driver_bounded_mode_only_allows_allowlisted_apps` (Bounded rechaza apps fuera de allowlist). |
| UI real: Settings → Computer Use, instalación gestionada y doctor | **OK** — con datos aislados vacíos, el driver del sistema 0.22.2 aparece como no soportado; el botón *Update to 0.76.3* descarga el ZIP oficial, verifica checksums, instala en `<datos>/computer/driver/cua-driver.exe` (34 223 440 bytes), pasa a *Repair install* y *Refresh diagnostics* muestra todos los probes `ok` (motor 0.76.3, runtime, sesión interactiva, UI Automation, EnumWindows, telemetría desactivada por entorno). |
| UI real: toggle global y persistencia | **OK** — activar arranca el runtime privado; al cerrar y relanzar la app con el mismo `NATIVE_CODE_DATA_DIR`, `Enable Computer Use` sigue `selected=true` y el motor gestionado 0.76.3 sigue detectado sin reinstalar. |
| UI real: Test live preview + PiP | **OK** — el botón *Test live preview (8 s)* abre el PiP con captura viva del escritorio, cabecera *Working*, acción `Preview test` y footer `LIVE`; arrastrar/cerrar y la supresión de foco se cubren además en test GPUI. Las capturas del PiP se retiraron al publicar el repo porque mostraban rutas locales y estado de ventanas del equipo de verificación. |
| UI real: temas claro/oscuro | **OK** — `docs/screenshots/computer-settings-dark.png` y `computer-settings-light.png`; la captura de diagnóstico del motor se retiró al publicar el repo por mostrar rutas locales del equipo. |
| UI real: Tools del composer | **OK** — el menú **Thread tools** muestra las secciones Browser y Computer Use con estado efectivo global y opciones Inherit default/On/Off; captura en `docs/screenshots/computer-tools-capabilities.png`. |
| UI real: panel Browser del Bot | **OK** — cubierto por `monos::tests::bot_browser_surface_follows_capability_and_persists_override` (botón Overview → Browser, `browser-view`, override Off oculta la superficie y persiste en el roster, On la restaura). |

### Capturas

Se verificaron en capturas locales (no versionadas) Settings → Computer Use en
tema oscuro (motor gestionado 0.76.3 y toggle activo), en tema claro, y el menú
Tools del composer con las capacidades Browser y Computer Use del hilo.

El diagnóstico real de Cua Driver (todos los probes en `ok`) y las vistas del
PiP con preview en vivo se verificaron en su momento; sus capturas se retiraron
al publicar el repo porque mostraban rutas locales y estado de ventanas del
equipo de verificación.

### Fallos preexistentes observados en la suite completa de core

La pasada completa `cargo test -p native-code-core` (no exigida para la
verificación dirigida de esta rama) dio 727 correctos y 5 fallos antes de
corregir el stream del PiP. De ellos, 4 son ajenos a los archivos tocados y se
reprodujeron individualmente: `browser_bridge::tests::mcp_exposes_definitions_and_routes_tool_calls_with_errors`
(espera el texto sin comillas de un `serde_json::Value`),
`browser::integration_tests::real_browser_end_to_end_fixture_workflow` (no
recibe el mensaje de consola `warning` a tiempo) y
`store::shared::tests::original_desktop_schema_opens_without_schema_or_history_migration`
(la apertura actual migra el esquema legacy de v2 a v7); el cuarto,
`browser::integration_tests::cli_bridge_drives_the_shared_browser_like_a_provider_turn`,
pasó al repetirlo solo. El quinto era el test de integración de Computer Use
(frame en vuelo tras cerrar el PiP y foco cambiado por otro test en paralelo):
se corrigió el stream para descartar capturas obsoletas y el test pasa en
ejecución aislada y dirigida; la comprobación estricta de foco sigue siendo
sensible a otros tests que abran ventanas si se ejecuta en paralelo con toda la
suite. No se repitió la suite completa tras ese arreglo.

## Resultados de Mistral Vibe (2026-12-16)

Rama `feat/mistral-vibe` sobre `d240e2e`. Entorno Windows 11 x64; `vibe-acp`
3.2.4 instalado con `uv tool install --python 3.14 mistral-vibe` en un
directorio temporal (`%LOCALAPPDATA%\Temp\vibe-tool`) y seleccionado con
`NATIVE_CODE_MISTRAL_VIBE_BINARY`; los smokes usaron `VIBE_HOME` temporal para
no escribir en el `~/.vibe` del usuario.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Formato Rust | `cargo fmt --all --check` (en `crates/native-code-gpui`) | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos (2m13s). |
| Higiene + scripts | `npm run check:fast` | **OK** — 80 archivos obligatorios, 315 includes, 247 enlaces Markdown, bundles/fork sin deriva, 14 tests de scripts correctos y 2 omitidos (macOS). |
| Tests dirigidos de core | `cargo test --locked -p native-code-core --profile native-dev <filtro>` para `provider::acp::tests`, `provider::questions::tests`, `catalog::tests`, `provider::commands::tests`, `provider::kind::tests`, `provider::tests::mistral_vibe_binary_override_wins_over_auto_detection`, `desktop_preferences::session_defaults` | **OK** — todos los tests de Vibe y de regresión ACP/catálogo pasan (incluye lifecycle de todos los ACP, modos/modelo/thinking, resume con MCP, error de autenticación, protocolo incompatible, elicitación y streaming de herramientas/permisos/preguntas). |
| Suite completa de `native-code-core` | `cargo test --locked -p native-code-core --profile native-dev` | **710 correctos, 4 fallos ajenos al cambio, 2 ignorados**. Los fallos observados están en `browser_bridge::tests::mcp_exposes_definitions_and_routes_tool_calls_with_errors`, `browser::integration_tests` (2) y `store::shared::tests::original_desktop_schema_opens_without_schema_or_history_migration`; no tocan `provider/*` ni Mistral Vibe y no se modificaron. |
| Tests dirigidos de GPUI | `cargo test --locked -p native-code-gpui --profile native-dev runtime::visual_discovery` y `settings::layout_tests` | **OK** — 3 + 3 correctos. |
| Build de desarrollo | `cargo build --locked -p native-code-gpui --bin native-code --profile native-dev` | **OK** — `native-code.exe` (98 MiB) actualizado. |
| Catálogo real de Vibe | `NATIVE_CODE_MISTRAL_VIBE_BINARY=... VIBE_HOME=<tmp> cargo run --locked -p native-code-core --profile native-dev --example provider_smoke -- mistral-vibe --models` | **OK** — devuelve `mistral-large-4-0 \| Mistral Large 4 \| ["low", "medium", "high"] \| fast=false`. |
| Transporte real ACP | Test de integración temporal (eliminado tras la prueba) con `provider::run` sobre `vibe-acp` 3.2.4 real, prompt local `/help`, modelo `mistral-medium-latest`, `effort=high`, `Supervised` | **OK** — `Event::SessionId`, `Event::Model("mistral-medium-latest")`, `Commands` (13 comandos nativos), texto `### Available Commands` y `Event::Done`; sin llamada LLM de pago. |
| Initialize real | Sonda JSON-RPC directa a `vibe-acp --help`/initialize/session | **OK** — `agentInfo` `@mistralai/mistral-vibe` 3.2.4, `protocolVersion: 1`, `loadSession`, `sessionCapabilities {resume, load, list, delete, fork, close}`, `authMethods: [browser-auth]`, modos `ask`/`accept-edits`/`auto-approve`, `configOptions` con `mode`/`model`/`thinking` y `thinking_levels` por modelo. |
| UI real aislada | `NATIVE_CODE_DATA_DIR=<tmp> NATIVE_CODE_MISTRAL_VIBE_BINARY=... native-code.exe --dev-data --cwd <worktree>` | **OK** — Settings → Providers muestra **Mistral Vibe** con icono oficial, insignia `INSTALLED`, pista de login (`vibe --setup`) y botón de detalles con ruta, versión (`python.exe …\vibe-acp 3.2.4`), documentación y ruta editable; el selector de modelos muestra la pestaña `Mistral Vibe` con los modelos reales del CLI. Ventana cerrada tras las capturas sin tocar la app del usuario. |

Capturas locales (no versionadas): Settings → Providers con Mistral Vibe
instalado y selector de modelos con la pestaña Mistral Vibe. Detalles del CLI
(ruta, versión, login y docs): verificados en vivo; la captura se retiró al
publicar el repo porque mostraba rutas locales del equipo.

### No verificado en vivo

- Turno LLM real contra la API de Mistral (no se envió ninguna petición de pago
  para no consumir la cuota del usuario). El catálogo, el handshake ACP y un
  turno local `/help` sí se ejecutaron contra `vibe-acp` 3.2.4 real.
- Aprobación de permisos, elicitación de preguntas y `session/resume` con una
  sesión persistida con historial LLM real: cubiertos por pruebas unitarias de
  protocolo con las formas de mensaje reales de Vibe 3.2.4, no contra el
  servidor real.
- Instalación con el script oficial de macOS/Linux y `vibe --setup` interactivo
  (solo se verificó `uv tool install --python 3.14 mistral-vibe` en Windows).

## Resultados de corrección de tests preexistentes (2026-12-16)

Rama `fix/core-preexisting-tests` sobre `38c9fff`. Se corrigieron los cuatro
fallos ajenos que aparecían en la suite completa de `native-code-core`:

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --all --check` | **OK**. |
| Clippy estricto (`-p native-code-core --all-targets --profile native-dev -- -D warnings`) | **OK**. |
| `mcp_exposes_definitions_and_routes_tool_calls_with_errors` | **OK** — el handler del test formatea la URL como `&str`, no como `Value` con comillas JSON. |
| `original_desktop_schema_opens_preserving_history_and_ensuring_artifacts` | **OK** — verifica que abrir una BD legacy conserva la sesión/historial y añade solo las tablas `artifacts`/`artifact_versions`. |
| `browser::integration_tests` (incluye `real_browser_end_to_end_fixture_workflow` y `cli_bridge_drives_the_shared_browser_like_a_provider_turn`) | **OK** — 4/4; los tests de motor real se serializan y la consola se sondea hasta recibir el aviso. |

## Resultados de deduplicación de Settings (2026-12-20)

Rama `fix/settings-dedup` sobre `c81b61c`. Un solo acceso a Settings global
(Focused: pie de la columna `sidebar-settings`; clásico: `rail-settings`) y un
solo acceso a los ajustes del Bot (botón de perfil → «Settings» en el popover;
el modal conserva General/Soul/Memory).

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --all --check` | **OK**. |
| `cargo check -p native-code-gpui --profile native-dev` | **OK**. |
| Clippy estricto (`-p native-code-gpui --all-targets --profile native-dev -- -D warnings`) | **OK**. |
| `icon_rail` (5 tests, incl. destinos y que no hay `icon-rail-settings`) | **OK** — 5/5. |
| `project_menu_drops_settings_and_the_sidebar_footer_opens_it` | **OK**. |
| `the_profile_opens_over_the_bots_chat_and_edits_name_and_role` | **OK**. |
| Dirigidos `icon_rail project_menu_drops_settings mono_settings the_profile_opens` | **OK** — 9/9. |

## Resultados de recuperación del navegador ante perfil bloqueado (2026-12-20)

Rama `nc/browser-orphan-recovery` sobre `39b8db4`. Causa observada en la app
real: un Edge headless huérfano de un arranque anterior retenía
`…/browser/profile` (23 procesos raíz, 184 `msedge.exe`, ~2,2 GB) y todo
`browser navigate`/`browser tabs` fallaba con
`Microsoft Edge exited during startup (exit code: 21)`.

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --all --check` | **OK**. |
| Clippy estricto (`-p native-code-core --all-targets --profile native-dev -- -D warnings`) | **OK**. |
| `browser::launch` (escaneo de procesos, `browser.pid` y recuperación real de motor huérfano) | **OK** — 4/4. |
| Módulo `browser` de core (`cargo test -p native-code-core -- browser`) | **OK** — 26/26. |
| Prueba real: matar Edge huérfanos y `browser navigate https://es.wikipedia.org/` | **OK** — navega; `browser snapshot` y `browser tabs` responden. |

## Resultados de Computer Use con Cua Driver 0.81.1 (2026-12-20)

Rama `nc/cua-0.81.1` (worktree `NativeCode-worktrees/nc-cua-0.81.1`, base `dev`
`a56a849`), Windows 11 Pro 10.0.26300 x64. Sin tocar la app abierta en `main`
ni archivos de UI sidebar/settings; las pruebas reales usaron directorios de
datos temporales aislados y solo terminaron PIDs de Notepad lanzados por las
propias pruebas.

Motor: **Cua Driver 0.81.1** (release `cua-driver-rs-v0.81.1`, publicada el
2026-12-20T19:16:42Z; etiqueta GitHub pre-release según la política del
monorepo, SemVer estable según sus notas). Asset Windows x64
`cua-driver-rs-0.81.1-windows-x86_64-binary.zip` (34 385 760 bytes), SHA-256
`32e385fdd8c4ec0af95bb87bf5f1a4552f5d0d98214fb6f6663124b466641471`
(coincide con `checksums.txt` y `SHA256SUMS` de la release); `cua-driver.exe`
extraído (36 015 440 bytes) SHA-256
`97e38f1f2b24452b6949c0590685e60e3fc27a71fb306e5683abab89a1efd481` (coincide
con `sha256sum` y con `build.exe_sha256` de `doctor --json`). Build:
`git_sha feb50f0db82006a4253d083696acafbe4ed3af5b`.

| Comprobación | Resultado |
| --- | --- |
| `cua-driver.exe --version` (0.81.1 extraído) | **OK** — `cua-driver 0.81.1`. |
| `cua-driver doctor --json` (0.81.1 extraído) | **OK** — `ok=true`, `build.version=0.81.1`, `build.exe_sha256=97e38f…`, `build.git_sha=feb50f0db820…`; probes `binary`, `install dir`, `home dir`, `telemetry` (disabled via environment), `interactive session`, `UI Automation` y `EnumWindows`. En la primera invocación directa `UI Automation` devolvió `warn` (el probe excedió 4000 ms y cayó a Win32-only en ese momento); en la ejecución tras instalar el doctor devolvió los 7 probes en `ok`. |
| Revisión de contrato 0.76.3 → 0.81.1 | **OK** — releases `0.76.6`–`0.79.3` revisadas (no hay assets publicados de `0.76.4`/`0.76.5`). `describe`/`input_schema` de las 18 tools legacy usadas por Native Code son idénticos byte a byte entre 0.76.3 y 0.81.1 (diff 0 líneas); `doctor --json` mantiene la forma (`build.{version,exe_sha256,git_sha}`, `ok`, `probes[]`). Desde 0.77.0 `cua-driver mcp --direct` anuncia la superficie packed (`apps`, `computer`, `browser`, `recording`) en `tools/list` (4 tools), pero los nombres legacy siguen invocables sin `--legacy-mcp`; verificado con `launch_app`, `list_windows`, `get_window_state`, `type_text`, `press_key`, `run_steps`, `verify_state` y `kill_app` reales. Se mantiene `mcp --direct` sin `--legacy-mcp` para no romper instalaciones 0.76.x soportadas. Novedad de salida adaptada: `launch_app` añade `app_pid` para apps Store alojadas en `ApplicationFrameHost`; `computer_launch` lo muestra y `tool_spec`/guía lo documentan. |
| Flujo de actualización real desde 0.76.3 instalado | **OK** — prueba temporal `crates/native-code-core/tests/cua_upgrade_probe.rs` (eliminada tras la verificación) con el `cua-driver.exe` 0.76.3 real en `<tmp>/driver/`: `probe_engine`/`ComputerService::refresh_status` lo detectaron como `0.76.3`, `supported=true`, `needs_update=true`, `pinned_version=0.81.1`; `ComputerService::install_managed()` (misma ruta del botón *Update to 0.81.1* de Settings) descargó el ZIP, verificó SHA-256 del ZIP y del `.exe`, extrajo, reemplazó y dejó `0.81.1` con `needs_update=false`; `run_doctor` devolvió `ok=true`, `version=0.81.1`, `exe_sha256=97e38f…`, 7/7 probes `ok` y sin restos de ZIP/staging. `format_status` ya no lleva la versión fija. |
| `cargo fmt --all --check` | **OK** — sin diferencias. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev` | **OK** — sin errores (aviso no bloqueante preexistente de `imap-proto` como dependencia futura inválida). |
| `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos. |
| Tests dirigidos `computer::` con `NATIVE_CODE_TEST_CUA_DRIVER=<0.81.1>` (`cargo test --locked ... -p native-code-core --profile native-dev computer:: -- --test-threads=1`) | **OK** — 20/20: unitarios de parsing de versión (`0.81.1`, `0.76.3`, `0.22.2`), detección `needs_update`/soporte, metadatos de release y SHA-256, parser de `doctor --json` con `warn` y ruta override; integración real `real_driver_background_workflow_preserves_focus_and_streams_preview` y `real_driver_bounded_mode_only_allows_allowlisted_apps`. La integración real ejercita en background-only: `computer_windows`, `computer_snapshot` (UIA + PNG), `computer_type` con readback, `computer_click` (token UIA), `computer_press_key` (`end`), `computer_steps` (lote `type_text` + `press_key`, `run_steps: executed=2`), `computer_verify` (`window.exists` + `Button.exists` → `satisfied`), preview en vivo/parada, foco sin cambios y Bounded rechazando apps fuera de la allowlist. El cursor se comprueba con la tolerancia del test (2 px; modo estricto con `NATIVE_CODE_TEST_STRICT_CURSOR=1`). |
| Nota de foco en lanzamiento empaquetado | **Observado en 0.76.3 y 0.81.1** — en arranques en frío lentos de Notepad Store, la activación (`IApplicationActivationManager`) puede adelantarse a la restauración best-effort de foco del driver y dejar la ventana nueva en primer plano (reproducido con ambos binarios en esta máquina; también varía por carga del sistema). El test de integración restaura el foreground previo como setup y verifica que todas las tools background posteriores no lo cambian; se documenta como límite upstream en `COMPUTER_USE.md` y `LIMITATIONS.md`. |
| `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev` | **OK** — binario reconstruido; `native-code.exe --version` imprime `Native Code 0.2.0` y `native-code.exe computer docs` imprime la guía (con `app_pid`). |
| `npm run check:fast` | **OK** — higiene (84 archivos obligatorios, versión 0.2.0, 240 includes, 532 enlaces Markdown válidos, sin secretos), deriva de bundles del editor y fork GPUI, 23 tests de scripts correctos + 2 omitidos solo macOS, 0 fallos. |

No se ejecutó la suite completa de tests de `native-code-core`/`native-code-gpui`
ni `npm run check` completo, ni clic automatizado en la página GPUI de Settings
(el flujo de actualización se verificó por `ComputerService::install_managed` /
`refresh_status` y `run_doctor`, la misma ruta que usa el botón). No se tocaron
archivos de UI del sidebar/Settings.

## Resultados de Vault simple e interacción nativa (2026-12-22)

Entorno: Windows 10.0.26300 x64, rama
`nc/native-7868510361684024-1797965345704` (desde `3d4ca18`), perfil
`native-dev`, worktree
`NativeCode-worktrees/nc-native-7868510361684024-1797965345704`.

| Comprobación | Resultado observado |
|---|---|
| `cargo fmt --all -- --check` | **OK** — sin diferencias tras formatear. |
| `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — 0 warnings/errores (solo el aviso no bloqueante de `imap-proto` como dependencia futura). |
| `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev --lib interact::` | **OK — 6/6**: formas de `ask_user`, secreto enrutado al Vault sin devolver valores, plan, cancelación/timeout y round-trip loopback con rechazo de tokens. |
| `cargo test ... -p native-code-core --lib session_plan::` | **OK — 2/2**: validación, aislamiento entre hilos, orden/secciones/progreso y persistencia; sincronización con To-dos. |
| `cargo test ... -p native-code-core --lib vault::` | **OK — 28/28**: auto-desbloqueo DPAPI, migración passphrase→DPAPI no destructiva con backup, handle a entrada existente, ausencia de auto-lock, cifrado en reposo, manipulación detectada. |
| `cargo test ... -p native-code-core --lib connectors::` | **OK — 32/32**, incluido `dpapi_vault_auto_unlocks_for_the_composio_key_across_restarts`. |
| `cargo test ... -p native-code-core --lib visual_bridge::` | **OK — 14/14** (guía GenUI nueva, publicación, actualización por id, validación de HTML/artifacts). |
| `cargo test ... -p native-code-core --lib mono::tests` | **OK — 21/21** (instrucciones de Bots actualizadas sin romper memoria/identidad). |
| `cargo test ... -p native-code-core --lib provider::` | **OK — 89/89** (Codex, Claude, ACP, OpenCode, attachments y compactación). |
| `cargo test ... -p native-code-gpui --bin native-code conversation::interaction::tests` | **OK — 3/3**: formulario ask con respuestas al tool en espera; confirmación de un clic y cancelación; tarjeta Vault con secreto nuevo enmascarado y entrada existente. |
| `cargo test ... -p native-code-gpui --bin native-code conversation::plan::tests` | **OK — 1/1**: panel del plan sobre el composer sincronizado con To-dos, checkboxes, clear y ocultación. |
| `cargo test ... -p native-code-gpui --bin native-code shell::new_thread::tests` | **OK — 2/2**: teclado del selector y creación de hilo real `cwd = "~"` + memoria de preferencia. |
| `cargo test ... -p native-code-gpui --bin native-code shell::new_chat_choice_tests` | **OK — 8/8**. |
| `cargo test ... -p native-code-gpui --bin native-code settings::pages::vault` | **OK — 2/2**. |
| `cargo test ... -p native-code-gpui --bin native-code runtime::visual_discovery::tests` | **OK — 3/3** (descubrimiento GenUI/CLI actualizado y sin envío duplicado). |
| `cargo test ... -p native-code-gpui --bin native-code projects_view_tests` | **8/10 OK en la primera pasada**; los 2 tests que fijaban el flujo antiguo de New thread se actualizaron para abrir el selector y confirmar con `new-thread-create`; ambos pasaron después (30.43 s y 39.63 s). |
| `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev` | **OK** (2m38s) — binario de desarrollo compilado. |
| Arranque aislado `NATIVE_CODE_DATA_DIR=C:\tmp\nc-verify-78685 native-code.exe --dev-data --todo-fixture --chat-fixture --visual-fixture` | **OK** — ventana `Native Code` abierta con fixtures aislados; se abrió Settings y se verificó su árbol AX (la captura de pantalla se tomó, pero este modelo no tiene visión para juicio visual píxel a píxel). El Vault DPAPI se creó en `C:\tmp\nc-verify-78685\vault`. |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** (archivos obligatorios, versión 0.4.0, includes, 544 enlaces Markdown y sin patrones de secretos). |
| `npm run check:fast` | **OK** (ver resumen de esta pasada; higiene + deriva + tests de scripts). |

No se ejecutó la suite completa de `native-code-core` (se intentó y se canceló
a los 5 min porque los tests de `checkpoint::` se quedaron en >60 s en Windows)
ni la suite completa de `native-code-gpui` (los tests de superficie usan
ventanas/tiempos reales y superan varios minutos). La cobertura de esta pasada
es la dirigida listada arriba. La verificación visual píxel a píxel de las
capturas de la ventana aislada queda pendiente para alguien con capacidad de
visión; los tests GPUI cubren la semántica y los estados de las superficies
nuevas.

## Qué no se ha ejecutado

- Sidebar unificado (2026-12-19): tests de `native-code-core` (sin cambios en
  core), capturas de la UI nueva ni prueba interactiva manual; la verificación
  es por tests de superficie GPUI. Quedan pendientes los 6 fallos preexistentes
  de la suite completa listado en su sección.
- `npm run build` (release) ni un flujo interactivo completo de la UI en esta
  pasada; el arranque de desarrollo se comprobó de forma aislada durante 6 s.
- Empaquetado NSIS, firma, instalación o actualizaciones (F5). En esta máquina
  no está instalado `makensis`, así que el instalador se revisó por código y
  pruebas de scripts, no se generó el `.exe`.
- Pruebas en vivo con proveedores de agentes (requieren CLIs y sesiones
  autenticadas; F4).
- Conexiones SSH remotas: el bootstrap actual apunta a los releases del
  proyecto original y `host/` no compila de forma autónoma (F4).
- App móvil (`mobile/`): no se ejecutó `npm ci`, ni build Android/iOS, ni
  pruebas Vitest; su suite apunta además a un test eliminado (F4).
- `host/`: no se ejecutó `tsc`/esbuild ni sus pruebas; faltan ~202 módulos
  TypeScript de `../src/` (F4).
- Prompts o flujos manuales de la UI con datos reales.
- Suite completa `npm run check` en la pasada del dock/tray (se ejecutaron
  `fmt`, `check`, build, tests dirigidos y prueba real de ventana/bandeja).
- Suite completa `npm run check` en la pasada de pulido del chat (se ejecutaron
  `check:fast`, `fmt`, `clippy` estricto, los tests dirigidos de core y los 141
  tests del módulo `transcript` de GPUI).

## Limitaciones y avisos observados

- `cargo` muestra el aviso no bloqueante `unused dependency tar` en
  `crates/native-code-core/Cargo.toml` al compilar los tests en Windows: la
  dependencia solo se usa en macOS y en tests. No hace fallar ni `clippy -D
  warnings` ni `npm run check`; queda pendiente para F6 (moverla a
  `dev-dependencies` y a dependencias específicas de macOS).
- Los fallos históricos de tests GPUI en Windows (enlaces a archivos, worktrees,
  terminal y layout) siguen corregidos y cubiertos por la ejecución completa de
  arriba.
- La allowlist de `rg -i "monocode|usemono"` tras F0 está documentada en
  [`adr/0007-nomenclatura-y-datos-native-code.md`](adr/0007-nomenclatura-y-datos-native-code.md);
  las coincidencias restantes se limitan a atribución/historial, compatibilidad
  explícita, móvil/host (F4), bundle JS (F2) y comentarios del fork GPUI (F3).
  Los recursos visuales heredados se retiraron en F1.
- El hook global de `commit-check` de esta máquina no forma parte del repo; el
  hook versionado es `.githooks/pre-push` (instalación opcional con
  `npm run hooks:install`).
- **Protección de rama en GitHub:** cuando se hizo esta pasada el repositorio
  era privado gratuito y la API devolvió
  `403 (Upgrade to GitHub Pro or make this repository public)`: no se pudo
  activar branch protection en `main`. La protección de `main` es
  procedimental (PR de integración desde `dev`, revisión de la plantilla y
  verificación local). Al pasar el repositorio a público se puede activar la
  protección de rama desde Settings → Branches. En GitHub sí quedaron
  configurados: Actions desactivadas, solo squash merge, sin merge commits ni
  rebase, borrar rama al mergear, issues activados, wiki desactivada y las
  etiquetas del proyecto.

## Cómo actualizar este documento

Cada PR que cambie el estado general de verificación debe añadir la fecha, el
entorno y el resultado observado (no previsto). Usa los comandos de
[`DEVELOPMENT.md`](DEVELOPMENT.md#qué-hace-npm-run-check) y pega el resumen real.

## Resultados de Sandbox Providers con API keys en el Vault (2026-12-25)

Entorno: Windows 10.0.26300 x64, worktree
`NativeCode-worktrees/nc-sandbox-vault-keys`, rama
`nc/sandbox-vault-keys-20261225` (desde `dev`, `050ff28`), Rust 1.100.1.
Sin datos reales: todos los tests usan directorios temporales, `VaultService`
de test (`KeyMode::Passphrase` con passphrase fixture) y claves fixture; el
round-trip DPAPI usa un vault temporal de Windows. No se imprimió ninguna clave
real ni se tocó el perfil del usuario.

**Cambios.** Las API keys de Sandbox Providers viven en el Vault cifrado
(`Instabox API key`, tags `sandbox` y `provider:instabox`, `EntryKind::ApiKey`);
`providers.json` solo guarda metadatos no secretos y la referencia
`key_entry_id`. El servicio crea/actualiza vía `VaultService` (`add_entry` /
`update_entry`), borra la entrada al desconectar, resuelve la key con `peek`
solo durante cada llamada HTTP y mantiene `SandboxError::scrub`. Los ficheros
legacy con `api_key` en claro (y configs en memoria con
`ProviderConfig::with_key`) se migran de forma idempotente al cargar/guardar y
se reescriben atómicamente sin `api_key`. `shell.rs` inicializa el Vault antes
que sandbox; el CLI local `native-code sandbox ...` abre `<datos>/vault`.

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** — sin diferencias. |
| `cargo check --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK** — core + gpui, todos los targets; solo el aviso no bloqueante preexistente de `imap-proto` como dependencia futura inválida. |
| `cargo clippy --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev -- -D warnings` | **OK** — 0 warnings/errores (mismo aviso no bloqueante de `imap-proto`). |
| Tests core `sandbox` (`cargo test ... -p native-code-core --profile native-dev sandbox -- --test-threads=1`) | **OK — 42 passed, 0 failed**: incluye guardado sin key en JSON y key en Vault, migración legacy con entrada preexistente sin duplicar, borrado al desconectar, re-guardado sin duplicados, errores con Vault ausente/no listo/legacy passphrase, round-trip DPAPI real en Windows y los 5 tests de integración HTTP usando Vault temporal (validar/listar/crear/exec/status/stop/upload/download y redacción de errores). |
| Tests core `vault` (`cargo test ... -p native-code-core --profile native-dev vault -- --test-threads=1`) | **OK — 50 passed, 0 failed**: incluye los tests de `sandbox::` que tocan el Vault (`in_memory_keys_migrate...`, `legacy_providers_json...`, `saving_again...`, `vault_errors...`, DPAPI) y los de connectors/email/webhooks/vault. |
| Tests GPUI `sandbox` (`cargo test ... -p native-code-gpui --profile native-dev --bin native-code sandbox -- --test-threads=1`) | **OK — 7 passed, 0 failed**: oferta del composer, binding de entorno, layout de Settings → Sandbox Providers, búsqueda y modelos de campos. |
| Tests GPUI `settings` (`cargo test ... -p native-code-gpui --profile native-dev --bin native-code settings -- --test-threads=1`) | **82 passed, 2 failed (ajenos/preexistentes)**: `shell::settings::tests::escape_closes_the_inner_settings_dialog_first` (el test espera `settings-management-dialog` para el formulario MCP actual, que no se modificó) y `shell::settings::tests::settings_replace_native_rail_and_tabs_and_return_to_the_same_session` (compara `Section::ALL` de 19 secciones contra 16 selectores: falla `ComputerUse == Instructions`). Ambos fallan también en aislamiento; `shell/settings.rs`, `settings/pages/mcp.rs` y `settings/model.rs` no se tocaron. Todos los tests de `settings::pages::sandbox`, `settings::layout_tests::sandbox_page...`, `settings::model::*sandbox*`, Vault y preferencias pasaron. |
| Higiene del repo | `node scripts/check-repo.mjs` — **OK** tras el último cambio (archivos obligatorios, versión, includes, enlaces Markdown y escaneo de secretos). |

No se ejecutó la suite completa de core/GPUI ni un smoke visual interactivo de
Settings → Sandbox Providers; la verificación es la dirigida anterior. Los dos
fallos de `shell::settings::tests` son de tests preexistentes en la base y
ajenos a este cambio (no se modificaron).

## Lenguaje de estado y tarjetas premium de procesos/background jobs (2026-12-25)

Entorno: Windows 10.0.26300 x64, worktree
`NativeCode-worktrees/nc-native-8899080394933851-1798203068857`, rama
`nc/native-8899080394933851-1798203068857` (desde `dev`, `355b604`), Rust
1.100.1. Sin credenciales ni datos reales: fixtures locales.

**Cambios.** `crates/native-code-gpui/src/status.rs` centraliza el lenguaje de
estado (`State`, tonos AA claro/oscuro, chips, dot animado, anillo de estado,
iconos, reloj tabular `m:ss`/`h:mm:ss`, duración, tiempo relativo y mapeo de
estados de Bots/hilos/notices). `transcript/notices.rs` reconstruye las
tarjetas de background jobs/procesos (anillo, título humano derivado del
comando, subtítulo job/tiempo, chip semántico con exit o reloj vivo, comando
con copiar al hover y exit badge, preview de líneas clave, barra/preview en
Running, salida plegable acotada con resaltado de errores/warnings y «Showing
last N lines», teclado/foco/reduce-motion) y agrupa background jobs
consecutivos con contadores y expandir/colapsar todo. El mismo lenguaje se
aplicó en cabecera Mono y sidebar/hilos, `Activity · N steps`, delegaciones y
lanzamientos, rooms, shelf de background tasks, dock/floating (color de
estado), To-dos y automatizaciones. `Conversation::workers` + botón/popover
Workers en la topbar listan tareas activas y notices recientes sin inventar
datos.

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** — sin diferencias. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK** — core + gpui, todos los targets; solo el aviso no bloqueante preexistente de `imap-proto`. |
| `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev -- -D warnings` | **OK** — 0 warnings/errores (mismo aviso no bloqueante de `imap-proto`). |
| Tests core `transcript::notice` (`cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev --lib transcript::notice`) | **OK — 8 passed, 0 failed**: XML/async-result, comando multilínea y exit no cero, async-notify Running + matched output, launch-completion 0/255/127/stopped, texto plano, aviso envuelto, títulos derivados del comando/fallback y `highlights()`. |
| Tests GPUI dirigidos (`... -p native-code-gpui --profile native-dev --bin native-code -- transcript::notices:: status::tests:: conversation::background_tasks::tests:: transcript::activity_panel::tests:: todos::tests::status_and_priority_tones_meet_wcag_aa_in_dark_and_light_themes theme::tests::bot_chrome_matches_normal_threads_in_the_monochrome_default launch_card_tracks_live_states delegation_card_animation_is_keyed mono_activity_opens_inline_updates mono_activity_panel_shows_each_step sidebar_bot_card_paints_a_large_avatar bot_card_subtitle_prefers_state -- --test-threads=1`) | **OK — 24 passed, 0 failed**: 7 de `transcript::notices` (render/expansión, agrupación y expandir/colapsar todo, Running con timer estático/barra/preview, labels de estado, contadores, Enter/Espacio, contraste AA), 3 de `status` (tonos AA, relojes/tiempos, mapeos), 4 de `background_tasks` (ledge, lone task, reloj, snapshot de Workers), 2 de `activity_panel`, contraste AA de To-dos, tema monocromo de Bots, lanzamiento, delegación, actividad en vivo y sidebar. |
| UI real aislada | **Parcial** — `cargo build ... --bin native-code --profile native-dev` **OK**; instancia aislada con `NATIVE_CODE_DATA_DIR` temporal + `--dev-data --chat-fixture --cwd` en un proyecto temporal, sin tocar la app del usuario. El árbol AX mostró las tarjetas de proceso con las nuevas etiquetas semánticas (`nc-app: nc-app · Failed · exit 255`, `nc-app-light: nc-app-light · Completed`) y se capturó una captura de la ventana (1175×801); el modelo de esta sesión no tiene visión para juzgar píxeles y la instancia se cerró al terminar el job de shell. No se verificó visualmente el popover Workers ni la tarjeta-grupo en píxeles (cubiertos por tests GPUI). |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** (archivos obligatorios, versión 0.7.0, includes literales, 565 enlaces Markdown, sin secretos). |

No se ejecutó la suite completa de `native-code-core` ni de `native-code-gpui`;
la verificación es la dirigida anterior. El único test nuevo de contraste AA
(`status::tests::semantic_tones_meet_wcag_aa_in_dark_and_light_themes`) falló
inicialmente con `light Completed chip contrast 4.46` y se corrigió el tono
`Completed` claro a `#0c6f4e` (contraste 5.10 sobre el lavado del chip, 5.77
sobre la base).

## Ventana flotante (PiP) premium para navegador y Computer Use (2026-12-25)

Entorno: Windows 10.0.26300 x64, worktree
`NativeCode-worktrees/nc-native-1499014589415184-1798222135330`, rama
`nc/native-1499014589415184-1798222135330` (desde `dev`, `6a1d038`, v0.8.0),
Rust 1.100.1, Node 24.22.3, perfil `native-dev` con `CARGO_TARGET_DIR`
compartido desde el árbol principal (los binarios de test se escriben bajo
`target/native-dev/build/...`; no se tocó el `native-code.exe` de la app
abierta del usuario ni sus datos).

**Cambios.** `floating_pip.rs` concentra el chrome premium de ambos PiP:
superficie de cristal (radio 18 px, `backdrop_blur_marker(24)` en macOS/Windows
con fill oscuro translúcido y tarjeta opaca en claro, borde hairline con
highlight interior, sombras en capas y tinte/glow de acento solo en vivo o al
redimensionar), cabecera de 40 px (chip de icono con spinner, título 12 px
semibold + subtítulo útil, pill semántica con punto en el reloj compartido y
acciones fantasma de 28 px con tooltip/aria/foco), marco de pantalla redondeado
con scrims, placeholders con acciones reales (Reintentar/Abrir en sidebar/Open
settings), fade único del primer frame, pie translúcido de 28 px con etiqueta
semántica, URL monoespaciada y acción rápida, y chevron de resize de 26 px con
feedback de borde. `browser_pip.rs` y `computer_pip.rs` aportan estados
(`browser_pip_phase`, `computer_pip_phase`), subtítulos/heading, reintento real
del navegador y acciones de pie; los eventos públicos, `shell.rs`, `clamp_rect`,
`FloatingPipState` y los selectores de debug se conservan sin cambios.

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| `cargo check --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev --locked` | **OK** — core + gpui, todos los targets; solo el aviso no bloqueante preexistente de `imap-proto`. |
| `cargo clippy --manifest-path crates/native-code-gpui/Cargo.toml --locked -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — 0 warnings/errores (mismo aviso no bloqueante de `imap-proto`). |
| Tests GPUI dirigidos (`cargo test --manifest-path crates/native-code-gpui/Cargo.toml --profile native-dev --locked -- pip --test-threads=1`) | **OK — 10 passed, 0 failed**: `card_chrome_keeps_premium_geometry`, `glass_chrome_clears_wcag_aa_in_dark_and_light_over_worst_case_backdrops` (títulos/subtítulos, pills Running/Waiting/Failed/Idle, placeholders y pie sobre peor fondo blanco/negro tras cristal/scrim en oscuro y claro), `browser_pip_phase_maps_service_states_to_pills`, `browser_subtitle_prefers_the_host_and_keeps_a_readable_fallback`, `computer_phase_maps_stream_states_to_pills`, `computer_heading_prefers_the_target_app_and_window`, los tests previos de `clamp_rect`, round-trip de `FloatingPipState` y `shell::hub_tests::computer_pip_opens_drags_resizes_and_closes_without_stealing_focus`. |
| Catch de regresión | El test de hub detectó un `percentage(-0.125)` inválido en el chevron del grip (`Percentage must be between 0 and 1`); se corrigió a `0.875` vueltas (= −45°). |
| Captura real aislada (oscuro y claro) | **OK (parcial en juicio visual)** — `cargo build --bin native-code --profile native-dev` en un `CARGO_TARGET_DIR` temporal (con `subst` a unidad corta por `LNK1104` de longitud de línea) e instancia con `NATIVE_CODE_DATA_DIR` + `--dev-data --chat-fixture --cwd` temporales; dos frames sintéticos locales (mock de página web y de ventana de escritorio) sembrados con un hook temporal retirado antes del commit, sin tocar la app/datos del usuario. El árbol AX de la instancia mostró ambas regiones (`Floating live browser preview`, `Floating live Computer Use preview`), toolbars y botones (`Open browser in sidebar`, `Close floating preview`, `Resize floating preview`, `Open Computer Use settings`, `Close live preview`). Capturas en `docs/screenshots/pip-preview-{dark,light}-full.png` (1279×1093) y recortes 2× `docs/screenshots/pip-{browser,computer}-{dark,light}.png` (no versionadas). El modelo no tiene visión: la comprobación de píxeles fue por muestreo programático (bordes de 131 px en oscuro y 193 px en claro, cabecera/pill/pie en sus alturas 40/20/28 px, texto tinta oscura 34/94 en claro, fondos de pill, glifos de acción y marcos de pantalla). No se repitió un smoke interactivo de hover/tooltip/error ni se validó subjetivamente la estética en píxeles. |
| Higiene del repo | `node scripts/check-repo.mjs` — **OK** tras el último cambio. |
| `npm run check:fast` | **OK** — higiene, bundles del editor, fork GPUI y `node --test` (23 pass, 2 skip macOS). |

No se ejecutó la suite completa de `native-code-core` ni de `native-code-gpui`;
la verificación es la dirigida anterior. Los tests de captura no cubren
explícitamente los estados vacío/error/cargando en píxeles reales: se cubren
por el test de contraste y por la estructura compartida de
`pip_placeholder`/`pip_footer`.

## Tarjetas premium de web_search / web_fetch / web_docs y diagnóstico de «without parseable results» (2026-12-29)

Entorno: Windows 10.0.26300 x64, worktree
`NativeCode-worktrees/nc-native-1146637456119513-1798555805776`, rama
`nc/native-1146637456119513-1798555805776` (desde `dev`, `c2c4b12`), Rust
1.100.1, Node 24.22.3. Datos aislados con `NATIVE_CODE_DATA_DIR` temporal;
sin credenciales del usuario ni de proveedores de pago.

**Diagnóstico.** El mensaje críptico aparecía cuando la fila de transcript
llegaba con una salida que el parser antiguo no reconocía: el `web_search` de
OMP (herramienta con nombre plano `web_search`, respuesta en texto numerado
`[1] Título / URL / snippet`) entraba en la tarjeta nativa como si fuera la
tool propia y caía en «The search finished without parseable results.»; el
parser solo aceptaba JSON compacto directo, prefijo con `{`/`}` y el sobre
`{"tool":"web_search","text":…}`. Además `bound_output` recortaba desde la
cabeza a 64 KiB, suficiente para romper un `web_fetch` máximo (50 000
caracteres más escapes JSON).

**Cambios.** `transcript/tools/web.rs` reescribe el parser (JSON del core,
alias camelCase, CLI `{"tool","text"}`, `content` MCP, JSON-RPC, string
doblemente codificado, errores JSON en Completed, texto numerado y
`next_offset`), el estado de la tarjeta (cabecera con consulta/dominio,
proveedor, contador/formato/duración; resultados con glifo de sitio, título,
URL legible, fecha y snippet; plegado 3 en 3 y `next_offset`; lectura con
cabecera de página clicable, **Open page**, Markdown renderizado con
encabezados/listas/negritas/código, **Show more**/**Show less**, rango de
caracteres, metadatos y notas; `web_docs` mínima plegable; carga con esqueleto
animado/estático según `reduce-motion`, vacío, error humano con CTA **Open
Settings → Web** y cancelado; texto plano como extracto legible). En modo
claro la tarjeta usa la superficie opaca `chat_surface()` para que la sombra
no la oscurezca. `shell.rs` añade la acción `OpenWebSettings` (abre Settings →
Web); `web_cli_action` reconoce también `web docs`; `tool.rs` sube el límite
de salida guardada de las tools web a 160 KiB; `transcript.rs` y
`transcript/tools.rs` incluyen `WebStep::Docs` en las tarjetas inline.
`fixtures.rs` añade `--web-fixture` y `shell/web_tour.rs` fotografía las
pantallas en oscuro/claro a 1600/860 px.

| Comprobación | Resultado observado |
| --- | --- |
| Llamada real al binario del worktree (`C:/c/nc-web-target/native-dev/native-code.exe web search --json '{"query":"rust programming language","limit":3}'`) | **OK — exit 0**; DuckDuckGo real devolvió `{"provider":"duckduckgo","query":"rust programming language","count":3,"results":[…]}` (1 190 caracteres), el mismo JSON que consume la tarjeta. |
| Llamada real de lectura (`native-code.exe web fetch --json '{"url":"https://example.org/","max_chars":500}'`) | **OK — exit 0**; `{"url":"https://example.org/","final_url":"https://example.org/","title":"Example Domain","provider":"http","content_type":"text/html","markdown":"…","offset":0,"max_chars":500,"total_chars":156,"truncated":false,"word_count":25}`. |
| Proveedores con clave (Brave, Tavily, Exa, Firecrawl, TinyFish, Serper, Jina) | **No probados contra red real** (requieren claves del usuario); cubiertos por los mocks de `crates/native-code-core/src/web/tests.rs` y por los estados de error con clave simulados en la tarjeta. |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** — sin diferencias tras el último cambio. |
| `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK** — core, gpui y host; solo el aviso no bloqueante preexistente de `imap-proto`. |
| `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — 0 warnings/errores (mismo aviso no bloqueante de `imap-proto`). |
| Tests core dirigidos (`... -p native-code-core --profile native-dev --lib web_tools_and_cli_fallback -- --test-threads=1`) | **OK — 1 passed, 0 failed**: `tool::presentation::visual_tests::web_tools_and_cli_fallback_read_as_web_steps_under_every_name` (incluye `web_cli_action("native-code web docs") == Some(WebStep::Docs)`). |
| Tests GPUI dirigidos (`... -p native-code-gpui --profile native-dev transcript::tools::web -- --test-threads=1`) | **OK — 14 passed, 0 failed**: parsing (normal, doble, CLI, MCP, JSON-RPC, inválido, vacío, error JSON, texto numerado, camelCase, fetch texto), CLI flags, errores humanos + CTA, carga, resultados con geometría, expandir/plegar lista, resultados numerados, vacío/error completado, fetch con Markdown renderizado/expandido/URL final/nota/footer, fetch vacío y texto plano, docs plegable, ancho 860 y límite de salida web. |
| Capturas reales aisladas con fixtures | **OK — 16 PNG** en `docs/screenshots/web/` (no versionadas): `{dark,light}-{1600,860}-{search,fetch,states,guide}.png`, tomadas con instancia `--dev-data --web-fixture` y `NATIVE_CODE_DATA_DIR`/`USERPROFILE` temporales, visitando los 4 hilos por tema y ancho. Revisadas por el agente: search muestra consulta, chips, 3 resultados, snippets y `Show 2 more results`; fetch muestra título/URL/Open page, Markdown con encabezados/listas/negritas/código, Show more, footer y nota; estados muestra vacío, clave requerida con CTA, URL bloqueada y cancelado; guía muestra la tarjeta mínima y la búsqueda en curso; a 860 no hay desbordes y en claro las tarjetas son blancas sobre el lienzo (se corrigió la composición gris detectada en la primera captura). |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones**. |
| `npm run check:fast` | **OK** — higiene, bundles del editor, fork GPUI y `node --test` (24 pass, 2 skip macOS). |

No se ejecutó la suite completa de `native-code-core` ni de
`native-code-gpui`; la verificación es la dirigida anterior. No se tocó la app
abierta del usuario, `dev`/`main` ni `native-dev`; los binarios se compilaron
en un `CARGO_TARGET_DIR` propio (`C:/c/nc-web-target`).

## Host Linux arm64 cruzado sin qemu (2026-12-29)

Prueba del cambio de procedimiento para `native-code-host` linux-arm64: en vez
de emular `almalinux:8` con qemu (~45 min), se compila cruzado en x64 en un
contenedor `ubuntu:20.04` (glibc 2.31) con `gcc-aarch64-linux-gnu`,
`g++-aarch64-linux-gnu`, `make`, `perl` y `rustup target add
aarch64-unknown-linux-gnu`, sobre el árbol de `fc76d66` (v0.9.1):

```sh
docker run --rm -v C:/tmp/src.tar:/io/src.tar -v C:/tmp/out:/out ubuntu:20.04 \
  bash -c 'apt-get update \
    && apt-get install -y --no-install-recommends build-essential ca-certificates make perl gcc-aarch64-linux-gnu g++-aarch64-linux-gnu \
    && curl -fsSL https://sh.rustup.rs -o /tmp/rustup.sh && sh /tmp/rustup.sh -s -- -y --profile minimal --default-toolchain 1.100.1 \
    && . "$HOME/.cargo/env" \
    && rustup target add aarch64-unknown-linux-gnu \
    && mkdir -p /work && tar -xf /io/src.tar -C /work && cd /work \
    && scripts/package-host.sh --arch arm64 --out /out'
```

El instalador de rustup se descarga a `/tmp/rustup.sh` antes de ejecutarlo; en
la ejecución real se usó la variante equivalente `curl ... | sh`.

| Comprobación | Resultado observado |
| --- | --- |
| Tiempo de compilación | **2 min 32 s** (frente a ~45 min con `--platform linux/arm64` emulado). |
| `file` del binario empaquetado | **`ELF 64-bit LSB shared object, ARM aarch64, version 1 (SYSV), dynamically linked, interpreter /lib/ld-linux-aarch64.so.1, stripped`**. |
| Versión máxima de glibc en símbolos (`aarch64-linux-gnu-objdump -T`) | **`GLIBC_2.30`** — el host arm64 necesita Ubuntu 20.04+, Debian 11+ o RHEL 9+ (el x64 en `almalinux:8` sigue en glibc 2.28). |
| Ejecución real en hardware arm64 | **No ejecutada** en esta prueba (solo se comprobó arquitectura y símbolos). |

## Notas de empaquetado de macOS v0.9.1 (2026-12-30)

Rama `nc/native-978505763665022-1798593403043` sobre `dev` (`2506c43`). Rust
1.101.0 y Node 22.24.0 en el MacBook Pro Intel (`x86_64`, macOS 15.8.5, SDK
15.5); Rust 1.100.1 y Node 24.22.3 en Windows. Los artefactos nuevos se
compilaron en `/tmp/nc-217` con `CARGO_TARGET_DIR` propio (host `x64`/`arm64` y
app `x64`); la línea base es el paquete `v0.9.1` (`fc76d66`) ya publicado. No
se instaló nada ni se dejaron servicios; los datos de la app fueron aislados
con `NATIVE_CODE_DATA_DIR`.

### WebKit en macOS: uso real y documentado

`bots/html.rs` monta un `WKWebView` en macOS para los documentos HTML generados
por los Bots (`bots/panels.rs`, `Route::Document` → `document.kind == "html"` →
`Html::new`): iframe `sandbox="allow-scripts"` sin `allow-same-origin`, CSP sin
`connect-src`/`frame-src`/`base-uri`/`form-action`, `WKWebsiteDataStore` no
persistente, sin handlers de mensajes ni URL base, y un `WKNavigationDelegate`
que solo permite `about:` y abre los enlaces `http(s)` en el navegador del
sistema. No es la UI. Por eso se conserva `objc2-web-kit`: cada feature
habilitada gatea una API usada (`setPageZoom` requiere
`objc2-core-foundation`; el delegado y la superclase `NSView` requieren
`objc2-app-kit`; `loadHTMLString` requiere `WKNavigation`; etc.) y `otool -L`
sigue mostrando `WebKit.framework` igual que en `v0.9.1`. La documentación
(READMEs, `docs/INSTALL.md`, `docs/LIMITATIONS.md`, `docs/ARCHITECTURE.md`)
ahora lo explica y corrige la afirmación de que macOS usaba el fallback de
texto; Windows y Linux lo mantienen.

### Entitlements, runtime endurecido y firma

`assets/branding/Entitlements.plist` queda vacío (`<dict/>`; `plutil -lint` OK)
sin `com.apple.security.cs.allow-jit` ni
`com.apple.security.cs.allow-unsigned-executable-memory`. El flujo ad-hoc del
script no cambia (`--sign -` sin `--options runtime`); para ejercitar la ruta
de Developer ID sin certificado se re-firmó el `.app` con
`codesign --force --sign - --options runtime --entitlements
assets/branding/Entitlements.plist` y se comprobó:

| Comprobación | Resultado observado |
| --- | --- |
| Firma ad-hoc de los paquetes (`NativeCode_0.9.1_x64.zip`/`.dmg`) | `shasum -a 256 -c` OK en ambos; `codesign --verify --deep --strict` OK; `Identifier=ai.esagra.nativecode`, `flags=0x2(adhoc)`, `TeamIdentifier=not set`; `--version` = `Native Code 0.9.1`; `Info.plist` `LSMinimumSystemVersion = 12.3`. |
| Firma endurecida ad-hoc con el nuevo `Entitlements.plist` | `codesign --verify --deep --strict` OK; `flags=0x10002(adhoc,runtime)`; `codesign -d --entitlements :-` devuelve `<dict></dict>`; sin claves de JIT ni memoria ejecutable sin firma. |
| Arranque real de la app release re-firmada con runtime endurecido | `NATIVE_CODE_DATA_DIR` temporal + `--dev-data`: proceso vivo a los 8 s, sin errores en stderr (el renderer Metal compila sus shaders en runtime sin panic) y datos creados en el directorio aislado. |
| `WKWebView` bajo runtime endurecido | Binario de prueba ObjC firmado igual (`flags=0x10002(adhoc,runtime)`, entitlements vacíos) que carga HTML con script y `WKWebsiteDataStore` no persistente: `OK:WkTest\|js-ok` (título y DOM actualizado por JS). |
| `otool -L` de la app nueva frente a `v0.9.1` | Idéntico: solo frameworks/librerías del sistema (incluido `WebKit.framework` por los documentos HTML); sin dylibs de Homebrew ni `/usr/local`. |
| `LC_BUILD_VERSION` (minos/sdk) | App `x64`: `minos 12.3`, `sdk 15.5` (igual que `v0.9.1`). Host `darwin-arm64`: antes `minos 12.0`, ahora `minos 12.3`; host `darwin-x64`: ahora `minos 12.3`; ambos `sdk 15.5`. `shasum -a 256 -c` OK. |
| `otool -L` del host nuevo | Solo `SystemConfiguration`, `Security`, `CoreFoundation`, `libiconv.2.dylib`, `libSystem.B.dylib`; `codesign --verify --strict` OK; ejecución x64 `--version` = `0.9.1`. |

### Checks

| Comprobación | Resultado observado |
| --- | --- |
| Mac, Node (`scripts/*.test.mjs`, 5 archivos) | **OK — 40 pass, 0 fail, 0 skipped** (incluye empaquetado, firma simulada/notarización de macOS, actualización y guarda de dependencias). |
| Mac, `cargo build --locked --release` (host arm64 4m 42s, host x64 4m 40s, app x64 10m 03s) | **OK**; solo avisos no bloqueantes preexistentes de futuras incompatibilidades (`imap-proto v0.10.2`, `block v0.1.6`). |
| Windows, `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| Windows, `cargo check --locked --manifest-path crates/native-code-gpui/Cargo.toml --all-targets --profile native-dev` | **OK**; solo el aviso no bloqueante preexistente de `imap-proto`. |
| Windows, test dirigido `cargo test ... -p native-code-gpui --bin native-code --profile native-dev bots::html -- --test-threads=1` | **OK — 1 passed, 0 failed**: `generated_markup_cannot_escape_the_opaque_iframe`. |
| Windows, `npm run check:fast` | **OK** — higiene, versión, enlaces, secretos, deriva de bundles/GPUI y 29 tests de scripts pasan, 3 omitidos (macOS). |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones**. |
| `gh repo view --json description` | Actualizada con Windows, macOS y Linux y «No app webview». |
| `cargo clippy ... -- -D warnings` | **Falla por un lint preexistente ajeno a este cambio**: `clippy::items_after_test_module` en `crates/native-code-core/src/web/service.rs:297` (introducido en el commit previo; no se toca). |

No se probó la firma con un certificado **Developer ID** real ni la
notarización (no hay certificado en el Mac); la ruta endurecida se verificó con
firma ad-hoc `--options runtime` y los mismos entitlements. No se ejecutó la
suite completa de Rust ni se abrió la app en Apple Silicon; la app `arm64` no se
recompiló (el script y el mínimo son compartidos y el host `arm64` sí se
comprobó). El CDHash ad-hoc cambia entre builds (queda documentado en
`docs/INSTALL.md` y `docs/LIMITATIONS.md`); migrar a Developer ID queda como
paso operativo pendiente, sin romper el flujo ad-hoc actual.

## Dictado de voz con TinyASR (2026-12-30)

Rama de trabajo `nc/native-8710041317507405-1798640903699` desde `dev`/base
`04c796f` (v0.9.1 + Malibu). Windows 10.0.26300 x64, Rust 1.100.1, Node
24.22.3, Docker 29.10.2. TinyASR integrado desde crates.io `0.1.0`
(Apache-2.0, API/modelo v9, sin dependencias): modelo INT4 Zipformer, streaming
y pase completo, Silero VAD v5/v6, `tinylid` y `tinypar`. Captura con cpal
0.18.2 (WASAPI/CoreAudio/ALSA). Packs y ficheros compartidos fijados al commit
`0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239` de `TelegramMessenger/TinyASR`;
los SHA-256 de `.gz` coinciden con los LFS oids de Hugging Face y los del pack
por defecto + compartidos se calcularon sobre los ficheros descomprimidos.

### Checks ejecutados (Windows, tras el último cambio)

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| `cargo check --locked --all-targets --profile native-dev` | **OK** (solo aviso preexistente de `imap-proto`). |
| `cargo test -p native-code-core --profile native-dev stt:: -- --test-threads=1` | **OK — 12 passed, 0 failed, 2 ignored**: resampler 48k/44,1k (tono, antialias, passthrough), WAV estéreo + downmix + resample, unión de palabras/puntuación, variantes de idioma, descarga HTTP local (checksum OK, checksum erróneo sin instalar ni temporales, reintento tras 500, cancelación), estado/borrado, modelos ausentes. |
| Pruebas reales opcionales (`--ignored` con `NATIVE_CODE_STT_TEST_DATA`/`_WAV`) | **OK — 2 passed**. WAV TTS inglés de 5,18 s (22,05 kHz/16 bits): texto exacto «Hello, this is a test of native speech recognition inside the application.» en **441–573 ms** (pase completo, incluye carga de modelos, `tinylid` y transcripción) y **12 parciales + `Eou`** en **1,61 s** (streaming con el mismo `push_chunk` del worker). |
| `cargo test ... -p native-code-gpui --bin native-code --profile native-dev dictation -- --test-threads=1` | **OK — 5 passed**: estados del botón/indicador (grabando/parcial/transcribiendo/descarga/error), inserción del texto final en el cursor sin enviar, aviso sin habla, cancelación con `Esc`, página Ajustes → Voice con modelos y atajo. |
| `cargo test ... composer_motion_tests -- --test-threads=1` | **OK — 5 passed**: no se rompió el layout del composer ni el primer envío. |
| `cargo test ... settings::model -- --test-threads=1` | **OK — 7 passed**. |
| `cargo test ... keybindings_page_lists_the_live_shortcut_table -- --test-threads=1` | **OK — 1 passed**. |
| `npm run check:fast` | **OK** — higiene + 32 tests de scripts (29 pass, 3 skipped de macOS). |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** (94 archivos obligatorios, 515 enlaces en 62 `.md`, 258 `include`). |
| `cargo clippy ... --all-targets --profile native-dev` | **0 avisos en los archivos nuevos**. Con `-D warnings` sigue fallando por lints preexistentes ajenos: `native-code-core/src/malibu.rs:409`, `store/shared.rs:1688`, `web/service.rs:297`; `native-code-gpui/src/runtime.rs` (37, 71/72, 219, 359), `transcript/user_links.rs:30`, `transcript/activity_tests.rs:618`, `shell/onboarding.rs:920`. |
| Linux x64: Docker `ubuntu:20.04` + Rust 1.100.1, `libasound2-dev`, `cargo check --locked -p native-code-core --all-targets --profile native-dev` | **OK** (`Finished`, 1m42s de compilación). Compila cpal/ALSA y TinyASR en Linux x64. No se compiló la app GPUI completa de Linux en este hilo. |
| macOS | **No compilado ni probado**. Se actualizaron `scripts/bundle-native-macos.sh` (`NSMicrophoneUsageDescription`), `assets/branding/Entitlements.plist` (`com.apple.security.device.audio-input`) y las listas de licencias; falta validar CoreAudio/permiso en un Mac real. |
| Micrófono físico / permisos interactivos | **No probado**: no hay dispositivo/permiso interactivo en el entorno. La captura compila en Windows y Linux x64; el pipeline se verificó con WAV real. |

### Medidas

| Medida | Valor observado |
| --- | --- |
| Descarga inicial (pack `en-es-it-pt` + Silero + tinylid + tinypar) | **38.731.524 bytes** (36,9 MiB) comprimidos; **44.379.806 bytes** (42,3 MiB) en disco tras descomprimir. |
| Tamaño de modelos descomprimidos | `en-es-it-pt.tzf` 36.923.569 B; `silero_vad.onnx` 2.204.103 B; `tinylid.bin` 4.443.098 B; `tinypar.tpar` 809.036 B. |
| Transcripción de 5,18 s de voz (WAV 22,05 kHz → 16 kHz) | **441–573 ms** con `transcribe_wav` (carga de modelos + detección + pase completo, ~9–12× tiempo real). |
| Streaming en vivo (mismos 5,18 s, bloques de 100 ms) | **1,61 s** de CPU hasta `finish`, 12 `Partial`, `Eou=true` (~3,2× tiempo real). |
| RAM pico del test en vivo (idioma explícito, sin tinylid) | **98,5 MiB** (`PeakWorkingSet64`); `tinylid` añade ~31 MiB. |
| Tamaño del binario release de Windows | Base `04c796f` 135.002.624 B → nueva build local 138.655.232 B (**+3.652.608 B ≈ 3,5 MiB**). |

No se probó la app abierta con micrófono real ni la emisión de permisos de
macOS; el atajo `Ctrl+Alt+V`/`⌘⌥V` y el rebinding se cubren por los tests de
Keybindings y de la página Voice. Queda pendiente validar en cada escritorio
real (Windows/macOS/Linux) el permiso de micrófono y la captura con hardware.

## Email integrado: carga, avatares, papelera y envío con confirmación (2026-12-31)

Rama `nc/native-928923669228218-1798723545492` desde `dev`/base `4bf2665`
(v0.9.3). Windows 10.0.26300 x64, Rust 1.100.1. Diagnóstico sobre el código y
tests con servidores IMAP/SMTP mock locales (`mock.rs`); **no se tocó la base
`%APPDATA%\ai.esagra.nativecode\email\email.db` ni se abrió la app del usuario**.
El rediseño toma como referencia la tarjeta de aprobación de envío y el flujo
de lectura de OpenBot adaptados al sistema visual de Native Code.

### Checks ejecutados (Windows, tras el último cambio)

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| `cargo check --locked --all-targets --profile native-dev` | **OK** (solo aviso preexistente `dead_code` en `store/shared.rs:127` y aviso de `imap-proto`). |
| `cargo test -p native-code-core --lib --profile native-dev email:: -- --test-threads=1` | **OK — 88 passed, 0 failed**: sync poda UIDs desaparecidos, `fetch_body` elimina fila obsoleta con `NO_SUCH_MESSAGE_ERROR`, papelera/restaurar/borrado definitivo, archivo sobre `\All` con cache de atributo, `UID MOVE`/`UID COPY` validados (rechazan CR/LF), UTF-7 de carpetas, fallback de avatar con claves de caché separadas para favicon, solo https y validación de dominio del favicon, y badges de no leídos deduplicados por cuenta. Una pasada previa falló en `live::tests::connection_failure_backs_off_and_recovers_without_manual_action` por timeout de 3 s bajo carga; pasó aislada y en la repetición completa. |
| `cargo test -p native-code-gpui --bin native-code --profile native-dev email:: -- --test-threads=1` | **OK — 7 passed**: lista virtualizada, banner de imágenes remotas, confirmación inline de envío, confirmación de borrado definitivo y error de cuerpo con Retry. |
| `cargo test -p native-code-gpui --bin native-code --profile native-dev shell::email_live -- --test-threads=1` | **OK — 3 passed**: badge de no leídos en la navegación y geometría de paneles/compose. |
| `cargo test --manifest-path crates/native-code-gpui/Cargo.toml --bin native-code --profile native-dev app_log:: -- --test-threads=1` (tras el fix del hook de pánico) | **OK — 8 passed**: incluye `crash_marker_log_tail_includes_the_synchronously_written_panic_entry` (flush de la cola + entrada de pánico síncrona antes de leer la cola del log). |
| `npm run check:fast` | **OK** — 32 tests de scripts (29 pass, 3 skipped de macOS). |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones**. |

### Límites

- Sin credenciales reales ni servidor IMAP de usuario: todo lo verificado usa
  mocks locales (IMAP con IDLE/MOVE/UID SEARCH, SMTP de prueba). No se probó
  contra un proveedor real (Gmail, Outlook) en este entorno.
- No se capturaron capturas de la app en vivo: el directorio de datos aislado
  no tiene cuentas configuradas y no se abrió la app del usuario. La UI se
  verificó con tests de interacción GPUI (`debug_bounds` sobre nodos reales).
- Solo se comprobó Windows x64; no se ejecutó el target Linux/macOS en este
  hilo (el cambio no introduce APIs de SO: solo Rust estándar, SQLite, IMAP/SMTP
  y GPUI).

## Feedback voluntario e informes de crash opt-in (2026-12-31)

Rama `nc/native-7369160441463983-1798737346473` desde `dev`. Windows 10.0.26300
x64, Rust 1.100.1. Verificado sobre código real y mocks HTTP locales
(`TcpListener` en loopback); no se contactó `hooks.zeryn.pro` ni se abrió la app
del usuario. Aplica los guardrails de privacidad: install id completo visible en
el diálogo, backtrace y cola de log exactos y editables en el preview de crash,
y la app solo envía `kind: "feedback" | "crash"` (sin crear issues).

### Checks ejecutados (Windows, tras el último cambio)

| Comprobación | Resultado observado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| `cargo check --manifest-path crates/native-code-core/Cargo.toml --locked --all-targets --profile native-dev` | **OK** (solo el aviso preexistente `dead_code` en `store/shared.rs:127`). |
| `cargo check --manifest-path crates/native-code-gpui/Cargo.toml --locked --all-targets --profile native-dev` | **OK**. |
| `cargo test --manifest-path crates/native-code-core/Cargo.toml --lib --profile native-dev feedback:: -- --test-threads=1` | **OK — 10 passed**: endpoint por defecto y override, install id UUID v4 creado/persistido/normalizado/reemplazado si corrupto, payload schema 1 exacto, validación 4000/200, redacción de secretos + home/usuario, truncación visible de backtrace/cola de log, marcador saneado y ≤16 KB, marcadores corruptos borrados, payload crash con `details.crash` editado, POST único con cabeceras mínimas sin cookies y error HTTP 400 sin reintentos. |
| `cargo test --manifest-path crates/native-code-gpui/Cargo.toml --bin native-code --profile native-dev -- --test-threads=1 report:: shell::feedback:: app_log:: settings::model::tests::privacy` | **OK — 18 passed**: diálogo de feedback con UUID completo visible, POST único + confirmación con id + mensaje limpiado, Cancel sin POST, límites de longitud bloquean Send, preview de crash editable enviado verbatim + marcador borrado, Don't send / Turn off voluntary reports sin POST y marcador borrado; hook de pánico no escribe marcador con opt-in OFF y lo sanea con ON; opt-in OFF limpia marcadores obsoletos sin popup; marcador corrupto ignorado y borrado; aviso de crash con opt-in ON (Don't send sin POST; Send report = un POST `kind:"crash"` y borra marcador); botón del rail abre el diálogo; sección Privacy & feedback buscable y `voluntary_reports` OFF por defecto. |
| `cargo test --manifest-path crates/native-code-gpui/Cargo.toml --bin native-code --profile native-dev settings::layout_tests::privacy -- --test-threads=1` | **OK — 1 passed**: filas, toggle OFF→ON→OFF sin envíos. |
| `cargo test --manifest-path crates/native-code-gpui/Cargo.toml --bin native-code --profile native-dev -- --test-threads=1 settings::layout_tests::diagnostics settings::layout_tests::pages_never_repeat` | **OK — 2 passed**: botón `Report a problem` visible en Diagnostics y ningún id repetido en ninguna sección (incluida Privacy). |
| `npm run check:fast` | **OK** — 32 tests de scripts (29 pass, 3 skipped de macOS). |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** (enlaces Markdown de `docs/PRIVACY.md` incluidos). |

### Límites

- Sin servidor real: los POST se verifican contra mocks HTTP locales; el
  contrato con `hooks.zeryn.pro` (DevOps) es el schema 1 documentado en
  `docs/PRIVACY.md`.
- Solo se comprobó Windows x64; el código nuevo no usa APIs de SO específicas
  (solo `std::env::consts`, `std::fs`, `std::net` y `ureq`).
- No se probó visualmente la app en vivo (no se reinició la app del usuario);
  la UI se verificó con tests GPUI de interacción sobre nodos reales.

## Usage: cobertura de precios, suscripciones locales y pulido del dashboard (2026-12-31)

Rama `nc/native-2273328240229230-1798737712297` desde `dev`/base `53a05c5`
(v0.9.4). Windows 10.0.26300 x64, Rust 1.100.1. No se modificó la base real del
usuario (`%APPDATA%\ai.esagra.nativecode\native-code.db.gpui.sqlite3`): el
análisis de cobertura se hizo sobre una copia de solo lectura en `%TEMP%`. No se
mató ni reinició la app abierta.

### Cambios verificados

- `usage_ledger/pricing.rs`: precios documentados a 2026-12-31 (Anthropic Opus
  5.6 / Sonnet 5.6 / Mythos 5.x; Google Gemini 4 Carbon/Neon/Hydrogen; catálogo
  OpenCode Go actual con Qwen4 Max, LongCat-2.5, Hy4.1 Flash, Kimi K3.2 Flash,
  Muse Ember 1.1, SubQ Savant 1.4/1.5 y gratuitos de contribuidor; OpenDesign
  Router DeepSeek V4.1 Flash Eco y Kimi K3.2 Flash Eco; snapshots routed/
  uncensored de Malibu). `price_for` resuelve rutas `proveedor/modelo`, ids
  Claude con punto, `-latest`, fechas de 8 dígitos, sufijo de 4 dígitos válido
  (`MMDD`) solo si la base existe, y alias `opus` → `claude-opus-5-6`,
  `codex` → `gpt-6.3-astra`.
- `usage/subscriptions.rs` + `accounts/identity.rs` + `usage/{opencode,devin,pi}.rs`:
  detección **solo local** (sin HTTP) de Claude Code, Codex CLI, OpenCode Go,
  Devin y Pi; reutiliza la resolución de `opencode-go` (entorno, config,
  `auth.json`) y los parsers de identidad. Sin tokens ni correos en la salida.
- `usage_dashboard.rs`: tarjeta **Subscriptions**, tarjetas Priced/Unpriced
  turns, chip de unpriced excluidos, filas sin tarifa marcadas «Unpriced» +
  insignia «No list price» (nunca `$0`), anillos de foco y refresco en vivo por
  `usage_epoch` y firma stat de archivos locales (reloj de 1,5 s + foco de
  ventana).

### Checks ejecutados (Windows, tras el último cambio)

| Comprobación | Resultado observado |
| --- | --- |
| `cargo check --locked --all-targets --profile native-dev` | **OK** (solo aviso preexistente `dead_code` en `store/shared.rs:127` y aviso de `imap-proto`). |
| `cargo test -p native-code-core --lib --profile native-dev -- --test-threads=1 usage_ledger` | **OK — 15 passed, 0 failed**. Incluye precios nuevos, rutas de proveedor, `-latest`/fechas/sufijos y alias. |
| `cargo test -p native-code-core --lib --profile native-dev -- --test-threads=1 usage::` | **OK — 36 passed, 0 failed**. Incluye `usage::subscriptions::tests` (fixtures de Claude/Codex/OpenCode Go/Devin/Pi, precedencia de `OPENCODE_AUTH_CONTENT`, firma stat) y precedencia de clave OpenCode Go. |
| `cargo test -p native-code-core --lib --profile native-dev -- --test-threads=1 identity` | **OK — 30 passed, 0 failed**. Incluye helpers de plan/expiración de Claude y claims de Codex. |
| `cargo test -p native-code-gpui --bin native-code --profile native-dev -- --test-threads=1 usage_dashboard` | **OK — 5 passed, 0 failed**: totales/gráfico/desglose/nota faltante, estado vacío con tarjeta Subscriptions, tarjeta Subscriptions + filas Unpriced + layout, y refresco en vivo avanzando el reloj de 1,6 s tras registrar un turno y `note_usage_recorded()`. |
| `cargo test -p native-code-gpui --bin native-code --profile native-dev -- --test-threads=1 usage_page` | **OK — 2 passed, 0 failed**: budgets de Settings → Usage sin regresiones (un mensaje de consola del harness sobre un proceso hijo ya terminado, sin fallo). |
| `npm run check:fast` | **OK** — 32 tests de scripts (29 pass, 3 skipped de macOS) + higiene. |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** (94 archivos obligatorios, 520 enlaces en 62 `.md`, 254 includes en 862 `.rs`). |

### Cobertura sobre el ledger real (copia de solo lectura)

- Filas totales 682; filas con `has_token_data=1`: **630**; sin métricas: 52
  (incluye `opus` 4 y `codex` 1, que quedan fuera de totales como «missing
  usage», no como unpriced).
- **Antes:** 485/630 con coste en `cost_usd` (77,0 %); 145 sin tarifa:
  `deepseek-v4.1-flash-eco-1214` (75), `deepseek-v4.1-flash-1214` (43),
  `claude-opus-5-6` (18), `qwen4-35b-a3b-gsq-rco-iq3_xxs` (5),
  `claude-sonnet-5-6` (2), `deepseek-v4.1-flash-eco` (2).
- **Después (recalculando con la tabla nueva):** **625/630 con coste (99,2 %)**;
  único modelo sin tarifa: `qwen4-35b-a3b-gsq-rco-iq3_xxs` (modelo local de
  Strata, 5 filas), deliberadamente unpriced. Coste recalculado del rango:
  `$231.85` (el ledger guarda `$29.28` con los precios antiguos; las filas
  nuevas usan la tabla nueva).

### Detección local en este PC (solo archivos, sin red)

- **Claude Code**: `Claude Pro`, **Signed in**, origen `.credentials.json`
  (`expiresAt` 1798745996070, futuro respecto a la fecha de prueba).
- **Codex**: `ChatGPT Free`, **Expired**, origen `auth.json` (`exp`
  1798288436 s ya vencido).
- **OpenCode Go**: **no detectado** — no existe
  `~/.local/share/opencode/auth.json`, no hay `OPENCODE_AUTH_CONTENT` ni
  `OPENCODE_CONFIG_CONTENT`, `~/.config/opencode/opencode.json` solo declara
  proveedores `strata`/`strata-custom`, y el Vault/ajustes de Native Code no
  guardan una clave `opencode-go` (el listado del Vault no tiene entrada de
  OpenCode). La tarjeta lo muestra en «Not detected locally» junto a Devin y Pi.
- **Devin** y **Pi**: sin `credentials.toml` / `~/.pi/agent/auth.json`.

### Límites

- No se capturaron capturas de pantalla desde los tests: el `VisualTestContext`
  de test no tiene renderer headless en Windows; la UI se verificó con
  `debug_bounds` sobre nodos reales y aserciones de estado/layout.
- Solo se compiló y probó Windows x64. El código nuevo usa `std::fs`,
  `std::env` y rutas por `HOME`/`APPDATA` ya existentes; no añade APIs de SO.

## Single instance per data directory and grant hardening (2026-12-31)

Worktree `nc-native-3337969503989665-1798740906446` from `dev` (`53a05c5`,
v0.9.4). Windows 10.0.26300 x64, Rust 1.100.1, Node 24.22.3, Docker 29.10.2.
The observed 0.9.4 double launch overwrote `external-access.json` with a dead
endpoint and left the live instance unreachable from `native-code run/app`.

### What changed

- `crates/native-code-core/src/single_instance.rs`: per data-directory lock
  acquired in `main.rs` before backup restore, `Store::open_desktop`, Shell
  construction, external bridge start and shortcut registration. Windows uses
  a named mutex + named auto-reset focus event; macOS/Linux use
  `flock(LOCK_EX | LOCK_NB)` on `<data_dir>/native-code.instance.lock` and a
  Unix socket in the temp dir for focus requests. A second launch signals the
  primary, logs a message and exits 0 without touching DB or grant. The primary
  calls `shell::focus_existing` (restores hidden/minimized window and activates
  the app; Windows `tray::show` now uses `SW_RESTORE`). `--check-data` and CLI
  bridge subcommands never acquire the lock.
- Relaunch/update: `app_update::schedule_relaunch`, NSIS `/UPDATEPID` and
  `cx.restart()` start the new process only after the old one exits, so the
  lock is released by process death; no bypass flag is needed. Chat pop-ups and
  the dock are windows of the same process; there is no second-process
  "new window" launch.
- `external_bridge.rs`: `write_grant` uses a unique temp file + atomic rename
  with `sync_all`, no pre-delete. `Server::start` refuses to replace a grant
  whose loopback endpoint still accepts connections; a dead endpoint from a
  crashed instance is replaced normally. `Drop` still removes only its own
  token.

### `RefCell already borrowed` finding

The guard removes the double-launch path that built a second Shell and hit
"That shortcut is already in use by another app" (log 19:01:49). The
`ERROR : RefCell already borrowed` lines are a separate pre-existing issue:
the same app log shows them for single-instance sessions hours before the
repro (e.g. pid 20900 from 17:39 at 17:47, 17:57, 18:02) and for earlier pids
(42596, 16128, 25136), and they continue after the double launch. They occur
during normal use without a second process, so they are outside this fix and
are documented here as a known separate panic log.

### Checks run (Windows, after the last edit)

| Check | Observed result |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK**. |
| `cargo check --manifest-path crates/native-code-gpui/Cargo.toml --locked --all-targets --profile native-dev` | **OK**; only the pre-existing `dead_code` warning in `store/shared.rs:127` and the `imap-proto` future-incompat warning. |
| `cargo test -p native-code-core --lib --profile native-dev single_instance -- --test-threads=1` | **OK — 3 passed, 0 failed**: second acquire rejected and signals focus; release allows a new instance; stale lock/socket recovered. |
| `cargo test -p native-code-core --lib --profile native-dev external_bridge::tests -- --test-threads=1` | **OK — 15 passed, 0 failed**: second start does not overwrite a live grant; dead grant replaced atomically with no temp leftovers; existing grant/MCP/CLI tests pass. |
| `npm run check:fast` | **OK** — 32 script tests (29 pass, 3 macOS-only skipped). |
| `node scripts/check-repo.mjs` | **OK — 6 checks**. |
| Linux x64 (Docker `native-code-linux`, Rust 1.100.1, `libssl-dev` installed ad hoc for core's native-tls) `cargo check -p native-code-core --lib --profile native-dev` and `cargo check -p native-code-gpui --bin native-code --profile native-dev` | **OK** (only pre-existing `store/shared.rs:127` warning). The Unix `flock`/socket code and Linux gpui paths compile. |

### Limits

- Not compiled or tested on macOS in this thread (no Mac available): the
  Unix module is shared with Linux and compiles on Linux, but AppKit window
  activation and the macOS single-instance lock were not run on a Mac.
- No live GUI double-launch was performed because the user's app was open; the
  behavior is covered by the deterministic lock and grant tests and by the
  main-path guard placement (verified by compilation/unit tests).

## Hito 0 — Confiar: aprobaciones, sesión, Vault, onboarding, tests y LTO (2027-01-01)

Worktree `NativeCode-wt-hito0` (rama `feat/trust-quality-security-onboarding`,
base `dev` `23e680d`, Native Code v0.9.5). Windows 10.0.26300 x64, Rust 1.100.1,
Node 24.22.3. Cambios sin commitear de un hilo anterior (GLM 5.4) revisados y
completados en la misma rama.

### Qué cambió

- **Aprobación humana de escrituras de conectores** (`connectors/approval.rs`,
  `connectors/tools.rs`, `connectors/service.rs`, `connectors_bridge.rs`,
  `runtime/remote/bridge.rs`, `native-code-host/src/tools.rs`): las acciones
  `CREATE/UPDATE/DELETE/SEND/...` pausan en una tarjeta nativa Allow once / Deny
  (espera 300 s) en la sesión del turno; `confirm: true` se acepta y se ignora;
  sin sesión falla cerrado; el fin del turno cancela la tarjeta; timeouts de
  CLI/MCP/Codex a 540 s; turnos remotos muestran la tarjeta en el escritorio.
- **Identidad de sesión en CLI/MCP externos** (`external_bridge.rs`,
  `bot/bridge.rs::TurnCredential`): un proceso heredado dentro de un turno usa
  `NATIVE_CODE_APP_*` y falla cerrado si la app ya no lo acepta; nunca cae al
  grant.
- **`backup.export` sin passphrase como argumento** (`backup/mod.rs`
  `export_with_vault`, `bot/api.rs`, `bot/bridge.rs`, `shell/app_commands.rs`):
  la app genera la passphrase (OsRng, 43 caracteres), la guarda en el Vault
  (`Native Code backup <yyyy-mm-dd HH:MM>`, ruta del archivo en notas), devuelve
  solo `{path, bytes, vaultEntry}`; un `passphrase` entrante se rechaza sin
  eco; sin Vault listo falla accionable y no exporta; si el export falla se borra
  la entrada recién creada.
- **Export/import del Vault en Settings → Vault** (`settings/pages/vault.rs`,
  `settings/mod.rs`, `shell/settings.rs`): grupo Move your vault con Export
  (passphrase enmascarada + confirmación, diálogo nativo de guardar, executor de
  fondo, aviso) e Import (diálogo nativo de abrir, passphrase enmascarada,
  confirmación previa, merge existente, aviso con contadores), línea de ayuda
  Windows/macOS/Linux, anillo de foco y sin animación.
- **«Describe tu Bot» y team packs** (`bot/describe.rs`, `bot/packs.rs`,
  `bots/creator.rs`, `bots/creator_tests.rs`, entradas en `bots/mod.rs`,
  `onboarding.rs`, `shell/onboarding.rs`, `shell/sidebar_list.rs`,
  `settings/pages/bots.rs`): borrador determinista sin red ni LLM con tarjeta
  de revisión editable antes de guardar; 5 packs (devops, email, research,
  release, support) con 3 Bots y sala, preview sin efectos y aplicación con
  nombres únicos (nunca sobrescribe por defecto).
- **Tests GPUI**: `ComposerMotion` con reloj fijado en tests; el watcher global
  de interacciones no se registra en tests; `ProjectGit` sin watcher del SO en
  tests; `remote::set_default_connections` no se pisa en tests; candidato de
  sandbox testeable; `AskService`/Vault e interacciones serializados con
  `INTERACT_TEST_LOCK`; tests de máquina con `MACHINE_TEST_LOCK`; caché de
  presupuestos validada con `Weak`; expectativas actualizadas en
  `transcript::phases` y en la escritura de `bot_blocks` de `bots::tests`;
  `projected_model_id` unifica la proyección de `provider:id` en lecturas y
  guardados compartidos; el shell de tests ya no inicializa `connectors` ni
  `email` globales (el estado de un test se filtraba al siguiente en la misma
  suite); test de login shell robusto por familia de shell.
- **Arreglos de core preexistentes**: `backup/collect.rs` cuenta mensajes desde
  `bot_blocks` para sesiones con marca de fila y solo usa `blocks_json` para las
  legacy; tests de `store::bots` escriben filas reales (o quitan la marca para
  el caso legacy); los tests de grant de `external_bridge` ignoran una
  credencial `NATIVE_CODE_APP_*` heredada del harness.
- **LTO y arranque** (`Cargo.toml` `[profile.release]`, `package-host.sh`,
  `shell.rs` pasos `Startup:` extra, `external_bridge.rs` sonda de grant 60 ms,
  `docs/PERFORMANCE.md`): thin LTO + 1 CGU; ejecutable release 131 122 176 B
  frente a 139 361 280 B (−5,9 %); build en frío 975 s; arranque medido (ver
  abajo).
- **Docs**: `ROADMAP.md` (Hito 0 y F6 al día), `LIMITATIONS.md`,
  `ARCHITECTURE.md`, `MCP.md`, `BOTS.md`, `PROACTIVITY.md`, `INBOX.md`,
  `CLI.md`, `ASK_SCREEN.md`, `EMAIL.md`, `CONNECTORS.md`, `BACKUP.md`,
  `VAULT.md`, `PERFORMANCE.md`, `CHANGELOG.md` `[Unreleased]`.

### Comandos y resultados reales (después del último cambio de cada área)

| Comprobación | Resultado |
| --- | --- |
| `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --lib --profile native-dev -- backup::tests:: store::bots::tests:: -- --test-threads=1` | **13 passed, 0 failed** (incluye `round_trip_restores_threads_bots_memory_settings_and_artifacts`, que pasaba aislado y fallaba en suite por la cuenta de mensajes con `bot_blocks`) |
| `... -p native-code-core --lib --profile native-dev -- backup::tests app_access::tests bot::describe bot::packs -- --test-threads=1` | **44 passed, 0 failed** |
| `... -p native-code-core --lib --profile native-dev -- connectors:: connectors_bridge:: interact::` (paralelo) | **74 passed, 0 failed** |
| `... -p native-code-core --lib --profile native-dev external_bridge::tests -- --test-threads=1` | **19 passed, 0 failed** (tras ignorar `NATIVE_CODE_APP_*` heredado en los tests de grant) |
| `NATIVE_CODE_CHROMIUM_PATH="C:/Program Files/Google/Chrome/Application/chrome.exe" cargo test ... -p native-code-core --lib --profile native-dev browser::integration_tests` | **2 passed, 0 failed**. Sin esa variable falla en este equipo porque el Edge instalado (159.0.4402.78) sale con código 15/0 en `--headless=new` aun con un perfil vacío; es un problema del navegador del host, no del test. No se fija el `PATH` en el test porque el descubrimiento de Edge es el comportamiento real en Windows. |
| `cargo test ... -p native-code-gpui --bin native-code --profile native-dev settings::pages::vault::tests -- --test-threads=1` | **5 passed, 0 failed** |
| `... operators_backup...` `operator_backup_actions_export_inspect_and_stage_a_restore` | **1 passed, 0 failed** |
| `... bots::creator_tests -- --test-threads=1` | **3 passed, 0 failed** (7,65 s) |
| `... shell::onboarding::tests -- --test-threads=1` | **7 passed, 0 failed** |
| Suite GPUI completa serial: `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev -- --test-threads=1` (primera pasada, binario anterior al último cambio del shell de tests) | **1487 passed, 4 failed, 0 ignored** en 1453,82 s (28 min 10 s). Los 4 fallos (`email::ui::tests::email_list_virtualizes_two_hundred_messages`, `email::ui::tests::trash_actions_confirm_before_permanent_delete`, `marketplace::gpui_tests::marketplace_cards_cover_loading_busy_error_and_grid_columns`, `marketplace::gpui_tests::marketplace_shows_apps_and_reveals_connection_settings_from_its_header`) pasan aislados; la causa fue el estado global de `connectors`/`email` que dejaba un `Shell` de tests anterior. El shell de tests ya no inicializa esos dos servicios globales y la suite se repitió (ver fila siguiente). |
| Suite GPUI completa serial (segunda pasada, binario recompilado tras el último cambio de `shell.rs`/`external_bridge.rs`): mismo comando `-- --test-threads=1` | **1491 passed, 0 failed, 0 ignored** en 1327,09 s (22 min 07 s de test; 1328 s de pared). Los 4 fallos de la primera pasada (email/marketplace) quedan resueltos al no inicializar los `Shell` de test los servicios globales de `connectors`/`email`. |
| Suite `native-code-core` completa: `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --lib --profile native-dev` | **1616 passed, 2 failed, 8 ignored** en 78,06 s. Los 2 fallos son los tests de integración del navegador real (`browser::integration_tests::cli_bridge_drives_the_shared_browser_like_a_provider_turn` y `real_browser_end_to_end_fixture_workflow`) por el Edge del host (sale con código 15/0 en headless); con `NATIVE_CODE_CHROMIUM_PATH` apuntando al Chrome instalado pasan **2/2** (fila anterior). Los 4 fallos preexistentes de `HEAD` (`backup::tests::round_trip_…`, `browser::…cli_bridge…`, `store::bots::tests::desktop_work_…`, `store::bots::tests::published_visuals_…`) quedan resueltos; los 2 `checkpoint::tests` que fallaban bajo carga pasaron. |
| `cargo check --locked --all-targets --profile native-dev --manifest-path crates/native-code-gpui/Cargo.toml` | **OK** (exit 0), solo el warning preexistente `store/shared.rs:127`. |
| `cargo clippy --manifest-path crates/native-code-gpui/Cargo.toml --locked --all-targets --profile native-dev` | **exit 0**; sin avisos nuevos. Quedan avisos preexistentes (core 5, gpui 13/21 en tests) en `store/shared.rs`, `malibu.rs`, `store/shared/window.rs`, `app_log.rs`, `bots/rooms.rs`, `report.rs`, `runtime.rs`, `settings/pages/privacy.rs`, `shell.rs:9572`, `transcript*`, `main.rs`, `shell/feedback.rs`, `shell/onboarding.rs:938`, `usage_dashboard.rs` (todos presentes en `HEAD`). |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (tras formatear `terminal.rs`). |
| `npm run check:fast` | **OK** — 32 tests: 29 pass, 3 skipped (macOS), 0 fail. |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones**, 534 enlaces. |
| Fallos paralelos: 3 × ejecución con paralelismo por defecto de los módulos antes inestables (`shell::app_commands::tests`, `shell::needs_you_tests`, `conversation::interaction::tests`, `bot_chat_renders…`, `a_connected_app_write_waits…`, `bots::tests::machine`, `bot_automations_actions_respect…`, `composer_motion_tests`) | **35 passed, 0 failed** en cada una (20,26 / 21,30 / 20,13 s) |
| Build release con LTO: `cargo build --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --release --bin native-code` (target temporal) | **OK en 975 s**; `native-code.exe` 131 122 176 B; `--version` → `Native Code 0.9.5` |
| Arranque release (6 s, perfil temporal aislado, `--dev-data`) | perfil usado: **2,06–2,36 s CPU** (1.er s 0,92–0,97 s, 2.º 1,00–1,14 s); primera ejecución con onboarding: **3,92–4,09 s**; primer frame 676–677 ms; `Shell::new` 75 ms en frío y 301–310 ms en caliente, con 261 ms de espera en la sonda del grant (reducida a 60 ms). **Objetivo <1,5 s no alcanzado.** |
| `rustfmt --check` en archivos propios (edición 2021 core, 2024 GPUI) | limpio (los últimos retoques de `shell.rs`/`external_bridge.rs` se pasan antes de commitear) |

### No ejecutado o límites

- No se compiló ni probó en macOS ni en Linux en este hilo (solo se compiló
  Windows x64). El código nuevo no añade APIs de SO fuera de `cfg(...)`; el
  `#[cfg(windows)]` de los tests de Vault/DPAPI ya existía como patrón.
- No se abrió la app para ver las tarjetas nuevas (aprobación de conectores,
  export/import del Vault, creador de Bot/packs) a ojo; se cubren con tests GPUI
  por `debug_bounds`/estado. La instancia instalada del usuario no se tocó.
- No se ejecutó la matriz de verificación en vivo (Telegram, conectores con
  cuentas reales, claves de búsqueda de pago, triggers de Composio, Instabox,
  micrófono, Computer Use en macOS/X11) ni la firma de código (requieren
  credenciales/hardware).
- `backup.restore` no lee solo la entrada del Vault: se lee la passphrase a mano
  (Settings → Vault) y se pasa. El import del Vault en UI exige passphrase ≥8;
  los exports ligados al sistema (`None`) solo se importan por API de core.
- La suite GPUI completa se volvió a ejecutar tras el último cambio de
  `shell.rs` y `external_bridge.rs`: **1491 passed, 0 failed, 0 ignored**
  (`--test-threads=1`, 1327,09 s). La suite completa de core se ejecutó una
  vez en paralelo: 1616 passed, 2 failed (solo los dos tests del navegador real
  por el Edge roto de este host; con Chrome pasan) y 8 ignored. `clippy` no
  falla pero deja avisos preexistentes que no se tocaron.

## Account UI premium y pulido OIDC (2027-01-01)

Worktree `NativeCode-worktrees/nc-native-6682659538191174-1798830503031`
(rama `nc/native-6682659538191174-1798830503031`, base `dev` `84ddc8a`,
Native Code v0.9.5). Windows 10.0.26300 x64.

### Qué cambió

- **UI premium de Account** (`cloud_ui.rs`, `onboarding.rs`,
  `settings/pages/account.rs`, `shell/account.rs`): helpers compartidos
  (`account_emblem`, `error_emblem`, `signing_tile` con spinner `pulse`
  sutil, `account_button` primario/secundario con `focus_visible` y hover,
  `account_header`, `account_feature`, `inline_error`, `profile_avatar_ringed`),
  tarjetas con degradado y jerarquía clara en onboarding (signed out /
  signing in / error + Retry + Continue in local / signed in con avatar,
  email, Manage account y Sign out) y en Settings → Account (mismos estados,
  perfil, relay, Sign out y enlaces de privacidad). La fila de cuenta del
  sidebar/rail muestra avatar con punto de sesión, subtítulo por estado,
  chevron animado con hover, foco visible y `aria_label`; compacto con
  spinner/dot según estado. `Continue in local` sigue disponible en todos
  los estados de onboarding y el modo local no hace red.
- **OIDC** (`crates/native-code-core/src/cloud/`): `CloudConfig.ui_locales`
  (default `en`, override `NATIVE_CODE_AUTH_UI_LOCALES`, vacío lo omite) se
  añade como `ui_locales` a la URL de autorización; la página de callback del
  listener loopback es ahora una tarjeta oscura con marca, icono OK/error,
  `role="status"`/`"alert"`, animación que respeta `prefers-reduced-motion` y
  copy "You can close this tab" / retorno a Native Code. Revisado el flujo
  completo (listener antes del navegador, timeout de 300 s, cancelación,
  error OIDC/red, reintento con discovery+PKCE+state+nonce nuevos).
- **Tests**: core `cloud::tests` (+ `ui_locales` default/override/vacío,
  captura del param en el flujo real simulado, página de callback premium,
  reintento tras error y proveedor inalcanzable); GPUI `shell::account::tests`
  (+ spinner en onboarding/Settings, Manage account, cancelar y sign-out
  volviendo a signed-out con local disponible).
- **Docs**: `docs/ACCOUNTS.md` (flujo OIDC, `ui_locales`, tabla de
  configuración, code map) y `CHANGELOG.md` `[Unreleased]`.

### Comandos y resultados reales (después del último cambio)

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (sin diffs) |
| `cargo check --locked --all-targets --profile native-dev --manifest-path crates/native-code-gpui/Cargo.toml` | **OK** (exit 0; solo warning preexistente `store/shared.rs:127`) |
| `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --lib --profile native-dev -- cloud::tests -- --test-threads=1` | **33 passed, 0 failed** (incluye los 5 tests nuevos/actualizados de `ui_locales`, callback, retry y offline) |
| `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev -- shell::account::tests -- --test-threads=1` | **7 passed, 0 failed** |
| `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --bin native-code --profile native-dev -- shell::onboarding::tests -- --test-threads=1` | **7 passed, 0 failed** |
| `npm run check:fast` | **OK** — 32 tests: 29 pass, 3 skipped (macOS), 0 fail |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones**, 565 enlaces en 67 archivos |

### No ejecutado o límites

- No se abrió la app ni se hizo verificación visual con captura (se cubre con
  tests GPUI deterministas por `debug_bounds`/estado; la instancia abierta del
  usuario no se tocó).
- No se compiló ni probó en macOS/Linux en este hilo (solo Windows x64). El
  código nuevo no añade APIs de SO nuevas.
- El login real contra Zitadel (botones Google/GitHub y branding) no se
  ejercitó; los tests usan el proveedor OIDC mock en loopback. La app solo
  envía `ui_locales=en` y no hardcodea proveedores sociales.

## Tarjetas web y trabajos en segundo plano compactos (2027-01-01)

Worktree `NativeCode-worktrees/nc-native-1047246804235892-1798841994286`
(rama `nc/native-1047246804235892-1798841994286`, base `dev` `4e13da9`,
Native Code v0.9.5). Windows 10.0.26300 x64.

### Qué cambió

- **Búsquedas web agrupadas (`transcript/tools/web.rs`)**: la cabecera es una
  sola fila de 30 px (icono, `Searched the web`, nº de resultados, primera
  consulta/+N y chevron) con `aria-expanded`, foco visible y animación de
  chevron respetando reduced-motion; por defecto plegada. Desplegada muestra
  cada búsqueda como fila compacta con resultados en filas de 28 px
  (favicon + título + host/fecha, enlace clicable); los snippets quedan tras
  **Show snippets** y el resto de resultados tras **Show N more results**.
- **Tarjetas web individuales (`web_search`, `web_fetch`, `web_docs`)**: una
  fila compacta (favicon/título/host o consulta + estado + chevron) con
  detalles solo al clic; preview Markdown reducida por defecto (360
  caracteres/4 filas) tras **Show details**, fallback de texto plano acotado
  (280 caracteres) y guía desplegable. Errores y cancelaciones conservan su
  panel compacto.
- **Tarjeta de trabajo en segundo plano (`transcript/job_card.rs`)**: cabecera
  de una fila de 32 px (tile de 24 px, título, tipo, duración/código de salida,
  estado y chevron); el cuerpo (comando, salida hasta `MAX_DETAIL_LINES=80`,
  hechos) solo se monta al desplegar. La tarjeta viva de un trabajo en curso
  usa la misma fila compacta con reloj y comando bajo demanda. Nota de fallo
  acotada a 2 líneas.
- **Bandeja del compositor (`conversation/background_tasks.rs`)**: filas de
  28 px con título + anillo de estado + reloj en una línea, 3 filas visibles
  antes del scroll; el popover Workers mantiene la lista completa con comando.
- **Tests**: métricas compactas y estados plegado/desplegado en
  `transcript::tools::web::tests` (incluye `cards_start_compact_and_expansion_reveals_details`),
  `transcript::activity_tests`, `transcript::dedupe_tests` y
  `conversation::background_tasks::tests` (incluye
  `ledge_rows_are_compact_and_scroll_after_three`). `CHANGELOG.md`
  `[Unreleased]` (Changed) actualizado.

### Comandos y resultados reales (después del último cambio)

| Comprobación | Resultado |
| --- | --- |
| `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all -- --check` | **OK** (sin diffs) |
| `cargo check --locked --all-targets --profile native-dev --manifest-path crates/native-code-gpui/Cargo.toml` | **OK** (exit 0; solo warning preexistente `store/shared.rs:127`) |
| `cargo test ... --bin native-code --profile native-dev -- transcript::tools::web::tests --test-threads=1` | **21 passed, 0 failed** |
| `cargo test ... -- transcript::activity_tests --test-threads=1` | **16 passed, 0 failed** |
| `cargo test ... -- transcript::dedupe_tests --test-threads=1` | **8 passed, 0 failed** |
| `cargo test ... -- conversation::background_tasks::tests --test-threads=1` | **6 passed, 0 failed** |
| `npm run check:fast` | **OK** — 32 tests: 29 pass, 3 skipped (macOS), 0 fail |
| `node scripts/check-repo.mjs` | **OK — 6 comprobaciones** (579 enlaces en 67 archivos) |

### No ejecutado o límites

- No se abrió la app ni se capturaron pantallas reales; los tests GPUI
  deterministas por `debug_bounds` cubren alturas compactas, plegado y
  expansión. La instancia abierta del usuario no se tocó.
- No se compiló ni probó en macOS/Linux en este hilo (solo Windows x64). El
  código nuevo no añade APIs de SO nuevas.
