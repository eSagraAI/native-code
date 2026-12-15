# ADR 0007 — Nomenclatura de Native Code y estrategia de datos en F0

- **Estado:** Aceptada
- **Fecha:** 2026-12-15
- **Decisores:** proyecto Native Code
- **Fase relacionada:** F0 (y dependencias en F4/F5)

## Contexto

La base importada de Monocode usa identificadores `monocode*` / `usemono` en
crates, binario, variables de entorno, app id, rutas de datos, textos visibles,
scripts de empaquetado y preferencias nativas. El [ADR 0005](0005-rebranding-por-fases.md)
separa el rebranding interno (F0) del diseño visual (F1). F0 necesita decidir
nombres definitivos y qué hacer con los datos y preferencias de instalaciones
anteriores antes de renombrar código y scripts.

La aplicación todavía está en fase previa a la primera release propia: no hay
canales de actualización ni datos de usuarios publicados por Native Code. La
base de datos de escritorio que usaba la app original (`com.monocode.desktop`)
y el directorio de desarrollo (`Monocode Development`) sí pueden existir en
máquinas de desarrollo.

## Decisión

### Nomenclatura

- **Crates y binario**
  - `native-code-core` (directorio `crates/native-code-core`, crate Rust
    `native_code_core`), motor sin UI.
  - `native-code-gpui` (directorio `crates/native-code-gpui`, crate Rust
    `native_code_gpui`), shell GPUI; su único binario se llama
    `native-code` (`native-code.exe` en Windows).
  - `native-code-mobile-link` (directorio `crates/mobile-link`, crate Rust
    `native_code_mobile_link`), enlace móvil. Los símbolos FFI y el protocolo
    con la app móvil se mantienen hasta F4.
- **Variables de entorno:** prefijo `NATIVE_CODE_*`. El sufijo `NATIVE_`
  redundante de la base se elimina en las variables principales:
  - `NATIVE_CODE_VERSION` (antes `NATIVE_CODE_VERSION`)
  - `NATIVE_CODE_UPDATER_ENDPOINT` / `NATIVE_CODE_UPDATER_PUBKEY`
  - `NATIVE_CODE_DATA_DIR` (antes `NATIVE_CODE_DATA_DIR`)
  - `NATIVE_CODE_SIGNING_IDENTITY` / `NATIVE_CODE_DEV_RELOAD`
  - el resto conserva su nombre tras el prefijo (`NATIVE_CODE_VISUAL_*`,
    `NATIVE_CODE_TEST_*`, `NATIVE_CODE_APP_*`, `NATIVE_CODE_FRAME_LOG`, etc.).
- **App id:** `ai.esagra.nativecode`. Ventanas auxiliares:
  `ai.esagra.nativecode.chat` y `ai.esagra.nativecode.quick-composer`.
- **Datos de la app**
  - Desarrollo: directorio `Native Code Development` (Windows
    `%LOCALAPPDATA%\Native Code Development\`, macOS
    `~/Library/Application Support/Native Code Development/`, Linux
    `$XDG_DATA_HOME/Native Code Development/`), sobrescribible con
    `NATIVE_CODE_DATA_DIR`, con base de datos `native-code.db`.
  - Escritorio instalado: `ai.esagra.nativecode/native-code.db` dentro del
    directorio de datos de aplicación de la plataforma (Windows
    `%APPDATA%\ai.esagra.nativecode\native-code.db`, macOS
    `~/Library/Application Support/ai.esagra.nativecode/native-code.db`, Linux
    `$XDG_DATA_HOME/ai.esagra.nativecode/native-code.db`).
  - Preferencias nativas laterales: `<base de datos>.gpui.sqlite3` (y el
    formato histórico `.gpui.json` solo como fuente de importación).
- **Textos visibles y paquetes:** nombre visible «Native Code»; bundle macOS
  `Native Code.app`; instalador NSIS en `%LOCALAPPDATA%\Programs\Native Code`,
  registro `Software\Native Code` / `NativeCode`; artefactos
  `NativeCode_<versión>_<archivo>`; Linux `/usr/lib/native-code`,
  `/usr/bin/native-code`, `native-code.desktop`.
- **CLI:** `native-code [--cwd RUTA] [--dev-data | --native-code-data |
  --native-code-db RUTA] [--legacy-data | --legacy-db RUTA]`.
  - `--dev-data`: datos de desarrollo aislados.
  - `--native-code-data`: base de escritorio instalada (por defecto en release).
  - `--native-code-db RUTA`: base de escritorio concreta.
  - `--legacy-data` / `--legacy-db RUTA`: abren explícitamente la base de datos
    heredada `com.monocode.desktop/monocode.db` (o una ruta indicada) con el
    mismo adaptador de esquema de escritorio.
- **Claves y etiquetas propias:** las claves nuevas de metadatos nativos usan
  `native-code.*` y las etiquetas de notificación `native-code-*`. Las claves
  `monocode.*` que lee `desktop_preferences` pertenecen al almacenamiento web
  de la app original y se conservan solo como compatibilidad de lectura.

### Estrategia de datos

Se adopta un **corte limpio** para los datos de Native Code:

1. Native Code usa sus propias rutas (`Native Code Development/native-code.db`
   en desarrollo y `ai.esagra.nativecode/native-code.db` en escritorio) y no
   lee, mueve ni sobrescribe automáticamente `Monocode Development` ni
   `com.monocode.desktop/monocode.db`.
2. Una instalación puede abrir la base heredada de forma explícita con
   `--legacy-data` o `--legacy-db RUTA`. Esa ruta usa el adaptador de esquema
   de escritorio existente y crea su sidecar `.gpui.sqlite3` junto a la base
   heredada, sin tocar `Monocode Development`.
3. La API explícita `Store::import_legacy_desktop` (antes `import_monocode`)
   sigue disponible para copiar conversaciones a una base nativa sin
   sobrescribir sesiones existentes; sus pruebas fijan ese contrato.
4. Las preferencias de la webview original (`com.monocode.desktop`) solo se
   leen en modo compatibilidad cuando se abre la base heredada; los datos
   nuevos no dependen de ellas.

## Consecuencias

- **Positivas:** identidad propia coherente en código, datos, instalador y
  documentación; sin riesgo de corromper datos heredados; allowlist acotada y
  verificable con `rg -i "monocode|usemono"`.
- **Negativas / costes:** una instalación existente que quiera conservar su
  historial debe abrirlo con `--legacy-data` o importarlo explícitamente; no
  hay migración automática ni copia de preferencias de la webview.
- **Riesgos:** quedan identificadores heredados en `mobile/`, `host/`, el
  protocolo móvil y los símbolos FFI; se abordan en F4 (ver allowlist).

## Allowlist de `rg -i "monocode|usemono"` al cerrar F0

Solo pueden quedar coincidencias en:

1. **Atribución legal e historial:** `LICENSE`, `NOTICE`, `docs/ATTRIBUTION.md`,
   este ADR y los ADR históricos que citan el origen (`0002`, `0005`),
   `CHANGELOG.md` (entradas históricas), `docs/ROADMAP.md`,
   `docs/VERIFICATION.md`, `README.md` y `CONTRIBUTING.md` en atribución,
   allowlist o marca heredada.
2. **Compatibilidad y migración explícita:** `legacy_desktop_database` y el
   módulo `store/legacy_import.rs` (rutas `com.monocode.desktop/monocode.db`,
   identificador `import:monocode:*` para no duplicar importaciones), la lectura
   de preferencias de la app original en `desktop_preferences` y sus consumidores
   (`monocode.*`, `monocode:*`, `com.monocode.desktop` en
   `desktop_preferences*`, `workspace.rs`, `inbox.rs`, `mono/desktop.rs`,
   `store/remote*.rs`), los marcadores de bloques históricos (`monocode`,
   `/monocode`) en `store/shared*` y `store/monos.rs`, y fixtures históricos de
   esquema bajo `store/shared/fixtures/`.
3. **Componentes y protocolo pendientes de F4:** todo `mobile/` y `host/`;
   cadenas de protocolo móvil en `crates/mobile-link` y
   `crates/native-code-core/src/mobile*` (`monocode-mobile/1`,
   `monocode.local`, `monocode://pair`, `com.monocode.mobile`, símbolos FFI
   `monocode_link_*` / `MonocodeLink*`, y prefijos `monocode-mobile` en
   `crates/native-code-gpui/src/mobile*`); bootstrap remoto heredado
   (`hardbeat920/monocode`, `~/.monocode-host`, `monocode-host*`) en
   `remote.rs`, `remote/*`, `crates/native-code-gpui/src/runtime/remote*`,
   `settings/pages/connections.rs` y textos de conexión hasta F4.
4. **Fuentes de herramientas del editor:** comentarios de atribución MIT en
   `scripts/editor-tools` (adaptados del proyecto original; F2). Los bundles
   regenerados exponen `nativeCodeAnalyze`, `nativeCodeComplete`,
   `nativeCodeSearch`, `nativeCodeChunkAction`, `nativeCodeEmmet`,
   `nativeCodeFormat` y `NativeArcade`, sin nombres globales heredados. Los
   recursos visuales heredados (`assets/branding/*` y `monocode.png`) quedaron
   sustituidos en F1; ver [`BRANDING.md`](../BRANDING.md).
5. **Comentarios de atribución del fork GPUI:** comentarios «Modified by
   Monocode» en `vendor/gpui-pre*` (F3).

Cualquier coincidencia nueva fuera de esta lista es un fallo de F0.

## Referencias

- [`docs/ROADMAP.md`](../ROADMAP.md#f0--rebranding-interno)
- [`docs/adr/0005-rebranding-por-fases.md`](0005-rebranding-por-fases.md)
- [`docs/ARCHITECTURE.md`](../ARCHITECTURE.md)
