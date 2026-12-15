# Changelog

Todos los cambios relevantes de Native Code se documentan en este archivo.

El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y
el proyecto usa [Versionado Semántico](https://semver.org/lang/es/).

## [Unreleased]

### Añadido

- Base inicial de Native Code: motor `monocode-core`, shell nativo GPUI
  `monocode-gpui`, enlace móvil `mobile-link` y framework GPUI vendorizado.

### Eliminado

- Aplicación web/React, shell Tauri, app móvil Expo, host Node.js, documentación
  y flujos de trabajo heredados del proyecto original.

## [0.16.0] - 2026-12-15

### Añadido

- Importación limpia del motor nativo Rust + GPUI como punto de partida de
  Native Code (ver `docs/ATTRIBUTION.md`).
