# ADR 0006 — Gestión del fork vendorizado de GPUI

- **Estado:** Aceptada
- **Fecha:** 2026-12-15
- **Decisores:** proyecto Native Code
- **Fase relacionada:** base / F3

## Contexto

La interfaz de Native Code depende de GPUI (el framework de UI de Zed) en una
instantánea vendorizada: `vendor/gpui-pre/` (GPUI 0.3.9) y los backends
`vendor/gpui-pre-apple/`, `-linux/`, `-macos/` y `-windows/`. El workspace Cargo
los redirige con `[patch.crates-io]`. El fork incluye parches locales, tiene
licencia Apache-2.0 (con avisos en `NOTICE`/`docs/licenses/`) y añade guardas de
seguridad: `crates/native-code-gpui/dependency_guard.rs` rechaza dependencias
`zed-scap`, y `vendor/gpui-pre/build.rs` impide activar la feature
`screen-capture`. La app móvil y otras partes no dependen de GPUI.

Mantener un fork sin política de actualización puede acumular deuda y parches
opacos; actualizar a ciegas puede romper la app o reintroducir dependencias no
deseadas.

## Decisión

1. **Fork fijado y vendorizado:** `vendor/gpui-pre*` se versiona en el
   repositorio y se compila con `[patch.crates-io]`; no se depende de una rama
   móvil de Git ni de crates.io sin revisión.
2. **Parches locales mínimos y documentados:** cada modificación respecto a la
   instantánea upstream debe tener un motivo y quedar inventariada (F3). Se
   evita reformatear o reescribir código del vendor sin necesidad.
3. **Guardas de seguridad obligatorias:** se mantienen el bloqueo de
   `zed-scap` en el build de la app y el bloqueo de la feature
   `screen-capture` en GPUI, con sus pruebas en
   `scripts/native-dependencies.test.mjs`.
4. **Actualización controlada:** las actualizaciones se hacen en F3 mediante un
   procedimiento reproducible (fijar revisión upstream, aplicar parches,
   resolver conflictos, ejecutar `npm run check` y pruebas manuales en Windows).
   Los cambios que afecten al backend de Windows se verifican específicamente.
5. **Licencias:** se conservan Apache-2.0/MIT y los avisos de Zed/GPUI en
   `NOTICE` y `docs/licenses/`; los cambios locales se documentan sin ocultar su
   origen.
6. **Prioridad Windows:** el backend `gpui-pre-windows` es el objetivo activo
   de verificación; los backends apple/linux/macos se conservan para los ports
   futuros, sin inversión activa hasta F6.

## Consecuencias

- **Positivas:** control total sobre la UI y el rendimiento; posibilidad de
  parchear comportamiento específico; seguridad frente a captura de pantalla;
  compilaciones reproducibles sin red para el vendor.
- **Negativas / costes:** carga de mantenimiento del fork; actualizar GPUI es
  costoso; hay que vigilar avisos de dependencias (por ejemplo, `block 0.1.6`
  y `tar` no usado en el manifiesto del motor). Mitigación: inventario y
  procedimiento en F3.
- Cualquier nuevo parche debe ir acompañado de pruebas o justificación en el PR.

## Alternativas consideradas

- **Usar GPUI desde crates.io/git upstream sin vendorizar:** menos código en el
  repo, pero se pierden los parches locales y las guardas de seguridad, y las
  actualizaciones romperían sin control.
- **Cambiar de framework de UI (egui, Slint, etc.):** reescritura masiva de la
  interfaz, inviable a corto plazo y contraria a la base importada.
- **Permitir captura de pantalla o `zed-scap`:** descartado por política de
  seguridad del proyecto.

## Implementación de F3 (2026-12-15)

La instantánea upstream se fijó en `scripts/gpui-fork/upstream.lock.json`
(crates `gpui-pre*` 0.3.9 de crates.io, snapshot Zed
`93d745668805029476e6d7fbb19652116fed51de`, con SHA-256 de cada `.crate`). Los
cambios locales se guardan como parches unificados en
`scripts/gpui-fork/patches/*.patch`; `vendor/gpui-pre*` se materializa desde
ellos y `scripts/gpui-fork/local.lock.json` detecta ediciones sin parche.

- `npm run gpui:check`: comprobación offline integrada en `npm run check`.
- `node scripts/gpui-fork/sync.mjs verify`: reconstruye desde upstream y compara
  con `vendor/` (validado el 2026-12-15).
- `extract`, `materialize` y `export`: procedimiento de actualización
  documentado en [`docs/GPUI_FORK.md`](../GPUI_FORK.md), junto con el inventario
  completo de 37 archivos parcheados y la lista de verificación manual de
  Windows.

## Referencias

- `vendor/gpui-pre/`, `vendor/gpui-pre-*/`
- `crates/native-code-gpui/dependency_guard.rs`
- `crates/native-code-gpui/build.rs`
- `scripts/native-dependencies.test.mjs`
- [`docs/ATTRIBUTION.md`](../ATTRIBUTION.md), [`NOTICE`](../../NOTICE)
- [`docs/ROADMAP.md`](../ROADMAP.md) — F3
