# Branding de Native Code

Recursos definitivos de identidad visual de Native Code (F1, 2026-12-15). La
fuente de verdad son los SVG de esta carpeta; los PNG, ICO e ICNS se generan
desde ellos.

- `native-code-icon.svg`: icono de aplicación (cuadrado redondeado + símbolo).
- `native-code-mark.svg`: símbolo suelto para superficies oscuras.
- `native-code-mark-mono.svg`: símbolo monocromo (`currentColor`).
- `native-code-wordmark.svg` / `native-code-wordmark-inverse.svg`: logotipo
  horizontal para fondo claro y oscuro.
- `icon.png`, `icon.ico`, `icon.icns`: iconos empaquetados.
- `native-code-menubar.png`: plantilla monocroma para la barra de menú de macOS.
- `Entitlements.plist`: permisos de firma de macOS; vacío a propósito (sin JIT
  ni memoria ejecutable sin firma).

Consumidores:

- `crates/native-code-gpui/build.rs` → `icon.ico` (recurso del `.exe`).
- `crates/native-code-gpui/src/assets.rs` → usa
  `crates/native-code-gpui/assets/native-code.png` (icono embebido en la UI).
- `crates/native-code-gpui/src/bots/status.rs` → `native-code-menubar.png`
  (barra de menú de macOS).
- `scripts/package-native.mjs` → `icon.png` (Linux), `icon.ico` (NSIS).
- `scripts/bundle-native-macos.sh` → `icon.icns`, `Entitlements.plist`.

Regeneración: `npm run branding` (requiere Edge/Chrome; ver
[`docs/BRANDING.md`](../../docs/BRANDING.md)). El diseño, la paleta y el uso se
documentan en [`docs/BRANDING.md`](../../docs/BRANDING.md).

Licencia: obra propia de Native Code bajo la licencia MIT del repositorio.
