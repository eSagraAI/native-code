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

> **Plataforma principal: Windows 10/11 x64.** Hay también versión de escritorio
> para [Linux](#linux) y [macOS](#macos), con sus [límites](LIMITATIONS.md).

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

## macOS

Funciona en **macOS 12.3 o posterior**, en Intel x86_64 y Apple Silicon arm64.
Necesita Xcode Command Line Tools (`xcode-select --install`) y Rust estable
instalado con `rustup` (`rustup target add x86_64-apple-darwin
aarch64-apple-darwin` para el nativo y el otro). Para empaquetar se usan
`codesign`, `hdiutil`, `ditto`, `lipo` y `xcrun` del sistema.

```bash
npm run dev     # desarrollo: datos de desarrollo aislados
npm run build   # release; no abre la app
open "crates/native-code-gpui/target/release/Native Code.app"
```

Los dos empaquetan el bundle con `scripts/bundle-native-macos.sh`, que:

- copia el ejecutable en `Contents/MacOS/native-code` (se lanza directamente,
  sin launcher que haga `exec`, porque macOS rechaza el ítem de la barra de
  menús tras `exec`);
- copia el icono `assets/branding/icon.icns`, `LICENSE`, `NOTICE`, las
  licencias de `docs/licenses/` y las de assets a `Contents/Resources/licenses/`;
- escribe `Info.plist` con `CFBundleIdentifier = ai.esagra.nativecode`,
  `LSMinimumSystemVersion = 12.3`, `NSAppleEventsUsageDescription`,
  `NSMicrophoneUsageDescription` y `NativeCodeDataMode` (`dev-data` o
  `native-code-data`);
- firma con identidad ad-hoc (`-`) salvo que se defina
  `NATIVE_CODE_SIGNING_IDENTITY` (en ese caso firma con endurecimiento de
  runtime y `assets/branding/Entitlements.plist`).

Datos: la app release usa
`~/Library/Application Support/ai.esagra.nativecode/native-code.db`; `npm run
dev` y las builds con `NativeCodeDataMode = dev-data` usan
`~/Library/Application Support/Native Code Development`. `NATIVE_CODE_DATA_DIR`
aísla cualquier build.

### Lo que la app aprovecha del escritorio

- **Llavero** (`login`): abre el vault solo. Sin él se pide una passphrase
  maestra, y si está bloqueado el error remite a Acceso a Llaveros. Ver
  [`VAULT.md`](VAULT.md).
- **Bandeja**: icono de plantilla en la barra de menús (Settings → General →
  **Menu bar icon**) con hilos trabajando, Bots y Quick Composer. El icono del
  Dock recupera la ventana oculta aunque el icono de la barra esté apagado:
  cerrar la ventana no termina la app si **Keep running when the window closes**
  está activo.
- **Barra de menús y atajos Cmd**: Acerca de, Ajustes…, Buscar actualizaciones…,
  Ocultar/Ocultar otros/Mostrar todos, Salir, Archivo/Editar/Ver/Ventana/Ayuda
  con sus atajos (`⌘Q`, `⌘W`, `⌘M`, `⌘H`, `⌘C`/`⌘V`…). Semáforos nativos en la
  barra de título; los paneles flotantes (chat, hilo, dock) no roban foco.
- **Notificaciones** por Notification Center, con el mismo filtro de duplicados
  que Windows y Linux.
- **Atajo global** (Ask the screen `Alt+Q` y Quick Composer): HIToolbox
  (`RegisterEventHotKey`), sin permiso de Accesibilidad.
- **Ask the screen**: ScreenCaptureKit en macOS 14 o posterior y
  `CGDisplayCreateImage` antes. Exige el permiso de **Grabación de pantalla**;
  la primera vez la app lo pide y, si falta, Settings → General muestra
  **Allow…** y Ask the screen lo explica. Ver [`ASK_SCREEN.md`](ASK_SCREEN.md).
- **Dock**, chat en ventana propia y popup de hilo: AppKit coloca la ventana
  junto al área de trabajo de la pantalla principal y recorta el puntero a lo
  dibujado. Ver [`DOCK_TRAY.md`](DOCK_TRAY.md).
- **Diálogos** abrir/guardar, abrir URLs y revelar en Finder: paneles nativos de
  GPUI/AppKit. **Fuentes**: `.SystemUIFont` (San Francisco) y `Menlo` para
  código y terminal.
- **Documentos HTML**: los documentos HTML que generan los Bots se renderizan
  en un `WKWebView` aislado (almacén no persistente, sin puente con la app y
  navegación externa limitada al navegador del sistema); es el único uso de
  `WebKit.framework`, la interfaz no usa webview. En Windows y Linux usan el
  fallback de texto. El alojamiento de medios necesita soporte de plataforma.

### Empaquetar, firmar y notarizar

`scripts/package-macos.sh [--out DIR] [--arch x64|arm64]` compila
`native-code-gpui` en `--release` para `x86_64-apple-darwin` o
`aarch64-apple-darwin` (por defecto la arquitectura de la máquina) y deja en
`dist/macos` (o `--out`) los paquetes de esa arquitectura con su `.sha256`. No
publica nada:

```bash
scripts/package-macos.sh --out dist/macos --arch x64
scripts/package-macos.sh --out dist/macos --arch arm64   # cruza desde Intel si hay target
```

- **Sin Developer ID** (sin `APPLE_SIGNING_IDENTITY`, o `-`): firma ad-hoc y
  genera `NativeCode_<versión>_<x64|arm64>.dmg` y `NativeCode_<versión>_<x64|arm64>.zip`.
  El `.dmg` lleva el `.app` y un acceso directo a `/Applications`. La primera
  vez macOS pide permitirla en Ajustes del Sistema → Privacidad y seguridad →
  «Abrir igualmente». No entra en el feed del updater: la app avisa de la
  versión nueva y enlaza a la descarga, pero no se sustituye sola. Cada build
  ad-hoc tiene un CDHash distinto, así que macOS vuelve a pedir los permisos
  de Grabación de pantalla, AppleEvents y Llavero tras actualizar; con
  Developer ID la identidad es estable y se conservan.
- **Con Developer ID** (`APPLE_SIGNING_IDENTITY="Developer ID Application: …"`,
  `APPLE_API_KEY_PATH`, `APPLE_API_KEY` y `APPLE_API_ISSUER`): firma con
  endurecimiento de runtime, notariza y grapa `.app` y `.dmg` con `notarytool`
  y `stapler`, verifica con `codesign --verify --deep --strict` y
  `spctl --assess --type execute`, y genera además
  `NativeCode_<versión>_<x64|arm64>.app.tar.gz`, que es lo que el updater
  instala (objetivo `darwin-x86_64-app` o `darwin-aarch64-app`). Los
  entitlements (`assets/branding/Entitlements.plist`) solo incluyen
  `com.apple.security.device.audio-input` para el dictado con el micrófono:
  la app no necesita JIT ni memoria ejecutable sin firma (QuickJS es un
  intérprete, los shaders Metal se compilan en el servicio del sistema y el
  contenido de `WKWebView` corre en procesos de WebKit). La primera vez que se
  pulsa el micro, macOS pide permiso (Ajustes del Sistema → Privacidad y
  seguridad → Micrófono); si se deniega, el composer muestra el error y cómo
  activarlo.
- `node scripts/package-native.mjs macos <binario> <salida> [x64|aarch64]`
  empaqueta un binario ya compilado con el mismo criterio (ad-hoc o Developer
  ID según `APPLE_SIGNING_IDENTITY`).
- El updater se activa al compilar con `NATIVE_CODE_UPDATER_PUBKEY` (el release
  lo fija). Un `.app` firmado por un equipo (Developer ID) instalado fuera de
  `AppTranslocation` se actualiza solo: descarga el `.app.tar.gz`, valida firma,
  SHA-256, tamaño, `codesign` y `spctl`, cambia el bundle (con autorización si
  `/Applications` no es escribible) y se relanza. Un `.app` ad-hoc se trata como
  tarball: avisa de la versión nueva y enlaza a la descarga, sin sustituirse
  solo. Un `.app` abierto desde la carpeta de cuarentena (`AppTranslocation`)
  ni siquiera comprueba versiones: pide moverlo a Aplicaciones y abrirlo desde
  allí.
- El proceso de release (`npm run release -- --macos-packages dist/macos`) está
  en [`RELEASES.md`](RELEASES.md#app-de-macos). No guardes credenciales de firma
  en el repositorio.

## Linux

Funciona en x86_64 desde Ubuntu 22.04, Debian 12 o Fedora 41, en X11 y en Wayland.
Con GPU pinta por **Vulkan** (`mesa-vulkan-drivers` o el controlador del fabricante) y,
si no lo hay, por **OpenGL** (`libgl1-mesa-dri`). Sin GPU usa el OpenGL por software de
Mesa: funciona, pero las animaciones a la vista gastan CPU. `VK_DRIVER_FILES` elige otro
controlador de Vulkan.

En Ubuntu 20.04 y Debian 11 los paquetes se instalan y el CLI funciona (basta glibc
2.31), pero sin GPU la ventana no se abre: su Mesa es demasiado antiguo. Con una GPU y
su controlador no se ha probado.

Hay tres paquetes. Los tres llevan el mismo ejecutable:

| Paquete | Para | Instalar |
| --- | --- | --- |
| `native-code_<versión>_amd64.deb` | Debian, Ubuntu y derivadas | `sudo apt install ./native-code_<versión>_amd64.deb` |
| `NativeCode_<versión>_amd64.AppImage` | Cualquier distribución | `chmod +x` y ejecutar. Sin FUSE: `--appimage-extract-and-run` |
| `native-code-<versión>-linux-x64.tar.gz` | Cualquier distribución, sin instalar | Descomprimir y ejecutar `./native-code`; `./add-to-menu.sh` lo añade al menú (`--remove` lo quita) |

El `.deb` instala en `/usr/lib/native-code`, con el comando `native-code`, la
entrada de menú y los iconos. Los datos van a
`~/.local/share/ai.esagra.nativecode` (o `$XDG_DATA_HOME`), y desinstalar no los
borra. `NATIVE_CODE_DATA_DIR` usa otra carpeta, para pruebas aisladas.

### Lo que la app aprovecha del escritorio

Nada de esto es obligatorio; sin ello la función se retira o lo dice:

- **Llavero** (GNOME Keyring o KWallet): abre el vault solo. Sin él se usa una
  passphrase maestra. Ver [`VAULT.md`](VAULT.md).
- **Bandeja** (StatusNotifierItem): KDE, Cinnamon, XFCE, MATE, barras de sway; en
  GNOME hace falta la extensión AppIndicator. Sin bandeja, cerrar la ventana cierra
  la app.
- **Notificaciones** del escritorio por D-Bus.
- **Sonidos** con `pw-play`, `paplay` o `aplay`.
- **Micrófono** para el dictado en local vía ALSA (los complementos de
  PulseAudio/PipeWire lo enrutan si están instalados). No necesita paquetes
  extra en tiempo de ejecución; para compilar hace falta `libasound2-dev`.
- **Sesión X11** para el dock y Ask the screen: Wayland no permite a una app
  colocar sus ventanas, leer la pantalla ni registrar atajos globales.
- **Git**: vale el de la distribución. Con uno anterior a 2.36 la app lee los
  worktrees por la vía antigua, y solo falla una ruta con un salto de línea.

### Compilar

En Debian o Ubuntu:

```bash
sudo apt-get install -y \
  build-essential clang libclang-dev cmake ninja-build pkg-config \
  libasound2-dev libfontconfig1-dev libfreetype6-dev \
  libxcb1-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcb-randr0-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libegl1-mesa-dev libvulkan-dev libdbus-1-dev
npm run dev     # desarrollo
npm run build   # release: crates/native-code-gpui/target/release/native-code
```

### Empaquetar

`scripts/package-linux.sh` compila y deja en `dist/linux` los tres paquetes con su
`.sha256`. No publica nada. Para que el resultado arranque en distribuciones
antiguas hay que compilar en una antigua: `scripts/linux/Dockerfile` es un Ubuntu
20.04 con todo lo necesario, y también sirve desde Windows con Docker Desktop:

```bash
docker build -t native-code-linux scripts/linux
docker run --rm -v "$PWD:/src:ro" -v native-code-linux:/work \
  -v "$PWD/dist/linux:/out" native-code-linux
```

`node scripts/package-native.mjs linux <binario> <salida> [x86_64|aarch64]`
empaqueta un binario ya compilado (necesita `dpkg-deb` y `appimagetool`, o la
variable `APPIMAGETOOL`), y `rpm` en vez de `linux` hace un `.rpm` con `rpmbuild`.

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
