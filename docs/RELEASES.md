# Releases, instalador y actualizaciones

Guía del proceso propio de Native Code para empaquetar, firmar, publicar y
actualizar la aplicación en Windows 10/11 x64 **en local, sin Tauri y
sin reutilizar el feed ni las claves del proyecto original**. Las builds
locales de desarrollo quedan sin firma Authenticode y sin updater activo salvo
que se configuren las variables indicadas. La app de Linux y la de macOS se
añaden al mismo feed, de forma opcional, con
[`--linux-packages`](#app-de-linux) y [`--macos-packages`](#app-de-macos).

## Esquema de versiones y fuente única

- **Formato:** SemVer `MAJOR.MINOR.PATCH` (`0.2.0` es la versión actual). El
  empaquetador acepta además pre-releases `X.Y.Z-preview.N` para pruebas
  internas; el canal público del feed es siempre `stable`.
- **Fuente única:** `package.json` (`version`). `scripts/version.mjs` mantiene
  sincronizados `crates/native-code-gpui/Cargo.toml` (`[workspace.package]`),
  `crates/mobile-link/Cargo.toml` y las entradas de workspace de
  `crates/native-code-gpui/Cargo.lock`. `crates/native-code-gpui/build.rs` lee
  `package.json`, falla la compilación si Cargo no coincide y expone la versión
  como `NATIVE_CODE_VERSION` (la que usan `--version`, Ajustes y el updater).
- **Cambiar de versión:**

  ```powershell
  npm run version:set -- 0.2.0
  npm run version:check
  ```

  `node scripts/check-repo.mjs` (y por tanto `npm run check:fast`/`check`)
  incluye `version:check` y rechaza cualquier deriva.
- **CHANGELOG:** se mantiene [Keep a Changelog](../CHANGELOG.md). Al preparar
  una release se mueve `## [Unreleased]` a `## [X.Y.Z] - YYYY-MM-DD` y se deja
  `## [Unreleased]` vacío. La app incrusta `CHANGELOG.md` y su parser
  (`notifications/app_update.rs`) lee `## [versión]` con fecha opcional para
  «What's new»; el script de release extrae el mismo cuerpo Markdown para las
  notas del feed y de GitHub.

## Artefactos

El proceso local (`npm run release`) genera en `dist/v<versión>/`:

| Archivo | Descripción |
| --- | --- |
| `native-code-<versión>-windows-x64.exe` | Ejecutable portable (copia firmable del binario release). |
| `NativeCode_<versión>_x64-setup.exe` | Instalador NSIS por usuario. |
| `SHA256SUMS.txt` | SHA-256 de portable e instalador en formato `sha256sum` (`<hex>  <archivo>`). |
| `latest.json` | Feed de actualizaciones JSON firmado (ver abajo). |
| `native-code-host-{darwin,linux}-{x64,arm64}.tar.gz` y su `.sha256` | Native Code Host: lo que la app instala en un Mac o Linux al añadirlo. |
| `native-code-host-windows-x64.zip` y su `.sha256` | Native Code Host para Windows x64 (`native-code-host.exe`); se usa por el relay o por URL, sin instalador automático. |
| `native-code-<versión>-linux-x64.tar.gz`, `native-code_<versión>_amd64.deb`, `NativeCode_<versión>_amd64.AppImage` | App de Linux. Solo con `--linux-packages` (ver [App de Linux](#app-de-linux)). |
| `NativeCode_<versión>_{x64,arm64}.dmg` y `.zip` o `.app.tar.gz` (con su `.sha256`) | App de macOS. Solo con `--macos-packages` (ver [App de macOS](#app-de-macos)). |
| `RELEASE_NOTES.md` | Notas de la release para `gh release create --notes-file`. |

Metadatos del ejecutable: `crates/native-code-gpui/build.rs` incrusta
`assets/branding/icon.ico` (ID 1) y un recurso `VERSIONINFO` con
`ProductName`/`FileDescription` «Native Code», `FileVersion`/`ProductVersion`
(`x.y.z`), `CompanyName`, `InternalName`, `OriginalFilename` y copyright. El
instalador NSIS declara a su vez `VIProductVersion` (`x.y.z.0`, o la secuencia
en previews) y los mismos metadatos.

## Instalador NSIS

`scripts/native-installer.nsi` se renderiza desde
`scripts/package-native.mjs` (`renderWindowsInstaller`):

- **Por usuario, sin administrador:** `RequestExecutionLevel user` e
  instalación por defecto en `%LOCALAPPDATA%\Programs\Native Code`
  (sobrescribible con `/D=RUTA`, que NSIS exige como último argumento).
- **Accesos directos:** menú Inicio (`Native Code.lnk`) y escritorio. El
  desinstalador queda en `$INSTDIR\Uninstall.exe`.
- **Registro:** `HKCU\Software\Native Code` (`InstallDir`, `Version`) y
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\NativeCode`
  (`DisplayName`, `DisplayVersion`, `Publisher`, `DisplayIcon`,
  `InstallLocation`, `UninstallString`, `QuietUninstallString`, `NoModify`,
  `NoRepair`).
- **Actualización controlada:** el updater ejecuta el instalador con
  `/S /UPDATEPID=<pid> /D=<carpeta>`. El instalador espera al proceso anterior,
  renombra el ejecutable a `native-code.previous.exe`, coloca el nuevo y
  restaura el anterior si el intercambio falla; al terminar relanza la app. Un
  fallo muestra error y conserva el ejecutable previo.
- **Desinstalación conserva datos:** elimina ejecutable, marcador
  `native-install.json`, licencias, accesos directos y claves de registro. Los
  datos de usuario (`%APPDATA%\ai.esagra.nativecode`) solo se borran si se pide
  explícitamente: en modo interactivo pregunta con **No** por defecto; en
  silencio (`/S`) no toca los datos salvo `/DELETEUSERDATA=1`.
- **Requisito de empaquetado:** `makensis` en `PATH` (NSIS 3.x; en Windows se
  puede instalar con `winget install --id NSIS.NSIS --exact` y añadir
  `C:\Program Files (x86)\NSIS` al `PATH`). Para empaquetar un binario ya
  compilado sin publicar:

  ```powershell
  $env:Path = "C:\Program Files (x86)\NSIS;$env:Path"
  $env:NATIVE_CODE_VERSION = "0.2.0"   # opcional; por defecto lee package.json
  node scripts/package-native.mjs windows crates/native-code-gpui/target/release/native-code.exe dist
  ```

### Firma Authenticode opcional

Las builds locales sin variables de firma quedan **sin firmar** (Windows
SmartScreen puede avisar). Si existen credenciales, `package-native.mjs` y
`release-native.mjs` firman el ejecutable del stage (antes de comprimirlo en el
instalador), el portable y el instalador final con `signtool`:

| Variable | Uso |
| --- | --- |
| `NATIVE_CODE_AUTHENTICODE_CERT` | Ruta a un `.pfx` de firma de código. |
| `NATIVE_CODE_AUTHENTICODE_PASSWORD` | Contraseña del `.pfx` (obligatoria con `CERT`; nunca se imprime). |
| `NATIVE_CODE_AUTHENTICODE_SHA1` | Alternativa: huella SHA-1 de un certificado del almacén de Windows. |
| `NATIVE_CODE_SIGNTOOL` | Ruta opcional a `signtool.exe` si no está en `PATH` (Windows Kits). |
| `NATIVE_CODE_AUTHENTICODE_TIMESTAMP` | URL RFC 3161 (por defecto `http://timestamp.digicert.com`). |
| `NATIVE_CODE_SKIP_SIGNTOOL_VERIFY` | `1` omite `signtool verify /pa /v` (no recomendado). |

No se puede definir `CERT` y `SHA1` a la vez. Los secretos y certificados viven
fuera del repositorio; `.gitignore` excluye `secrets/`, `*.key.json`, `.pfx`,
`.p12`, `.pem` y `.env*`.

## Feed de actualizaciones y firma propia

`latest.json` se publica como asset de la GitHub Release (`v<versión>`) y se
sirve por HTTPS en
`https://github.com/eSagraAI/native-code/releases/latest/download/latest.json`.
La URL del endpoint se puede cambiar en tiempo de compilación con
`NATIVE_CODE_UPDATER_ENDPOINT`.

```json
{
  "schema": 1,
  "app_id": "ai.esagra.nativecode",
  "channel": "stable",
  "version": "0.2.0",
  "published_at": "2026-12-20T00:00:00.000Z",
  "notes": "cuerpo Markdown de ## [0.2.0] del CHANGELOG",
  "targets": {
    "windows-x86_64-nsis": {
      "filename": "NativeCode_0.2.0_x64-setup.exe",
      "url": "https://github.com/eSagraAI/native-code/releases/download/v0.2.0/NativeCode_0.2.0_x64-setup.exe",
      "sha256": "<64 hex en minúsculas>",
      "size": 12345678,
      "signature": "<base64 de la firma Minisign prehashed del instalador>"
    }
  },
  "signature": "<base64 de la firma Minisign prehashed del feed>"
}
```

- **Algoritmo:** Ed25519 en formato Minisign **prehashed** (`ED` +
  BLAKE2b-512 del contenido), implementado en Rust con `minisign-verify` y en
  Node con `node:crypto` (sin dependencias npm). Se rechazan firmas legacy no
  prehashed.
- **Firma del feed:** firma sobre la serialización JSON canónica de todos los
  campos excepto `signature` (claves ordenadas, sin espacios, UTF-8, escapes
  estándar). El script y el cliente Rust implementan la misma canonicalización,
  por lo que el formato del archivo puede ser legible sin invalidar la firma.
- **Firma del paquete:** firma independiente del instalador (comentario
  confiable `timestamp:…\tfile:<nombre>\tprehashed`); el feed fija además su
  SHA-256 y tamaño.
- **Validación del cliente (`native-code-core/src/app_update`):** exige HTTPS
  sin credenciales, `schema == 1`, `app_id` y `channel` esperados, target
  coincidente, versión SemVer estrictamente mayor que la actual, nombre de
  archivo sin rutas, URL cuyo último segmento coincide con el archivo,
  SHA-256 hexadecimal de 64 caracteres, tamaño en rango, y verifica las dos
  firmas y el SHA-256 antes de instalar (y de nuevo justo antes de aplicar).
  Cualquier manipulación de feed, firma, hash o bytes se rechaza.

### Claves

La clave privada **nunca** va al repositorio; la pública se incrusta en la build
en tiempo de compilación mediante `NATIVE_CODE_UPDATER_PUBKEY`.

```powershell
npm run update:keygen
# crea %USERPROFILE%\.native-code\update-key.json (0600) e imprime:
# NATIVE_CODE_UPDATER_PUBKEY=<base64 de 42 bytes: "Ed" + key_id(8) + pubkey(32)>

$env:NATIVE_CODE_UPDATE_SIGNING_KEY = "$env:USERPROFILE\.native-code\update-key.json"
```

`node scripts/update-key.mjs generate --out RUTA` exige una ruta fuera del
repositorio; `public [--key RUTA]` vuelve a imprimir la clave pública. No se
reutilizan claves ni el formato de clave de Tauri/Monocode: la clave pública
antigua (base64 de un archivo Minisign con comentario) se rechaza.

**Rotación:** las builds existentes solo confían en la clave incrustada en su
binario. Para rotar, publica una última versión firmada con la clave antigua
que incorpore la nueva clave (flujo de bootstrap manual), o pide a los usuarios
reinstalar la nueva release.

### Variables de entorno

| Variable | Ámbito | Uso |
| --- | --- | --- |
| `NATIVE_CODE_UPDATE_SIGNING_KEY` | release (Node) | Ruta a la clave privada Ed25519; obligatoria para publicar de verdad. |
| `NATIVE_CODE_UPDATER_PUBKEY` | build Rust | Clave pública Minisign de 42 bytes en base64; sin ella el updater queda desactivado. El script la fija automáticamente al compilar. |
| `NATIVE_CODE_UPDATER_ENDPOINT` | build Rust / release | Endpoint HTTPS del feed; por defecto `https://github.com/eSagraAI/native-code/releases/latest/download/latest.json`. |
| `NATIVE_CODE_RELEASE_REPO` / `--repo` | release | Repositorio `owner/name` para URLs y `gh` (por defecto `eSagraAI/native-code`). |
| `NATIVE_CODE_VERSION` | `package-native.mjs` CLI | Sobrescribe la versión leída de `package.json` para empaquetar previews locales; el binario debe declarar la misma versión. |
| `SOURCE_DATE_EPOCH` | scripts | Fecha Unix fijada para `published_at` y comentarios de firma. |

## Flujo en la aplicación

- **Comprobación:** al arrancar y cada 4 horas en segundo plano (sin modales ni
  avisos si falla), más bajo demanda desde **Ajustes → General → Check for
  updates** o el menú. Si la build no tiene clave pública, el estado indica que
  las actualizaciones automáticas no están configuradas.
- **Estado en Ajustes:** muestra comprobando, «You're on the latest version»,
  «Native Code X is available» con botón **Update to X**, descarga con
  porcentaje, instalación o el último error. El aviso discreto es la fila del
  pie de la barra lateral («Update to vX» / progreso) mientras hay una
  actualización accionable.
- **Descarga e instalación:** la descarga y la verificación corren en el
  ejecutor de fondo (la UI no se bloquea); se escribe en un directorio temporal
  y se verifican tamaño, SHA-256 y firma. Al instalar se guarda el marcador
  `native-code.installedUpdate` y las notas en `native-code.nativeReleaseNotes`;
  en Windows se lanza el instalador silencioso con `/UPDATEPID` y se cierra la
  app para que el instalador intercambie el ejecutable y la relance. Si falla,
  se limpia el marcador, se informa del error y la app sigue utilizable. Al
  arrancar la versión nueva, `consume_installed_update` muestra una sola vez el
  aviso «Updated to X» y «What's new» usa el texto del CHANGELOG o, si falta,
  las notas guardadas del feed.
- **Configuración y CHANGELOG:** se conservan las claves `native-code.*` y el
  parser de `CHANGELOG.md`; no hay preferencias nuevas obligatorias.

## Publicar una release (local)

Requisitos: Windows 10/11 x64, Rust MSVC, Node 22+, `gh` autenticado, `makensis`
en `PATH`, árbol limpio y commit ya empujado a `dev`/`main` según el flujo.

1. Actualiza `CHANGELOG.md`: mueve `[Unreleased]` a `## [X.Y.Z] - YYYY-MM-DD` y
   deja `[Unreleased]` vacío.
2. Sincroniza la versión con `npm run version:set -- X.Y.Z`.
3. Ejecuta la verificación local (`npm run check`; como mínimo `check:fast`,
   `fmt`, Clippy y tests dirigidos) y registra los resultados reales en
   [`VERIFICATION.md`](VERIFICATION.md).
4. Compila los cinco paquetes del host en tus equipos (ver «Paquetes del
   host») y cópialos a `dist/host` en Windows, o pásalos con
   `--host-packages <carpeta>`. Deben estar los cinco paquetes y sus
   `.sha256`:

   ```sh
   # Mac Intel: darwin-x64 y darwin-arm64
   # (una vez: rustup target add aarch64-apple-darwin)
   # Conserva el clon y su target/ entre releases: las builds pasan a ser incrementales.
   scripts/package-host.sh --out dist/host
   scripts/package-host.sh --arch arm64 --out dist/host

   # Linux x64: en un contenedor almalinux:8 (glibc 2.28)
   scripts/package-host.sh --out dist/host

   # Linux arm64: en OTRO contenedor, ubuntu:20.04 (glibc 2.30+, cruzado, sin qemu, ~3 min)
   # (una vez: apt install gcc-aarch64-linux-gnu g++-aarch64-linux-gnu
   #  y rustup target add aarch64-unknown-linux-gnu)
   scripts/package-host.sh --arch arm64 --out dist/host

   # Windows x64: en el PC de la release (PowerShell)
   powershell -ExecutionPolicy Bypass -File scripts/package-host-windows.ps1 --out dist/host
   ```

5. Prueba en seco el release (no publica nada; sin clave usa una clave efímera
   solo para verificar el flujo):

   ```powershell
   npm run release:dry
   # o con tu clave real, que además deja el feed firmado definitivo:
   $env:NATIVE_CODE_UPDATE_SIGNING_KEY = "$env:USERPROFILE\.native-code\update-key.json"
   npm run release -- --dry-run
   ```

   El script exige los cinco paquetes del host y su SHA-256, compila release
   con `NATIVE_CODE_UPDATER_PUBKEY` incrustada, empaqueta con NSIS, aplica
   Authenticode si está configurado, genera `SHA256SUMS.txt`, `latest.json` y
   `RELEASE_NOTES.md`, y verifica el feed y el instalador con
   `cargo run … --example verify_native_update` (el mismo verificador Rust del
   cliente).
6. Commit y push de los cambios de versión/CHANGELOG y publica con:

   ```powershell
   $env:NATIVE_CODE_UPDATE_SIGNING_KEY = "$env:USERPROFILE\.native-code\update-key.json"
   npm run release
   ```

   Sin `--dry-run` el script exige la clave privada, los cinco paquetes del
   host en `dist/host` (o `--host-packages <carpeta>`) con su SHA-256
   verificado, comprueba que el árbol esté limpio y el tag no exista, y ejecuta
   `gh release create vX.Y.Z` con el portable, el instalador, `SHA256SUMS.txt`,
   `latest.json`, las notas y `--target <commit actual> --latest`.
7. Comprueba la release publicada: assets descargables, SHA-256 de
   `SHA256SUMS.txt`, feed en `releases/latest/download/latest.json` y una
   instalación/actualización real desde la versión anterior.

### Paquetes del host

No hay GitHub Actions: `scripts/package-host.sh` compila `native-code-host` en
la máquina donde se ejecuta y deja `native-code-host-<os>-<arch>.tar.gz` y su
`.sha256` en `--out` (por defecto `dist/host`). Con `--arch` compila la otra
arquitectura. En Windows x64, `scripts/package-host-windows.ps1` compila en
release sin LTO con el mismo perfil (`CARGO_PROFILE_RELEASE_STRIP=symbols`,
`LTO=false`, `CODEGEN_UNITS=16`), comprueba `--version` contra la versión del
workspace y deja `native-code-host-windows-x64.zip` (con
`native-code-host.exe`, `LICENSE`, `NOTICE` y
`docs/licenses/LICENSE-CUA-DRIVER-MIT`) más su `.sha256` en `--out` (o `-Out`,
por defecto `dist/host`):

- **Mac Intel** (`darwin-x64`): `scripts/package-host.sh`; y `darwin-arm64` con
  `scripts/package-host.sh --arch arm64` tras
  `rustup target add aarch64-apple-darwin`. Ambos se compilan con
  `MACOSX_DEPLOYMENT_TARGET=12.3`, el mismo mínimo que la app
  (`LSMinimumSystemVersion`).
- **Linux x64** (`linux-x64`): `scripts/package-host.sh` dentro de un contenedor
  con glibc 2.28 (p. ej. `almalinux:8`) para que el paquete arranque en
  cualquier distribución.
- **Linux arm64** (`linux-arm64`): compílalo cruzado en x64 dentro de un
  contenedor `ubuntu:20.04` con `gcc-aarch64-linux-gnu`,
  `g++-aarch64-linux-gnu` y `rustup target add aarch64-unknown-linux-gnu`, y
  ejecuta `scripts/package-host.sh --arch arm64 --out /out`. Tarda unos 3 min
  (frente a ~45 min con emulación) y el binario pide glibc 2.30 o posterior
  (Ubuntu 20.04+, Debian 11+, RHEL 9+). Si necesitas glibc 2.28 también en
  arm64, usa `almalinux:8` con `--platform linux/arm64` (emulado con qemu).
- **Windows x64** (`windows-x64`): `powershell -ExecutionPolicy Bypass -File
  scripts/package-host-windows.ps1 --out dist/host` con Rust MSVC en Windows
  x64. El paquete no lleva updater (como el resto de hosts): la app no lo
  instala por SSH; se descomprime y se usa con `native-code-host.exe relay key`
  y `service install` (ver [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md)).

Copia los cinco paquetes (con sus `.sha256`) a `dist/host` en el PC de la
release. `npm run release` comprueba antes de compilar que están todos y que
cada SHA-256 coincide; si falta alguno o no cuadra, se detiene.

**Tiempos**: los paquetes de Linux y macOS se pueden compilar en paralelo antes
de lanzar `npm run release`; el build release de Windows domina el total
(~15 min con Cargo caliente, ~35 min en frío). Conservar el clon y `target/` del
Mac, el volumen Docker `native-code-linux:/work` y los contenedores/volúmenes de
los hosts hace que las releases siguientes sean incrementales.

### App de Linux

Es opcional: sin `--linux-packages`, `npm run release` hace la release de Windows de
siempre. Para incluirla, compila antes los paquetes de la misma versión en un
contenedor con glibc 2.31, que es lo que fija la distribución más antigua en la que
arrancan. Desde Windows, con Docker Desktop:

```powershell
docker build -t native-code-linux scripts/linux
docker run --rm -v "${PWD}:/src:ro" -v native-code-linux:/work `
  -v "${PWD}/dist/linux:/out" -e NATIVE_CODE_UPDATER_PUBKEY native-code-linux
npm run release -- --linux-packages dist/linux
```

- `NATIVE_CODE_UPDATER_PUBKEY` tiene que ser la **misma clave pública** que usa la
  release (`-e` la pasa desde el entorno). Sin ella los paquetes funcionan, pero su
  updater queda desactivado y lo dice en Ajustes.
- La release comprueba que están los tres paquetes de esa versión con su `.sha256`,
  los firma con la clave del feed y añade a `latest.json` los objetivos
  `linux-x86_64-deb` y `linux-x86_64-appimage`.
- Cómo se actualiza cada uno: el **AppImage** se sustituye a sí mismo; el **.deb** se
  instala con `pkexec dpkg -i`, que pide la contraseña; el **tarball** no se
  actualiza solo, avisa de que hay versión nueva y dónde descargarla. Lo mismo dice
  cualquier paquete si el feed no trae su objetivo, como en una release solo de
  Windows.
- **arm64**: el mismo Dockerfile en una máquina arm64 deja los paquetes `arm64`. Si
  la carpeta trae alguno, la release exige los tres.

### App de macOS

Es opcional, igual que Linux: sin `--macos-packages`, la release de Windows no
cambia. Se compila en un Mac (Intel o Apple Silicon) con
`scripts/package-macos.sh`, una vez por arquitectura (ver
[`INSTALL.md`](INSTALL.md#macos)):

```sh
scripts/package-macos.sh --out dist/macos --arch x64
scripts/package-macos.sh --out dist/macos --arch arm64
```

y se publica con `npm run release -- --macos-packages dist/macos`, con
`NATIVE_CODE_UPDATER_PUBKEY` en el entorno al compilar, como en Windows y
Linux. La release:

- comprueba que cada arquitectura presente tiene su `.dmg` y su `.zip` o
  `.app.tar.gz`, cada uno con su `.sha256` válido; si falta algo o no cuadra, se
  detiene. `x64` es Intel y `arm64` Apple Silicon;
- añade a `latest.json` solo los objetivos `darwin-x86_64-app` y
  `darwin-aarch64-app` de los `.app.tar.gz` presentes, que solo existen en
  builds firmados con Developer ID y notarizados. Un `.dmg`/`.zip` ad-hoc se
  publica como descarga, sin objetivo en el feed: la app avisa de la versión
  nueva y enlaza a la descarga;
- copia los `.dmg`/`.zip`/`.app.tar.gz` a los assets de la release con su
  `SHA256SUMS.txt`, y las notas dicen si la build es ad-hoc (hay que abrirla una
  vez con «Abrir igualmente» en Ajustes del Sistema → Privacidad y seguridad);
- no toca los artefactos de Windows ni de Linux.

Para que exista `.app.tar.gz` hace falta `APPLE_SIGNING_IDENTITY` con una
identidad **Developer ID Application** y credenciales de notarización
(`APPLE_API_KEY_PATH`, `APPLE_API_KEY`, `APPLE_API_ISSUER`); sin ellas el
script firma ad-hoc y genera `.dmg` y `.zip`. La firma con endurecimiento de
runtime usa `assets/branding/Entitlements.plist` con solo
`com.apple.security.device.audio-input` para el dictado (sin JIT ni memoria
ejecutable sin firma); el bundle declara `NSMicrophoneUsageDescription`. Igual que con Linux, la release
firma cada paquete con la clave del feed; el updater de macOS verifica además la
firma del `.app` descargado con `codesign` y `spctl` antes de sustituirlo.

> **Privacidad y reproducibilidad:** no se publican binarios ni claves en el
> repositorio (`dist/`, `*.exe`, `latest.json` y `secrets/` están ignorados).
> Las builds locales sin `NATIVE_CODE_UPDATER_PUBKEY` no descargan
> actualizaciones y las que no tienen certificado Authenticode quedan sin
> firmar; se indica en las notas de la release.

## Pruebas automatizadas

- `scripts/native-update.test.mjs`: versiones/comparación, sincronización de
  versión, parser de CHANGELOG, canonicalización JSON, firma y verificación
  Ed25519/Minisign (acepta y rechaza manipulación de feed, firma, hash y
  tamaño), metadatos de artefactos, checksums, plantilla NSIS y Authenticode,
  y la entrada de macOS en la release (ad-hoc en las notas, `.app.tar.gz` solo
  como objetivo del feed).
- `crates/native-code-core/src/app_update/tests.rs`: feed firmado, objetivos y
  versión, rechazo de feed/firma/hash/paquete manipulados, validación de
  identidad/canal/esquema/URL/nombre/tamaño y claves.
- `crates/native-code-gpui/src/notifications/app_update.rs`: parser de
  `CHANGELOG.md` y aviso de actualización instalada.
- `crates/native-code-gpui/src/notifications/updater.rs`: estados y acciones
  del updater en Ajustes, gate de cierre y versión incrustada.
- `crates/native-code-core/examples/verify_native_update.rs`: verificación
  offline de un directorio de release con el verificador real.
