# Changelog

Todos los cambios relevantes de Native Code se documentan en este archivo.

El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y
el proyecto usa [Versionado Semántico](https://semver.org/lang/es/).

## [Unreleased]

### Añadido

- Base inicial de Native Code: motor `monocode-core`, shell nativo GPUI
  `monocode-gpui`, enlace móvil `mobile-link` y framework GPUI vendorizado.
- `mobile/` (app Expo/React Native) y `host/` (fuente TypeScript del host
  remoto) recuperados del proyecto original como componentes complementarios
  para F4, con su estado real documentado.
- Documentación en español con foco en Windows: arquitectura, desarrollo,
  instalación, roadmap por fases F0–F6, acceso remoto, límites conocidos,
  verificación, atribución y ADRs.
- CI local sin GitHub Actions (`npm run check`, `check:fast`), higiene del
  repositorio (`check:repo`), detección automática de `cargo` en
  `%USERPROFILE%\.cargo\bin`, hook `pre-push` opcional y plantillas de PR e
  issues.

### Corregido

- Adaptación de la base a Windows: los tests de atajos usan el modificador
  nativo `secondary-` en lugar de `cmd-`; los fixtures de enlaces a archivos y
  worktrees usan separadores y rutas nativas; la terminal obtiene el PID del
  shell en Windows y sus pruebas usan comandos válidos en PowerShell o cmd; el
  cierre de ventanas y la limpieza de temporales en tests toleran bloqueos de
  archivos de Windows.
- Correcciones de formato y de Clippy estricto (`-D warnings`) en
  `monocode-core` y `monocode-gpui` (gates de plataforma, imports y constantes
  no usados en Windows).

### Eliminado

- Aplicación web/React, shell Tauri, pruebas web, documentación y workflows de
  GitHub Actions heredados del proyecto original. El historial Git upstream no
  se conserva.

## [0.16.0] - 2026-12-15

### Añadido

- Importación limpia del motor nativo Rust + GPUI como punto de partida de
  Native Code (ver `docs/ATTRIBUTION.md`).
