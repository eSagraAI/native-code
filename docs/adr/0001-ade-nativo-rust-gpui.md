# ADR 0001 — ADE nativo en Rust + GPUI, sin Tauri ni web

- **Estado:** Aceptada
- **Fecha:** 2026-12-15
- **Decisores:** proyecto Native Code
- **Fase relacionada:** base / F6 (ports)

## Contexto

La base importada de Native Code contiene un motor nativo en Rust y un shell de
escritorio dibujado con GPUI (fork vendorizado `gpui-pre`), además de una
aplicación web React, un shell Tauri y un host Node.js. Native Code nace como
un ADE (_Agent Development Environment_) propio, privado y de escritorio, con
Windows como objetivo activo actual y macOS/Linux como puertos futuros.

Mantener dos interfaces (web/Tauri y GPUI) duplicaría esfuerzo, dependencias y
superficie de seguridad, y obligaría a conservar una pila web que no es el
objetivo del producto.

## Decisión

Native Code será una aplicación de escritorio **nativa**:

- La interfaz se dibuja con **GPUI** y toda la lógica de producto vive en
  **Rust** (`crates/native-code-core` y `crates/native-code-gpui` mientras no se
  complete F0).
- No habrá webview, React, Tauri ni Node.js en el tiempo de ejecución del
  escritorio.
- Node.js queda limitado a scripts de desarrollo, empaquetado y verificación
  local. Los bundles JavaScript que necesita el editor/visuales se incrustan y
  ejecutan en intérpretes acotados (QuickJS) dentro del proceso nativo.
- La app móvil (`mobile/`) y el host remoto (`host/`) son componentes
  complementarios separados del binario de escritorio; su futuro se decide en
  F4. `crates/mobile-link` sí forma parte del workspace por ser la biblioteca de
  enlace.
- El foco de plataforma es **Windows 10/11 x64**; macOS y Linux se conservan
  como puertos futuros y no se verificarán hasta que la app esté lista.

## Consecuencias

- **Positivas:** menor número de dependencias en runtime, rendimiento y
  control visual, una sola base de código de producto, sin puente IPC web.
- **Negativas / costes:** hay que mantener el fork de GPUI (ADR 0006), los
  bundles del editor necesitan tooling propio (F2) y algunas funciones que
  dependían del frontend (generadores, host) requieren trabajo de recuperación.
- **Restricciones para contribuir:** no se reintroducen Tauri, React ni
  workflows web; cualquier necesidad de UI se resuelve en GPUI. Los scripts
  Node.js de la raíz deben seguir siendo libres de dependencias.

## Alternativas consideradas

- **Conservar Tauri + React:** reutiliza el frontend existente, pero mantiene
  webview/Node y contradice el objetivo de app nativa.
- **Electron u otra envoltura web:** descartada por consumo de recursos y
  dependencia de Chromium.
- **Solo web (PWA):** pierde integración nativa con la GPU, archivos, terminal
  y sistema operativo que motivan el proyecto.

## Referencias

- [`docs/ARCHITECTURE.md`](../ARCHITECTURE.md)
- [`docs/ROADMAP.md`](../ROADMAP.md)
- [`docs/ATTRIBUTION.md`](../ATTRIBUTION.md)
