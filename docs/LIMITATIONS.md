# Limitaciones conocidas

Native Code parte de una base experimental (el antiguo «Monocode Native
preview»). Que una función exista en el código **no** implica que esté verificada
en todas las plataformas ni en vivo contra todos los proveedores. Este documento
resume el estado real; el registro de verificaciones está en
[`VERIFICATION.md`](VERIFICATION.md) y el plan de cierre en
[`ROADMAP.md`](ROADMAP.md).

## Estado de esta base

- **Sin verificación Rust en este repositorio todavía**: la limpieza inicial
  (eliminación de React/Tauri/móvil/host, adaptación de includes, tests y rutas)
  se hizo en una máquina sin `cargo`/`rustc`. Las pruebas de scripts Node.js sí
  se ejecutaron; las de Rust, el formateo, Clippy y la compilación GPUI quedan
  pendientes de ejecutar cuando se instale el toolchain. Ver
  [`VERIFICATION.md`](VERIFICATION.md).
- **Identificadores y textos heredados**: crates `monocode-*`, binario
  `monocode-gpui`, variables `MONOCODE_*`, app id `dev.usemono.gpui`, rutas
  `Monocode Development` y textos como «Monocode Native» siguen presentes. Está
  planificado en F0.
- **Marca provisional**: iconos, `Assets.car` y el icono embebido
  `crates/monocode-gpui/assets/monocode.png` son heredados. Está planificado en
  F1.
- **Sin GitHub Actions ni releases propias**: las Actions están desactivadas y
  no hay feed de actualizaciones ni publicación de binarios. Está planificado en
  F5.
- **Bundles del editor no regenerables aún**: `native-editor.js`,
  `native-format.js`, `editor-palettes.json` y `settings-arcade.js` se
  conservan versionados en `crates/monocode-gpui/assets/`, pero sus generadores
  dependían del frontend React eliminado (`scripts/native-editor/` y
  `scripts/native-settings/` ya no existen). Su regeneración se abordará en F2.
- **App móvil fuera del repositorio**: `crates/mobile-link` conserva el
  transporte TLS, pero no hay app móvil ni instrucciones de compilación móvil en
  este repositorio.
- **Conexiones remotas no operativas**: el host Node.js (`host/`) y sus scripts
  de empaquetado se eliminaron; el código SSH del motor aún apunta a releases del
  proyecto original. Ver [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md) y F4.

## Proveedores

Los once proveedores tienen descubrimiento, selección de modelo y transporte
nativo. La cobertura en vivo que se registró en el proyecto original (octubre de
2026) fue:

| Proveedor | Transporte | Última cobertura en vivo registrada (histórica) |
| --- | --- | --- |
| Claude Code | `stream-json` | Streaming, reanudación y cancelación durante el primer corte nativo. |
| Codex | app-server | Streaming, persistencia tras relanzar, contexto reanudado y cancelación (22 oct). |
| Cursor | ACP | Catálogo, streaming, reanudación en dos turnos y modo Plan de solo lectura (19 oct). |
| Grok Build | ACP | Catálogo, streaming y reanudación en dos turnos (19 oct). |
| OpenCode | HTTP/SSE v1/v2 | El transporte actual solo tiene revisión de código; las comprobaciones ACP anteriores no lo cubren. |
| Pi | RPC | Catálogo, streaming y reanudación en dos turnos (19 oct). |
| omp | RPC | Catálogo, streaming y reanudación en dos turnos (19 oct). |
| fx | ACP | Catálogo, streaming y reanudación en dos turnos (19 oct). |
| Hermes Agent | ACP | Catálogo; el envío de prompt quedó bloqueado por crédito de la cuenta upstream (19 oct). |
| Antigravity | ACP | Solo fixtures de protocolo; no había servidor instalado para prueba en vivo. |
| Devin | ACP | Catálogo, streaming, reanudación en dos turnos y aprobación de escritura supervisada (19 oct). |

Advertencias:

- Los cambios de ciclo de vida de proveedores posteriores (21 oct: steering,
  compactación, rewind, reanudación en caliente, preguntas y confirmaciones MCP)
  necesitan comprobaciones en vivo.
- El descubrimiento de comandos antes del primer turno está incompleto fuera de
  Pi/omp.
- Los permisos dependen del CLI: la política por defecto de Cursor no pedía
  aprobación para cada edición y el modo Supervisado nativo no añade esa garantía.
- Las pruebas en vivo son comprobaciones puntuales, no certificación de todas las
  funciones de cada proveedor ni de la revisión actual.

## Aplicación

| Área | Verificación o trabajo pendiente |
| --- | --- |
| Chat | Adjuntos, steering y rewind en vivo; selección completa por teclado y navegación con lector de pantalla; artefactos de tareas anidados más ricos y controles de tareas específicos por proveedor. |
| Historial y espacio de trabajo | Paginación de transcripts/base de datos, comprobaciones en tiempo de ejecución de caché, consumidores restantes del layout de escritorio, importación/exportación explícita. |
| Archivos y Git | Comprobaciones visuales de plataforma e IME; alojamiento de medios en Linux/Windows; checkpoints fuera de Git; Undo/Keep por archivo en checkpoints e integración con checkpoints de orquestación. |
| Cuentas y ajustes | Comprobaciones en vivo de autenticación OAuth/MCP y comportamiento restante de ajustes por plataforma. |
| Inbox | Comprobaciones de ejecución/visuales, vídeo en línea, avisos de actualizaciones vinculadas y evidencia/reparación de CI más rica. |
| Notas | Comprobaciones de ejecución/visuales y presentación de tarjetas de notas en el composer. |
| Automatizaciones | Comprobaciones de planificador, proveedor y recuperación; la implementación actual solo tiene revisión de código. |
| Monos | Comprobaciones con datos existentes, heartbeat y delegación en segundo plano en vivo, accesibilidad de visuales/documentos nativos, interacciones de documentos flotantes y recuperación duradera de orquestación. |
| Conexiones remotas | Instalación/actualización en máquina real, restauración de datos existentes y comprobaciones multiplataforma; además, el host Node.js ya no está en el repositorio. |
| Integraciones | Notificaciones de finalización/aprobación, sonidos y badges del Dock; adjuntos y atajos de Quick Composer; MCP/skills y endpoints restantes de control de la app. La entrega de recordatorios de macOS y el enrutado al hacer clic pasaron el 22 oct. |
| Datos compartidos | El uso concurrente con la app original (Tauri) y tareas programadas o conexiones de teléfono activas sigue sin verificar; además, la app original ya no está en este repositorio. |

## Plataforma y distribución

- **macOS** es el objetivo principal verificado históricamente. Quedan
  pendientes: accesibilidad, IME, perfilado de scroll, pruebas de fallo y
  recuperación, y actualizaciones empaquetadas reales.
- **Linux**: el 25 de octubre se compiló y arrancó desde código una build ARM64
  en una VM Ubuntu 24.04 (con Rust 1.98 y un ajuste gráfico específico de la VM),
  cubriendo arranque e interacción básica de UI, no peticiones en vivo ni
  instalación/actualización de los paquetes x64. En Linux y Windows los paneles
  HTML usan un fallback de texto y la entrega de notificaciones nativas no está
  disponible; el alojamiento de medios necesita soporte de plataforma.
- **Windows**: el 27 de octubre una build `native-dev` pasó pruebas manuales de
  la barra de título en Windows 10 x64. En la suite GPUI de entonces, 684 tests
  en serie dieron 668 correctos y 16 fallos preexistentes en fixtures de enlaces
  a archivos, worktrees, terminal y layout de paneles; Clippy estricto fallaba
  por avisos preexistentes en el build de Windows. La lectura de preferencias
  WebView2 solo tiene cobertura con fixtures sintéticos; la compatibilidad con un
  perfil real de Windows no está verificada. El cierre a la bandeja (close-to-tray)
  en Windows sigue sin implementar/verificar.
- **Preferencias de escritorio**: el lector de localStorage de WebView2 abre una
  copia temporal; copiar mientras la app original escribe es _best-effort_ y
  puede dejar preferencias incompletas. En macOS/Linux se lee el almacén del
  escritorio instalado. Las preferencias nativas editadas se guardan aparte.
- **Distribución**: no hay binarios oficiales de Native Code, ni notarización, ni
  actualizaciones automáticas configuradas. Las builds locales quedan con el
  updater desactivado salvo que se definan `MONOCODE_NATIVE_UPDATER_ENDPOINT` y
  `MONOCODE_NATIVE_UPDATER_PUBKEY`.

## Limitaciones de funciones integradas

- **Visuales interactivos**: sin sistema de archivos, red, procesos, DOM, módulos
  ni temporizadores; presupuesto de 16 MiB y 60 ms por llamada, 64 KiB de código,
  512 componentes y 16 niveles de anidamiento. Solo escritorio; la app móvil (no
  incluida) mostraba el título. Detalle en [`VISUALS.md`](VISUALS.md).
- **Mermaid**: implementación nativa con cobertura distinta a Mermaid.js; sin
  directivas de configuración de Mermaid.js, CSS personalizado ni enlaces
  interactivos. Límites de 32 KiB, 512 líneas y 256 nodos/aristas combinados.
  Detalle en [`MERMAID.md`](MERMAID.md).
- **Fragmentos de código y bundles**: el análisis del editor usa tree-sitter en
  Rust y QuickJS para lenguajes sin gramática nativa; si un bundle embebido falla
  o no cubre un lenguaje, el editor recurre a resaltado básico.
- **Dependencias de terceros**: `cargo` muestra un aviso de compatibilidad futura
  para `block 0.1.6` (heredado de la instantánea de GPUI).
- **Tests ignorados**: algunas pruebas requieren fixtures SSH/host (ya no
  disponibles), un dispositivo Metal real o medición manual de frames.
