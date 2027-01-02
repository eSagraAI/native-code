# Desarrollo y verificación local

Guía práctica para trabajar en Native Code en Windows, ejecutar las
comprobaciones locales y entender el flujo de ramas. Las reglas de contribución
están en [`CONTRIBUTING.md`](../CONTRIBUTING.md); el plan por fases, en
[`ROADMAP.md`](ROADMAP.md).

## Plataforma objetivo actual

- **Objetivo activo: Windows 10/11 x64**. El desarrollo y la verificación se
  centran en Windows durante las fases F0–F5.
- **Linux x86_64**: versión de escritorio soportada; compilar, probar y empaquetar
  está en [`INSTALL.md`](INSTALL.md#linux).
- **macOS** (Intel x86_64 y Apple Silicon arm64, macOS 12.3 o posterior): versión
  de escritorio soportada; compilar, empaquetar y sus límites están en
  [`INSTALL.md`](INSTALL.md#macos). Se verificó en un Mac Intel; el cruce a
  arm64 se compila y empaqueta, pero no se ha ejecutado en Apple Silicon.
- Los componentes heredados aún sin adaptar (app móvil Expo y host remoto
  TypeScript) **no forman parte de este repositorio público**; se mantienen
  fuera de Git (`.gitignore`) hasta abordarlos en F4.

## Entorno de desarrollo (Windows)

Requisitos:

| Herramienta | Notas |
| --- | --- |
| Node.js 22+ (recomendado 24) | Solo para scripts, pruebas y empaquetado. La raíz no tiene dependencias npm: **no** hace falta `npm install`. |
| Rust estable MSVC | Toolchain `stable-x86_64-pc-windows-msvc` con `rustfmt` y `clippy`. |
| Visual Studio Build Tools | Carga de trabajo «Desarrollo para escritorio con C++» (`link.exe`, `rc.exe`, SDK de Windows). |
| Git | Flujo de ramas, hooks y scripts de pruebas que crean repos temporales. |
| `gh` (opcional) | Para crear PRs e issues desde la terminal. |

Instalación de componentes Rust si faltan:

```powershell
rustup default stable-x86_64-pc-windows-msvc
rustup component add rustfmt clippy
```

### `cargo` no está en el `PATH`

En Windows es frecuente que `rustup` deje los binarios en
`%USERPROFILE%\.cargo\bin` sin añadirlos al `PATH` de la sesión. Los scripts del
proyecto (`scripts/cargo-env.mjs`) detectan esa carpeta automáticamente y la
añaden al entorno de los procesos hijos:

- `npm run check` (y `check:fast`, `check:scripts`);
- `npm run dev` y `npm run build`;
- las pruebas de `scripts/native-dependencies.test.mjs`.

Para ejecutar `cargo` manualmente, añade la carpeta al `PATH` de tu terminal:

```powershell
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
```

## Comandos principales

Ejecuta siempre desde la raíz del repositorio, salvo que se indique lo contrario.

| Comando | Qué hace |
| --- | --- |
| `npm run dev` | Compila con el perfil `native-dev` y lanza la app con datos de desarrollo aislados. Acepta argumentos tras `--` (`--cwd RUTA`, `--fixture`, `--interactions-fixture` para sembrar en modo debug las superficies de interacción, background jobs e hilo lanzado, `--jobs-fixture` para los hilos de background jobs, hilos lanzados y búsquedas divididas, `--native-code-data`, etc.). En Windows lanza `crates\native-code-gpui\target\native-dev\native-code.exe`. |
| `npm run build` | Compila en perfil `release` y no abre la app. En Windows deja `crates\native-code-gpui\target\release\native-code.exe`. |
| `npm test` | Pruebas de los scripts Node.js (`scripts/*.test.mjs`) con `node --test`. |
| `npm run check` | Comprobación completa: higiene, pruebas Node.js y Rust (`fmt`, `clippy` y tests). |
| `npm run check:fast` | Higiene + pruebas Node.js, sin Rust. |
| `npm run check:scripts` | Solo pruebas Node.js. |
| `npm run check:repo` | Solo higiene del repositorio (incluye sincronía de versión). |
| `npm run version:check` | Comprueba que `package.json`, Cargo y `Cargo.lock` comparten versión. |
| `npm run version:set -- X.Y.Z` | Actualiza la versión en `package.json`, Cargo y `Cargo.lock`/móvil. |
| `npm run release -- --dry-run` | Genera y verifica artefactos de release Windows sin publicar. Ver [`RELEASES.md`](RELEASES.md). |
| `npm run release` | Publica la release actual con `gh release create` (requiere clave de firma y `makensis`). |
| `npm run update:keygen` | Genera la clave privada Ed25519 propia fuera del repo e imprime la pública. |
| `npm run hooks:install` | Activa `.githooks/pre-push` como hook local de Git. |

Scripts adicionales:

- `node scripts/package-native.mjs windows <exe> <salida>` genera el instalador
  NSIS por usuario (requiere `makensis` en `PATH`; la versión se lee de
  `package.json` o de `NATIVE_CODE_VERSION`). El instalador, la firma
  Authenticode opcional, las claves y el feed están en
  [`RELEASES.md`](RELEASES.md).
- `scripts/release-native.mjs` (`npm run release`) orquesta build release,
  empaquetado, firma, checksums, feed `latest.json` firmado, verificación con el
  cliente Rust y publicación con `gh release create`; `--dry-run` hace todo
  salvo publicar. Detalle en [`RELEASES.md`](RELEASES.md).
- `scripts/perf/` contiene utilidades heredadas de perfilado orientadas a macOS;
  su portada a Windows está pendiente (F6). Ver
  [`scripts/perf/README.md`](../scripts/perf/README.md).

## Qué hace `npm run check`

`scripts/check.mjs` ejecuta en este orden, deteniéndose en el primer fallo:

1. `node scripts/check-repo.mjs` — higiene del repositorio:
   - existencia de documentos, plantillas, hooks y assets obligatorios;
   - ningún workflow ni YAML de workflow en `.github/`
     ([ADR 0004](adr/0004-ci-local-sin-actions.md));
   - todos los `include_str!` / `include_bytes!` literales de `crates/**/*.rs`
     apuntan a archivos existentes;
   - todos los enlaces locales relativos de los `.md` del repositorio existen
     (ignorando bloques de código y enlaces externos).
2. Pruebas Node.js: todos los `scripts/*.test.mjs` con `node --test`. Las
   pruebas que necesitan `cargo`/`rustc` se omiten si no están instalados; en
   Windows las pruebas exclusivas de macOS se omiten solas.
3. Si **no** se pasa `--fast` ni `--scripts-only`:
   - `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check`
   - `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui -p native-code-host --all-targets --profile native-dev -- -D warnings`
   - `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev`
   - `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-host --profile native-dev`
   - `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- --test-threads=1`

El perfil `native-dev` (`opt-level = 1`, `debug = 0`, `incremental = false`)
está definido en `crates/native-code-gpui/Cargo.toml`. La primera compilación
descarga y compila las dependencias (puede tardar varios minutos); las
siguientes son incrementales. El workspace usa `--locked`: si cambias una
dependencia, actualiza el lockfile con Cargo y commitea ambos archivos.

Las pruebas de `native-code-gpui` se ejecutan en serie (`--test-threads=1`)
porque varias tocan estado global de la UI y de la plataforma. Las pruebas de
`native-code-core` pueden ejecutarse en paralelo.

## Hook `pre-push`

`.githooks/pre-push` ejecuta la comprobación local antes de cada push:

- con `cargo` disponible (en `PATH` o en `~/.cargo/bin`): `node scripts/check.mjs`;
- sin `cargo`: `node scripts/check.mjs --fast`.

Instalación y bypass:

```powershell
npm run hooks:install
# bypass puntual:
$env:NATIVE_CODE_SKIP_HOOKS = "1"; git push
```

`hooks:install` escribe `core.hooksPath=.githooks` en la configuración **local**
del repo. Eso sustituye en este repositorio cualquier `core.hooksPath` global
(por ejemplo, un hook personal de `commit-check`). Para volver al global:

```powershell
git config --local --unset core.hooksPath
```

## Flujo de ramas

Resumen (detalle en [`CONTRIBUTING.md`](../CONTRIBUTING.md)):

- `main`: estable; solo entra por PR de integración desde `dev`.
- `dev`: desarrollo diario.
- `feat/<scope>`, `fix/<scope>`, `docs/<scope>`, `chore/<scope>`: ramas cortas
  para cambios grandes, con PR a `dev`.
- Integración `dev → main` con plantilla
  `.github/PULL_REQUEST_TEMPLATE/integration.md` y squash merge.
- Después de integrar, resincronizar `dev`:

  ```powershell
  git switch dev
  git fetch origin
  git reset --hard origin/main
  git push --force-with-lease origin dev
  ```

Antes de abrir un PR:

```powershell
npm run check:fast   # mínimo si no tocas Rust o no tienes toolchain
npm run check        # recomendado siempre que haya Rust disponible
```

Registra los resultados relevantes en el PR y, cuando cambie el estado general
de verificación, en [`VERIFICATION.md`](VERIFICATION.md).

## Pruebas y cobertura

### Rust

- `native-code-core`: motor sin UI. Cubre proveedores, store SQLite, Git/SCM,
  checkpoints, búsqueda, cuentas, automatizaciones, visuales, enlace móvil, etc.
- `native-code-gpui`: shell GPUI. Cubre vistas, análisis de editor, menús,
  terminal, notificaciones, preferencias y plataforma.
- Algunas pruebas requieren un entorno real y están marcadas `#[ignore]` (por
  ejemplo, lectura de preferencias del escritorio instalado o SSH loopback con
  variables `NATIVE_CODE_TEST_*`). No se ejecutan en `npm run check`.
- Las pruebas no hacen llamadas en vivo a los proveedores de agentes: usan
  fixtures y procesos simulados. La verificación en vivo es manual y se anota en
  [`VERIFICATION.md`](VERIFICATION.md).

- `native-code-host`: host de máquinas remotas (macOS, Linux y Windows). Sus
  pruebas hablan por HTTP con un host real en loopback y un agente simulado.
  Se ejecutan en Windows, macOS y Linux (`cargo test --manifest-path
  crates/native-code-gpui/Cargo.toml -p native-code-host`; `tests/ssh.rs` se
  salta si no hay `NATIVE_CODE_TEST_SSH_TARGET`). Se empaqueta con
  `scripts/package-host.sh` en macOS/Linux y con
  `scripts/package-host-windows.ps1` en Windows x64;
  `scripts/test-host-ssh.sh` prueba la instalación por SSH en contenedores. En
  un Linux x64, `scripts/package-host.sh --arch arm64` compila `linux-arm64`
  cruzado en un contenedor `ubuntu:20.04` (ver
  [`RELEASES.md`](RELEASES.md#paquetes-del-host)).

### Scripts Node.js

- `scripts/dev-native.test.mjs`: runner de desarrollo (reconstrucción,
  reinicios, señales, argumentos).
- `scripts/bundle-native-macos.test.mjs`: empaquetado de macOS (se omite en
  Windows o sin bash).
- `scripts/package-native.test.mjs`: empaquetador multiplataforma.
- `scripts/native-update.test.mjs`: versiones, sincronía de versión, parser de
  CHANGELOG, feed/firma Ed25519-Minisign (acepta y rechaza manipulación),
  checksums, plantilla NSIS, Authenticode y argumentos de publicación.
- `scripts/native-dependencies.test.mjs`: guarda que prohíbe `zed-scap` y
  captura de pantalla en GPUI; usa `cargo`/`rustc` reales y se omite si faltan.

### Qué no cubre `npm run check`

- Compilación de la app en modo release ni ejecución interactiva de la UI
  (`npm run build`, `npm run dev`).
- Empaquetado real con Authenticode (requiere certificado) ni publicación real
  de una release en GitHub; el flujo se ensaya con `npm run release -- --dry-run`
  y el instalador NSIS se prueba localmente en Windows.
- Actualizaciones contra el feed real publicado; la verificación de firma,
  hash, versión y feed está cubierta por tests y por el ejemplo offline.
- El componente heredado excluido de la publicación: la app móvil Expo
  (pendiente de F4).
- Pruebas en vivo con proveedores, máquinas remotas o dispositivos móviles.

## Componentes heredados excluidos (F4)

La app móvil (`mobile/`) es una fuente heredada que todavía no está adaptada ni
verificada. Se ha retirado del árbol público y está en `.gitignore`; el
protocolo de enlace (`crates/mobile-link`) sí permanece en el workspace. El host
remoto heredado (`host/`) se sustituyó por `crates/native-code-host`. El plan
para el móvil está en [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md) y en la fase F4 de
[`ROADMAP.md`](ROADMAP.md).

## Bundles, assets y versionado

- **Bundles del editor**: `native-editor.js`, `native-format.js`,
  `editor-palettes.json` y `settings-arcade.js` están en
  `crates/native-code-gpui/assets/` y se incrustan en el binario. Se regeneran
  desde `scripts/editor-tools/` (proyecto Node separado con su propio
  `package.json`/`package-lock.json`; nunca en la raíz de runtime) con:
  - `npm ci --prefix scripts/editor-tools` (una vez, con red);
  - `npm run editor:build` (regenera los cinco artefactos y
    `scripts/editor-tools/sources.lock.json`);
  - `npm run editor:check` (detecta deriva sin necesitar `node_modules`; ya se
    ejecuta dentro de `npm run check`).

  No edites los bundles a mano. El proyecto de herramientas usa `esbuild`
  0.28.2, CodeMirror/Lezer, Prettier y las fuentes locales adaptadas de
  `scripts/editor-tools/src/`; los globals del intérprete son `nativeCode*` y
  `NativeArcade`. La licencia generada es
  `crates/native-code-gpui/assets/native-editor.LICENSE.txt`.
- **Marca**: `assets/branding/` contiene los SVG fuente (logotipo y símbolo) y
  los iconos generados; `crates/native-code-gpui/assets/native-code.png` es el
  icono embebido en la app. `npm run branding` regenera PNG/ICO/ICNS desde los
  SVG (requiere Edge/Chrome). `crates/native-code-gpui/build.rs` incrusta
  `assets/branding/icon.ico` en el `.exe` de Windows. Ver
  [`BRANDING.md`](BRANDING.md).
- **Versión**: `package.json` (raíz) es la fuente única (`0.2.0` es la próxima
  versión). `npm run version:set -- <versión>` sincroniza
  `crates/native-code-gpui/Cargo.toml`, `crates/mobile-link/Cargo.toml` y
  `Cargo.lock`, y `node scripts/check-repo.mjs` rechaza derivas. El `build.rs`
  de `native-code-gpui` lee `package.json`, comprueba que coincide con Cargo y
  define `NATIVE_CODE_VERSION`; `--version`, Ajustes y el updater usan ese
  valor. Los encabezados de [`CHANGELOG.md`](../CHANGELOG.md)
  (`## [versión]`) alimentan «What's new» y las notas del feed.
- **Empaquetado y releases**: [`RELEASES.md`](RELEASES.md) describe el
  instalador NSIS por usuario, los metadatos del ejecutable, la firma
  Authenticode opcional, las claves Ed25519 propias, el feed `latest.json`
  firmado y el proceso `npm run release` (con `--dry-run`), en local.
- **Actualizaciones**: el updater solo se activa en builds que incrustan
  `NATIVE_CODE_UPDATER_PUBKEY` (y usan `NATIVE_CODE_UPDATER_ENDPOINT`, por
  defecto el `latest.json` de la última release de GitHub); las builds locales
  sin clave quedan sin updater. Verifica la firma del feed, la firma del
  instalador, su SHA-256 y su tamaño antes de aplicar el instalador NSIS
  silencioso con `/UPDATEPID`.

## Releases

El proceso local, reproducible y propio (sin Tauri) está
detallado en [`RELEASES.md`](RELEASES.md):

1. **CHANGELOG**: pasar `## [Unreleased]` a `## [x.y.z] - YYYY-MM-DD` (Keep a
   Changelog) con los cambios de usuario; dejar `## [Unreleased]` vacío.
2. **Versión única**: `npm run version:set -- x.y.z` (sincroniza `package.json`,
   Cargo y `Cargo.lock`); comprobar con `npm run version:check` y
   `native-code --version`.
3. **Verificación**: registrar los checks reales de la pasada en
   [`VERIFICATION.md`](VERIFICATION.md) (fmt, Clippy estricto, tests dirigidos,
   `npm run check:fast`, build `release`).
4. **Build y artefactos**: `npm run release -- --dry-run` compila release,
   incrusta la clave pública, genera el portable, el instalador NSIS
   `NativeCode_<versión>_x64-setup.exe`, `SHA256SUMS.txt`, `latest.json` firmado
   y `RELEASE_NOTES.md`, y verifica el conjunto con el verificador Rust. Con
   `NATIVE_CODE_UPDATE_SIGNING_KEY` la firma es la definitiva; sin clave en
   seco se usa una clave efímera no publicable. La firma Authenticode se aplica
   si hay variables `NATIVE_CODE_AUTHENTICODE_*`.
5. **Publicar**: commit + push y `npm run release` (invoca
   `gh release create vX.Y.Z` con el portable, el instalador, checksums, feed,
   notas, `--target` y `--latest`). Requiere `makensis`, `gh` autenticado y la
   clave privada fuera del repositorio.
6. **Comprobar**: URL de los assets accesible, SHA-256 correcto, `latest.json`
   en `releases/latest/download/latest.json`, instalación/actualización real en
   Windows y `dev` sincronizado con `main`.

## Fork GPUI (`vendor/gpui-pre*`)

Los crates `gpui-pre*` se fijan a la instantánea upstream declarada en
`scripts/gpui-fork/upstream.lock.json` (crates.io 0.3.9, Zed
`93d745668805029476e6d7fbb19652116fed51de`). Los cambios locales **no** se
editan directamente en `vendor/`: viven como parches en
`scripts/gpui-fork/patches/*.patch` y `vendor/` se materializa desde ellos.

```sh
npm run gpui:check                    # offline, incluido en npm run check
node scripts/gpui-fork/sync.mjs verify # reconstruye y compara (requiere red)
node scripts/gpui-fork/sync.mjs extract build/gpui-upstream
node scripts/gpui-fork/sync.mjs materialize build/gpui-next
node scripts/gpui-fork/sync.mjs export build/gpui-upstream
```

`sync.mjs export` regenera parches y `local.lock.json`; tras editar un parche o
cambiar de versión upstream hay que ejecutar `verify` y `npm run check`. El
inventario completo por archivo, los motivos y la lista de comprobación manual
de Windows están en [`GPUI_FORK.md`](GPUI_FORK.md). Las guardas de seguridad
(`dependency_guard.rs` y el `compile_error!` de `vendor/gpui-pre/build.rs`) y
la prueba `scripts/native-dependencies.test.mjs` son obligatorias.

## Resolución de problemas

- **`cargo` no encontrado**: usa `npm run check:fast` o añade
  `%USERPROFILE%\.cargo\bin` al `PATH`; los scripts ya lo buscan.
- **Primer `npm run check` lento**: es normal; compila dependencias Rust.
- **Error de enlazado en Windows (`link.exe` / `rc.exe`)**: faltan las Visual
  Studio Build Tools con C++ o el SDK de Windows. Abre una terminal nueva tras
  instalarlas.
- **`include_str!` roto o enlace Markdown roto**: `npm run check:repo` indica
  archivo y línea. Los includes se resuelven relativos al `.rs`; los enlaces,
  relativos al `.md`.
- **El hook `pre-push` no salta**: comprueba
  `git config --local --get core.hooksPath`; debe devolver `.githooks`. En
  Windows Git ejecuta el hook con su propio `sh` (Git Bash).
- **Acentos raros en la consola de PowerShell**: algunas terminales muestran mal
  UTF-8 aunque los archivos estén bien; usa Windows Terminal o
  `chcp 65001`. Los documentos y el código deben guardarse en UTF-8.
- **Pruebas GPUI en Windows**: la suite completa se ejecutó en Windows en la
  base inicial; consulta [`VERIFICATION.md`](VERIFICATION.md) y
  [`LIMITATIONS.md`](LIMITATIONS.md) para los resultados y límites vigentes.
