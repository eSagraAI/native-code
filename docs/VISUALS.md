# Visuales interactivos en sesiones

> Los visuales también pueden publicarse como **artifact de tipo `visual`**
> para conservar versiones y abrirlos en el visor de Artifacts. La publicación,
> el modelo y el visor se describen en [`ARTIFACTS.md`](ARTIFACTS.md).

Un agente publica **GenUI nativa** por defecto para explicar, no solo texto:
arquitectura, comparativas, pasos, datos, planes, decisiones, estado de tareas,
diagramas, tablas, gráficos, timelines y widgets interactivos (calculadoras,
formularios, botones, selects, sliders). El visual permanece en el transcript
junto al resto de la respuesta y sigue siendo utilizable cuando termina el
turno. Los Bots usan la misma capacidad y la misma guía por defecto en sus
conversaciones.

## GenUI por defecto

- El puente visual de sesión (`visual_bridge.rs`) se arranca en **todos** los
  turnos foreground, incluidos los chats de Bot; no es opt-in.
- Claude, Codex y ACP reciben el servidor MCP `native_code_visual` y el prompt
  de sistema/instrucciones de desarrollador/instrucciones del servidor MCP
  declara la GenUI como **capa de explicación por defecto** (no solo para
  gráficos). Pi, omp, OpenCode, Grok y fx reciben el descubrimiento CLI una vez
  por contexto, con la misma guía; el SDK completo sigue cargándose bajo
  demanda con `visual_docs`.
- La guía cubre arquitectura, comparativas/trade-offs, pasos, datos, planes,
  decisiones, estado de tareas, diagramas, tablas y formularios interactivos;
  las respuestas triviales pueden seguir en prosa.
- Las instrucciones de cada Bot (`mono::instructions`) repiten el uso por
  defecto de GenUI, `ask_user`, el plan de sesión y el Vault para secretos.
- Las tarjetas del chat y el visor de Artifacts dibujan el **mismo**
  `VisualView` nativo (sin HTML/webview) y el mismo SDK QuickJS; un artifact de
  tipo `visual` conserva versiones.

El renderizado interactivo es una función nativa de escritorio: la app dibuja los
componentes directamente con GPUI y el programa se ejecuta en un intérprete
QuickJS acotado. No hay superficie de navegador ni documento HTML en este camino.
La app móvil (no incluida en este repositorio) solo mostraba el título del visual
con una indicación de abrirlo en escritorio.

## Cómo pedir un visual

- No hace falta pedirlo: los agentes deben usar GenUI por defecto al explicar.
  `/visualize` sigue disponible para forzar una publicación.

- Escribe `/visualize` en una conversación local de escritorio inactiva para pedir
  un visual del tema actual, o `/visualize <petición>` para concretar qué
  mostrar. Como `/stage` y `/commit`, este comando local envía un prompt
  específico al agente: debe leer la referencia visual, comprobar el programa y
  publicar un visual nativo en línea antes de responder, con el CLI de respaldo
  si las herramientas MCP no están disponibles. Espera a que terminen el turno
  actual y los mensajes en cola; el comando no está disponible en sesiones
  remotas ni en chats de Bots (allí pide el visual en lenguaje natural). Si se
  rechaza, el borrador y los adjuntos se conservan.
- Un agente con sesión activa recibe las herramientas MCP `visual_docs`,
  `visual_check`, `visual_show`, `visual_update`, `visual_remove` y las de
  artifacts (`artifact_docs`, `artifact_publish`, `artifact_update`) cuando el
  proveedor admite herramientas inyectadas. Las descripciones son resúmenes
  breves; la API completa se obtiene con `visual_docs` / `artifact_docs`.
  El `initialize` del servidor MCP anuncia la guía breve de GenUI por defecto.
- Claude Code recibe una guía breve en su prompt de sistema añadido y Codex en
  sus instrucciones de desarrollador cuando el puente visual de la sesión está
  configurado. Las herramientas de sesión `native_code_visual` de Claude se permiten
  sin pedir permiso adicional, incluso en turnos de solo lectura o planificación;
  no se modifica la configuración permanente del proveedor.
- Pi, omp y OpenCode usan el respaldo ejecutable (el binario con subcomandos
  `visual`). Grok y fx también reciben descubrimiento del respaldo al reanudar
  por un protocolo que no puede refrescar herramientas MCP. Estas rutas reciben
  una referencia CLI de descubrimiento de GenUI (no opcional como capacidad)
  una vez por conversación de proveedor
  (un recibo guardado evita repetirla; una conversación, cuenta o ejecutable
  nuevos reciben una referencia nueva). El SDK solo se carga con `visual docs` o
  `visual --help`.

### Flujo de trabajo del agente

1. Llama a `visual_docs` con `{}` para cargar la referencia al crear un visual.
2. Escribe un cuerpo de función JavaScript que devuelva una función de
   renderizado síncrona.
3. Llama a `visual_check` con `{ "source": "..." }` y corrige cualquier error de
   ejecución o de componente.
4. Llama a `visual_show` con `{ "title": "Título descriptivo corto", "source": "..." }`
   durante el turno actual. Un `id` opcional identifica una publicación.
5. Añade texto de apoyo sin repetir lo que el visual ya explica.

### Actualizar y retirar

- `visual_show` con el `id` de una publicación anterior crea una publicación
  nueva que sustituye a la anterior: en el chat solo se dibuja la más reciente
  de cada `id`.
- `visual_update` exige `id` y publica la nueva versión; los controles del
  programa nuevo empiezan con el estado inicial salvo que la nueva versión
  conserve los mismos controles.
- `visual_remove` publica un tombstone con ese `id`: todas sus publicaciones
  dejan de renderizarse en el chat (y en móvil). Reutilizar `requestId` solo
  vale para reintentar una llamada incierta.

### Controles con estado

- El estado local del programa (`visual.state`) es efímero mientras la vista
  está viva.
- Las elecciones del usuario en los controles (botones, pestañas, selects,
  sliders, inputs, checkboxes, radios, collapsibles, envíos) se recuerdan en
  memoria por conversación y se reproducen al recargar el transcript: una
  vista recreada arranca con las mismas elecciones. No se escriben en el
  transcript; al reiniciar la aplicación se parte de los valores iniciales.
- `visual.send(label, texto, onClick?)` es un botón que, tras confirmarlo el
  usuario en una tarjeta aparte, envía `texto` a la conversación como mensaje
  de seguimiento (nunca se envía sin confirmación). Así los botones, opciones y
  formularios de una GenUI devuelven la respuesta al agente que espera en la
  conversación.

`visual_check` ejecuta el programa y valida el árbol de componentes nativos y los
controles representativos; no genera una captura. Publicar valida de nuevo antes
de guardar el visual y confirmar la petición.

### Comandos equivalentes con archivo

```sh
native-code visual docs
native-code visual check --input /ruta/al/explicacion.js
native-code visual show --input /ruta/al/explicacion.js --title "Explicación"
```

(también se puede ejecutar con
`cargo run --manifest-path crates/native-code-gpui/Cargo.toml --locked -p native-code-gpui --profile native-dev -- visual ...`).

Leer la referencia y comprobar funcionan también fuera de una app en ejecución.
`show` requiere la capacidad heredada del agente de una sesión viva. El
descubrimiento del CLI proporciona la ruta del ejecutable, que el agente también
recibe en `NATIVE_CODE_VISUAL_EXECUTABLE`.

## Documentos de Bot

Un visual publicado en un chat de Bot aparece también en la pestaña
**Documents** de ese Bot. Al abrirlo se usa el mismo lector interactivo nativo.
Reutilizar el `id` del visual actualiza el documento existente conservando su
fecha de creación original. La API de la app para Bots acepta
`artifacts.write` con `kind: "document"` para documentos Markdown; crear un
artefacto con `kind: "html"` se rechaza: el contenido interactivo se publica con
`visual_show` o el comando ejecutable equivalente.

## Programas y controles nativos

```js
const state = visual.state({ quantity: 4, price: 12 });

return () => visual.column([
  visual.text("Explorador de costes", { size: "title" }),
  visual.stat("Total", "$" + state.quantity * state.price),
  visual.slider("Cantidad", state.quantity, 1, 20,
    value => { state.quantity = value; }),
  visual.button("Restablecer", () => { state.quantity = 4; }),
], { gap: 16 });
```

Los manejadores actualizan el estado local y la app vuelve a renderizar el árbol
de componentes. El intérprete persiste mientras la vista se conserva;
«Restablecer» recrea el estado inicial. `Math.random()` parte de una semilla
repetible derivada del código fuente, de modo que los datos de ejemplo generados
son consistentes al comprobar o reabrir el programa. Los iconos de la cabecera
cambian al código JavaScript resaltado y permiten restablecer el visual; el modo
fuente ofrece además copiar el código. Los visuales crecen hasta la altura de su
contenido y se desplazan con la conversación; el visor de código desplaza
programas largos dentro de su panel.

| Componente | Firma |
| --- | --- |
| Layout | `column(children, {gap})`, `row(children, {gap})`, `grid(children, {columns, gap})`, `section(title, children, {gap})`, `collapsible(label, children, {open, gap})` |
| Texto | `text(value, {size, color})`, `stat(label, value, {detail, color})`, `markdown(text)` |
| Datos | `table(columns, rows, {sortable, filterable})`, `chart(type, series, {labels, height})`, `sparkline(values, {label, color})`, `scatter(series, {height})`, `gauge(...)`, `donut(...)`, `heatmap(...)`, `progress(...)` |
| Tiempo | `timeline(events)`, `flow(nodes, edges, {height})` |
| Mockups | `mockup('app'|'browser'|'mobile'|'terminal', children, {title, gap})`, `terminal(lines, {title})`, `diff(before, after)` |
| Imagen | `image(dataUrl, {alt, width, height})` (solo `data:image/*;base64,`) |
| Acciones | `button(label, handler, {disabled})`, `toggle(label, value, handler)`, `checkbox(label, value, handler)`, `send(label, text, onClick)` |
| Valores | `slider(label, value, min, max, handler, {step})`, `input(label, value, handler, {placeholder})` |
| Elección | `tabs(labels, selectedIndex, handler)`, `select(label, options, selectedIndex, handler)`, `radio(label, options, selectedIndex, handler)` |
| Dibujo | `canvas(shapes, {width, height})` |
| Geometría | `scene(objects, {width, height, camera})` |

Todas las funciones pertenecen a `visual`. Los objetos de opciones y sus campos
son opcionales salvo cuando el componente necesita el valor. Los tipos de
gráfico son `bar`, `stacked-bar`, `line` y `area`. Cada serie lleva `label`,
`values` numéricos y un `color` semántico opcional; todas las series tienen la
misma longitud y, si se pasan `labels`, también coinciden en longitud. Las
tablas con `sortable` y/o `filterable` ordenan y filtran en la vista sin salir
de ella.

El dibujo en lienzo usa `rect`, `circle`, `line`, `polyline` y `label`. Las
coordenadas se refieren al ancho y alto declarados del lienzo y la app escala el
dibujo para ajustarlo a la conversación.

## Estilos

Usa `ink`, `muted`, `faint`, `accent`, `positive`, `negative`, `warning` y
`series1`…`series6` para colores, y `caption`, `small`, `body`, `subtitle`,
`title` o `hero` para tamaños de texto. Las propiedades no soportadas y las
cadenas de color arbitrarias fallan la validación.

Deja que la app dibuje botones, campos, interruptores y controles de elección.
Usa componentes de layout en lugar de pintar controles sobre un lienzo. Prefiere
separaciones de 8–16, títulos contenidos, unidades claras y alturas de gráfico o
escena de unos 220–360. El visual hereda la apariencia de la conversación en
lugar de introducir un fondo de página.

## Geometría 3D

Las escenas aceptan cajas, esferas, cilindros, conos, planos, mallas de
triángulos personalizadas y polilíneas 3D. Cada objeto tiene posición, rotación
en radianes, escala y color semántico. Los índices de malla son ternas de índices
de vértices. La geometría se transforma, se recorta en el plano cercano de la
cámara, se ilumina, se proyecta y se dibuja con trazados GPUI nativos. Arrastrar
orbita la escena; Command/Control más rueda cambia la distancia de cámara. El
scroll normal sigue perteneciendo al transcript.

```js
return () => visual.scene([
  visual.object({ kind: "box" }, {
    rotation: [0.2, 0.5, 0], scale: [2, 1, 1], color: "accent",
  }),
  visual.object({
    kind: "mesh",
    vertices: [[-1, 0, 0], [1, 0, 0], [0, 2, 0]],
    indices: [[0, 1, 2]],
  }, { position: [2, 0, 0], color: "series2" }),
], { height: 320 });
```

Este renderizador soporta geometría acotada, no shaders GPU arbitrarios, modelos
externos ni texturas. Los controles pueden modificar geometría y parámetros de
cámara a través del estado.

## Vida útil y límites

El código fuente del visual se guarda como un mensaje dedicado del transcript,
incluidos los programas divididos entre bloques de almacenamiento. Su fila nativa
queda fuera de la actividad de herramientas plegada. Un transcript cargado
mantiene como máximo ocho intérpretes visuales, descartando las vistas pintadas
menos recientemente cuando hace falta. Reabrir una vista descartada recrea el
estado inicial del programa en esa vista; el transcript que se recarga
reproduce las elecciones de controles guardadas en memoria para la
conversación, y reiniciar la app parte de los valores iniciales. El estado de
los controles no se escribe en el transcript.

Cada intérprete tiene un presupuesto de **16 MiB** de memoria y un límite de
**60 ms** de ejecución por llamada. El código fuente está limitado a **64 KiB**,
los árboles a **512 componentes** y **16 niveles** de anidamiento. Tablas,
series de gráficos, comandos de dibujo, texto y geometría de mallas tienen
límites validados adicionales. Los programas no tienen enlaces a sistema de
archivos, red, procesos, DOM, carga de módulos ni temporizadores. Los controles
solo cambian el estado local del visual. La publicación está acotada a la sesión
que la invoca y requiere un turno activo; no puede apuntar a otra conversación.
Un programa inválido o interrumpido muestra un error en su propia vista y se
puede restablecer.

## Ejemplos locales

- [Dashboard de ejemplo](../crates/native-code-gpui/assets/examples/visual-dashboard.js):
  gráficos, pestañas, estadísticas, deslizadores, interruptores y tablas.
- [Escena de ejemplo](../crates/native-code-gpui/assets/examples/visual-scene.js):
  primitivas 3D, órbita, controles de geometría y dibujo 2D.

Ambos ejemplos se comprueban contra el intérprete real en las pruebas. Para
cargarlos en una conversación de desarrollo aislada:

```sh
cargo run --manifest-path crates/native-code-gpui/Cargo.toml --locked -p native-code-gpui --profile native-dev -- --dev-data --visual-fixture
```

El fixture no puede escribirse en la base de datos de producción.
