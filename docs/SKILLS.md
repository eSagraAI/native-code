# Skills instalables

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
- `Mono.disabledSkills` es opcional en el roster; roster antiguos cargan con la
  lista vacía.

## Activar/desactivar

- **Global**: Settings → Skills permite ocultar cualquier skill (instalada o
  descubierta) añadiendo su ruta `SKILL.md` a `disabled_skill_paths` en las
  preferencias; sigue en disco pero desaparece del picker.
- **Por Bot**: `Mono.disabledSkills` guarda nombres de skills desactivadas
  para ese Bot. Se edita en el perfil del Bot (sección Skills), en Ajustes del
  Bot → Skills y con `skills.assign`. Afecta al picker `/` del chat de ese Bot
  y a la expansión de `/name` al enviar: una skill desactivada no se expande,
  aunque siga instalada para otros Bots.

Desactivar una skill no borra sus archivos ni cambia permisos; no hay
ejecución automática nueva.

## UI

- **Settings → Skills**: sección *Installed library* con nombre, versión,
  descripción, autor/fuente, etiquetas, número de recursos, estado
  Enabled/Hidden, toggle global, Preview (visor Markdown), *Install file…* /
  *Install folder…* (selectores nativos con preview), Update… (abre el
  selector nativo y muestra el preview), Uninstall con confirmación en línea,
  estados de carga/vacío/error y aviso de resultado. Debajo sigue la lista de
  skills de archivo descubiertas, excluyendo las de la biblioteca para no
  duplicarlas.
- **Perfil del Bot**: sección Skills con switches por skill instalada y acceso
  a *Manage skills…*.
- **Ajustes del Bot → Skills**: página completa con versión, descripción,
  autor/fuente, etiquetas, recursos y switches por Bot.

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
