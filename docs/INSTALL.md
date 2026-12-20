# Instalación y compilación (Windows primero)

Las builds para Windows 10/11 x64 se publican en
[GitHub Releases](https://github.com/eSagraAI/native-code/releases/latest). La
release pública actual es `v0.2.0`: instalador por usuario
`NativeCode_0.2.0_x64-setup.exe` y portable
`native-code-0.2.0-windows-x64.exe`, acompañados de `SHA256SUMS.txt` y el feed
`latest.json` firmado que alimenta el updater integrado. Las builds no tienen
firma Authenticode, por lo que Windows puede mostrar un aviso de SmartScreen.
El proceso de release propio está documentado en [`RELEASES.md`](RELEASES.md).
Esta guía explica también cómo compilarlo y ejecutarlo desde el código fuente.

> **Plataforma objetivo actual: Windows 10/11 x64.** El desarrollo y la
> verificación se centran en Windows. Las secciones de macOS y Linux se
> conservan como **referencia para los puertos futuros** cuando la app esté
> lista; no son objetivo de trabajo ni de verificación ahora.

## Requisitos comunes

1. **Node.js 22 o superior** (probado con 24). Solo se usa para los scripts de
   `scripts/`; **no** hace falta ejecutar `npm install`, porque la raíz no tiene
   dependencias npm.
2. **Rust estable reciente** mediante [rustup](https://rustup.rs), con los
   componentes `rustfmt` y `clippy`:

   ```powershell
   rustup default stable-x86_64-pc-windows-msvc
   rustup component add rustfmt clippy
   ```

   La base se verificó con Rust 1.100.1; la edición de `native-code-gpui` es 2024,
   por lo que se recomienda una versión estable actual.
3. **Al menos un proveedor de agentes** instalado e iniciado sesión (ver
   [`PROVIDERS.md`](PROVIDERS.md)).
4. **Git**, si vas a trabajar con ramas y PRs.

No hay que instalar dependencias del frontend ni compilar JavaScript: los únicos
bundles JS que usa la app (editor, formateo, arcade) están versionados en
`crates/native-code-gpui/assets/`.

> **Si `cargo` no está en tu `PATH`:** en Windows es común que rustup lo instale
> en `%USERPROFILE%\.cargo\bin` sin añadirlo al `PATH`. Los scripts
> `npm run dev`, `npm run build`, `npm run check` y las pruebas de scripts lo
> detectan automáticamente. Para invocar `cargo` a mano:
>
> ```powershell
> $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
> ```

## Compilar y ejecutar

Desde la raíz del repositorio:

```powershell
npm run dev     # perfil native-dev + datos de desarrollo aislados
npm run build   # perfil release; en Windows no abre la app
```

- `npm run dev` compila con el perfil `native-dev` (`opt-level = 1`,
  `debug = 0`, `incremental = false`) y lanza la app con una base de datos de
  desarrollo separada. En la terminal, escribe `r` y pulsa Enter para
  reconstruir y reiniciar; `Ctrl+C` detiene el runner y la app. No hay recarga
  en caliente ni recompilación al guardar.
- `npm run build` compila con el perfil `release` y **no** abre la app. En
  Windows deja el ejecutable en
  `crates\native-code-gpui\target\release\native-code.exe` (las variables
  `CARGO_TARGET_DIR` y `CARGO_BUILD_TARGET` cambian la ruta de salida).
- Para ejecutar la build release:

  ```powershell
  .\crates\native-code-gpui\target\release\native-code.exe
  ```

> **Datos**: una build release abre `ai.esagra.nativecode/native-code.db`; no
> lee ni modifica datos de Monocode. Para abrir la base heredada se usa
> `--legacy-data` o `--legacy-db RUTA`. `npm run dev` usa un directorio de
> desarrollo separado. Detalles en el
> [README](../README.md#datos-y-configuración).

## Windows (objetivo activo)

- **Requisitos**: Windows 10/11 x64, toolchain
  `stable-x86_64-pc-windows-msvc` de Rust y **Visual Studio Build Tools** con
  la carga de trabajo «Desarrollo para escritorio con C++» (enlazador
  `link.exe` y compilador de recursos `rc.exe`). El `build.rs` de
  `native-code-gpui` incrusta `assets/branding/icon.ico` y un recurso
  `VERSIONINFO` (producto, descripción y versión desde `package.json`) en el
  ejecutable.
- **Compilación y ejecución**:

  ```powershell
  npm run dev     # datos de desarrollo
  npm run build   # release
  .\crates\native-code-gpui\target\release\native-code.exe
  ```

- **Terminal integrada**: prefiere PowerShell 7 (`pwsh.exe`), luego Windows
  PowerShell (`powershell.exe`) y por último `cmd.exe`; puede sobrescribirse con
  `SHELL` apuntando a un ejecutable nativo instalado.
- **Instalador NSIS (opcional para desarrollo)**: requiere `makensis` en
  `PATH` (NSIS 3.x; por ejemplo `winget install --id NSIS.NSIS --exact` y
  añadir `C:\Program Files (x86)\NSIS` al `PATH`). El paquete acepta versiones
  `x.y.z` o `x.y.z-preview.N`:

  ```powershell
  $env:Path = "C:\Program Files (x86)\NSIS;$env:Path"
  node scripts/package-native.mjs windows crates/native-code-gpui/target/release/native-code.exe dist
  # opcional: $env:NATIVE_CODE_VERSION = "0.2.0-preview.1" para un preview local
  ```

  Genera `NativeCode_<versión>_x64-setup.exe` desde
  `scripts/native-installer.nsi`: instalación **por usuario** (sin
  administrador) en `%LOCALAPPDATA%\Programs\Native Code`, accesos directos en
  menú Inicio y escritorio, desinstalador y registro de versión. Al
  desinstalar conserva los datos del usuario salvo que se pida borrarlos
  (`/DELETEUSERDATA=1` en modo silencioso o respuesta afirmativa al aviso
  interactivo). Si defines las variables `NATIVE_CODE_AUTHENTICODE_*` y hay
  `signtool`, firma el ejecutable y el instalador; sin ellas la build local
  queda sin firma. El feed propio, las claves, el updater y el proceso de
  release están en [`RELEASES.md`](RELEASES.md).
- **Actualizaciones automáticas**: solo se activan en builds que incrustan una
  clave pública propia (`NATIVE_CODE_UPDATER_PUBKEY` en tiempo de compilación)
  y apuntan al feed HTTPS (`NATIVE_CODE_UPDATER_ENDPOINT`; por defecto
  `releases/latest/download/latest.json`). El updater verifica la firma del
  feed y del instalador, su SHA-256 y su tamaño; detalles y variables en
  [`RELEASES.md`](RELEASES.md).
- **Estado de las pruebas**: la suite Rust se ejecuta en Windows con
  `npm run check`; los resultados reales y limitaciones conocidas están en
  [`VERIFICATION.md`](VERIFICATION.md) y [`LIMITATIONS.md`](LIMITATIONS.md). La
  lectura de preferencias desde WebView2 existe pero no está verificada con
  perfiles reales; el cierre a la bandeja (close-to-tray) sigue pendiente.

## macOS (puerto futuro — referencia heredada)

> Sin trabajo ni verificación activos en esta fase. El código y los scripts se
> conservan para cuando se aborde el port.

- Requisitos: Xcode o Command Line Tools con SDK de macOS (`xcode-select
  --install`). Para el empaquetado y la firma se usan `codesign`, `hdiutil`,
  `ditto`, `lipo` y `xcrun` del sistema.
- `npm run dev` y `npm run build` empaquetan el bundle con
  `scripts/bundle-native-macos.sh`, que:
  - copia el ejecutable en `Contents/MacOS/native-code`;
  - copia el icono propio `assets/branding/icon.icns` (el `Assets.car` Liquid
    Glass de macOS 26 se generará al verificar el port);
  - copia `LICENSE`, `NOTICE`, las licencias de `docs/licenses/` y las licencias
    de assets a `Contents/Resources/licenses/`;
  - escribe `Info.plist` con `CFBundleIdentifier = ai.esagra.nativecode` y
    `NativeCodeDataMode` (`dev-data` o `native-code-data`);
  - firma con identidad ad-hoc (`-`) salvo que se defina
    `NATIVE_CODE_SIGNING_IDENTITY` (en ese caso firma con endurecimiento de
    runtime y `assets/branding/Entitlements.plist`).
- En macOS `npm run build` deja `crates/native-code-gpui/target/release/Native Code.app`.
- Empaquetado avanzado:
  `scripts/package-native.mjs macos <binario> <salida> [x64|aarch64]` exige una
  identidad **Developer ID** y credenciales de notarización (`APPLE_SIGNING_IDENTITY`,
  `APPLE_API_KEY_PATH`, `APPLE_API_KEY`, `APPLE_API_ISSUER`) y rechaza firmas
  ad-hoc. Genera `.dmg` y `.app.tar.gz` con nombres `NativeCode_*`. No guardes
  credenciales de firma en el repositorio.

## Linux (puerto futuro — referencia heredada)

> Sin trabajo ni verificación activos en esta fase. El código y los scripts se
> conservan para cuando se aborde el port.

### Dependencias de compilación (Debian/Ubuntu)

GPUI en Linux usa X11/Wayland, xkbcommon, fontconfig, EGL/Vulkan y el motor
necesita D-Bus para algunas pruebas. Instala:

```bash
sudo apt-get update
sudo apt-get install -y \
  build-essential clang cmake ninja-build pkg-config \
  libfontconfig1-dev libfreetype6-dev \
  libxcb1-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcb-randr0-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libegl1-mesa-dev libvulkan-dev libasound2-dev libdbus-1-dev
```

En otras distribuciones instala los paquetes equivalentes. Para `npm run check`
hace falta además `pkg-config` y `libdbus-1-dev`, porque las pruebas del motor
compilan ese enlace.

### Compilación y empaquetado (referencia)

```bash
npm run dev
# o
npm run build
./crates/native-code-gpui/target/release/native-code
```

`npm run dev` lanza el ejecutable directamente (sin bundle `.app`). La build
release usa la base de datos instalada; para aislar datos en desarrollo se puede
usar `NATIVE_CODE_DATA_DIR`.

El script `scripts/package-native.mjs` empaqueta un binario ya compilado (no
compila ni publica nada):

```bash
NATIVE_CODE_VERSION=0.1.0-preview.1 \
  node scripts/package-native.mjs linux crates/native-code-gpui/target/release/native-code dist
```

- `kind = linux`: genera `.deb` y `.AppImage` (requiere `dpkg-deb` y
  `appimagetool`, o la variable `APPIMAGETOOL` con su ruta).
- `kind = rpm`: genera `.rpm` con `rpmbuild` (necesita el árbol de herramientas
  de empaquetado RPM).
- La versión debe tener el formato `x.y.z-preview.N`; el script ejecuta el
  binario con `--version` y comprueba que coincide con `Native Code <versión>`.
- El paquete Linux instala en `/usr/lib/native-code`, crea el lanzador
  `/usr/bin/native-code`, el `.desktop` y el icono propio de
  `assets/branding/icon.png`.

No hay paquetes oficiales de Native Code.

## Comprobaciones

Con el toolchain instalado:

```powershell
npm run check         # completo: higiene + scripts + Rust (fmt, clippy, tests)
npm run check:fast    # higiene + scripts, sin Rust
npm run check:scripts # solo pruebas Node.js
```

El detalle de cada comprobación y el flujo de ramas está en
[`DEVELOPMENT.md`](DEVELOPMENT.md). El registro de lo verificado y lo pendiente
está en [`VERIFICATION.md`](VERIFICATION.md).
