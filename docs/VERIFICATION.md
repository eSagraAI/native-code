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

## Resultados de esta base

Ejecución completa del **2026-12-15** sobre el estado de `dev` que se integra en
`main` (commits `c853fc4` y `22d65ab` más la documentación, scripts y CI local).
Duración total de `npm run check`: **~22 minutos** (14:53:32–15:15:29), con
salida final `[check] Comprobación completa: OK` y código de salida `0`.

| Comprobación | Comando | Resultado |
| --- | --- | --- |
| Higiene del repositorio | `npm run check:repo` | **OK** — 47 archivos obligatorios presentes, sin workflows de GitHub Actions, 197 includes literales en 477 `.rs` y 172 enlaces locales válidos en 29 Markdown. |
| Pruebas de scripts Node.js | `npm run check:scripts` | **OK** — 16 tests: 14 correctos, 2 omitidos (solo macOS), 0 fallos (7,99 s). Incluye `native-dependencies.test.mjs` con `cargo`/`rustc` reales. |
| Formato Rust | `cargo fmt --manifest-path crates/monocode-gpui/Cargo.toml --all --check` | **OK** — sin diferencias. |
| Clippy estricto | `cargo clippy --locked --manifest-path crates/monocode-gpui/Cargo.toml -p monocode-core -p monocode-gpui --all-targets --profile native-dev -- -D warnings` | **OK** — sin avisos de `rustc`/Clippy (32,70 s de comprobación). |
| Tests de `monocode-core` | `cargo test --locked --manifest-path crates/monocode-gpui/Cargo.toml -p monocode-core --profile native-dev` | **OK** — 663 correctos, 0 fallos, 2 ignorados (75,96 s). |
| Tests de `monocode-gpui` | `cargo test --locked --manifest-path crates/monocode-gpui/Cargo.toml -p monocode-gpui --profile native-dev -- --test-threads=1` | **OK** — 860 correctos, 0 fallos, 0 ignorados (1.027,86 s) más 3 correctos de la integración `review_wheel_tmp.rs` (0,58 s). |
| `npm run check` completo | `npm run check` | **OK** — exit `0`, `[check] Comprobación completa: OK`. |

### Correcciones de Windows incluidas en esta verificación

Los fallos y avisos iniciales al ejecutar la suite en Windows se corrigieron en
el commit `22d65ab` (`fix(windows): adaptar pruebas y Clippy de Rust a Windows`):

- tests de atajos con el modificador nativo `secondary-` en lugar de `cmd-`
  (`cmd-` sigue siendo exclusivo de macOS);
- fixtures de enlaces a archivos y worktrees con separadores y rutas nativas;
- terminal: PID del shell en Windows y comandos de prueba válidos en
  PowerShell/cmd;
- limpieza tolerante de ventanas y temporales bloqueados en tests;
- gates de plataforma, imports y constantes no usados en Windows para
  `cargo fmt --check` y Clippy `-D warnings`.

## Qué no se ha ejecutado

- `npm run build` (release) ni `npm run dev` interactivo en esta pasada.
- Empaquetado NSIS, firma, instalación o actualizaciones (F5).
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
  `crates/monocode-core/Cargo.toml` al compilar los tests en Windows: la
  dependencia solo se usa en macOS y en tests. No hace fallar ni `clippy -D
  warnings` ni `npm run check`; queda pendiente para F6 (moverla a
  `dev-dependencies` y a dependencias específicas de macOS).
- Los fallos históricos de tests GPUI en Windows (enlaces a archivos, worktrees,
  terminal y layout) están corregidos y cubiertos por la ejecución completa de
  arriba.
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
