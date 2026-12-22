# Dock superior y bandeja del sistema

El dock superior es una **ventana flotante independiente** de Native Code, no
un overlay dentro del workspace: aparece siempre encima de las demás ventanas
en la parte superior central de la pantalla y sigue visible cuando Native Code
se oculta a la bandeja o pierde el foco.

## Estética OpenBot (fase P4)

El dock se rediseñó con la estética **OpenBot** (dark-first, chrome monocromo y
color solo en los avatares Bloub de los Bots como chispa), manteniendo todas
sus funciones:

- **Escala generosa**: ancho máximo 740 px (antes 640), radio de tarjeta 28
  (antes 20), cabecera de 56 px, filas de hilo de 60 px (antes 42) y píldora de
  460×56 (antes 420×46). Elevación en capas: sombra ambiental amplia + sombra
  de contacto + hairline, sobre la placa translúcida de siempre.
- **Cabecera limpia**: marca con punto live + titular en lenguaje natural
  (`2 threads · 1 Bot working`) a 15 px semibold y una segunda línea quieta a
  12 px (`3 Bots · 1 new reply`, `dock_subline`). Sin chips LIVE ni de no
  leídos: el estado se lee en el texto y en los badges de los avatares.
- **Hilos como tarjetas táctiles**: tile de proyecto de 34 px, título a 14.5 px
  semibold, segunda línea a 12 px con punto de estado (pulso suave mientras
  trabaja —`dock_working_dot` sobre el reloj `pulse`, que bajo `reduce_motion`
  se queda fijo—; ámbar fijo cuando necesita aprobación), chip de tiempo con
  números tabulares y acciones circulares de 28 px que se iluminan al hover de
  la fila (`group_hover` por hilo).
- **Bots protagonistas**: chips de 46 px con avatares Bloub de 36 px (antes 26),
  anillo de selección de 2 px, badge de no leídos y punto de estado; el nombre
  debajo a 11.5 px.
- **Composer tipo píldora**: radio 22, fila `TO` con avatar de 30 px, campo de
  46 px con texto a 14.5 px y botón circular de 38 px: enviar (acento con
  texto) o **stop** mientras el Bot genera (`working`/`thinking`), que llama al
  nuevo `Shell::dock_stop_bot`.
- **Píldora colapsada**: burbuja de 56 px totalmente redondeada con hasta 4
  mascotas de 34 px, titular a 14.5 px y detalle a 12 px; clic para expandir.
  La expansión es el redimensionado de ventana (instantáneo en GPUI); las
  animaciones decorativas (avatares, punto de trabajo) respetan
  `reduce_motion` a través del reloj `pulse`.

## Qué muestra

- **Hilos activos**: los mismos agentes vivos del sidebar (trabajo en curso,
  aprobaciones pendientes y recién terminados) con título, proyecto, actividad,
  tiempo transcurrido y tres acciones por fila:
  - **Parar** (solo mientras corre).
  - **Popup / desacoplar** (`maximize-2`): abre el hilo en una ventana flotante
    independiente.
  - **Abrir en la app** (`chevron-right`): lo abre en el workspace.
- **Bots**: avatar, nombre, estado y badge de respuestas sin leer. Un clic en el
  avatar selecciona el Bot del composer; la fila `TO` del composer muestra
  avatar, nombre, estado (`Thinking`, `Working`, `Needs you`, `Blocked`, `Done`,
  `Idle`), respuestas nuevas y el botón **Open chat**.
- **Modo píldora**: botón para colapsar/expandir; en píldora (burbuja de 56 px)
  muestra el resumen de hilos y Bots, hasta 4 avatares de 34 px con punto de no
  leídos y un clic para volver a abrir.
- **Tema**: respeta los tokens de la app (oscuro/claro), radio 28, borde con
  acento suave, sombra en capas y glass coherente con popovers/PiP.

## Hilos y Bots no se mezclan

El header y la píldora separan siempre el trabajo de hilos del estado de los
Bots (`dock_headline`, `dock_pill_title`, `dock_pill_detail`):

- `2 threads working` solo cuenta hilos en ejecución.
- Un Bot trabajando dice `1 Bot working` / `2 Bots working`, nunca
  `1 thread working`.
- Con hilos y Bots a la vez: `2 threads · 1 Bot working`.
- Las respuestas de Bot sin leer muestran `1 new` / `n new` en el header, en el
  chip del Bot y en la fila `TO`, y `Bot replied` en la píldora.
- `Shell::live_agents` excluye las sesiones que pertenecen a un Bot
  (`Monos::is_mono_session`), de modo que la conversación propia de un Bot no
  aparece como hilo en el dock ni en la tarjeta de agentes vivos del sidebar.

## Popup de hilo

La acción de popup de una fila abre `ThreadPopupView`
(`shell/thread_popup.rs`) en una ventana `WindowKind::PopUp` propia:

- **Una ventana por hilo**: `Shell::thread_popups` guarda el handle por sesión;
  volver a pulsar popup en ese hilo reutiliza y enfoca la ventana existente.
  Cerrar la ventana (botón o sistema) elimina la entrada mediante
  `on_window_closed`.
- **Misma conversación, sin duplicar estado**: el popup renderiza la entidad
  `Conversation` ya cargada por el Shell (transcript, streaming, aprobaciones,
  preguntas y composer reales). Mientras está abierto, el panel del workspace
  muestra un placeholder con **Show here** en lugar de dibujar la conversación
  en dos ventanas a la vez.
- **Trabajo cómodo**: redimensionable (mínimo 420×420, por defecto 600×680),
  movible arrastrando la cabecera, con título, proyecto, estado y tiempo en
  vivo, botón de stop, **abrir en el workspace** y **cerrar y volver al dock**.
- **Foco**: abrir el popup desde el dock es una acción del usuario y enfoca la
  ventana y el composer; `Shell::open_thread_popup(id, false, cx)` existe para
  aperturas automáticas y no roba el foco.
- Al abrirse se considera el hilo visto: no reaparece como «recién terminado»
  en el dock mientras su popup siga abierto.

## Conversación de Bot

- El composer del dock envía con **Enter** o con el botón circular de envío
  (acento cuando hay texto, apagado cuando está vacío). Mientras el Bot destino
  está generando (`working`/`thinking`) el botón se convierte en **stop** y
  cancela el turno mediante `Shell::dock_stop_bot`; en `waiting`/`blocked` sigue
  siendo enviar, porque esos estados necesitan al usuario. El placeholder es
  `Ask <Bot>…`; el foco ilumina el borde y la sombra del composer.
- Al enviar desde el dock, `Monos::dock_send` encola el mensaje en la
  conversación real del Bot y **abre su ventana flotante automáticamente sin
  robar el foco** (`open_floating(id, false, cx)`), para ver el turno, el
  streaming y la respuesta.
- **Open chat** abre o enfoca la ventana flotante del Bot seleccionado
  (`open_floating(id, true, cx)`). Se reutiliza el panel flotante de Bots
  (`monos/floating.rs`): rail de Bots, cabecera con avatar/estado, stop, abrir
  en Native Code y cerrar; dentro se renderiza la misma entidad `Conversation`
  (historial, streaming, estado, composer y stop).
- Hay una ventana por Bot: abrir de nuevo su chat reutiliza la existente.
  Mientras la ventana flotante está activa, las respuestas nuevas se marcan
  como vistas (`Monos::mark_seen`) y el badge de no leídos del dock se limpia;
  si la ventana se abrió automáticamente sin foco, el no leído permanece hasta
  que el usuario la activa o pulsa **Open chat**.
- El estado del Bot sale de `bot_state()` de su conversación (`thinking`,
  `working`, `waiting`, `blocked`, `done`, `idle`) y, si el Bot lanzó sesiones
  de fondo, se promociona a `working` como en su dashboard.

## Ventana, foco y marco

- `WindowOptions`: `WindowKind::PopUp` (Win32 `WS_EX_TOOLWINDOW | WS_EX_TOPMOST`),
  `focus: false` (se muestra con `SW_SHOWNOACTIVATE`), `is_movable: true`,
  `window_background: Transparent`, `app_id: ai.esagra.nativecode.dock`.
- **No roba foco**: además `window_style::non_activating_popup` añade
  `WS_EX_NOACTIVATE` y el fork `gpui-pre-windows` responde `MA_NOACTIVATE` a
  `WM_MOUSEACTIVATE` en ventanas con ese estilo. Hover, resize, stream,
  re-medición del contenido, clic en filas, stop, píldora o colapsar/expandir
  dejan el foco donde estaba; solo el composer (clic o Enter/avatares de Bot)
  llama a `activate_window` y enfoca el campo. Al ocultarse estando activa (por
  ejemplo tras colapsar con el composer enfocado) devuelve el foco al workspace
  si está visible. En el fork, `Window::resize` usa
  `SWP_NOACTIVATE | SWP_NOZORDER` y `activate()` no llama a `SetActiveWindow`
  antes de pedir el foreground.
- **Sin marco negro en Windows**: el fork `gpui-pre-windows` creaba las ventanas
  `PopUp` con estilo `0`; Windows lo interpreta como ventana solapada con
  `WS_CAPTION` y marco no cliente, que DWM pintaba negro alrededor del dock
  transparente. Ahora `PopUp` usa `WS_POPUP` (más `WS_THICKFRAME` solo si es
  redimensionable), de modo que el área cliente ocupa toda la ventana. Además
  `window_style::borderless_popup` desactiva el borde DWM
  (`DWMWA_BORDER_COLOR = NONE`), el redondeo DWM y el render no cliente.
- La tarjeta mide su contenido real con `on_children_prepainted` y ajusta la
  ventana a esa altura: no queda banda transparente muerta arriba/abajo ni se
  recorta la tarjeta. En píldora la ventana mide 56 px de alto; en reposo con
  auto-hide queda en la zona invisible de 12 px.
- Se abre en la parte superior central del monitor primario (`visible_bounds`),
  se reposiciona/redimensiona según el contenido y se arrastra desde la
  cabecera (`WindowControlArea::Drag` en Windows; `start_window_move()` en
  macOS/Linux).
- `Shell::sync_top_dock` mantiene la ventana viva siempre que `top_dock` esté
  activo (y la elimina al desactivar la preferencia). Con `top_dock_autohide`,
  en reposo la ventana se encoge a una zona invisible de 12 px en el borde
  superior central, sin pintar nada ni marco; al entrar el puntero se expande
  al dock real (tarjeta o píldora) y, al salir, se mantiene durante una gracia
  de 350 ms (cancelable si el puntero vuelve) antes de ocultarse, siempre que
  no haya trabajo ni el composer esté enfocado y activo. Con trabajo activo
  permanece visible; al cambiar `top_dock`/`top_dock_autohide` en Settings la
  ventana se sincroniza en el momento. `WM_MOUSELEAVE` en Windows emite
  `MouseExited` (con posición fuera de la ventana) para que `on_hover(false)`
  llegue también al salir por el borde.

## Bandeja de Windows

- Icono propio en el área de notificación (`NativeCode::Tray`) con
  `Shell_NotifyIconW`; tooltip con hilos/Bots activos.
- Menú contextual: hilos activos (abrir), Bots (abrir su chat), mostrar/ocultar
  Native Code y salir de verdad. Antes de abrirlo se toma el foreground (con
  `AttachThreadInput` si otra app lo tenía) para que el menú se muestre y se
  cierre al hacer clic fuera; al cerrarse se restaura la ventana que tenía el
  foco (nunca se deja el foreground en la ventana oculta de la bandeja). Un
  guard evita abrir dos menús cuando Windows envía `WM_RBUTTONUP` y
  `WM_CONTEXTMENU` por el mismo clic.
- Clic izquierdo: alterna mostrar/ocultar la ventana principal y, al mostrar,
  la trae al foreground con su foco de teclado. Al ocultar se conservan hilos,
  terminales y procesos hijo; un aviso `NIF_INFO` explica que la app sigue
  viva. El `WM_LBUTTONUP` que sigue a `WM_LBUTTONDBLCLK` se ignora para que un
  doble clic no alterne dos veces.
- Al cerrar la ventana con **Close to tray** activo se llama a
  `ShowWindowAsync(SW_HIDE)` y `tray::set_shown(false)` para que el siguiente
  clic del icono restaure (no vuelva a ocultar) la ventana.
- Aviso opcional al terminar un turno mientras la ventana está oculta
  (`tray_finish_notifications`).

## Ajustes

Settings → General:

- **Top dock**: activa la ventana flotante.
- **Hide the dock when idle**: mantiene una zona invisible en el borde
  superior central que revela el dock al pasar el ratón y lo oculta al salir;
  desactivado deja el dock visible todo el tiempo.
- **Close to tray**: mantiene la app viva en la bandeja al cerrar la ventana.
- **Tray notices when a turn finishes**: aviso al terminar un turno oculto.

## Atajos y acciones

| Acción | Cómo |
| --- | --- |
| Enviar mensaje rápido a un Bot | Escribir en el composer del dock y pulsar **Enter** o el botón circular de envío. |
| Parar la respuesta de un Bot | Con el Bot generando, el botón circular del composer se vuelve **stop**. |
| Elegir Bot destinatario | Clic en su avatar del rail; la fila `TO` confirma nombre, estado y no leídos. |
| Abrir la conversación de un Bot | **Open chat** en el composer (enfoca la ventana flotante del Bot). |
| Desacoplar un hilo | Botón `maximize-2` en la fila del hilo (abre/enfoca su popup). |
| Abrir un hilo en la app | `chevron-right` en la fila o el botón de abrir en el workspace del popup. |
| Parar un hilo o una respuesta | Botón de stop en la fila del dock, en la cabecera del popup o en el composer de la conversación. |
| Cerrar el popup de hilo | `×` en la cabecera (vuelve al dock); el hilo reaparece en el workspace. |
| Mover / redimensionar ventanas flotantes | Arrastrar la cabecera; redimensionar desde los bordes. |
| Colapsar / expandir el dock | Botón `chevron-up` de la cabecera; clic en la píldora para expandir. |
| Revelar el dock oculto | Pasar el puntero por la zona superior central (12 px de alto). |

## Notificaciones nativas en Windows

- `crates/native-code-gpui/src/notifications/platform_windows.rs` entrega
  toasts WinRT reales mediante el puente de plataforma de GPUI
  (`ToastNotificationManager`, identidad `NativeCode.NativeCode` registrada en
  HKCU y `SetCurrentProcessExplicitAppUserModelID` al iniciar). Se disparan
  cuando la ventana no está enfocada o está oculta en la bandeja, con el toggle
  ya existente **Settings → General → Notifications** y los silencios por
  proyecto; los hilos y los Bots usan el mismo circuito que las notificaciones
  de escritorio (incluido `NotificationFinished` de los Bots).
- Respeta los ajustes de Windows: comprueba el interruptor global
  (`PushNotifications\ToastEnabled`) y el de la app
  (`Notifications\Settings\NativeCode.NativeCode\Enabled`); Focus Assist / No
  molestar y el centro de notificaciones los aplica Windows. Si están
  desactivadas, `permission()` devuelve `Denied`, Settings muestra **Open System
  Settings** (`ms-settings:notifications`) y `show` falla con un error limpio
  sin romper el turno.
- Dedupe y rate-limit en `delivery::NotificationGate`: mismo destino y cuerpo
  dentro de 15 s se suprime, mínimo 1,5 s entre avisos distintos y máximo 5 por
  minuto. Con notificaciones nativas activas, el globo heredado de la bandeja
  (`tray_finish_notifications`) no se duplica.
- Clic en el toast: restaura la ventana si estaba oculta en la bandeja, la trae
  al frente y abre el hilo o el chat del Bot destino (`Target::Session`); en
  recordatorios conserva `due_at` para no limpiar una ocurrencia más nueva.
- Pruebas: `notifications::delivery` (gate puro), `notifications::platform_windows`
  (identidad, dedupe/rate-limit, permisos y ruteo de clic sobre el mock de
  GPUI) y `shell::notifications` (toast con ventana desenfocada/oculta y clic
  que abre Bot o hilo).

## Archivos

- `crates/native-code-gpui/src/shell/top_dock.rs` — `TopDockView`, ventana
  flotante, acciones del Shell, composer, atribución hilos/Bots y fixture
  `--dock-fixture`.
- `crates/native-code-gpui/src/shell/thread_popup.rs` — `ThreadPopupView`,
  ventana única por hilo, placeholder del workspace y limpieza al cerrar.
- `crates/native-code-gpui/src/monos/floating.rs` y `monos/mod.rs` — ventana
  flotante de conversación de Bot, `open_floating(id, focus)`, `mark_seen`,
  envío desde el dock y fixture de Bot.
- `crates/native-code-gpui/src/window_style.rs` — atributos DWM para popups sin
  borde (`borderless_popup`) y `WS_EX_NOACTIVATE` para el dock
  (`non_activating_popup`).
- `vendor/gpui-pre/src/window.rs` y `vendor/gpui-pre-windows/src/{window,events}.rs`
  (parches `scripts/gpui-fork/patches/gpui-pre*.patch`) — `WindowKind::PopUp`
  con `WS_POPUP`, `resize` con `SWP_NOACTIVATE`/`SWP_NOZORDER`, `activate()`
  sin `SetActiveWindow` previo, `WM_MOUSEACTIVATE`→`MA_NOACTIVATE` con
  `WS_EX_NOACTIVATE`, `WM_MOUSELEAVE`→`MouseExited` y actualización de
  `mouse_position` al salir.
- `crates/native-code-gpui/src/tray.rs` y `shell/tray_icon.rs` — icono/menú
  Win32 y comandos.
- `crates/native-code-gpui/src/settings/preferences.rs` y
  `settings/pages/general.rs` — preferencias y controles.

## Capturas

Las capturas de verificación (dock expandido en oscuro y claro, píldora,
composer con foco, popup de hilo, conversación de Bot, dock idle revelado por
hover y dock tras la corrección de foco) son locales y no se versionan en el
repositorio público.

## Verificación

Ver [`VERIFICATION.md`](VERIFICATION.md) (sección «Foco, auto-hide y bandeja del
dock superior, 2026-12-17»).
