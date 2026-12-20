# Hoja de ruta de Native Code

Plan de evolución de la base nativa (Rust + GPUI) desde la importación inicial
de Native Code hasta una aplicación propia, estable y distribuible. El roadmap se
divide en fases **F0–F6**; cada fase tiene alcance, tareas, criterios de
aceptación y riesgos, y se trabaja en ramas cortas con PRs hacia `dev`.

> **Estado de partida (integración inicial).** `main` contiene la base nativa
> limpia de web/Tauri; `dev` añade la documentación, el CI local sin GitHub
> Actions, las plantillas y la recuperación de `mobile/` y `host/` como fuentes
> heredadas. La verificación real de esta base en Windows está en
> [`VERIFICATION.md`](VERIFICATION.md).

## Estrategia de plataformas

- **Windows 10/11 x64 es el objetivo activo.** El desarrollo, las
  comprobaciones, el empaquetado y las pruebas manuales se centran en Windows
  durante F0–F5. Las fases y criterios de aceptación se refieren a Windows salvo
  que se indique lo contrario.
- **macOS y Linux quedan aplazados** como puertos futuros para cuando la app
  esté lista (final de F6 o fase posterior). Su código y sus scripts se
  conservan en el repositorio para no perderlos y evitar romper el workspace,
  pero no se invierte tiempo en verificarlos, empaquetarlos ni adaptar su
  experiencia de usuario. La documentación de [`INSTALL.md`](INSTALL.md)
  conserva las instrucciones heredadas marcadas como referencia.
- **Móvil y host son complementarios.** `mobile/` y `crates/mobile-link` se
  conservan para F4 (el móvil iOS requerirá un Mac cuando llegue el momento;
  Android podría abordarse desde Windows). `host/` se conserva como fuente para
  decidir en F4 cómo hacerlo operativo.
- F0 (2026-12-15) renombró los identificadores internos según el
  [`ADR 0007`](adr/0007-nomenclatura-y-datos-native-code.md); F1 sustituyó los
  recursos visuales temporales por la identidad propia documentada en
  [`BRANDING.md`](BRANDING.md). Las coincidencias heredadas restantes están
  acotadas en la allowlist del ADR.

## Cómo se trabaja el roadmap

1. Cada fase se divide en PRs pequeños con prefijo de alcance
   (`feat/f0-…`, `fix/f0-…`, `docs/f0-…`) que se integran en `dev` con la
   plantilla normal.
2. Cuando una fase o un hito estable cumple sus criterios, se abre un PR de
   integración `dev → main` con la plantilla
   `.github/PULL_REQUEST_TEMPLATE/integration.md` y squash merge.
3. Tras integrar, se resincroniza `dev` con `main` (ver
   [`DEVELOPMENT.md`](DEVELOPMENT.md#flujo-de-ramas)).
4. No se mezclan fases en un mismo PR salvo dependencia justificada. Si una
   decisión cambia la arquitectura, se añade o actualiza un ADR en
   [`docs/adr/`](adr/).
5. Cada fase actualiza [`VERIFICATION.md`](VERIFICATION.md), `CHANGELOG.md` y la
   documentación afectada.

## Resumen de fases

| Fase | Tema | Objetivo principal | Estado |
| --- | --- | --- | --- |
| **F0** | Rebranding interno | Eliminar identificadores, rutas y textos heredados `monocode`/`usemono`. | Completada (2026-12-15, ADR 0007) |
| **F1** | Identidad visual y diseño | Nuevo logo, iconos de Windows, recursos de marca y ajustes visuales. | Completada (2026-12-15) |
| **F2** | Tooling del editor | Recuperar la regeneración de bundles JS/paletas del editor. | Completada (2026-12-15) |
| **F3** | Fork GPUI gestionado | Documentar y automatizar parches y actualizaciones de `vendor/gpui-pre*`. | Completada (2026-12-15) |
| **F4** | Remoto, host, móvil y proveedores | Decidir y hacer operativo el host, adaptar el móvil y verificar proveedores en vivo. | Siguiente |
| **F5** | Releases y updater sin Tauri | Empaquetado, firma, instalador y actualizaciones propias en Windows. | Completada (2026-12-20; ver [`RELEASES.md`](RELEASES.md)) |
| **F6** | Calidad, rendimiento y ports | Estabilizar Windows, rendimiento, accesibilidad y ports futuros macOS/Linux. | Planificada |

---

## F0 — Rebranding interno

**Estado:** Completada el 2026-12-15. Nomenclatura, corte limpio de datos y
allowlist en [`ADR 0007`](adr/0007-nomenclatura-y-datos-native-code.md).

**Objetivo:** que el proyecto deje de llamarse `monocode` en todo lo que no sea
atribución legal, historial documentado o compatibilidad explícita.

**Punto de partida (deuda heredada, histórica):**

- Crates y binario: `monocode-core`, `monocode-gpui`, `crates/mobile-link`
  (este último nombre neutro), `Monocode Native.app` (macOS), NSIS
  `MonocodeNative_*`, paquetes Linux.
- Variables de entorno `MONOCODE_*` (datos, versión, updater, firma,
  proveedores, rendimiento, `MONOCODE_DEV_RELOAD`, etc.).
- App IDs y rutas: `dev.usemono.gpui` en `Info.plist`,
  `com.monocode.desktop` y `monocode.db`, directorios `Monocode Development`
  (Windows `%LOCALAPPDATA%\Monocode Development\`), `com.monocode.desktop` en
  preferencias de escritorio, archivos `*.gpui.sqlite3`, `remote-machines.json`.
- Textos visibles: título/versión (`Monocode Native`), pistas de proveedores,
  menús, diálogos, README de la app, `CHANGELOG` visible en actualizaciones.
- Scripts: `package.json` raíz (`name: native-code` ya está), scripts de
  empaquetado, `scripts/bundle-native-macos.sh`, `scripts/package-native.mjs`,
  `scripts/perf/*` (rutas y variables), `scripts/native-installer.nsi`.
- En componentes complementarios: `mobile/` (`monocode-mobile`,
  `com.hardbeat920.monocode-mobile`, scheme `monocode`, textos) y `host/`
  (`monocode-host`, `~/.monocode-host`), aplazados a F4.
- Tests y fixtures que mencionaban la marca heredada.

**Tareas:**

1. Definir y documentar en un ADR la nomenclatura final: nombres de crates y
   binario, variables de entorno (`NATIVE_CODE_*` o equivalente), app id,
   directorios de datos, base de datos y textos visibles.
2. Renombrar crates, binario, variables de entorno, app id, rutas de datos,
   nombres de archivos de configuración y textos de interfaz.
3. Diseñar la estrategia de **datos existentes**: decidir si se ofrece
   migración/importación desde la base de datos heredada
   (`com.monocode.desktop/monocode.db`) y desde las preferencias de la app
   original, o si se documenta un corte limpio. Si hay migración, debe ser
   explícita, probada y sin sobrescribir datos del usuario.
4. Actualizar todos los scripts de desarrollo, empaquetado y pruebas, incluido
   el empaquetador de Windows (`package-native.mjs`, `native-installer.nsi`).
5. Actualizar la documentación completa y eliminar las notas de «heredado»
   cuando dejen de aplicar. Mantener las excepciones legales en `LICENSE`,
   `NOTICE` y [`ATTRIBUTION.md`](ATTRIBUTION.md).
6. Dejar una lista de comprobación con `rg -i "monocode|usemono"` y una
   allowlist documentada (atribución, compatibilidad, fixtures históricos).

**Criterios de aceptación:**

- `npm run check` en verde en Windows tras el renombrado.
- La app compila, arranca y realiza un flujo básico en Windows con los nombres
  nuevos; `--version` y el título muestran Native Code.
- No quedan identificadores `monocode*` / `usemono` fuera de la allowlist
  documentada.
- El instalador NSIS y el empaquetado se generan con nombres propios (aunque
  F5 los firme y publique).
- Existe una decisión escrita sobre migración de datos y pruebas que la
  respaldan.

**Riesgos:** romper la compatibilidad de datos de usuarios existentes; renombrar
sin toolchain o sin pruebas; olvidar cadenas dentro de assets o tests. Mitigación:
cambios por lotes pequeños, `rg` de verificación y pruebas en cada PR.

**Fuera de alcance:** logo, iconos y rediseño visual (F1); cambios de
protocolo con el móvil o el host (F4).

---

## F1 — Identidad visual y diseño

**Estado:** Completada el 2026-12-15. Símbolo `N_` (N geométrica + cursor de
terminal), logotipo claro/oscuro, iconos Windows de 9 resoluciones, tema por
defecto azul grafito y recursos macOS/Linux documentados en
[`BRANDING.md`](BRANDING.md).

**Objetivo:** sustituir la marca provisional y definir la nueva identidad visual
de Native Code, empezando por Windows.

**Punto de partida (histórico):** `assets/branding/*` (`icon.ico`, `icon.png`,
`icon.icns`, `Assets.car`, `Entitlements.plist`) y
`crates/native-code-gpui/assets/monocode.png` eran heredados; `build.rs`
incrustaba `assets/branding/icon.ico` en el ejecutable de Windows y
`monos/status.rs` usaba `icon.png` en macOS.

**Tareas:**

1. Diseñar el logo y la identidad de Native Code (versiones clara/oscura,
   monocromo y tamaños pequeños).
2. Generar y versionar los recursos de Windows: `icon.ico` multirresolución,
   iconos de instalador/NSIS y cualquier recurso de ventana o bandeja.
3. Sustituir el icono embebido de la app (`assets/monocode.png` →
   recurso propio) y actualizar `assets/branding/`.
4. Revisar y actualizar los tokens visuales de la UI (tema claro/oscuro,
   colores de acento, tipografía, iconos de proveedores si procede) con capturas
   de referencia en [`VISUALS.md`](VISUALS.md) o documento de diseño.
5. Renombrar `assets/branding`/recursos si F0 dejó nombres heredados.
6. Dejar preparados (sin verificar) los recursos de macOS/Linux que se usarán
   en los ports futuros, o documentar explícitamente que se generarán entonces.
7. Verificar que no quede ningún logo o icono heredado en el `.exe`, instalador
   y recursos visibles.

**Criterios de aceptación:**

- El ejecutable y el instalador de Windows muestran el icono nuevo en todas las
  resoluciones y contextos (explorador, barra de tareas, ventana, instalador).
- No hay recursos de marca heredados en la app ni en `assets/branding/`.
- La UI mantiene contraste y legibilidad en tema claro y oscuro; hay capturas o
  notas de verificación en Windows.
- Los recursos nuevos son propios o tienen licencia compatible documentada en
  `NOTICE`/`docs/licenses/`.

**Riesgos:** iconos mal renderizados en Windows a tamaños pequeños; recursos de
macOS (`Assets.car`) que no se pueden generar en Windows: se dejan para el port
futuro sin bloquear F1.

---

## F2 — Tooling y regeneración de bundles del editor

**Estado:** Completada el 2026-12-15. Proyecto `scripts/editor-tools/`,
comandos `npm run editor:build` / `editor:check`, globals `nativeCode*` y
`NativeArcade`, licencias generadas y manifiesto de deriva; ver
[`scripts/editor-tools/README.md`](../scripts/editor-tools/README.md).

**Objetivo:** recuperar la capacidad de regenerar de forma reproducible los
bundles JavaScript y datos que el editor y los ajustes incrustan en el binario.

**Punto de partida (histórico):** `crates/native-code-gpui/assets/native-editor.js`,
`native-format.js`, `editor-palettes.json` y `settings-arcade.js` se conservan
versionados, pero sus generadores (`scripts/native-editor/`,
`scripts/native-settings/`) dependían del frontend React eliminado y no están
en el repositorio. El análisis del editor usa tree-sitter en Rust y QuickJS para
el resto.

**Tareas:**

1. Inventariar los bundles, sus fuentes, licencias y cómo se cargan en
   `crates/native-code-gpui/assets/`.
2. Recuperar del upstream las fuentes/generadores que sean útiles (adaptando
   licencias y evitando reintroducir React en runtime) o reimplementar los
   generadores como scripts Node.js independientes en `scripts/`.
3. Hacer la generación determinista (versión fijada de herramientas, sin red en
   tiempo de compilación) y documentar el comando de regeneración.
4. Añadir comprobaciones que detecten si un bundle versionado no coincide con
   sus fuentes o si falta su licencia.
5. Actualizar `NOTICE`/`docs/licenses` si cambian dependencias embebidas.

**Criterios de aceptación:**

- Un comando local en Windows regenera los cuatro artefactos sin depender de la
  app web eliminada.
- La salida es reproducible y la app pasa `npm run check` y una prueba manual de
  resaltado/formateo/ajustes en Windows.
- Las licencias de los bundles están documentadas.

**Riesgos:** diferencias de comportamiento entre el bundle heredado y el
regenerado; tamaño del bundle; dependencias npm nuevas (deben vivir en un
proyecto de herramientas separado, no en la raíz de runtime).

---

## F3 — Gestión del fork de GPUI

**Estado:** Completada el 2026-12-15. Inventario, parches, materializador y
procedimiento de actualización en [`GPUI_FORK.md`](GPUI_FORK.md).

**Objetivo:** convertir `vendor/gpui-pre*` en un fork gestionado, reproducible
y fácil de actualizar.

**Punto de partida:** `vendor/gpui-pre/` es GPUI 0.3.9 (instantánea de Zed) con
parches locales y `vendor/gpui-pre-apple/`, `-linux/`, `-macos/`, `-windows/`;
`[patch.crates-io]` los redirige. `dependency_guard.rs` rechaza `zed-scap` y
`vendor/gpui-pre/build.rs` bloquea la feature `screen-capture`. La política
está en [`adr/0006-gestion-fork-gpui.md`](adr/0006-gestion-fork-gpui.md).

**Tareas:**

1. Inventariar todos los parches locales respecto a la instantánea upstream
   (por crate y archivo) y documentarlos con su motivo.
2. Fijar las revisiones/commits upstream de origen y crear un procedimiento
   reproducible de actualización (aplicar parches, resolver conflictos,
   ejecutar `npm run check`).
3. Reducir parches innecesarios o separarlos en commits/archivos claros;
   considerar enviarlos aguas arriba cuando sea viable.
4. Verificar específicamente el backend de Windows (entrada, IME, portapapeles,
   título de ventana, escalado, renderizado) tras cada actualización.
5. Mantener las guardas de seguridad (`zed-scap`, captura de pantalla) y sus
   pruebas; documentar cualquier cambio de política.
6. Conservar las licencias Apache-2.0/MIT de GPUI y sus avisos en `NOTICE`.

**Criterios de aceptación:**

- Documento de parques/actualización con lista completa y comandos probados en
  Windows.
- `cargo test`/`clippy` y la app funcionan tras una actualización de prueba o,
  como mínimo, el procedimiento queda validado con la instantánea actual.
- Las guardas de dependencias pasan (`npm run check`).

**Riesgos:** el upstream de GPUI cambia rápido; actualizar puede romper APIs.
No es bloqueante para F0–F2 si el fork actual compila y pasa las pruebas.

---

## F4 — Acceso remoto, host, móvil y proveedores

**Objetivo:** dejar operativas y propias las conexiones remotas y el enlace
móvil, y verificar los proveedores de agentes en Windows.

**Punto de partida:**

- El cliente SSH, el túnel y el protocolo remoto viven en
  `crates/native-code-core/src/remote/`. El bootstrap descarga paquetes del host
  desde los releases del proyecto original (`hardbeat920/monocode`) y espera
  rutas `~/.monocode-host` y el binario `monocode-host`.
- `host/` se recuperó como fuente TypeScript, pero depende de módulos
  compartidos de la antigua app web (`../src/`) y no compila de forma autónoma.
- `crates/mobile-link` (QUIC + TLS mutuo) y `mobile/` (Expo/React Native) se
  conservan; la app móvil usa identificadores y textos heredados y su suite de
  tests incluye una prueba que dependía del escritorio React eliminado.
- `scripts/test-remote-ssh.py` no está en el repositorio; hay que recuperarlo y
  adaptarlo.
- Los 11 proveedores tienen transporte nativo, pero las pruebas en vivo son
  históricas (macOS/octubre) y no se han repetido en esta base Windows.

**Tareas (remoto y host):**

1. Decidir en un ADR el futuro de `host/`: (A) hacerlo autónomo extrayendo a un
   paquete propio el *harness*/protocolo TypeScript que necesita, o (B)
   reescribirlo en Rust para eliminar Node también en la máquina remota. La
   opción elegida debe permitir compilar, empaquetar y probar el host desde el
   repositorio, preferiblemente en Windows y en los sistemas remotos que se
   quieran soportar.
2. Sustituir la URL de descarga de releases del proyecto original en
   `ssh.rs` por un mecanismo propio (releases de Native Code o instalación
   firmada), con verificación de integridad y actualización.
3. Renombrar rutas, binarios y comandos del host según F0 y planificar la
   migración de instalaciones existentes.
4. Recuperar/adaptar `scripts/test-remote-ssh.py` y ejecutar la prueba de túnel
   loopback (`remote::ssh::tests::loopback_transport_preserves_host_and_reconnects`
   con sus variables de entorno) en Windows.
5. Documentar y verificar el flujo completo: emparejar, conectar por SSH,
   reconectar, revocar y desinstalar.

**Tareas (móvil):**

6. Actualizar `mobile/` con la marca Native Code (app id, slug, scheme,
   permisos, textos) y revisar su README.
7. Ajustar la suite de tests móvil (sustituir la prueba que dependía de
   `src/features/mobile/model/mobileWatch` por una prueba de protocolo/fixture o
   restaurar lo mínimo necesario).
8. Verificar el enlace con `crates/mobile-link` y el escritorio Windows en la
   medida de lo posible (Android desde Windows; iOS cuando haya un Mac). Si no
   se puede probar una plataforma, documentarlo como pendiente.

**Tareas (proveedores):**

9. Revisar las pistas de instalación y textos heredados por proveedor (F0) y
   ejecutar una pasada de verificación en vivo en Windows de los proveedores
   instalables, registrando fecha, versión y resultados en
   [`VERIFICATION.md`](VERIFICATION.md).
10. Documentar y acotar permisos, descubrimiento de modelos y limitaciones
    reales en [`LIMITATIONS.md`](LIMITATIONS.md).

**Criterios de aceptación:**

- Ninguna URL ni descarga de host apunta al proyecto original.
- El host se construye desde el repositorio y el flujo SSH loopback pasa en
  Windows (o el alcance remoto se retira explícitamente y se documenta).
- La app móvil compila al menos para la plataforma que se pueda probar y su
  suite de tests ya no depende de código eliminado.
- Matriz de proveedores verificada en vivo en Windows o con limitaciones
  claras documentadas.

**Riesgos:** el host es la pieza más acoplada al frontend eliminado; la opción
(B) es más trabajo inicial pero elimina Node del host; la opción (A) es más
rápida pero mantiene deuda TypeScript. La app móvil iOS no se puede compilar en
Windows.

---

## F5 — Releases y updater sin Tauri

**Estado:** Completada el 2026-12-20. Proceso e interfaz documentados en
[`RELEASES.md`](RELEASES.md): versión única en `package.json` (`0.2.0` como
próxima), empaquetado reproducible con `scripts/package-native.mjs` + NSIS
por usuario, metadatos del ejecutable, Authenticode opcional, feed `latest.json`
firmado con clave Ed25519/Minisign propia, verificación de firma/SHA-256/tamaño,
updater nativo con estados en Ajustes y aviso discreto, y `npm run release`
(con `--dry-run`) que publica con `gh release create`. La primera publicación
real firmada y con certificado Authenticode del mantenedor queda pendiente de
ejecutar el proceso con las claves fuera del repositorio; no se publicaron
releases desde esta rama.

**Objetivo:** distribuir Native Code en Windows con un proceso propio de
empaquetado, firma y actualizaciones, sin Tauri ni GitHub Actions.

**Punto de partida:** `scripts/package-native.mjs` genera paquetes con nombres
heredados y exige una versión `x.y.z-preview.N`; `scripts/native-installer.nsi`
es la base del instalador NSIS. El updater de `native-code-core`/`native-code-gpui`
solo se activa con `NATIVE_CODE_UPDATER_ENDPOINT` y
`NATIVE_CODE_UPDATER_PUBKEY` y está pensado para el feed del proyecto
original. No hay releases propias.

**Tareas:**

1. Definir el esquema de versiones de Native Code y el formato de
   `CHANGELOG.md` (la app incrusta el changelog; mantener compatibilidad con el
   parser de `app_update`).
2. Adaptar el empaquetado de Windows: instalador NSIS con marca Native Code
   (F0/F1), instalación por usuario o por máquina, asociaciones si aplican,
   desinstalador y comprobación de archivos instalados.
3. Firmar el ejecutable y el instalador (Authenticode) y documentar la gestión
   de secretos fuera del repositorio; permitir builds locales sin firma para
   desarrollo.
4. Diseñar el feed de actualizaciones propio y el proceso de firma de paquetes
   que espera el updater (endpoint HTTPS y clave pública incrustada en build),
   sin reutilizar el feed ni las claves del proyecto original.
5. Crear un proceso de release local reproducible (scripts + `gh release
   create`/subida manual, sin workflows) que publique instalador, changelog y
   metadatos del feed.
6. Probar en Windows: instalación limpia, actualización desde una versión
   anterior, rollback/reintento ante fallo y desinstalación.
7. Documentar el proceso en [`INSTALL.md`](INSTALL.md) o un documento de
   releases.

**Criterios de aceptación:**

- Un comando local genera el instalador firmado y los artefactos de release.
- El updater descubre, verifica y aplica una actualización real en Windows; una
  firma o paquete manipulado se rechaza.
- El proceso no depende de GitHub Actions ni de infraestructura del proyecto
  original.
- La documentación permite repetir el release desde cero.

**Riesgos:** pérdida de claves, bloqueos de SmartScreen mientras no haya
reputación de firma, compatibilidad del updater con el formato heredado. Los
paquetes macOS/Linux quedan para los ports futuros.

---

## F6 — Calidad, rendimiento y ports futuros

**Objetivo:** consolidar la calidad en Windows y, cuando la app esté lista,
iniciar los ports a macOS y Linux.

**Punto de partida:** la base histórica tenía fallos conocidos en Windows
(pruebas GPUI de enlaces a archivos, worktrees, terminal y layout; avisos de
Clippy estrictos) y la experiencia macOS estaba más verificada. En esta base se
ejecutó la suite completa en Windows y se corrigieron los fallos iniciales de
formato, Clippy y pruebas GPUI; el resultado real y el aviso pendiente de `tar`
están en [`VERIFICATION.md`](VERIFICATION.md). La accesibilidad, IME,
notificaciones y perfilado de scroll tienen cobertura desigual; `scripts/perf/`
está orientado a macOS.

**Tareas:**

1. Mantener `npm run check` en verde de forma sostenida en Windows y eliminar
   los avisos restantes (por ejemplo, la dependencia `tar` declarada en
   `native-code-core`, usada solo en macOS y en tests).
2. Revisar la experiencia Windows: ventana, escalado DPI, IME, atajos,
   portapapeles, terminal (PowerShell 7 / Windows PowerShell / cmd), bandeja y
   notificaciones nativas, accesibilidad básica y navegación por teclado.
3. Portar o crear alternativas en Windows para las utilidades de rendimiento
   (`scripts/perf/`) y medir arranque, streaming y frames en builds release.
4. Añadir pruebas de regresión y, si aporta valor, ampliar la higiene local
   (por ejemplo, comprobaciones de enlaces/estructura adicionales) sin depender
   de GitHub Actions.
5. Cuando la app esté lista para dar el salto: planificar y ejecutar los
   **ports futuros** a macOS (bundle, firma, notarización, `Assets.car`,
   actualizador) y Linux (dependencias, `.deb`/`.rpm`/AppImage, verificación en
   VM), actualizando docs/instalación y el CI local para esas plataformas.
6. Mantener la documentación de limitaciones y verificación al día.

**Criterios de aceptación:**

- `npm run check` completo en verde en Windows (salvo pruebas `#[ignore]`
  documentadas).
- No hay fallos conocidos de severidad alta sin issue o plan.
- Rendimiento medido y comparable en builds release.
- Existe un plan o implementación inicial de los ports macOS/Linux cuando se
  aborden.

**Riesgos:** los ports requieren hardware/CI real (macOS, Linux); el fork de
GPUI y el empaquetado son la mayor fuente de trabajo. No bloquean la salida en
Windows.

---

## Dependencias entre fases

- **F0 → F1**: el rebranding interno debe preceder a los recursos visuales
  definitivos para no retocar nombres dos veces; F1 puede empezar el diseño del
  logo en paralelo sin tocar código.
- **F0 → F4/F5**: los identificadores de host, móvil, instalador y updater
  dependen de la nomenclatura decidida en F0.
- **F2 y F3** son independientes de F1 y pueden abordarse en paralelo cuando
  F0 esté estable.
- **F4 → F5**: el release del host y el updater pueden compartir firma/feed,
  pero se puede avanzar F5 para el escritorio Windows aunque F4 se retrase.
- **F6** es transversal al final; los ports macOS/Linux solo se abordan cuando
  la app Windows esté lista.
