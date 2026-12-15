# ADR 0005 — Rebranding por fases (F0 interno, F1 visual)

- **Estado:** Aceptada
- **Fecha:** 2026-12-15
- **Decisores:** proyecto Native Code
- **Fase relacionada:** F0 y F1

## Contexto

La base importada conserva identificadores, rutas, textos y recursos visuales
del proyecto original: crates `monocode-*`, binario `monocode-gpui`, variables
`MONOCODE_*`, app id `dev.usemono.gpui`, base de datos
`com.monocode.desktop/monocode.db`, directorios `Monocode Development`, textos
como «Monocode Native», iconos en `assets/branding/` y
`crates/monocode-gpui/assets/monocode.png`, identificadores de `mobile/` y
`host/`.

Renombrar y rediseñar todo de golpe en la importación inicial mezclaría cambios
masivos de código, datos y assets en un momento en el que la prioridad es
establecer el flujo de trabajo y la verificación local. Además, el siguiente
cambio de diseño (logo e identidad) está previsto como una fase propia.

## Decisión

Separar el cambio de marca en dos fases consecutivas:

1. **F0 — Rebranding interno (primero):** renombrar crates, binario,
   variables de entorno, app id, rutas y base de datos, textos visibles,
   scripts de empaquetado e identificadores de componentes complementarios.
   Incluye decidir y documentar la estrategia de migración o corte de datos
   existentes y actualizar pruebas/documentación. No incluye el logo ni los
   iconos definitivos.
2. **F1 — Identidad visual y diseño (después):** nuevo logo, iconos de Windows
   (`.ico` multirresolución, instalador), recursos embebidos, tokens visuales y
   capturas de referencia. Los recursos de macOS/Linux se dejan preparados o
   documentados para los ports futuros.

Mientras F0 no se complete, los identificadores heredados **se conservan
deliberadamente** para no introducir cambios de código sin la verificación
correspondiente, y la documentación debe señalarlos como tales. Las únicas
excepciones ya aplicadas en la base son enlaces externos propios (menú de
ayuda y repositorio apuntan a `eSagraAI/native-code`) y la documentación de
proyecto.

## Consecuencias

- **Positivas:** PRs revisables y verificables; la migración de datos se piensa
  antes de romper compatibilidad; el diseño visual no bloquea la estabilización
  técnica.
- **Negativas / costes:** durante un tiempo conviven nombres viejos y nuevos en
  docs, código y datos; hay que evitar que la deuda se filtre a documentos
  nuevos sin marcarla. El cambio de app id/rutas puede invalidar datos o
  preferencias si no se ofrece migración.
- **Regla de aceptación:** al cerrar F0, `rg -i "monocode|usemono"` solo puede
  encontrar coincidencias en la allowlist documentada (atribución legal,
  compatibilidad/migración y fixtures históricos justificados).

## Alternativas consideradas

- **Renombrar todo en la importación inicial:** habría hecho la base más
  «limpia» de nombre, pero con riesgo alto sin compilación/pruebas y mezclando
  marca con arquitectura.
- **Mantener los nombres indefinidamente:** contradice la identidad propia del
  proyecto y complica distribución y soporte.

## Referencias

- [`docs/ROADMAP.md`](../ROADMAP.md) — fases F0 y F1.
- [`README.md`](../../README.md#marca-e-identificadores-heredados)
- [`docs/ATTRIBUTION.md`](../ATTRIBUTION.md)
