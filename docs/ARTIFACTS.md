# Artifacts nativos

Los **artifacts** son entregables nativos de Native Code inspirados en Claude
Artifacts: un hilo (agente) los publica directamente, aparecen como tarjeta con
previsualización real dentro del transcript y se conservan en un visor propio
con historial de versiones. No hay servicio remoto ni webview: el contenido se
guarda en la base local y se dibuja con los componentes nativos (Markdown,
código resaltado, Mermaid, visuales QuickJS e imágenes).

## Tipos

| Tipo (`kind`) | Contenido de `body` | Vista previa |
| --- | --- | --- |
| `document` | Markdown | Render Markdown nativo (tablas, listas, código, Mermaid…) |
| `code` | Código fuente; `language` opcional (`rust`, `typescript`, `python`…) | Bloque de código con resaltado y fuente |
| `mermaid` | Diagrama Mermaid (`flowchart`, `sequenceDiagram`, etc.) | Diagrama renderizado en Rust con opción de fuente |
| `visual` | JavaScript del SDK de visuales nativos (el mismo de `visual_show`) | Visual interactivo QuickJS en vivo |
| `image` | Data URI `data:image/png\|jpeg\|webp\|gif;base64,...` (máx. 2 MiB) | Imagen nativa |

HTML no se acepta: para contenido interactivo se usa `visual` (componentes
nativos seguros) y para diagramas `mermaid`. Los límites son 200 caracteres de
título, 2000 de resumen, 256 KiB de cuerpo (64 KiB y validación QuickJS para
`visual`, 2 MiB para `image`) y 100 versiones retenidas por artifact.

## Publicar desde un hilo

Cada turno activo recibe una capacidad efímera de publicación de sesión (la
misma que usan los visuales). El servidor MCP `native_code_visual` ofrece:

- `artifact_docs`: guía de tipos, campos y flujo (no publica).
- `artifact_publish {kind, title, body, summary?, language?, id?, streaming?}`:
  crea un artifact o añade/actualiza uno existente de este hilo.
- `artifact_update {id, title?, summary?, body?, language?, streaming?}`:
  actualiza el artifact indicado.

Al publicar se guarda primero en SQLite y se añade una fila compacta de
transcript asociada al hilo; la herramienta solo responde `saved: true` cuando
ambas escrituras y la actualización en vivo del transcript se han aceptado.
Los reintentos con el mismo `requestId` son idempotentes.

Sin MCP (Pi, omp, OpenCode, Grok/fx reanudados) o desde una terminal con la
capacidad heredada:

```sh
native-code artifact docs
native-code artifact publish --input report.md --kind document --title "Release readiness"
native-code artifact publish --input diagram.mmd --kind mermaid --title "Pipeline"
native-code artifact update --id release-report --input report-v2.md --streaming
native-code artifact update --id release-report --title "Rollout plan"
```

`--input FILE` admite texto plano o un objeto JSON con los campos del artifact
(`-` lee de stdin); `--json` acepta el objeto directamente. `--kind`, `--title`,
`--summary`, `--language`, `--id`, `--body`, `--streaming` y `--request-id`
sobrescriben el archivo. En el composer, `/artifact <petición>` pide al agente
que publique un artifact en ese turno.

### Versiones y streaming

- Reutilizar `id` actualiza el mismo artifact; solo puede hacerlo el hilo dueño.
- Un cambio finalizado de contenido crea una versión nueva (`v2`, `v3`…).
- `streaming: true` revisa la versión actual en su sitio para actualizaciones en
  vivo; la llamada con `streaming: false` (o el fin del turno) la finaliza.
- Las tarjetas del chat se actualizan en vivo y el visor conserva el historial.

## Tarjeta en el chat

Cada artifact publicado aparece en el transcript como una tarjeta nativa (una
por artifact y turno, en la posición de su primera publicación) con:

- icono y color semánticos por tipo (`Document`, `Code`, `Diagram`, `Visual`,
  `Image`) con contraste AA en tema claro y oscuro;
- título, resumen, chip de tipo, chip de versión (`v2`) y estado `Updating`
  mientras hay una publicación en streaming;
- previsualización real del contenido (Markdown, código, diagrama Mermaid,
  visual interactivo o imagen);
- acciones `Copy` y `Open`; pulsar la cabecera o `Open` abre el visor en el
  artifact correspondiente.

Las tarjetas permanecen visibles aunque el trabajo del turno se pliegue y
tienen la transición de entrada estándar del transcript.

## Visor de Artifacts

La biblioteca se abre de dos formas, con la misma vista nativa:

- **Desde cualquier hilo**: la entrada **Artifacts** del sidebar principal
  izquierdo (junto a Inbox, To-dos y Automations) muestra el contador de la
  biblioteca y el estado activo, y abre el destino de app a pantalla completa
  con pestaña propia, alcance **Project** por defecto y botón `Back` para volver
  al hilo. En el layout clásico la misma entrada aparece en la navegación
  original; el riel de apps también ofrece el icono de Artifacts.
- **Desde un hilo**: el botón de artifacts de la barra del composer (muestra el
  número de artifacts del hilo) abre el visor superpuesto en el panel, y las
  tarjetas del chat abren directamente el artifact correspondiente.

El visor ofrece:

- cabecera con icono y acento por tipo, título completo, resumen, tipo y versión,
  selector de alcance **This thread**, **Project** o **All**, búsqueda y, en la
  vista de app, `Back` para volver;
- tarjeta de biblioteca con filas semánticas (icono y color por tipo, título,
  resumen, versión, lenguaje y tiempo), selección con acento y estado `Live`;
- escenario de previsualización enmarcado con pestañas `Preview` / `Source`,
  barra de versiones y acciones `Copy`, `Export`, `Rename` y `Delete`;
- selector de versiones con indicación de la última y marca de versión antigua;
- renombrar título, copiar al portapapeles, exportar a archivo (diálogo nativo
  con nombre sugerido) y eliminar con confirmación;
- actualización en vivo mientras el hilo sigue publicando.

Capturas reales con el fixture aislado:
`docs/screenshots/artifacts-dark.png` y `docs/screenshots/artifacts-light.png`.

`Esc` cierra el visor. La exportación usa la extensión adecuada (`md`, `rs`,
`mmd`, `js`, `png`…).

## Persistencia y migraciones

- Tablas `artifacts` y `artifact_versions` en la base local, creadas de forma
  idempotente (`CREATE TABLE IF NOT EXISTS`) al abrir una base escribible; las
  bases existentes no se reescriben ni pierden datos.
- Metadatos por artifact: id estable, tipo, título, resumen, lenguaje, cuerpo,
  `sessionId`, proyecto, autor (proveedor), fechas, versión actual y estado
  `streaming`.
- Las filas de transcript usan el rol `artifact` con un descriptor pequeño
  (`ArtifactCardRef`); el contenido se lee del almacén por id, de modo que un
  artifact actualizado en un turno posterior se ve al día sin duplicar cuerpos
  en el transcript.
- La base de datos puede abrirse en solo lectura sin crear tablas; los
  artifacts se muestran vacíos si la tabla aún no existe.
- `artifacts.write` de los Bots sigue gestionando sus documentos existentes;
  los artifacts de hilo no interfieren con `todos` ni con la tabla heredada
  `notes`. El trabajo accionable vive en los To-dos ([`TODOS.md`](TODOS.md));
  los documentos y visuales viven en Artifacts.

## Demostración local

Con datos de desarrollo aislados:

```sh
cargo run --manifest-path crates/native-code-gpui/Cargo.toml --locked \
  -p native-code-gpui --profile native-dev -- --dev-data --artifact-fixture
```

El fixture crea un hilo con un documento en dos versiones, un diagrama Mermaid,
código Rust, un visual interactivo y una imagen, todos con sus tarjetas en el
chat. El flag exige `--dev-data` y nunca escribe en la base de producción.
