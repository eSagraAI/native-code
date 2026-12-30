# Perfiles de streaming y frames

Utilidades para medir el rendimiento de la UI mientras llega una respuesta:
sin agente real, sin red y con el mismo texto al mismo ritmo en cada ejecución.
Los scripts `.sh` usan macOS por defecto y conservan los nombres de binario,
rutas y variables de entorno originales. En Windows, `frame-run.ps1` replica el
mismo replay de forma desatendida y mide también RSS/CPU del proceso.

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

### Windows: `frame-run.ps1`

Crea un `NATIVE_CODE_DATA_DIR` temporal, compila `fake-claude-stream.rs` como
lanzador `.exe` del replay (Rust no ejecuta un `.cmd` con los argumentos de
Claude), arranca el binario con `--dev-data`, espera a `REPLAY_MARK`, vacía el
log justo antes de la ventana medida y mata solo el proceso que inició.

```powershell
powershell -ExecutionPolicy Bypass -File scripts/perf/frame-run.ps1 `
  -Binary crates/native-code-gpui/target/release/native-code.exe -Mode stream -Seconds 12
```

| `-Mode` | Qué mide |
| --- | --- |
| `stream` | Una respuesta Markdown a 25 Hz mientras llega (`-Warmup` segundos de asentamiento antes). |
| `scroll` | Deja terminar la respuesta y luego hace scroll con `NATIVE_CODE_PERF_SCROLL`. |
| `fixture` | Abre el hilo de 10 000 mensajes (`--fixture`) mientras hace scroll. |
| `idle` | Ventana en reposo sobre un perfil vacío; útil para RSS/CPU. |
| `startup` | Arranque hasta el primer frame; `-DataDir` reutiliza un perfil para medir en caliente. |

Al final imprime `PROCESS: rss=… private=… cpu=…`, `WINDOW_CPU` (segundos de
CPU del proceso consumidos solo durante la ventana medida), las líneas del
frame log, los hitos de arranque de `data/logs/native-code.log` y las medias.
`-KeepTemp` conserva el directorio temporal.

### Settings: `settings-run.ps1`

Abre la app con datos y carpeta de usuario desechables, 400 hilos y 120 skills,
y mata solo el proceso que inició. Necesita PowerShell 7 (`pwsh`).

```powershell
# Coste por frame de abrir, navegar, hover, scroll, buscar, arrastrar y redimensionar
pwsh scripts/perf/settings-run.ps1 -Binary <native-code.exe> -Out settings.tsv
# Una captura por página
pwsh scripts/perf/settings-run.ps1 -Binary <native-code.exe> -Mode tour -Out shots -Look open,narrow
```

- `perf` escribe una línea por fase (frames, media y máximo de `Window::draw`,
  renders de Shell y Settings) y los totales de CPU y memoria. Para comparar dos
  binarios, ejecútalos seguidos y en la misma sesión.
- `tour` admite `-Pages general,mcp` y `-Look` con `open` (todo desplegado),
  `narrow`, `wide` y `light`. Las páginas que consultan el equipo (red, Docker,
  CLIs) muestran sus datos reales: revisa las capturas antes de compartirlas.

Una línea del registro de frames tiene este aspecto:

```text
fps=39 layout=34 paint=5 refresh=0 draw=3.35/5.10ms busy=12.7% main=14.8% views=330/30
  by: session_mark::SessionMark=60 transcript::TranscriptView=39 ... | measure:markdown=7417 shape:lines=91
```

`fps` separa frames donde cambió el contenido (`layout`), frames solo de animación
(`paint`) y redibujados de toda la ventana (`refresh`). `draw` es la media y el
máximo de `Window::draw`, `busy` la fracción del segundo dedicada a dibujar,
`main` la CPU del hilo principal (Mach en macOS, `GetThreadTimes` en Windows) y
`views` las vistas de entidad renderizadas frente a las reutilizadas de caché.
`by` nombra las vistas cuyo propio `notify` provocó esos frames. Tras `|` aparecen
contadores que la app añade con `gpui::frame_stats::count` / `add`: medidas
frescas de filas en microsegundos por tipo, líneas y caracteres que GPUI tuvo que
dar forma porque falló su caché de líneas, `pulse:tick`/`pulse:ride` (frames de
animación propios o compartidos con contenido), `stream:update`, y renders de las
vistas raíz (`render:shell`, `render:conversation`, `render:transcript`,
`render:dock`) para detectar repintados redundantes. Cualquier ejecución de la
app acepta `NATIVE_CODE_FRAME_LOG=<archivo>`, no solo el replay.

### Marketplace: `marketplace-run.ps1`

Crea datos aislados con `catalog-cache.json` de 2500 apps remotas y 300 skills
descubiertas, abre Marketplace y mide apertura/re-apertura, scroll, hover,
búsqueda, categoría, orden, detalle, cambio de pestaña, resize e inactividad.

```powershell
# Perfil por fases + registro de frames (fps, draw, CPU principal, views, by)
pwsh scripts/perf/marketplace-run.ps1 -Binary <native-code.exe> -Out marketplace.tsv
# Capturas de Apps/Skills/Templates y sus detalles en oscuro/claro, 1600 y 860
pwsh scripts/perf/marketplace-run.ps1 -Binary <native-code.exe> -Mode tour -Out shots -Look dark,light
```

- `-Mode perf` escribe una línea por fase (handler, frames, draw medio/máximo,
  views, by, contadores) y el registro de frames por segundo con sus medias.
  El perfil se marca como ya incorporado para que el diálogo de bienvenida no
  tape Marketplace; las credenciales locales de detección directa siguen siendo
  las de la máquina.
- `-Mode tour` guarda `PNG` por página y aspecto (`<tema>-<ancho>-<página>`),
  con un `*.ready` por captura que el script convierte y elimina. `-Look`
  filtra temas y anchos de forma independiente: `dark,light` hace todas las
  anchuras, `860` todas las combinaciones de 860 px y `light,860` solo esa.
- `-KeepTemp` conserva el perfil temporal; `-DataDir` reutiliza una carpeta.
- Marketplace dibuja solo las filas cercanas al viewport (virtualización con
  `ListState`); las fases de hover/scroll/tecleo miden ese coste real y no el
  de reconstruir todas las tarjetas.

El arranque deja hitos en el log de diagnósticos (`Workspace ready`, `First
frame started/presented … ms after process start`) y, en builds de desarrollo,
los tiempos `Startup: … ready in … ms` y `Shell constructed in … ms`.

Compara un cambio con el informe anterior (CPU, hilo principal y filas de vistas
y layout). Perfila una build **release**: los números de una build de debug dicen
poco sobre release.

### Bot chat replay

`NATIVE_CODE_PERF_BOT=1` (development builds) opens a Bot chat at launch so
`NATIVE_CODE_PERF_PROMPT`/`NATIVE_CODE_CLAUDE_BINARY` exercise the Bot transcript
instead of a regular chat. `NATIVE_CODE_PERF_BOT_FULL=1` forces the previous
full-turn rebuild path for Bot updates, for A/B profiling of the incremental
path.
