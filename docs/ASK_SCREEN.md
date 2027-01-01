# Ask the screen (Windows, macOS y Linux X11)

Atajo global para congelar la pantalla, seleccionar una región, añadir una
nota corta y enviarla como imagen adjunta a un hilo o a un Bot de Native Code.
Sigue el patrón OpenBot / OpenMausBot (`Alt+Q` por defecto).

## Atajo global

- **Registro:** `crates/native-code-gpui/src/global_hotkey.rs` usa
  `RegisterHotKey` + `WM_HOTKEY` sobre una ventana oculta propia
  (`NativeCode::Hotkeys`) creada en el hilo de UI. GPUI ya bombea los mensajes
  del hilo, así que no hay hilo de polling ni robo de foco en reposo.
  `MOD_NOREPEAT` evita repeticiones mientras se mantiene pulsado.
- **Por defecto:** `Alt+Q`. Se resuelve en
  `ask_screen::shortcut_from_prefs`: si
  `Preferences::keybindings["App: Ask the Screen"]` no existe se usa el valor
  por defecto; `Some(shortcut)` lo sobrescribe y `None` lo desactiva. Los
  cambios se persisten en `Preferences::keybindings` y se editan en
  **Settings → Keybindings** (la fila `App: Ask the Screen` solo se muestra en
  Windows).
- **Interruptor:** `Preferences::ask_screen` (por defecto `true`, persistido)
  activa o desactiva el registro y se edita en **Settings → General → Ask the
  screen**.
- **Conflicto:** si otro proceso posee el atajo, `RegisterHotKey` falla con
  `ERROR_HOTKEY_ALREADY_REGISTERED` (1409) y se muestra un aviso no bloqueante
  (toast descartable en la ventana principal y nota en Settings → General) con
  **Retry** y **Shortcut** (salta a Keybindings). Si el error desaparece al
  reintentar o cambiar el atajo, el aviso se limpia. Al cambiar de atajo se
  desregistra el anterior antes de pedir el nuevo.
- **Fuera de foco / bandeja:** el registro es del sistema, no de una ventana
  GPUI; funciona con Native Code minimizado, en la bandeja o detrás de otra
  app. Al dispararse se captura la pantalla y se abren las ventanas overlay.

## Captura congelada y overlay

- **Captura:** `ask_screen::capture::capture_desktop` corre en el ejecutor de
  fondo, fija el thread a Per-Monitor-V2 DPI y copia el escritorio virtual
  completo (`SM_XVIRTUALSCREEN`/`SM_YVIRTUALSCREEN`/`SM_CXVIRTUALSCREEN`/
  `SM_CYVIRTUALSCREEN`) con `BitBlt` + `GetDIBits` (BGRA → RGBA).
  `EnumDisplayMonitors`, `GetMonitorInfoW` y `GetDpiForMonitor` dan el rect
  físico y la escala de cada monitor. La captura completa vive **solo en
  memoria** (`Arc<FrozenDesktop>`) mientras el overlay está abierto; no se
  escribe ningún PNG de pantalla completa.
- **Ventanas:** se abre una ventana `WindowKind::PopUp` topmost por monitor,
  con `window_bounds = display.bounds()` y `display_id` del monitor GPUI que
  corresponde al `HMONITOR` capturado. La ventana de control (la del puntero al
  disparar) es activable y recibe teclado/foco; las demás usan
  `window_style::non_activating_popup` (`WS_EX_NOACTIVATE`) para que arrastrar
  sobre otro monitor no quite el foco al panel ni al campo de nota.
- **Geometría DPI:** la selección y los puntos de ratón se guardan en píxeles
  físicos globales (`ask_screen/geometry.rs`). Cada ventana convierte a sus
  píxeles lógicos con su propia escala (`físico = origen + lógico × escala`),
  de modo que monitores con escalas distintas (p. ej. 150 % y 100 %) quedan
  alineados. El área de selección se interseca con cada monitor para dibujar
  solo su parte.
- **Interacción:** arrastrar fuera de una selección existente crea una nueva
  (redo); arrastrar dentro la mueve; los tiradores de esquinas/bordes la
  redimensionan (los puntos se limitan al escritorio virtual). Mientras se
  arrastra, un `canvas` registra listeners de ratón a nivel de ventana para
  seguir recibiendo movimiento aunque el puntero salga de la ventana o cruce
  de monitor. El fondo se oscurece y la región seleccionada se redibuja sin
  oscurecer, recortada exactamente a la selección, con borde y tiradores; al
  soltar se genera una miniatura de vista previa y el tamaño en píxeles.
- **Panel de control** (solo en la ventana de control): vista previa, chip
  `TO` con el destino, campo de nota de una línea (máximo 500 caracteres),
  lista rápida de destinos, error en línea, `Cancel` y `Send`.
- **Teclado:** `Enter` confirma (si hay selección válida de al menos 4×4 px y
  destino), `Esc` cancela siempre, `Tab` cicla el destino, y con el chooser
  abierto `↑`/`↓` mueven el resaltado y `Enter` elige. `Esc` nunca envía nada.

## Destino y envío

- **Chooser** (`ask_screen/chooser.rs` + `Shell::ask_screen_chooser`):
  - Por defecto: el Bot activo si hay un chat de Bot visible; si no, el hilo
    activo; si no hay activo, el hilo regular más reciente; si no hay hilos,
    el primer Bot.
  - Lista rápida: hasta 6 hilos recientes y 6 Bots, con el activo primero.
  - Nunca son destinos: hilos archivados, chats de Bot, sesiones lanzadas o
    de hábitos de un Bot, sesiones ocultas del sidebar, hilos remotos
    (`remote://`) ni Bots archivados.
- **Hilo regular:** `Shell::send_ask_screen_thread` adopta el PNG temporal con
  `Store::adopt_attachments` en `<db>.threads/<id>/attachments/` (el mismo
  pipeline que los adjuntos de composer), llama a
  `Conversation::ask_screen_submit` y abre/enfoca el hilo con
  `dock_open_thread` (mostrando la ventana principal si estaba en bandeja).
  `ask_screen_submit` espera a la restauración del historial para usar los
  ajustes guardados del hilo, manda el turno (o follow-up/steer si está
  ocupado) y rechaza si hay un borrador sin enviar para no pisarlo.
- **Bot:** `Bots::ask_screen_send` adopta el PNG en los adjuntos del chat del
  Bot si ya tiene sesión, o lo mueve a `<datos>/bots/<id>/attachments/` si
  aún no existe; encola el mensaje con `mobile_send` y
  `Shell::dock_land_bot` abre/enfoca la conversación del Bot. El turno del Bot
  lleva la imagen por el pipeline nativo ya usado por los adjuntos de Bots.
- **Desde el dock:** **Ask the screen**, en el menú de un asiento o de su chat,
  propone ese hilo o Bot como destino (`Shell::dock_ask_screen`). Al enviar se
  abre su chat en el dock y la ventana principal no se mueve.
- **Errores de envío:** si el destino desapareció, está archivado o tiene un
  borrador, el overlay sigue abierto y muestra el error en el panel para
  reintentar o cambiar de destino. Un envío correcto cierra el overlay y
  limpia el staging.

## Privacidad y temporales

- La captura completa es solo memoria; al cancelar o cerrar se libera (y se
  liberan las texturas `RenderImage` con `cx.drop_image`).
- Solo al confirmar se recorta la región seleccionada (`FrozenDesktop::crop`)
  y se codifica un PNG (límite 20 MB, el máximo de adjuntos del composer).
- El PNG se escribe en `%TEMP%/native-code-ask-screen/ask-<id>/ask-screen-<id>.png`
  con nombre único; al enviarse se mueve al directorio de adjuntos del hilo o
  Bot y se borra el directorio temporal. Cancelar, cerrar o fallar limpia el
  staging; al abrir se podan directorios abandonados de más de 24 h.
- No se registran en logs el contenido de la captura ni la nota del usuario.

## Archivos

| Ruta | Responsabilidad |
| --- | --- |
| `crates/native-code-gpui/src/global_hotkey.rs` | `RegisterHotKey`/`WM_HOTKEY`, parser de atajos, errores de conflicto y liberación al soltar. Linux: `global_hotkey/linux.rs`. |
| `crates/native-code-gpui/src/ask_screen/mod.rs` | `Controller`, entidad `AskScreen`, overlay por monitor, panel, teclado/ratón y limpieza de texturas. |
| `crates/native-code-gpui/src/ask_screen/geometry.rs` | Rectángulos en píxeles físicos, conversión lógica/física por DPI, drag/resize/redo y tiradores. |
| `crates/native-code-gpui/src/ask_screen/chooser.rs` | Modelo de destinos recientes/Bots, default y selección. |
| `crates/native-code-gpui/src/ask_screen/capture.rs` | `FrozenDesktop`, captura GDI mult-monitor, recorte, PNG, staging y limpieza. Linux: `capture_linux.rs`. |
| `crates/native-code-gpui/src/shell/ask_screen.rs` | Registro/reintento del atajo, disparo, apertura de overlays, envío a hilo/Bot y restauración de foco. |
| `crates/native-code-gpui/src/shell/settings.rs`, `settings/` | Preferencia `ask_screen`, keybinding `App: Ask the Screen`, error + Retry en General. |
| `crates/native-code-gpui/src/conversation.rs` | `Conversation::ask_screen_submit`. |
| `crates/native-code-gpui/src/bots/mod.rs` | `Bots::ask_screen_send`. |

## Límites conocidos

- Funciona en Windows, en Linux con sesión X11 y en macOS 12.3 o posterior. En
  Linux el atajo es un `XGrabKey` sobre la ventana raíz (con Bloq Mayús y Bloq
  Núm en cualquier estado) y la captura es un `GetImage` de la raíz: una sola
  superficie cubre todos los monitores.
- En **macOS** (`global_hotkey/macos.rs`, `ask_screen/capture_macos.rs`):
  - El atajo usa HIToolbox (`RegisterEventHotKey`), que no pide permiso de
    Accesibilidad.
  - La captura usa **ScreenCaptureKit** (`SCScreenshotManager`) en macOS 14 o
    posterior y `CGDisplayCreateImage` (obsoleto pero funcional) antes. Ambas
    exigen el permiso de **Grabación de pantalla**; sin él macOS entrega solo el
    fondo, así que la app no captura y dice qué hacer. Settings → General muestra
    **Allow…**, que pide el permiso y abre Ajustes del Sistema → Privacidad y
    seguridad → Grabación de pantalla; tras concederlo hay que reabrir la app.
  - El overlay de cada monitor es un panel sin marco ni esquinas redondeadas que
    cubre la pantalla entera, también en Espacios y pantalla completa.
  - El espacio virtual usa la escala de la pantalla más nítida para todas, así
    que en una configuración con un Retina y un monitor normal la selección se
    mide en esa escala común.
- En **Wayland** no se ofrece: el protocolo no deja a una app leer la pantalla,
  colocar el overlay ni registrar atajos globales. Settings oculta la fila
  (`platform::ask_screen()`).
- `BitBlt` desde el DC de pantalla puede capturar en negro contenido protegido
  por DRM o algunas superficies aceleradas por hardware.
- Un hilo remoto (`remote://`) no se ofrece como destino.
- Un hilo con borrador sin enviar se rechaza con un mensaje; no se sobrescribe.
- Un fallo del proveedor después de encolar el turno no revierte el mensaje;
  queda en el hilo/Bot como cualquier otro envío.

## Verificación manual en Windows

1. Compilar `native-dev` y lanzar la app con un `NATIVE_CODE_DATA_DIR`
   temporal y `--dev-data --cwd <carpeta>` (o `--dock-fixture` para tener hilos
   y Bots de prueba). No usar el perfil real.
2. Con otra app en primer plano (o Native Code minimizado/en bandeja), pulsar
   `Alt+Q`: deben aparecer overlays topmost en todos los monitores con la
   imagen congelada y oscurecida, el panel en el monitor bajo el puntero.
3. Arrastrar una región; comprobar que solo esa región se ve sin oscurecer,
   con borde y tiradores; redimensionar desde esquinas/bordes, moverla desde
   dentro y volver a arrastrar fuera para rehacerla.
4. Escribir una nota, abrir el chooser (`TO`) y cambiar entre hilo y Bot con
   clic o `Tab`; pulsar `Enter`: el overlay se cierra y el hilo/Bot elegido se
   abre y enfoca con la imagen adjunta y la nota en el transcript.
5. Repetir y pulsar `Esc`: el overlay se cierra sin enviar nada y el foco vuelve
   a la ventana que estaba delante.
6. Con `Alt+Q` ya registrado por otro proceso (o una segunda instancia de
   prueba), abrir Settings → General: aparece el aviso de conflicto con
   `Retry`; liberar el atajo y pulsar `Retry` (o cambiar el atajo en
   Keybindings) y comprobar que se registra sin reiniciar.
7. Comprobar que no queda ningún PNG de pantalla completa en disco y que
   `%TEMP%/native-code-ask-screen/` queda vacío tras enviar o cancelar.
