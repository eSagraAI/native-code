# ADR 0003 — Flujo de ramas `main`/`dev` y plantillas de PR

- **Estado:** Aceptada
- **Fecha:** 2026-12-15
- **Decisores:** proyecto Native Code
- **Fase relacionada:** base / todas

## Contexto

El proyecto lo mantiene inicialmente una sola persona, pero necesita un flujo
que mantenga `main` siempre estable, permita iterar en `dev` y deje rastro de
qué se integra en cada hito (fases F0–F6). GitHub no ejecutará checks porque
las Actions están desactivadas; la calidad debe garantizarse localmente y en la
revisión de cada PR.

## Decisión

1. **Ramas principales:**
   - `main`: rama estable e integrada. No se hace push directo; solo recibe PRs
     de integración desde `dev`.
   - `dev`: rama de desarrollo diaria.
2. **Cambios grandes:** ramas cortas `feat/<scope>`, `fix/<scope>`,
   `docs/<scope>`, `chore/<scope>` creadas desde `dev`, con PR hacia `dev`
   usando la plantilla por defecto
   (`.github/PULL_REQUEST_TEMPLATE.md`) y squash merge.
3. **Cambios pequeños:** pueden ir directos a `dev` tras ejecutar como mínimo
   `npm run check:fast` (o `npm run check` si hay Rust).
4. **Integraciones:** PR de `dev` a `main` usando la plantilla de integración
   (`.github/PULL_REQUEST_TEMPLATE/integration.md`), con alcance, verificación,
   riesgos y resincronización. Merge con squash.
5. **Resincronización de `dev`:** después de integrar, `dev` se alinea con
   `main`:

   ```sh
   git switch dev
   git fetch origin
   git reset --hard origin/main
   git push --force-with-lease origin dev
   ```

   El `--force-with-lease` evita pisar trabajo remoto inesperado; el `reset`
   requiere coordinación si hubiera más de una persona trabajando en `dev`.
6. **Plantillas e issues:** se versionan plantillas de PR normal e integración
   y de issues (`bug_report.yml`, `feature_request.yml`,
   `integration_task.yml`, `config.yml`). Los nombres `bug_report.yml` y
   `feature_request.yml` son contrato con los enlaces del menú de ayuda de la
   app (`app_menu.rs`).
7. **Revisión:** al no haber CI remoto, cada PR incluye la evidencia de las
   comprobaciones ejecutadas en local (comandos y resultado) y actualiza
   `CHANGELOG.md` o `docs/VERIFICATION.md` cuando corresponde.

## Consecuencias

- **Positivas:** `main` refleja hitos estables y verificados; historial lineal y
  legible; las plantillas fuerzan a documentar verificación y riesgos; no
  depende de servicios externos.
- **Negativas / costes:** el flujo `reset --hard` de `dev` puede ser peligroso
  si hay trabajo sin integrar; hay que coordinarlo. La disciplina de checks
  locales recae en quien desarrolla y en el hook opcional `pre-push`.

## Alternativas consideradas

- **Git Flow completo (release/develop/hotfix):** demasiada ceremonia para un
  proyecto en solitario.
- **Solo `main` con commits directos:** menos fricción, pero pierde el colchón
  de integración y las plantillas de verificación.
- **Merge commits en lugar de squash:** conserva el detalle de cada commit,
  pero ensucia `main` con el ruido de las ramas de trabajo.

## Referencias

- [`CONTRIBUTING.md`](../../CONTRIBUTING.md)
- [`docs/DEVELOPMENT.md`](../DEVELOPMENT.md)
- `.github/PULL_REQUEST_TEMPLATE.md`
- `.github/PULL_REQUEST_TEMPLATE/integration.md`
