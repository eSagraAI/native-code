# Herramientas de bundles del editor

Proyecto Node.js **separado del runtime** para regenerar los artefactos que
`crates/native-code-gpui/assets/` incrusta en el binario:

| Artefacto | Fuente | Licencia |
| --- | --- | --- |
| `native-editor.js` | `tools/native-editor/index.ts` + `src/features/files/editor/*` | MIT (CodeMirror/Lezer/Replit + código MIT heredado) |
| `native-format.js` | `tools/native-editor/format.ts` | MIT (Prettier + plugins) |
| `editor-palettes.json` | `src/features/settings/model/workspaceThemes.ts` | MIT (proyecto) |
| `settings-arcade.js` | `tools/native-settings/arcade.ts` + motores de `src/features/terminal/arcade/*` | MIT (proyecto) |
| `native-editor.LICENSE.txt` | Avisos de `node_modules` | Generado y versionado |

El código de partida de las herramientas procede de la base MIT de Monocode
(`src/features/...` y `scripts/native-editor/build.mjs`), recortado para no
arrastrar React ni la app web eliminada. Los puntos de entrada exponen las
funciones globales de QuickJS como `nativeCodeAnalyze`, `nativeCodeComplete`,
`nativeCodeSearch`, `nativeCodeChunkAction`, `nativeCodeEmmet` y
`nativeCodeFormat`; `settings-arcade.js` expone `NativeArcade.frame` y
`NativeArcade.runnerFrame`. El runtime de la app no incluye Node.js ni React.

## Preparación (una vez)

Requiere Node.js 22+ y acceso a npm solo en esta instalación de herramientas:

```sh
npm ci --prefix scripts/editor-tools
```

Las dependencias quedan en `scripts/editor-tools/node_modules` (ignorado por
Git) y sus versiones están fijadas en `package-lock.json`. El build de la app
no descarga nada.

## Regenerar

Desde la raíz del repositorio:

```sh
npm run editor:build
```

El comando reconstruye los cinco artefactos, ejecuta comprobaciones de humo
del intérprete QuickJS (análisis, resaltado de archivo grande, autocompletado,
búsqueda, formateo y motores de arcade) y reescribe
`scripts/editor-tools/sources.lock.json` con los hashes SHA-256 de las fuentes
y de los artefactos.

## Comprobar deriva

`npm run editor:check` (y `npm run check`, sin necesidad de `node_modules`) lee
`sources.lock.json` y falla si una fuente o un artefacto versionado cambió sin
regenerar, si falta un artefacto o si falta la licencia. Con las dependencias
instaladas, `node scripts/editor-tools/build.mjs --check` reconstruye en
memoria y exige salida idéntica byte a byte.

## Salida

Los archivos generados se escriben en `crates/native-code-gpui/assets/` y se
versionan para que compilar la app no requiera npm. La salida es determinista
para una versión fijada de esbuild y del lockfile; no se usa la fecha ni el
nombre de la máquina.
