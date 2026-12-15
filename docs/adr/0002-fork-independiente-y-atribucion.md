# ADR 0002 — Fork independiente y atribución

- **Estado:** Aceptada
- **Fecha:** 2026-12-15
- **Decisores:** proyecto Native Code
- **Fase relacionada:** base

## Contexto

Native Code parte del motor nativo (Rust + GPUI) de Native Code
(`https://github.com/hardbeat920/monocode`), publicado bajo licencia MIT con
copyright de Nick (2026). El objetivo es construir un proyecto privado
independiente en `eSagraAI/native-code`, sin arrastrar el historial ni la pila
web del proyecto original, pero cumpliendo las obligaciones de la licencia MIT y
sin apropiarse de la identidad ni del trabajo ajeno.

## Decisión

1. **Repositorio e historial nuevos:** Native Code usa un repositorio propio con
   un historial Git nuevo (`git init`), sin remotos ni commits del upstream. El
   repositorio original se puede consultar puntualmente como referencia, pero no
   forma parte del historial de este proyecto.
2. **Base independiente:** se conserva el código nativo útil (motor Rust, shell
   GPUI, `crates/mobile-link`, `vendor/gpui-pre*`, scripts adaptados, assets y
   licencias necesarios); se retiran la web React (`src/`), Tauri
   (`src-tauri/`), las pruebas web y los workflows de GitHub. `mobile/` y
   `host/` se recuperan como componentes complementarios heredados y quedan
   sujetos a este mismo ADR.
3. **Atribución explícita:** se conservan `LICENSE` con el copyright original
   junto al de Native Code, `NOTICE` con los avisos de terceros y
   [`docs/ATTRIBUTION.md`](../ATTRIBUTION.md) con el origen, lo conservado, lo
   retirado y las obligaciones.
4. **Sin afiliación:** Native Code es un proyecto independiente y no está
   afiliado, respaldado ni patrocinado por los creadores de Native Code ni por los
   titulares de las marcas de los agentes que controla.
5. **Rebranding planificado:** la marca `Native Code` y los identificadores
   heredados se sustituyen por los de Native Code en F0/F1; no se reutilizan
   logotipos ni nombres de producto del upstream en la distribución.

## Consecuencias

- **Positivas:** historia limpia y enfocada en la app nativa; trazabilidad
  legal clara; libertad para evolucionar la marca y la arquitectura.
- **Negativas / costes:** no se puede hacer `git cherry-pick` directo de
  arreglos del upstream; hay que portarlos manualmente y volver a verificarlos.
  El código heredado mantiene temporalmente nombres `monocode-*` y
  `hardbeat920/monocode` en tests/URLs hasta F0/F4.
- Cualquier archivo nuevo de terceros debe tener licencia compatible y quedar
  documentado en `NOTICE`/`docs/licenses/`.

## Alternativas consideradas

- **Fork con historial upstream:** facilita recibir cambios, pero arrastra Tauri,
  React y workflows a la historia y complica la narrativa de proyecto
  independiente.
- **Reescritura total sin código heredado:** más lento y arriesgado; la licencia
  MIT permite reutilizar la base con atribución.

## Referencias

- [`LICENSE`](../../LICENSE)
- [`NOTICE`](../../NOTICE)
- [`docs/ATTRIBUTION.md`](../ATTRIBUTION.md)
