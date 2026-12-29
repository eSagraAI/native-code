# Identidad visual de Native Code

Documento de referencia de la marca definida en F1 (2026-12-15). Los SVG de
`assets/branding/` son la fuente de verdad; los PNG/ICO/ICNS se regeneran desde
ellos con `npm run branding`.

## Concepto

El símbolo es una **N geométrica** construida con tres trazos de grosor
constante: dos mástiles verticales en blanco frío y una diagonal en degradado
cian-azul. Bajo el mástil derecho descansa un cursor de terminal redondeado:
`N_`. La N identifica el producto y el cursor recuerda que Native Code es un
entorno de desarrollo para agentes, local y nativo. La forma se lee a 16 px y
mantiene una silueta propia sin detalles finos.

Sobre fondo oscuro, la N vive dentro de un cuadrado redondeado azul tinta con un
resplandor cian en la esquina superior izquierda, sin borde ni trazo claro en el
perímetro. El degradado de la diagonal va de `#7DE3F9` a `#3B82F6`, con `#38BDF8`
como punto medio; los mástiles bajan de `#FFFFFF` a `#D5E5FA`. El resultado es
luminoso en Windows claro y oscuro, en barra de tareas, Alt-Tab, explorador y
escritorio.

## Paleta

| Token | Hex | Uso |
| --- | --- | --- |
| Tinta profunda | `#050A13` | Fondo inferior del icono, texto de marca en claro |
| Tinta | `#0B1424` | Centro del icono, texto de wordmark claro |
| Grafito nativo | `#141414` | Superficie por defecto en tema oscuro (neutro) |
| Panel | `#0D0D0D` | Panel del tema oscuro (neutro) |
| Sólido elevado | `#1F1F1F` | Tarjetas y superficies del tema oscuro (neutro) |
| Azul Native Code | `#4DA3F5` | Marca: icono, wordmark y paletas de color opt-in |
| Cian de marca | `#38BDF8` | Diagonal, cursor y resplandor del icono |
| Papel | `#F5F5F5` | Superficie por defecto en tema claro (neutro) |
| Tinta clara | `#1A1A1A` | Texto principal en tema claro (neutro) |

El tema `default` es **estrictamente monocromo** desde la evolución de
diseño de 2026-12-19: una escala neutra real (negro profundo, grises,
blanco) sin acentos cromáticos en el chrome —superficies, glows,
gradientes, bordes, botones, selecciones, chips, burbujas—. El acento del
tema default es blanco en oscuro y tinta casi negra (`#0A0A0A`) en claro;
la jerarquía viene de luminancia, contraste, elevación y tipografía. Los
colores de marca (cian/azul) viven en los assets del icono y del wordmark y
en las paletas de color opt-in. El resto de paletas (`harbor`, `moss`,
`ember`, `orchid`, `tidepool`, `dune`, `rosewood`, `glacier`, `arcade`,
`ink`) se conserva como temas de color funcionales; se rediseñarán más
adelante.

## Recursos

| Archivo | Formato | Uso |
| --- | --- | --- |
| `assets/branding/native-code-icon.svg` | SVG 1024 | Fuente del icono de aplicación (fondo + símbolo) |
| `assets/branding/native-code-mark.svg` | SVG | Símbolo suelto para superficies oscuras |
| `assets/branding/native-code-mark-mono.svg` | SVG | Símbolo monocromo (`currentColor`) |
| `assets/branding/native-code-wordmark.svg` | SVG | Logotipo horizontal para fondo claro |
| `assets/branding/native-code-wordmark-inverse.svg` | SVG | Logotipo horizontal para fondo oscuro |
| `assets/branding/icon.png` | PNG 1024 RGBA | Icono maestro; escritorios Linux y documentación |
| `assets/branding/icon.ico` | ICO | 9 tamaños (16, 20, 24, 32, 40, 48, 64, 128, 256); `.exe` y NSIS |
| `assets/branding/icon.icns` | ICNS | 7 tamaños (16–1024); bundle macOS (`Native Code.app`) |
| `assets/branding/native-code-menubar.png` | PNG 64 RGBA | Plantilla monocroma para el icono de la barra de menú de macOS |
| `crates/native-code-gpui/assets/native-code.png` | PNG 1024 RGBA | Icono embebido en la UI (pantalla vacía, actividad, actualizaciones) |

`Assets.car` (icono Liquid Glass de macOS 26) se retiró junto con los recursos
heredados: no puede generarse en Windows y queda pendiente para macOS 26. El
bundle de macOS usa `icon.icns` y la barra de menú la plantilla monocroma.

## Regeneración

```sh
npm run branding
```

El script `scripts/generate-branding.mjs` busca Edge o Chrome (o la ruta de
`NATIVE_CODE_BROWSER`), rasteriza cada SVG al tamaño exacto con fondo
transparente y construye `icon.ico` e `icon.icns` con los PNG resultantes. No
hay dependencias npm nuevas. Los archivos generados se versionan para que el
build no dependa de un navegador.

## Uso en la interfaz

- La pantalla vacía de una conversación muestra el icono de 56 px dentro de un
  único anillo orbital de 96 px con resplandor amplio y un punto de órbita, el
  rótulo monoespaciado `LOCAL AGENT WORKSPACE` sin guiones, la pregunta de
  inicio en 22 px y un subtítulo de ayuda (`empty-session-brand`,
  `empty-session-title`, `empty-session-subtitle`). Detrás, un campo de puntos
  en retícula de 26 px se difumina radialmente desde el hero
  (`atmosphere::constellation`). En el tema default monocromo el campo de
  tinta, los spinners, el anillo y su resplandor se pintan en tonos neutros
  (rampa de grises / blanco); los tonos azul/cian/hielo de la marca aparecen
  con las paletas de color opt-in.
- La tarjeta del workspace pinta una atmósfera quieta con dos degradados, una
  veladura vertical de profundidad y un reflejo de 1 px en el borde superior;
  en el tema default esa luz es neutra (blanco en oscuro, tinta en claro) y el
  acento activo la tiñe solo cuando una paleta de color está activa.
- El composer de sesión y sus variantes laterales (`btw` y Bots) comparten
  radio, elevación, borde neutro en reposo y borde de foco con halo contenido;
  los controles de su barra son fantasma hasta el hover. Las tarjetas de
  pregunta reutilizan la misma superficie de cristal. En el tema default el
  «acento» es blanco en oscuro y tinta en claro: botón de envío, burbuja de
  usuario (blanca con tinta negra en oscuro, invertida en claro), pestañas
  activas, navegación seleccionada y selector de proyecto. Los hilos de Bots
  usan exactamente el mismo tratamiento que los hilos normales; el color de
  cada Bot vive solo en el glifo de su avatar.
- Las notificaciones de actualización y las tarjetas de actividad usan el mismo
  icono embebido.
- El icono de ventana y de la barra de tareas en Windows sale de `icon.ico`
  mediante `crates/native-code-gpui/build.rs`.
- La sección de atribución y marca vive en [`ATTRIBUTION.md`](ATTRIBUTION.md) y
  [`NOTICE`](../NOTICE).

## Avatares de bot

Los avatares de Bots son un **port nativo** de
[`Bloub`](https://github.com/meowsora/bloub) (MIT, Copyright (c) 2026 Jérémy
Perret / MeowSora; adapta Bloub v0.7.0 con arte original de NorbertBodziony).
Consta de:
- **Plush** (`plush:<personaje>`): los 6 personajes (`nexo`, `vita`, `cloe`,
  `malu`, `yoshi`, `fred`) con sus texturas WebP reales en
  `crates/native-code-gpui/assets/bloub/`, decodificadas una vez y recoloreadas
  con el color del Bot mediante la rampa de tinte de Bloub; ojos vectoriales
  proyectados, estados (`idle`, `thinking`, `working`, `waiting`, `blocked`,
  `done`, `asleep`, `failed`…) y detalles propios (dots de pensamiento, `Z`s
  de dormir, insignia de notificación).
- **Planos** (`flat:<forma>`): las 14 formas (círculo, fantasma, pulpo, nube,
  pebble, etc.) como perfiles radiales de 64 muestras con morphing por
  interpolación, 16 expresiones y estados animados (pulso, pop, alerta, etc.).

La matemática pura vive en `crates/native-code-core/src/bloub.rs` (port sin
dependencias de `src/core/*.ts` de Bloub); el render GPUI (contornos SVG,
texturas y transformaciones) en `crates/native-code-gpui/src/bots/avatar.rs`
y los bytes embebidos en `bots/bloub_assets.rs` más
`crates/native-code-gpui/assets/bloub/`. El selector de avatar (Settings y
panel del Bot) ofrece las filas Bloub con vista previa en vivo; los ids
heredados (`invader`, `robot`, `skull`, `crab`, `mushroom`, `dino`, `frog`,
`ghost`, `cloud`, `pebble`…) se resuelven a una forma o personaje Bloub
determinista al normalizar (`project_appearance::resolve_mascot_id`), con
expresión opcional separada por `~`. La UI anima la pose con el reloj
compartido de `pulse` y respeta `reduce_motion` y los listados estáticos. La
licencia y el origen están en `docs/licenses/LICENSE-BLOUB-MIT` y
`docs/ATTRIBUTION.md`.

## Licencia y autoría

El logotipo, los iconos y los SVG de `assets/branding/` son obra propia del
proyecto Native Code y se distribuyen bajo la licencia MIT del repositorio
(`LICENSE`). No incorporan fuentes, iconos ni trazos de terceros. Los
proveedores de agentes conservan sus propias marcas, tal como se indica en
`NOTICE`.

## Verificación

- `icon.ico` contiene 9 resoluciones y `icon.icns` 7; comprobado con
  `file` y `PIL.Image` tras regenerar. El borde interior blanco se retiró de
  todos los SVG de marca para que el icono de la pantalla vacía no muestre
  líneas claras en la parte superior.
- Pruebas de render a 16–1024 px sobre fondo claro y oscuro (ver
  [`VERIFICATION.md`](VERIFICATION.md)).
- La UI conserva contraste de texto y acento en tema claro y oscuro; capturas
  de la pantalla vacía y del icono en Windows en la sección F1 de
  `VERIFICATION.md`.
