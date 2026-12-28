# Skills y capa de control Native Code

Las skills se resuelven en dos niveles que comparten la misma fuente efectiva:

1. **Descubrimiento Native Code** (biblioteca instalada + raíces de proyecto,
   usuario y harness), con dedupe por nombre y `disabled_skills` por Bot.
2. **Inyección por harness** (`control.rs`), para que cualquier CLI reciba las
   mismas skills sin depender de dónde las busque.

## Capa de control unificada (todos los harnesses)

`control::prepare_turn` corre en cada turno (hilos normales y chats/subsessions
de Bots) y produce `TurnControl` (`Settings.control`, `#[serde(skip)]`):

- **Fuente efectiva**: `skills::list_skills_with_library` (proyecto
  `.agents/skills`, usuario `.agents/skills`, raíces de cada harness y
  biblioteca Native Code, deduplicado por nombre). Precedencia vigente:
  proyecto/personal/harness primero; la biblioteca instalada entra al final y
  solo gana si no existe ese nombre. Se aplican `disabled_skill_paths` globales
  y los nombres `disabledSkills` del Bot (los deshabilitados no aparecen ni en
  catálogo ni en `--skill`).
- **Catálogo compacto** (`name + description + ruta exacta de SKILL.md`): el
  modelo lee el cuerpo bajo demanda con la tool de lectura; el cuerpo no se
  inyecta en cada turno. El catálogo tiene un presupuesto total de 16 KiB:
  si muchas skills harían crecer el prompt, se acorta la descripción por
  entrada (mínimo 40 caracteres) y, si aun así no cabe, la cola se sustituye
  por «(N more skills exist; use / to search in Native Code.)».
- **Cuerpo bajo demanda** para OpenCode/Pi/omp: se exponen las skills reales
  en el mecanismo nativo del harness (ver tabla).
- **Instrucciones ACP sin repetir**: el bloque `<native_code_control>` viaja
  una vez por sesión ACP (en `systemPrompt` con `mode:"append"` cuando el
  agente anuncia `sessionCapabilities.systemPrompt`, o antepuesto al primer
  prompt en el resto); solo se reenvía si su contenido cambia o tras compactar.

| Harness | Mecanismo de skills | Dedupe / precedencia |
| --- | --- | --- |
| Claude | Catálogo en `--append-system-prompt` (junto a instrucciones) | Native Code deduplica por nombre y manda en el catálogo; Claude puede seguir listando sus skills nativas, pero el catálogo fija la ruta autoritativa |
| Codex | Catálogo en `developerInstructions` (`thread/start`) | Igual que Claude; el catálogo se envía al crear el hilo |
| ACP (Cursor, Grok, Mistral Vibe, etc.) | Catálogo + instrucciones se anteponen al prompt de `session/prompt` en cada turno (ACP no tiene campo de system prompt estándar) | Native Code deduplica por nombre; el prompt lleva el catálogo autoritativo |
| OpenCode | Las skills efectivas se materializan en `<datos>/control/skills-<hash>/<nombre>/` (copia acotada: 128 ficheros, 256 KiB/fichero, 2 MiB total, sin symlinks) y se pasan en `OPENCODE_CONFIG_CONTENT` → `skills:[ruta]` | Las entradas explícitas de `skills` tienen la máxima precedencia en OpenCode y sustituyen el mismo ID descubierto por la CLI; nunca se escribe en el repo |
| Pi | `--no-skills` + `--skill <carpeta>` repetible por cada skill efectiva; `-e` extensión temporal solo para MCP | Se desactiva el descubrimiento propio de Pi y se cargan exactamente las skills efectivas |
| omp | `--no-skills` + `--skill <carpeta>` repetible por cada skill efectiva; `--no-rules --no-context-files` para instrucciones | Igual que Pi: solo las skills efectivas |

Los turnos `text_only` no reciben catálogo ni skills.

## Skills instalables

Native Code conserva el descubrimiento de skills de archivo (`.agents/skills`,
`.claude/skills`, `.cursor/skills`, `.codex/skills`, etc.) y añade una
**biblioteca versionada instalada** en los datos de la app. Las skills
instaladas se materializan como `SKILL.md` normales, así que el composer, el
picker `/` y la expansión de prompts siguen funcionando sin cambiar el
contrato existente.

## Almacenamiento

Raíz de la biblioteca: `<datos>/skills-library` (junto a `native-code.db`).

```text
skills-library/
├── index.json                 # formato, versión y definiciones completas
└── skills/
    └── <name>/
        ├── SKILL.md           # frontmatter + instrucciones
        └── <resources...>     # recursos de texto relativos
```

`index.json` es la fuente de verdad de metadatos y definiciones; los archivos
materializados existen para el descubrimiento existente. Un índice ausente es
una biblioteca vacía; un índice corrupto o de una versión más nueva devuelve
un error legible sin borrar nada.

Metadatos de una skill (`SkillDefinition`):

- `name`: slug obligatorio (`a-z`, `0-9`, guiones, 1–64; sin guion inicial/final).
- `description`: hasta 500 caracteres, en una línea.
- `version`: por defecto `1.0.0`; 1–32 caracteres `[A-Za-z0-9.+-_]` con al
  menos un alfanumérico. Cambiar la versión es lo que habilita una
  actualización.
- `tags`: hasta 12 etiquetas de hasta 24 caracteres.
- `author` / `source`: opcionales, hasta 120 caracteres.
- `entry`: siempre `SKILL.md`.
- `instructions`: cuerpo Markdown, hasta 128 KiB, no vacío.
- `resources`: hasta 64 archivos de texto (≤ 64 KiB cada uno, ≤ 512 KiB en
  total) con rutas relativas portables; se rechazan rutas absolutas, `..`,
  componentes ocultos, unidades de Windows, `NUL`/nombres reservados y
  duplicados sin distinguir mayúsculas.

Los recursos son texto plano y **nunca se ejecutan automáticamente**. No se
siguen symlinks, no se aceptan binarios/NUL/UTF-8 inválido y no se extraen
archivos comprimidos. Cualquier script (`.sh`, `.ps1`, `.py`, …) viaja como
recurso de solo lectura y queda sujeto a las reglas normales de permisos y
sandbox cuando un agente decida usarlo.

## Instalar, actualizar y desinstalar

Orígenes admitidos por `skills::library::inspect_source`:

1. Un `SKILL.md` (`.md`/`.markdown`/`.txt`) con frontmatter opcional
   (`name`, `description`, `version`, `tags`, `author`, `source`). Si falta
   `name` se deriva del nombre del archivo o de la carpeta; si falta
   `version` se usa `1.0.0`.
2. Un `.json` con un bundle
   `{"format":"native-code-skill-bundle","version":1,"skills":[...]}` o una
   única `SkillDefinition`.
3. Una carpeta que contiene `SKILL.md` y recursos de texto.
4. Un directorio de catálogo local: subcarpetas inmediatas con `SKILL.md` y
   bundles `.json` (hasta 64 skills por lote).

La inspección devuelve una vista previa (`ImportPreview`) con cada skill, su
instrucción completa, recursos y la acción calculada:

- `Install`: no existe en la biblioteca.
- `Update { from }`: existe con una versión distinta; al aplicar se reemplazan
  definición y archivos conservando `installedAt`.
- `Unchanged`: misma versión. Si el contenido cambia sin subir la versión se
  informa y **no se sobrescribe**.

La UI de Settings → Skills muestra el preview (instrucciones incluidas) antes
de instalar; Cancelar no escribe nada. Uninstall pide confirmación en la misma
fila y elimina la entrada del índice y su carpeta materializada.

Compatibilidad y migración:

- Las skills de archivo existentes no se tocan ni se renombran.
- El frontmatter mínimo (`name`/`description`) sigue siendo válido; la versión
  y etiquetas son opcionales al importar.
- Las skills instaladas se añaden al descubrimiento con `source: "library"` y
  `scope: "user"` al final de la precedencia: una skill de proyecto, personal
  o de harness con el mismo nombre sigue ganando.
- `Bot.disabledSkills` es opcional en el roster; roster antiguos cargan con la
  lista vacía.

## Activar/desactivar

- **Global**: Settings → Skills permite ocultar cualquier skill (instalada o
  descubierta) añadiendo su ruta `SKILL.md` a `disabled_skill_paths` en las
  preferencias; sigue en disco pero desaparece del picker.
- **Por Bot**: `Bot.disabledSkills` guarda nombres de skills desactivadas
  para ese Bot. Se edita en el perfil del Bot (sección Skills), en Ajustes del
  Bot → Skills y con `skills.assign`. Afecta al picker `/` del chat de ese Bot
  y a la expansión de `/name` al enviar: una skill desactivada no se expande,
  aunque siga instalada para otros Bots.

Desactivar una skill no borra sus archivos ni cambia permisos; no hay
ejecución automática nueva.

## UI

- **Settings → Skills**: grupo *Installed* con nombre, descripción, versión e
  interruptor por skill; *Preview* (visor Markdown), *Update from a file…* y
  *Uninstall…* (con confirmación en línea) están en el menú **⋯** de cada fila,
  y el menú **Install** ofrece *From a file…* / *From a folder…* (selectores
  nativos con preview). Debajo, *From your folders* lista las skills de archivo
  descubiertas, excluyendo las de la biblioteca para no duplicarlas; las listas
  largas solo construyen las filas visibles.
- **Perfil del Bot**: sección Skills con switches por skill instalada y acceso
  a *Manage skills…*.
- **Ajustes del Bot → Skills**: página completa con versión, descripción,
  autor/fuente, etiquetas, recursos y switches por Bot.
- **Marketplace → Skills**: catálogo real de la biblioteca instalada y de las
  skills de archivo descubiertas en proyecto, usuario y harness (excluyendo las
  copias materializadas de la biblioteca). El núcleo expone `skills::catalog`
  (`SkillScope`, `CatalogSkill`, búsqueda, filtros por colección
  Installed/Project/Personal, orden Default/A–Z y agrupación en secciones) con
  tests sin red. La pestaña muestra búsqueda, chips con contador, orden,
  skeleton/error/vacío, tarjetas con **Enable/Disable** y **Details**; el
  detalle incluye instrucciones Markdown (`SkillDocument`), recursos,
  metadatos y acciones **Enable/Disable for agents**, **Uninstall…** con
  confirmación en línea solo para instaladas, **Show in folder**, **Skills
  settings** (abre Settings → Skills) e **Install from file… / From folder…**
  con panel de preview (acción Install/Update/Up to date, avisos y
  instrucciones) antes de instalar o actualizar. Activar/desactivar emite
  `MarketplaceEvent::SetSkillEnabled`, que el shell persiste en
  `disabled_skill_paths` y aplica al instante.

Los selectores de archivo/carpeta usan el diálogo nativo de GPUI
(`prompt_for_paths`).

## Acciones de app/CLI

Disponibles para la capability `app` de un Bot (y por tanto vía
`native-code app ...` dentro de su entorno):

```bash
native-code app skills.list --json '{}'
native-code app skills.preview --json '{"definition":{"name":"review-pr","description":"Review PRs","version":"1.0.0","instructions":"Read the diff."}}'
native-code app skills.install --json '{"definition":{"name":"review-pr","description":"Review PRs","version":"1.0.0","instructions":"Read the diff."}}'
native-code app skills.assign --json '{"bot":"Atlas","skill":"review-pr","enabled":false}'
native-code app skills.remove --json '{"name":"review-pr"}'
```

`skills.list` devuelve metadatos (sin cuerpo de instrucciones);
`skills.preview` valida/normaliza y calcula la acción sin escribir;
`skills.install` instala o actualiza según versión; `skills.assign` resuelve
el Bot por id o nombre único y exige que la skill esté instalada; `skills.remove`
desinstala. Las mutaciones siguen el recibo idempotente por `requestId` del
bridge de app.

## Límites conocidos

- No hay catálogo remoto ni descarga automática de skills; la instalación es
  siempre desde archivo/carpeta/catálogo local elegido explícitamente.
- Los recursos binarios se omiten con aviso; las skills deben ser Markdown +
  texto plano.
- El estado habilitado global vive en las preferencias de escritorio; un Bot
  en otro dispositivo no hereda ese toggle por sí solo.


## Capa de instrucciones unificada

`control::compose_instructions` compone, en cada turno y para todos los
harnesses (hilos y Bots):

1. **Instrucciones globales** de Settings → Agent instructions
   (`agent_instructions` en preferencias, se aplican en el siguiente turno).
2. **Instrucciones de proyecto** si `project_instructions` está activo:
   detecta `AGENTS.md`, `CLAUDE.md` y `.cursorrules` desde el directorio del
   proyecto hasta la raíz del repo (inclusive), de más externo a más cercano,
   y deduplica por contenido idéntico entre ficheros. Un fichero que el harness
   ya lee por su cuenta se omite para ese harness:
   - Claude: omite `CLAUDE.md` (lo lee nativo); inyecta `AGENTS.md`/`.cursorrules`.
   - Codex y OpenCode: omiten `AGENTS.md` (lo leen nativo); inyectan `CLAUDE.md`/`.cursorrules`.
   - Pi y omp: se ejecutan con `--no-context-files` (y `--no-rules` en omp),
     así que reciben todos los ficheros.
   - ACP: recibe todos (se anteponen al prompt; no hay flag estándar para
     desactivar su lectura propia, así que puede haber solapamiento con su
     configuración nativa, documentado como limitación).
3. **Reglas/soul/memoria del Bot** por los caminos existentes (no se duplican).
4. **Catálogo de skills** al final para harnesses en modo catálogo.

Bajo este bloque, las definiciones de Native Code mandan sobre los ficheros
propios de la CLI. La UI (Settings → Agent instructions) muestra el campo
global, el toggle de proyecto y una vista previa del bloque de proyecto
deduplicado (`preview_project_instructions`).

### Límites

- La lectura de instrucciones de proyecto se acota a 16 ancestros, 128 KiB por
  fichero y 192 KiB en total; las instrucciones globales a 32 KiB.
- La materialización de skills para OpenCode y los payloads temporales de
  Pi/omp viven en `<datos>/control/` (nunca en el proyecto); `prune_staging`
  elimina entradas con más de 7 días al arrancar.
- Codex conserva las `developerInstructions` con las que se creó el hilo; en
  hilos reanudados el catálogo/instrucciones actualizados no se reinyectan en
  el system prompt (el mencionado `developerInstructions` se envía al crear el
  hilo o proceso). Para instrucciones actualizadas en caliente, usar un hilo
  nuevo o editarlas antes de iniciarlo.
