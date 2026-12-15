# Perfiles de streaming y frames

Utilidades para medir el rendimiento de la UI mientras llega una respuesta:
sin agente real, sin red y con el mismo texto al mismo ritmo en cada ejecución.
Están orientadas a macOS (el binario por defecto y el perfilador externo son de
macOS) y usan nombres de binario, rutas y variables de entorno **heredados** del
proyecto original; se actualizarán en F0.

- `fake-claude-stream.py` sustituye a `claude`. Cada mensaje recibe una respuesta
  Markdown larga (prosa, listas, bloques de código, tablas) enviada como deltas de
  texto, cada 40 ms por defecto. `REPLAY_SECONDS`, `REPLAY_INTERVAL_MS` y
  `REPLAY_CHARS` cambian duración y ritmo. La prueba
  `provider::process_tests::perf_replay_streams_a_whole_claude_turn` mantiene el
  script sincronizado con el parser.
- `stream-profile.sh [binario] [segundos]` abre una ventana separada sobre datos
  desechables con el replay como Claude, espera a que envíes un mensaje y perfila
  esa ventana con `--profile` de Native Code Performance (herramienta externa no
  incluida en el repositorio; se puede configurar con `NATIVE_CODE_PROFILER`).

  ```sh
  scripts/perf/stream-profile.sh                                   # app instalada
  scripts/perf/stream-profile.sh crates/native-code/target/release/native-code 30
  ```

- `frame-run.sh [binario] [segundos]` hace lo mismo sin intervención manual:
  `NATIVE_CODE_PERF_PROMPT` hace que el primer chat cambie al Claude reproducido y
  envíe un mensaje automáticamente, y `NATIVE_CODE_FRAME_LOG` escribe una línea por
  segundo. Imprime el log y sus medias. `PROFILE=1` muestrea pilas durante la
  misma ventana.

  ```sh
  scripts/perf/frame-run.sh crates/native-code/target/release/native-code 20
  PROFILE=1 scripts/perf/frame-run.sh crates/native-code/target/release/native-code 15
  ```

Una línea del registro de frames tiene este aspecto:

```text
fps=39 layout=34 paint=5 refresh=0 draw=3.35/5.10ms busy=12.7% main=14.8% views=330/30
  by: session_mark::SessionMark=60 transcript::TranscriptView=39 ... | measure:markdown=7417 shape:lines=91
```

`fps` separa frames donde cambió el contenido (`layout`), frames solo de animación
(`paint`) y redibujados de toda la ventana (`refresh`). `draw` es la media y el
máximo de `Window::draw`, `busy` la fracción del segundo dedicada a dibujar,
`main` la CPU del hilo principal y `views` las vistas de entidad renderizadas
frente a las reutilizadas de caché. `by` nombra las vistas cuyo propio `notify`
provocó esos frames. Tras `|` aparecen contadores que la app añade con
`gpui::frame_stats::count` / `add`: medidas frescas de filas en microsegundos por
tipo, y líneas y caracteres que GPUI tuvo que dar forma porque falló su caché de
líneas. Cualquier ejecución de la app acepta `NATIVE_CODE_FRAME_LOG=<archivo>`, no
solo el replay.

Compara un cambio con el informe anterior (CPU, hilo principal y filas de vistas
y layout). Perfila una build **release**: los números de una build de debug dicen
poco sobre release.
