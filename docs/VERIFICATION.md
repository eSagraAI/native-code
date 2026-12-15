# Verificación

Registro de las comprobaciones reales ejecutadas sobre esta base. No es una
certificación de todas las funciones: las pruebas Rust y de scripts son
automáticas y reproducibles; lo que no se ha ejecutado se indica como
**pendiente** o **no ejecutado**.

Última actualización: **2026-12-15**.

## Entorno

| Elemento | Valor |
| --- | --- |
| Sistema operativo | Windows 11 Pro 10.0.26300 (x64) |
| Toolchain Rust | `rustup` default `stable-x86_64-pc-windows-msvc` |
| `cargo` / `rustc` | 1.100.1 (2026-11-05 / 2026-11-25) |
| `rustfmt` / `clippy` | 1.11.0-stable / 0.1.100 |
| Visual Studio Build Tools | MSVC 14.44.35207 |
| Node.js / npm | v24.22.3 / 11.19.1 |
| Git / GitHub CLI | 2.56.1.windows.1 / 2.106.0 |
| Datos | Perfil de desarrollo aislado; sin proveedores en vivo ni dispositivos |

`cargo` está instalado en `%USERPROFILE%\.cargo\bin`, que no está en el `PATH`
del sistema en esta máquina. Los scripts lo detectan con
`scripts/cargo-env.mjs`; para ejecutar Rust a mano se añade al `PATH`.

## Resultados de F0 (2026-12-15)

Ejecución completa sobre la rama `feat/f0-rebranding-interno` (rebranding
interno, ADR 0007). Duración total de `npm run check`: **1.136 s (~18,9 min)**,
con salida final `[check] Comprobación completa: OK` y código de salida `0`.
La ejecución anterior de la base (22 min, estado de `dev` sin F0) quedó
sustituida por esta pasada.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Higiene del repositorio | `npm run check:repo` | **OK** — 47 archivos obligatorios presentes, sin workflows de GitHub Actions, 197 includes literales en 477 `.rs` y 183 enlaces locales válidos en 30 Markdown. |
| Pruebas de scripts Node.js | `npm run check:scripts` | **OK** — 16 tests: 14 correctos, 2 omitidos (solo macOS), 0 fallos. Incluye `native-dependencies.test.mjs` con `cargo`/`rustc` reales. |
| Formato Rust | `cargo fmt --manifest-path crates/native-code-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core -p native-code-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos de `rustc`/Clippy. |
| Tests de `native-code-core` | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core --profile native-dev` | **OK** — 665 correctos, 0 fallos, 2 ignorados (52,24 s). Incluye la separación de rutas nativas/heredadas y el corte limpio de preferencias web. |
| Tests de `native-code-gpui` | `cargo test --locked --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-gpui --profile native-dev -- --test-threads=1` | **OK** — 860 correctos, 0 fallos, 0 ignorados (785,75 s) más 3 correctos de la integración `review_wheel_tmp.rs` (0,58 s). |
| `npm run check` completo | `npm run check` | **OK** — exit `0`, `[check] Comprobación completa: OK` (1.136,01 s). |
| Binario y versión | `cargo build --profile native-dev --bin native-code` + `native-code.exe --version` | **OK** — salida `Native Code 0.16.0`; `--help` documenta `--dev-data`, `--native-code-data`, `--native-code-db`, `--legacy-data` y `--legacy-db`. |
| Arranque aislado | `NATIVE_CODE_DATA_DIR=<tmp> native-code.exe --dev-data --cwd .` | **OK** — el proceso siguió vivo tras 6 s y creó `native-code.db` y `native-code.db.gpui.sqlite3` en el directorio temporal; se cerró el proceso. |

### Correcciones de F0 incluidas en esta verificación

- Rebranding completo de crates, binario, variables, app id, rutas, textos,
  scripts, empaquetado NSIS/Linux/macOS y pruebas de scripts.
- Separación de datos: base de escritorio nueva
  `ai.esagra.nativecode/native-code.db`, base de desarrollo
  `Native Code Development/native-code.db`, y acceso explícito a la heredada
  con `--legacy-data` / `--legacy-db`.
- Preferencias web de la app original restringidas al modo de base heredada.
- Fixture firmado del updater regenerado con app id `ai.esagra.nativecode` y
  firmas prehashed para `verify_stream`.
- Correcciones previas de Windows (`secondary-`, rutas nativas, terminal,
  limpieza de temporales y gates de plataforma) conservadas.

## Qué no se ha ejecutado

- `npm run build` (release) ni un flujo interactivo completo de la UI en esta
  pasada; el arranque de desarrollo se comprobó de forma aislada durante 6 s.
- Empaquetado NSIS, firma, instalación o actualizaciones (F5). En esta máquina
  no está instalado `makensis`, así que el instalador se revisó por código y
  pruebas de scripts, no se generó el `.exe`.
- Pruebas en vivo con proveedores de agentes (requieren CLIs y sesiones
  autenticadas; F4).
- Conexiones SSH remotas: el bootstrap actual apunta a los releases del
  proyecto original y `host/` no compila de forma autónoma (F4).
- App móvil (`mobile/`): no se ejecutó `npm ci`, ni build Android/iOS, ni
  pruebas Vitest; su suite apunta además a un test eliminado (F4).
- `host/`: no se ejecutó `tsc`/esbuild ni sus pruebas; faltan ~202 módulos
  TypeScript de `../src/` (F4).
- Prompts o flujos manuales de la UI con datos reales.

## Limitaciones y avisos observados

- `cargo` muestra el aviso no bloqueante `unused dependency tar` en
  `crates/native-code-core/Cargo.toml` al compilar los tests en Windows: la
  dependencia solo se usa en macOS y en tests. No hace fallar ni `clippy -D
  warnings` ni `npm run check`; queda pendiente para F6 (moverla a
  `dev-dependencies` y a dependencias específicas de macOS).
- Los fallos históricos de tests GPUI en Windows (enlaces a archivos, worktrees,
  terminal y layout) siguen corregidos y cubiertos por la ejecución completa de
  arriba.
- La allowlist de `rg -i "monocode|usemono"` tras F0 está documentada en
  [`adr/0007-nomenclatura-y-datos-native-code.md`](adr/0007-nomenclatura-y-datos-native-code.md);
  las coincidencias restantes se limitan a atribución/historial, compatibilidad
  explícita, móvil/host (F4), bundle JS (F2), recursos visuales (F1) y
  comentarios del fork GPUI (F3).
- El hook global de `commit-check` de esta máquina no forma parte del repo; el
  hook versionado es `.githooks/pre-push` (instalación opcional con
  `npm run hooks:install`).
- **Protección de rama en GitHub:** el repositorio es privado gratuito y la API
  devolvió `403 (Upgrade to GitHub Pro or make this repository public)`: no se
  pudo activar branch protection en `main`. La protección de `main` es
  procedimental (PR de integración desde `dev`, revisión de la plantilla y
  verificación local). En GitHub sí quedaron configurados: Actions
  desactivadas, solo squash merge, sin merge commits ni rebase, borrar rama al
  mergear, issues activados, wiki desactivada y las etiquetas del proyecto.

## Cómo actualizar este documento

Cada PR que cambie el estado general de verificación debe añadir la fecha, el
entorno y el resultado observado (no previsto). Usa los comandos de
[`DEVELOPMENT.md`](DEVELOPMENT.md#qué-hace-npm-run-check) y pega el resumen real.
