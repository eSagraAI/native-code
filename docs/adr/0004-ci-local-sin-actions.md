# ADR 0004 — CI 100 % local sin GitHub Actions

- **Estado:** Aceptada; el [ADR 0008](0008-host-propio-para-maquinas-remotas.md)
  añade una excepción para el host remoto
- **Fecha:** 2026-12-15
- **Decisores:** proyecto Native Code
- **Fase relacionada:** base / F5 / F6

## Contexto

El repositorio es privado, de una sola persona y con foco Windows. Se quiere
evitar depender de GitHub Actions (minutos, secretos en la nube, workflows que
se desincronizan del entorno local) y garantizar que las comprobaciones se
puedan ejecutar enteras en la máquina de desarrollo. A la vez, hacen falta
comprobaciones fiables para higiene, scripts Node.js y Rust (formato, Clippy y
pruebas).

## Decisión

1. **Sin GitHub Actions:** las Actions quedan desactivadas en el repositorio y
   no existe `.github/workflows/`. `scripts/check-repo.mjs` falla si aparece un
   workflow.
2. **Comando canónico:** `npm run check` ejecuta, según `scripts/check.mjs`:
   - higiene del repositorio (`scripts/check-repo.mjs`): archivos
     obligatorios, ausencia de workflows, `include_str!`/`include_bytes!`
     literales de `crates/**/*.rs` y enlaces locales de Markdown;
   - pruebas Node.js (`scripts/*.test.mjs`);
   - Rust: `cargo fmt --check`, `cargo clippy --locked ... -D warnings`,
     `cargo test --locked -p native-code-core --profile native-dev` y
     `cargo test --locked -p native-code-gpui --profile native-dev -- --test-threads=1`.
3. **Modos ligeros:** `npm run check:fast` (higiene + scripts) y
   `npm run check:scripts` (solo scripts) permiten comprobar sin toolchain Rust
   o durante iteraciones rápidas; `npm run check:repo` aísla la higiene.
4. **Detección de Cargo:** `scripts/cargo-env.mjs` añade
   `%USERPROFILE%\.cargo\bin` (o `~/.cargo/bin`) al `PATH` de los procesos
   hijos si `cargo` no está ya en `PATH`. Así los scripts funcionan en Windows
   aunque rustup no haya actualizado el `PATH` de la sesión.
5. **Hook opcional:** `.githooks/pre-push` ejecuta `node scripts/check.mjs` si
   hay Cargo o `--fast` si no. Se instala con `npm run hooks:install` (fija
   `core.hooksPath=.githooks` a nivel local) y se puede omitir con
   `NATIVE_CODE_SKIP_HOOKS=1`.
6. **Plataforma:** el CI local se ejecuta y verifica primero en Windows; los
   ports macOS/Linux adaptarán las comprobaciones cuando se aborden (F6).

## Consecuencias

- **Positivas:** mismos comandos en local y antes de integrar; sin secretos ni
  minutos de Actions; las comprobaciones de higiene detectan errores típicos de
  la limpieza (includes/enlaces rotos, workflows colados).
- **Negativas / costes:** no hay verificación automática en cada push remoto;
  el hook es opcional y puede saltarse; la evidencia de verificación se registra
  manualmente en PRs y [`docs/VERIFICATION.md`](../VERIFICATION.md). En el
  futuro, si se desea CI remoto, habría que reabrir esta decisión con un ADR.
- Los tests que necesitan herramientas externas (empaquetadores, `makensis`,
  CLIs de proveedores, dispositivos móviles) quedan fuera del check canónico y
  se documentan como verificación manual.

## Alternativas consideradas

- **GitHub Actions en Windows:** daría verificación automática, pero contradice
  la preferencia de CI local y añade mantenimiento/secretos.
- **Solo `cargo test`:** insuficiente para los scripts Node.js, includes,
  enlaces y plantillas.
- **Husky/lint-staged u otras dependencias npm:** añaden dependencias a la raíz
  sin aportar nada frente a `scripts/` con módulos integrados y un hook sh.

## Referencias

- `scripts/check.mjs`, `scripts/check-repo.mjs`, `scripts/install-hooks.mjs`
- `.githooks/pre-push`
- [`docs/DEVELOPMENT.md`](../DEVELOPMENT.md)
- [`docs/VERIFICATION.md`](../VERIFICATION.md)
