# Instalación y compilación (Windows primero)

Native Code todavía no publica binarios propios: el repositorio es privado y no
tiene pipeline de releases (ver [`ROADMAP.md`](ROADMAP.md), fase F5). Esta guía
explica cómo compilarlo y ejecutarlo desde el código fuente.

> **Plataforma objetivo actual: Windows 10/11 x64.** El desarrollo y la
> verificación se centran en Windows. Las secciones de macOS y Linux se
> conservan como **referencia para los puertos futuros** cuando la app esté
> lista; no son objetivo de trabajo ni de verificación ahora.

> Los nombres de binarios, instaladores y rutas de esta guía son heredados de la
> base (`monocode-gpui`, `Monocode Native.app`, `dev.usemono.gpui`,
> `MonocodeNative_*`, etc.) y se renombrarán en la fase F0.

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

   La base se verificó con Rust 1.100.1; la edición de `monocode-gpui` es 2024,
   por lo que se recomienda una versión estable actual.
3. **Al menos un proveedor de agentes** instalado e iniciado sesión (ver
   [`PROVIDERS.md`](PROVIDERS.md)).
4. **Git**, si vas a trabajar con ramas y PRs.

No hay que instalar dependencias del frontend ni compilar JavaScript: los únicos
bundles JS que usa la app (editor, formateo, arcade) están versionados en
`crates/monocode-gpui/assets/`.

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
  `crates\monocode-gpui\target\release\monocode-gpui.exe` (las variables
  `CARGO_TARGET_DIR` y `CARGO_BUILD_TARGET` cambian la ruta de salida).
- Para ejecutar la build release:

  ```powershell
  .\crates\monocode-gpui\target\release\monocode-gpui.exe
  ```

> **Datos**: una build release abre la base de datos de escritorio instalada
> `com.monocode.desktop/monocode.db` (la misma que usaba el proyecto original).
> Haz copia de seguridad antes de probarla. `npm run dev` usa un directorio de
> desarrollo separado. Detalles en el
> [README](../README.md#datos-y-configuración).

## Windows (objetivo activo)

- **Requisitos**: Windows 10/11 x64, toolchain
  `stable-x86_64-pc-windows-msvc` de Rust y **Visual Studio Build Tools** con
  la carga de trabajo «Desarrollo para escritorio con C++» (enlazador
  `link.exe` y compilador de recursos `rc.exe`). El `build.rs` de
  `monocode-gpui` incrusta `assets/branding/icon.ico` como recurso del
  ejecutable.
- **Compilación y ejecución**:

  ```powershell
  npm run dev     # datos de desarrollo
  npm run build   # release
  .\crates\monocode-gpui\target\release\monocode-gpui.exe
  ```

- **Terminal integrada**: prefiere PowerShell 7 (`pwsh.exe`), luego Windows
  PowerShell (`powershell.exe`) y por último `cmd.exe`; puede sobrescribirse con
  `SHELL` apuntando a un ejecutable nativo instalado.
- **Instalador NSIS (opcional)**: requiere `makensis` instalado y una versión con
  formato `x.y.z-preview.N` en `MONOCODE_NATIVE_VERSION` (nombre heredado):

  ```powershell
  $env:MONOCODE_NATIVE_VERSION = "0.16.0-preview.1"
  node scripts/package-native.mjs windows crates/monocode-gpui/target/release/monocode-gpui.exe dist
  ```

  Genera `MonocodeNative_<versión>_x64-setup.exe` a partir de
  `scripts/native-installer.nsi`, con instalación por usuario en
  `%LOCALAPPDATA%\Programs\Monocode Native` (nombres heredados). El proceso de
  release, firma y updater propio se definirá en F5.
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
  - copia el ejecutable en `Contents/MacOS/monocode-gpui`;
  - copia los iconos temporales de `assets/branding/` (`icon.icns`,
    `Assets.car`);
  - copia `LICENSE`, `NOTICE`, las licencias de `docs/licenses/` y las licencias
    de assets a `Contents/Resources/licenses/`;
  - escribe `Info.plist` con `CFBundleIdentifier = dev.usemono.gpui` y
    `MonocodeDataMode` (`dev-data` o `monocode-data`);
  - firma con identidad ad-hoc (`-`) salvo que se defina
    `MONOCODE_NATIVE_SIGNING_IDENTITY` (en ese caso firma con endurecimiento de
    runtime y `assets/branding/Entitlements.plist`).
- En macOS `npm run build` deja `crates/monocode-gpui/target/release/Monocode Native.app`.
- Empaquetado avanzado:
  `scripts/package-native.mjs macos <binario> <salida> [x64|aarch64]` exige una
  identidad **Developer ID** y credenciales de notarización (`APPLE_SIGNING_IDENTITY`,
  `APPLE_API_KEY_PATH`, `APPLE_API_KEY`, `APPLE_API_ISSUER`) y rechaza firmas
  ad-hoc. Genera `.dmg` y `.app.tar.gz` con nombres heredados `MonocodeNative_*`.
  No guardes credenciales de firma en el repositorio.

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
./crates/monocode-gpui/target/release/monocode-gpui
```

`npm run dev` lanza el ejecutable directamente (sin bundle `.app`). La build
release usa la base de datos instalada; para aislar datos en desarrollo se puede
usar `MONOCODE_NATIVE_DATA_DIR`.

El script `scripts/package-native.mjs` empaqueta un binario ya compilado (no
compila ni publica nada):

```bash
MONOCODE_NATIVE_VERSION=0.16.0-preview.1 \
  node scripts/package-native.mjs linux crates/monocode-gpui/target/release/monocode-gpui dist
```

- `kind = linux`: genera `.deb` y `.AppImage` (requiere `dpkg-deb` y
  `appimagetool`, o la variable `APPIMAGETOOL` con su ruta).
- `kind = rpm`: genera `.rpm` con `rpmbuild` (necesita el árbol de herramientas
  de empaquetado RPM).
- La versión debe tener el formato `x.y.z-preview.N`; el script ejecuta el
  binario con `--version` y comprueba que coincide con `Monocode Native <versión>`
  (texto heredado).
- El paquete Linux instala en `/usr/lib/monocode-native`, crea el lanzador
  `/usr/bin/monocode-native`, el `.desktop` y el icono temporal de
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
