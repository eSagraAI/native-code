# Diagramas Mermaid

La app GPUI previsualiza bloques cercados `mermaid` en conversaciones, archivos
Markdown, notas, documentos del inbox y documentos de skills. El renderizado
ocurre **en local en Rust** con `mermaid-rs-renderer` 0.3.1 y el rasterizador SVG
de GPUI; no hace falta navegador ni Node.js.

```mermaid
flowchart LR
    A[Leer código] --> B{¿Diagrama válido?}
    B -->|Sí| C[Mostrar vista previa]
    B -->|No| D[Mostrar código]
```

Usa **Source** para inspeccionar el texto del diagrama, **Diagram** para volver a
la vista previa y **Copy** para copiar el código Mermaid original. El diagrama
sigue el tema claro u oscuro de la app. El código fuente sigue siendo buscable y
seleccionable en el chat.

```mermaid
sequenceDiagram
    participant U as Usuario
    participant A as App
    U->>A: Abrir Markdown
    A-->>U: Vista previa nativa del diagrama
```

El renderizado espera brevemente a que el texto en streaming se estabilice y se
ejecuta fuera del hilo de UI. Los diagramas incompletos o no soportados muestran
su código y un error, y se reintentan cuando cambia el código fuente. El panel
sigue la relación de aspecto del diagrama, con un máximo de 640 puntos de alto, y
ajusta el diagrama completo dentro del panel con el mismo relleno superior e
inferior cuando cambia el ancho de la ventana o de la barra lateral. El código
fuente se desplaza dentro del mismo panel. Las conexiones de flowchart usan curvas
suaves con puntas de flecha. Los identificadores largos de participantes en
diagramas de secuencia se parten dentro de sus cajas superior e inferior; copiar
sigue usando el código original.

## Cobertura y diferencias con Mermaid.js

Este renderizador es una implementación nativa de Mermaid, así que el layout y
la cobertura de sintaxis pueden diferir de Mermaid.js. Las pruebas de integración
cubren diagramas comunes de flowchart, secuencia, clases, estados y entidades
(ER). La vista previa **no** aplica directivas de configuración de Mermaid.js,
CSS personalizado ni enlaces interactivos.

## Límites

- El código fuente admitido en la vista previa es de hasta **32 KiB**, **512
  líneas** y **256 nodos y aristas combinados**.
- Las imágenes rasterizadas están limitadas a **2048 píxeles por lado**. Los
  diagramas más grandes conservan su código y la acción de copiar.
- Una caché de hasta **32 diagramas** y **32 MiB** de imágenes conserva las
  vistas previas al volver a desplazarlas a la pantalla. Los diagramas sin caché
  muestran un marcador de carga, nunca un parpadeo del código fuente.
- El panel de código muestra como máximo 32 KiB y 512 líneas; **Copy** siempre
  incluye el código original completo.
- Antes de parsear, una estimación conservadora limita las aristas agrupadas y
  las asignaciones de clase a **256 expansiones**. Esto incluye cadenas y
  extremos agrupados; las entradas complejas pueden caer al código fuente aunque
  su grafo final sea más pequeño.
- Las líneas de comandos de estilo están limitadas a 2048 bytes y los valores de
  estilo emitidos a 128 bytes con un alfabeto CSS restringido.
- El parseo de SVG de Mermaid desactiva toda resolución de imágenes, incluidas
  rutas del sistema de archivos e imágenes de datos anidadas.

El renderizador es una dependencia MIT (`mermaid-rs-renderer`); su texto de
licencia está en [`licenses/LICENSE-MERMAID-MIT`](licenses/LICENSE-MERMAID-MIT) y
en [`NOTICE`](../NOTICE).
