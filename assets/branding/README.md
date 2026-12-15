# Branding (temporal)

Esta carpeta contiene los recursos de marca **heredados** de la base original
del proyecto (iconos `.ico` / `.icns` / `.png`, catálogo de iconos de macOS
`Assets.car` y `Entitlements.plist`).

Se han movido aquí para poder eliminar por completo la antigua carpeta
`src-tauri/` y para que los scripts de compilación y empaquetado sigan
funcionando sin depender de nada del proyecto original.

> **Pendiente (fase F1 — Identidad visual):** sustituir todos estos recursos por
> el logotipo, iconos y nombre definitivos de Native Code. Hasta entonces son
> activos provisionales y no deben considerarse la identidad de la aplicación.

Consumidores de estos archivos:

- `crates/native-code-gpui/build.rs` → `icon.ico` (icono del ejecutable en Windows).
- `crates/native-code-gpui/src/monos/status.rs` → `icon.png` (icono de la barra de menú en macOS).
- `crates/native-code-gpui/src/assets.rs` → usa `crates/native-code-gpui/assets/monocode.png` (icono incrustado en la app).
- `scripts/package-native.mjs` → `icon.png` (Linux), `icon.ico` (instalador NSIS).
- `scripts/bundle-native-macos.sh` → `icon.icns`, `Assets.car`, `Entitlements.plist`.
