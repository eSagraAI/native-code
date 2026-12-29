# Contribuir a Native Code

Native Code es un proyecto en construcción. Esta guía resume las reglas
para trabajar en el repositorio sin romper la base nativa ni el flujo de
integración.

## Alcance y principios

- **Windows primero**: el objetivo activo es Windows 10/11 x64, que es donde se
  desarrolla y verifica la app. El código y los scripts de macOS y Linux se
  conservan, pero son **puertos futuros** hasta que la app esté lista; no son
  objetivo de trabajo ni de verificación en las fases actuales. Ver
  [`docs/ROADMAP.md`](docs/ROADMAP.md#estrategia-de-plataformas).
- **Escritorio nativo**: la interfaz es GPUI y el motor es Rust. No se
  reintroduce webview, React, Tauri ni Node en el tiempo de ejecución del
  escritorio.
- **CI local**: la verificación es `npm run check` y, opcionalmente, el hook
  `pre-push`. No se usan GitHub Actions ni hay workflows en `.github/workflows`
  ([ADR 0004](docs/adr/0004-ci-local-sin-actions.md)); `scripts/check-repo.mjs`
  falla si aparece alguno. Los paquetes del host de macOS y Linux se compilan en
  equipos propios con `scripts/package-host.sh` al preparar una release
  ([ADR 0008](docs/adr/0008-host-propio-para-maquinas-remotas.md)).
- **Raíz sin dependencias npm**: `package.json` en la raíz solo contiene scripts
  Node.js con módulos integrados. La app móvil heredada queda fuera de
  este repositorio hasta que se adapte (F4).
- **Cambios pequeños y verificables**: mejor varios PRs pequeños que uno grande
  que mezcle fases.

## Puesta en marcha (Windows)

Requisitos:

1. **Node.js 22+** (probado con 24) y npm.
2. **Rust estable** con el toolchain `stable-x86_64-pc-windows-msvc`,
   `rustfmt` y `clippy`.
3. **Visual Studio Build Tools** con la carga de trabajo «Desarrollo para
   escritorio con C++» (enlazador `link.exe` y compilador de recursos `rc.exe`).
4. **Git** para el flujo de ramas y hooks.

> Si `cargo` está instalado en `%USERPROFILE%\.cargo\bin` pero esa carpeta no
> está en el `PATH` de la terminal, no pasa nada: `scripts/check.mjs`,
> `scripts/dev-native.mjs`, `scripts/build-native.mjs` y las pruebas de scripts
> lo detectan automáticamente. Para invocar `cargo` a mano, añade esa carpeta al
> `PATH` de tu sesión.

Primeros comandos:

```powershell
npm run check:fast    # higiene del repo + pruebas Node, sin Rust
npm run check         # completo: higiene + scripts + fmt, clippy y tests Rust
npm run hooks:install # opcional: activa el hook pre-push versionado
```

Detalles del entorno, comandos y resolución de problemas en
[`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md).

### Hook pre-push y hooks globales

`npm run hooks:install` configura `core.hooksPath=.githooks` a nivel **local**
del repositorio. Eso significa que, en este repo, deja de ejecutarse el
`core.hooksPath` global que tengas configurado en Git (por ejemplo, un
`commit-check` personal). Si necesitas ese hook global, ejecútalo a mano o
desactiva el local con:

```powershell
git config --local --unset core.hooksPath
```

El hook `pre-push` ejecuta `npm run check` si hay `cargo` disponible o
`npm run check:fast` si no. Para saltarlo de forma justificada:

```powershell
$env:NATIVE_CODE_SKIP_HOOKS = "1"; git push
```

## Ramas y flujo de integración

- **`main`**: rama estable e integrada. Solo recibe PRs de integración desde
  `dev`; no se hace push directo.
- **`dev`**: rama de desarrollo diaria.
- **Ramas cortas**: `feat/<scope>`, `fix/<scope>`, `docs/<scope>`,
  `chore/<scope>` cuando el cambio es grande o arriesgado.

Reglas:

1. Los **cambios pequeños** (un arreglo puntual, una corrección de docs) pueden
   ir directos a `dev` con `npm run check:fast` o `npm run check` antes del push.
2. Las **funcionalidades o refactors grandes** salen de `dev` en una rama corta
   y se integran en `dev` con un PR que usa la plantilla por defecto
   (`.github/PULL_REQUEST_TEMPLATE.md`). El merge es _squash_.
3. Las **integraciones** se llevan de `dev` a `main` con un PR que usa la
   plantilla de integración (`.github/PULL_REQUEST_TEMPLATE/integration.md`).
   Requieren la comprobación completa en verde (o la excepción documentada en
   [`docs/VERIFICATION.md`](docs/VERIFICATION.md)).
4. Tras integrar `dev → main`, se resincroniza `dev` con el contenido de `main`
   (squash) para que no queden commits divergentes:

   ```powershell
   git switch dev
   git fetch origin
   git reset --hard origin/main
   git push --force-with-lease origin dev
   ```

   Este `reset --hard` es seguro en el flujo de una sola persona o si se
   coordina antes; no lo ejecutes si otra persona tiene trabajo sin integrar en
   `dev`. El `--force-with-lease` evita pisar cambios remotos inesperados.

Ejemplo de rama de funcionalidad:

```powershell
git switch dev
git pull --ff-only origin dev
git switch -c feat/f0-renombrar-entorno
# editar, comprobar
git add -A
git commit -m "feat(f0): renombrar variables de entorno heredadas"
git push -u origin feat/f0-renombrar-entorno
gh pr create --base dev --fill
```

Ejemplo de integración:

```powershell
gh pr create --base main --head dev --template integration.md --title "chore: integración F0"
```

No mezcles fases del roadmap en el mismo PR de integración salvo que se indique
en la descripción.

## Commits

- Usa mensajes concisos en formato Conventional Commits:
  `feat(f0): ...`, `fix(gpui): ...`, `docs: ...`, `chore: ...`,
  `refactor: ...`, `test: ...`. El alcance entre paréntesis es opcional pero
  ayuda (`f0`, `f1`, `windows`, `gpui`, etc.).
- Escribe en imperativo y explica en el cuerpo **por qué** se cambia, no solo
  qué archivos se tocan. Los commits de integración y los cambios de
  comportamiento deben enlazar el issue o la fase correspondiente.
- No mezcles cambios funcionales con reformateos masivos no relacionados.
- Actualiza [`CHANGELOG.md`](CHANGELOG.md) si el cambio es visible o relevante
  para quien usa la app. Respeta el formato de encabezados `## [versión]`,
  porque la app incrusta ese archivo en tiempo de compilación.
- No incluyas secretos, rutas personales, credenciales ni artefactos de build.

## Pull requests

Antes de abrir un PR:

1. Revisa que la rama base sea la correcta (`dev` para cambios normales,
   `main` solo para integración desde `dev`).
2. Rellena la plantilla completa: resumen, tipo de cambio, cómo se ha probado y
   checklist. Si es integración, usa la plantilla `integration.md`, que además
   pide el alcance, los riesgos y el plan de resincronización de `dev`.
3. Ejecuta la comprobación adecuada:
   - `npm run check:fast` como mínimo si no hay toolchain Rust;
   - `npm run check` cuando el cambio afecte a Rust, al empaquetado o a la
     integración.
4. Si el cambio toca la interfaz, añade una descripción de lo comprobado en
   Windows (y capturas solo si no exponen datos personales).
5. Enlaza el issue relacionado con `Closes #N` o `Refs #N` cuando aplique.

El repositorio usa **squash merge** para mantener el historial de `main` y
`dev` limpio. Los checks de GitHub no se ejecutan: la evidencia de verificación
sale de tu máquina y debe quedar registrada en el PR y, cuando corresponda, en
[`docs/VERIFICATION.md`](docs/VERIFICATION.md).

### Configuración del repositorio en GitHub

- Actions desactivadas; solo se permite squash merge (sin merge commits ni
  rebase) y se borra la rama al mergear.
- Issues activados, wiki desactivada y etiquetas `area:*`, `type:*` e
  `integration`.
- **Protección de rama**: mientras el repositorio era privado gratuito, GitHub
  devolvió un `403` al intentar activarla en `main`. Al ser público se puede
  activar desde Settings → Branches; hasta entonces la protección es
  procedimental: todo cambio en `main` entra por PR de integración desde `dev`
  con la plantilla y la verificación registrada.

## Issues

Las plantillas están en `.github/ISSUE_TEMPLATE/`:

- `bug_report.yml` — errores reproducibles (la usa el menú de ayuda de la app).
- `feature_request.yml` — propuestas de funcionalidad.
- `integration_task.yml` — tareas y fases del roadmap.

Las _Actions_ están desactivadas; las etiquetas (`bug`, `enhancement`,
`documentation`, `integration`, `area:*`, `type:*`) se asignan a mano. Los
problemas de seguridad no se abren como issue público: sigue
[`SECURITY.md`](SECURITY.md).

## Comprobaciones locales

| Comando | Qué ejecuta |
| --- | --- |
| `npm run check:repo` | Higiene: archivos obligatorios, ausencia de workflows, includes literales de Rust y enlaces locales de Markdown. |
| `npm run check:scripts` | Solo las pruebas Node.js de `scripts/*.test.mjs`. |
| `npm run check:fast` | `check:repo` + pruebas Node.js (sin Rust). |
| `npm run check` | `check:repo` + pruebas Node.js + `cargo fmt --check`, `cargo clippy -D warnings` y tests de `native-code-core` y `native-code-gpui`. |
| `npm test` | Equivalente directo a las pruebas Node.js (`node --test`). |

Más detalle en [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md). El registro de lo
que está realmente verificado y lo que queda pendiente está en
[`docs/VERIFICATION.md`](docs/VERIFICATION.md).

## Estilo y convenciones

- **Rust**: `cargo fmt`, Clippy estricto (`-D warnings`) y pruebas en verde. No
  añadas dependencias sin justificarlo en el PR; si tocas `Cargo.toml`, actualiza
  el lockfile con Cargo y usa siempre `--locked` en los comandos del proyecto.
- **GPUI vendorizado**: no edites `vendor/gpui-pre*` sin justificarlo y sin
  documentar el parche; la política está en
  [`docs/adr/0006-gestion-fork-gpui.md`](docs/adr/0006-gestion-fork-gpui.md) y
  se desarrolla en la fase F3.
- **Scripts Node.js**: ESM (`.mjs`), solo módulos integrados de Node 22+, rutas
  con `node:path` (sin suposiciones de separadores), y ejecutables tanto en
  PowerShell como en Git Bash. No añadas dependencias a la raíz.
- **Bundles del editor**: `crates/native-code-gpui/assets/native-editor.js`,
  `native-format.js`, `editor-palettes.json` y `settings-arcade.js` están
  versionados; sus generadores se perdieron con el frontend y se recuperarán en
  F2. No los sustituyas a mano.
- **Documentación**: en español, UTF-8, saltos de línea LF y enlaces relativos
  válidos (los comprueba `check:repo`). F0 completó el rebranding interno: usa
  los nombres de `docs/adr/0007-nomenclatura-y-datos-native-code.md` y no
  introduzcas identificadores fuera de su allowlist.
- **Activos y licencias**: cualquier recurso de terceros nuevo debe incluir su
  licencia en `docs/licenses/` y su aviso en [`NOTICE`](NOTICE). No copies
  código o assets con licencias incompatibles con MIT.

## Atribución

Al contribuir aceptas que tus cambios se publiquen bajo la licencia MIT del
proyecto. El aviso original de Monocode se conserva en [`LICENSE`](LICENSE) y
[`NOTICE`](NOTICE); el origen y los compromisos están en
[`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md).
