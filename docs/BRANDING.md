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
| Grafito nativo | `#111318` | Superficie por defecto en tema oscuro |
| Panel | `#0F1115` | Panel del tema oscuro |
| Sólido elevado | `#171B24` | Tarjetas y superficies del tema oscuro |
| Azul Native Code | `#4DA3F5` | Acento por defecto en oscuro (6,97:1 sobre `#111318`) |
| Cian de marca | `#38BDF8` | Diagonal, cursor y resplandor del icono |
| Azul de acción claro | `#0F6FCB` | Acento por defecto en claro (4,67:1 sobre `#F4F6F9`) |
| Papel | `#F4F6F9` | Superficie por defecto en tema claro |
| Tinta clara | `#1B2432` | Texto principal en tema claro (14,42:1 sobre `#F4F6F9`) |

El tema `default` pasa a un grafito frío (`hue 220`, `saturación 18 %`,
`luminosidad 8 %`) en oscuro y a un azul más profundo en claro para que el
acento tenga contraste AA sobre el papel. El resto de paletas (`harbor`, `moss`,
`ember`, `orchid`, `tidepool`, `dune`, `rosewood`, `glacier`, `arcade`, `ink`)
se conserva.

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
| `assets/branding/icon.icns` | ICNS | 7 tamaños (16–1024); bundle macOS futuro |
| `assets/branding/native-code-menubar.png` | PNG 64 RGBA | Plantilla monocroma para la barra de menú de macOS |
| `crates/native-code-gpui/assets/native-code.png` | PNG 1024 RGBA | Icono embebido en la UI (pantalla vacía, actividad, actualizaciones) |

`Assets.car` (icono Liquid Glass de macOS 26) se retiró junto con los recursos
heredados: no puede generarse en Windows y se producirá al verificar el port de
macOS. Hasta entonces el bundle usa `icon.icns`.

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
  (`atmosphere::constellation`). El campo de tinta y los spinners usan los
  tonos azul/cian/hielo de la marca.
- La tarjeta del workspace pinta una atmósfera quieta con dos degradados
  (cian desde la esquina superior izquierda, azul profundo en la inferior
  derecha), una veladura vertical de profundidad y un reflejo de 1 px en el
  borde superior; el acento activo tiñe esa luz para que las paletas de
  proyecto sigan siendo propias.
- El composer de sesión y sus variantes laterales (`btw` y Bots) comparten
  radio 14, elevación, borde neutro en reposo y borde en el acento activo con
  halo contenido al enfocar o mientras trabaja; los controles de su barra son
  fantasma hasta el hover. Las tarjetas de pregunta reutilizan la misma
  superficie de cristal. El acento se aplica al botón de envío, las burbujas de
  usuario, las pestañas activas, la navegación seleccionada y el selector de
  proyecto, con tintes atenuados.
- Las notificaciones de actualización y las tarjetas de actividad usan el mismo
  icono embebido.
- El icono de ventana y de la barra de tareas en Windows sale de `icon.ico`
  mediante `crates/native-code-gpui/build.rs`.
- La sección de atribución y marca vive en [`ATTRIBUTION.md`](ATTRIBUTION.md) y
  [`NOTICE`](../NOTICE).

## Avatares de bot

Los avatares de bots y de proyectos se generan con
[`open-bot-avatar`](https://github.com/DominikScholz/open-bot-avatar) 0.5.2
(MIT, Dominik Scholz). Las definiciones de `gallery/` seleccionadas se guardan
en `scripts/bot-avatars/definitions/` y el generador produce máscaras SVG
monocromas en `crates/native-code-gpui/assets/bots/<avatar>/` más la tabla
`crates/native-code-gpui/src/monos/bot_assets.rs`.

Cada avatar tiene seis estados: `idle`, `thinking`, `working`, `waiting`,
`blocked` y `done`. Cada estado separa cuerpo, cintas (cuando existe) y ojos en
capas que GPUI tiñe en tiempo de ejecución con el color del bot, de modo que
cualquier color personalizado funciona sin regenerar recursos. La UI anima la
pose con el reloj compartido de `pulse` y respeta `reduce_motion` y los listados
estáticos. Los identificadores antiguos (`invader`, `robot`, `skull`, `crab`,
`mushroom`, `dino`, `frog`) se migran a los nuevos al normalizar.

Regeneración (requiere red solo para instalar la dependencia fijada):

```sh
npm ci --prefix scripts/bot-avatars
npm run bots
```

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
