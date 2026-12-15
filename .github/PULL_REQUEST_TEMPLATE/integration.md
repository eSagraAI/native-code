## Integración `dev → main`

<!-- PR de integración: consolida en main un hito estable de dev. Usa squash merge. -->

## Resumen

<!-- Qué hito o fases se integran y por qué main queda estable con este merge. -->

- Fases / hitos incluidos: <!-- F0 / F1 / ... -->
- PRs o issues relacionados: <!-- #N, #M -->

## Cambios principales

<!-- Lista breve de los cambios que llegan a main. -->

-
-

## Verificación realizada

Marca lo ejecutado y adjunta evidencia (resumen de comandos, fechas y plataforma):

- [ ] `npm run check` completo en Windows (higiene + scripts + `cargo fmt`, `clippy`, tests de `native-code-core` y `native-code-gpui`)
- [ ] `npm run build` en Windows y prueba de arranque/uso básico
- [ ] Empaquetado o instalador probado (si aplica)
- [ ] Pruebas manuales específicas del hito (si aplica): <!-- describe -->
- [ ] `docs/VERIFICATION.md` actualizado con fecha, entorno y resultados
- [ ] `CHANGELOG.md` actualizado con los cambios visibles

Entorno de verificación:

```text
<!-- SO/versión, Rust, Node, fecha y cualquier limitación conocida -->
```

Resultado:

```text
<!-- pega el resumen de la salida o referencia el registro de VERIFICATION.md -->
```

## Riesgos y rollback

<!-- ¿Qué podría romperse? ¿Hay migración de datos, cambios de formato, cambios de protocolo? ¿Cómo se revierte? -->

- Riesgo:
- Rollback / mitigación:

## Checklist de integración

- [ ] `dev` contiene todo lo que debe entrar en este hito y `main` no tiene cambios pendientes fuera de este PR.
- [ ] La verificación completa está en verde en Windows o la excepción está documentada en `docs/VERIFICATION.md`.
- [ ] No hay workflows de GitHub Actions ni secretos en el diff.
- [ ] La documentación (README, ROADMAP, guías, ADR) refleja el estado integrado.
- [ ] Los identificadores heredados que aún quedan están documentados como deuda de F0/F1/F4.
- [ ] Tras el merge se resincronizará `dev`:

  ```sh
  git switch dev
  git fetch origin
  git reset --hard origin/main
  git push --force-with-lease origin dev
  ```

## Notas para el merge

<!-- Opcional: texto sugerido para el squash commit, breaking changes, hitos desbloqueados. -->
