## Resumen

<!-- ¿Qué cambia y por qué? Enlaza el issue o la fase si aplica: Closes #N, Refs #N. -->

## Tipo de cambio

- [ ] `feat`: nueva funcionalidad
- [ ] `fix`: corrección de error
- [ ] `docs`: documentación
- [ ] `refactor`: reorganización sin cambio de comportamiento
- [ ] `test`: pruebas
- [ ] `chore`: mantenimiento, dependencias, build o tooling

## Alcance

<!-- Marca las áreas tocadas y describe lo relevante. -->

- [ ] Motor Rust (`crates/native-code-core`)
- [ ] Shell GPUI (`crates/native-code-gpui`)
- [ ] Enlace móvil (`crates/mobile-link`)
- [ ] Scripts de desarrollo / empaquetado / CI local
- [ ] Documentación, plantillas o ADR
- [ ] `mobile/` (app Expo, complementaria)
- [ ] `host/` (fuente heredada, F4)
- [ ] `vendor/gpui-pre*` o assets

Fase del roadmap (si aplica): <!-- F0 / F1 / F2 / F3 / F4 / F5 / F6 / base -->

## Cómo se ha probado

<!-- Indica comandos ejecutados y su resultado. Adjunta logs o capturas solo si no exponen datos personales. -->

- [ ] `npm run check:fast`
- [ ] `npm run check` (incluye `cargo fmt`, `clippy` y tests)
- [ ] Prueba manual en Windows: <!-- describe qué flujo has probado -->
- [ ] No aplica / solo documentación

Resultado observado:

```text
<!-- pega aquí el resumen de la salida o indica "pendiente" si no se pudo ejecutar y por qué -->
```

## Capturas o notas de UI

<!-- Si hay cambios visuales, capturas de Windows y notas de claro/oscuro. Si no, escribe "No aplica". -->

## Checklist

- [ ] La rama base es `dev` (o `main` solo si es una integración desde `dev`).
- [ ] No se ha añadido ningún workflow ni archivo en `.github/workflows/`.
- [ ] No se reintroducen Tauri, React, webview ni Node en el runtime de escritorio.
- [ ] No hay secretos, credenciales, rutas personales ni artefactos de build.
- [ ] `CHANGELOG.md` actualizado si el cambio es visible o relevante.
- [ ] Documentación y enlaces actualizados (los valida `check:repo`).
- [ ] Si hay recursos de terceros, su licencia está en `docs/licenses/` y en `NOTICE`.
- [ ] Si el cambio afecta a la verificación general, se ha actualizado `docs/VERIFICATION.md`.
- [ ] Se han señalado los identificadores heredados que siguen vigentes hasta F0/F1.
