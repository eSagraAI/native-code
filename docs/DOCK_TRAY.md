# Dock y bandeja del sistema

El dock es una **ventana flotante propia** en el lado derecho de la pantalla,
por encima de las demás. Tiene los Bots a mano y los hilos en marcha, y abre su
chat al lado sin sacar al usuario de la app en la que está. Sigue visible con
Native Code oculto en la bandeja.

El diseño replica el agent dock de OpenBot: medidas, colores, movimiento e
interacción. El código es propio; ver [Origen del diseño](#origen-del-diseño).

## Qué muestra

- **Asientos** de 44 px, uno cada 54 px. Primero los Bots fijos, en el orden
  del usuario; tras una línea, las visitas: hilos en marcha, esperando o recién
  terminados, y Bots que no están en el dock pero tienen algo que decir.
- **Un distintivo por asiento**, el primero que aplique:

  | Estado | Distintivo |
  | --- | --- |
  | Espera al usuario, o Bot bloqueado por límite | Círculo ámbar con interrogación |
  | Trabajando | Tres bolas que saltan |
  | Respuestas de Bot sin leer | Círculo ciruela con el número (`9+` desde 10) |
  | Hilo terminado sin ver | Círculo verde con check |

- **Añadir** (`+`): los Bots que no están en el dock, con buscador a partir de 9.
- **Asa** bajo el cuerpo: mueve el dock a lo largo del lado.
- Con más de ocho asientos y medio la lista se desplaza y se funde en los extremos.

Los hilos y los Bots no se mezclan: `Shell::live_agents` excluye las sesiones de
un Bot, y el trabajo que lanza un Bot se lee en su asiento.

## Chat

Un clic en un asiento saca un panel de 380×560 unido al dock.

- Muestra los últimos 60 mensajes: los del usuario, las respuestas con markdown
  y los errores. El trabajo interno se queda en Native Code, y **Earlier
  messages** abre allí la conversación completa.
- En un Bot, el subtítulo cambia de chat o crea uno nuevo; lo elige en el mismo
  Bot que ve el workspace. En un hilo muestra proyecto, actividad y tiempo.
- **Enter** envía; con el agente trabajando y el campo vacío, el botón para el
  turno. La respuesta llega al propio panel: enviar ya no trae la ventana
  principal al frente. Cada asiento guarda su borrador hasta cerrar la app.
- Los permisos (**Deny**, **Allow for session**, **Allow**) y las preguntas de
  una sola elección se contestan ahí. El resto se abre en Native Code.
- Abrir el chat marca lo leído. Escape, un segundo clic en el asiento o pasar a
  otra app lo cierran; el pin lo mantiene abierto.

## Shelf

Cuando un turno termina con algo que leer, sale una tarjeta junto a su asiento
con el principio de la respuesta. Se ven tres como mucho, más un contador. Duran
8 s, sin contar el tiempo con el puntero encima, y no salen con un chat abierto.

## Ocultar

Con **Hide the dock when idle**, 900 ms sin uso lo recogen tras una franja de
6 px. Tocarla lo saca. Si alguien espera al usuario, una luz recorre la franja.
El trabajo en marcha no lo mantiene fuera; un chat, un menú, un arrastre o una
tarjeta sí.

## Ratón y teclado

| Acción | Cómo |
| --- | --- |
| Abrir o cerrar un chat | Clic en el asiento, o **Enter** con el foco en él |
| Recorrer el dock | **Arriba** y **Abajo**; **Tab** pasa también por el asa y el chat |
| Reordenar Bots | Arrastrar el asiento, o **Alt+Arriba** / **Alt+Abajo**; Escape cancela el arrastre |
| Menú de un asiento | Clic derecho, tecla de menú o **Mayús+F10** |
| Menú del dock | Clic derecho en el cuerpo |
| Mover el dock | Arrastrar el asa, o flechas con el foco en ella |
| Abrir en la app o en una ventana | Menú del asiento o `…` del chat |
| Preguntar por la pantalla | **Ask the screen** en esos menús; la captura va a ese asiento |
| Parar | Menú del asiento, o el botón del compositor |

## Popup de hilo

**Open in a window**, en el menú de un hilo, abre `ThreadPopupView`
(`shell/thread_popup.rs`) en una ventana `WindowKind::PopUp` propia:

- **Una ventana por hilo**: `Shell::thread_popups` guarda el handle por sesión;
  volver a abrirla reutiliza y enfoca la ventana existente.
  Cerrar la ventana (botón o sistema) elimina la entrada mediante
  `on_window_closed`.
- **Misma conversación, sin duplicar estado**: el popup renderiza la entidad
  `Conversation` ya cargada por el Shell (transcript, streaming, aprobaciones,
  preguntas y composer reales). Mientras está abierto, el panel del workspace
  muestra un placeholder con **Show here** en lugar de dibujar la conversación
  en dos ventanas a la vez.
- **Trabajo cómodo**: redimensionable (mínimo 420×420, por defecto 600×680),
  movible arrastrando la cabecera, con título, proyecto, estado y tiempo en
  vivo, botón de stop, **abrir en el workspace** y **cerrar**.
- **Foco**: abrir el popup desde el dock es una acción del usuario y enfoca la
  ventana y el composer; `Shell::open_thread_popup(id, false, cx)` existe para
  aperturas automáticas y no roba el foco.
- Al abrirse se considera el hilo visto: no reaparece como «recién terminado»
  en el dock mientras su popup siga abierto.

## Movimiento

`dock/motion.rs` mueve cada valor con un muelle y `dock/shape.rs` convierte esos
valores en contornos. Cuerpo, cuello, panel y gotas se funden en una sola masa
que se calcula en la CPU: cobertura en una rejilla de 4 px, desenfoque y
contorno. Solo ocurre mientras algo se funde; en reposo se pinta el contorno
directo y no se piden frames. Con movimiento reducido todo llega a su sitio de
golpe y los bucles se quedan quietos.

## Ventana y foco

- `WindowKind::PopUp` transparente de 497×640, siempre del mismo tamaño y pegada
  al lado derecho del área de trabajo del monitor principal. Si la pantalla es
  más baja, se centra. `dock/window.rs` la coloca con `SetWindowPos`.
- **Solo lo dibujado recibe el puntero**: `SetWindowRgn` recorta la ventana al
  cuerpo, el panel y las tarjetas; lo demás pertenece a la app de detrás. Durante
  un movimiento, un arrastre o un menú cuenta la ventana entera.
- **No roba el foco**: `window_style::non_activating_popup` añade
  `WS_EX_NOACTIVATE`. Solo un chat o un menú piden el teclado, y al cerrarse lo
  devuelven a la ventana que lo tenía.
- `Shell::sync_dock` abre y cierra la ventana según `top_dock`. La vista lee un
  `Snapshot` plano fuera del dibujo, así que los tokens de otros chats no la
  repintan.
- **Linux, X11** (`dock/window.rs` y `platform/x11.rs`): la misma ventana, sin
  gestor de ventanas de por medio. El puntero se recorta con la extensión SHAPE;
  si el escritorio no tiene compositor, SHAPE recorta también lo que se ve, porque
  ahí una ventana transparente sale negra. El área de trabajo es la del monitor
  principal menos los paneles (`_NET_WORKAREA`).
- **Linux, Wayland**: no hay dock. Una app no puede colocar sus ventanas, y
  Settings no ofrece el ajuste (`platform::dock()`).
- **macOS** (`platform/macos.rs`): la misma ventana `PopUp` transparente, pegada
  al área de trabajo de la pantalla principal (sin barra de menús ni Dock). El
  puntero se recorta alternando `ignoresMouseEvents` de la ventana según cruce la
  región dibujada (los eventos de ratón no piden permiso); un arrastre conserva
  la ventana en la que empezó. El chat en ventana propia y el popup de hilo usan
  paneles flotantes nativos (`traffic_lights::floating_panel`).

## Bandeja de macOS

- Icono de plantilla monocroma (`native-code-menubar.png`) en la barra de menús
  con `NSStatusItem`, activado por **Menu bar icon** (independiente de **Keep
  running when the window closes**).
- Menú: Show/Hide Native Code, Quick Composer, hilos trabajando (abrir), Bots
  (abrir su chat), Quit Native Code. El tooltip dice cuántos hilos trabajan.
- Ocultar con la ventana en pantalla completa sale primero de pantalla completa
  para no dejar un hueco negro. El icono del Dock siempre recupera la ventana
  (incluso minimizada), con o sin icono en la barra de menús, porque en macOS
  cerrar la ventana no termina la app.
- Sin globo de «sigue en marcha» (`tray/macos.rs::balloon` es no-op): las
  notificaciones van por Notification Center.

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

## Bandeja de Linux

- Un `StatusNotifierItem` por D-Bus (`tray/linux.rs`), con el mismo menú y el
  mismo clic que en Windows. La dibuja el escritorio: KDE, Cinnamon, XFCE, MATE y
  las barras de sway la traen; GNOME necesita la extensión AppIndicator.
- **Sin bandeja no se oculta nada**: si ningún escritorio la recoge
  (`tray::available`), cerrar la ventana cierra la app aunque **Close to tray**
  esté activo. Si aparece más tarde, el icono se registra solo.
- En X11 la ventana se desmapea y se vuelve a mapear. En Wayland no hay forma de
  ocultarla, así que se minimiza.

## Ajustes

Settings → General → Advanced:

- **Dock** (`top_dock`): activa la ventana.
- **Hide the dock when idle** (`top_dock_autohide`).
- **Close to tray** y **Tray notices when a turn finishes**.

El orden de los Bots (`dock_bots`; sin valor, todos) y la altura
(`dock_offset`) se guardan al usarlos. `top_dock_collapsed` desaparece: un valor
guardado se ignora.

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

## Origen del diseño

La referencia es el agent dock de [OpenBot](https://openbot.run). Su repositorio
usa la licencia PolyForm Noncommercial 1.0.0, incompatible con la MIT de Native
Code, así que aquí no hay código traducido, imágenes ni textos suyos: la
geometría, la fusión y los distintivos están escritos para Native Code.

Diferencias conocidas:

- El contenido del panel aparece con un fundido. GPUI no escala ni desenfoca un
  subárbol, y la referencia hace las dos cosas.
- Las bolas de «trabajando» son degradados, no ilustraciones.
- No hay ajuste de lado, tamaño ni monitor, ni dictado en el compositor, ni
  canales. Native Code no los tiene o no hacían falta.

## Archivos

- `crates/native-code-gpui/src/shell/dock.rs` — datos y acciones del Shell,
  ciclo de vida de la ventana y fixture `--dock-fixture`.
- `shell/dock/view.rs` — estado, muelles, arrastre, shelf, ocultar y dibujo.
- `shell/dock/{chat,menu,seats}.rs` — panel, menús y asientos.
- `shell/dock/{motion,shape,paint,tokens,window}.rs` — movimiento, geometría,
  pintado, colores y ventana Win32.
- `shell/dock/tests.rs` — pruebas GPUI.
- `shell/thread_popup.rs` y `bots/floating.rs` — ventanas de hilo y de Bot.
- `window_style.rs`, `tray.rs` y `shell/tray_icon.rs` — estilo de popups y bandeja.
- `vendor/gpui-pre-windows` (parches en `scripts/gpui-fork/patches/`) —
  `WS_POPUP`, `MA_NOACTIVATE` y `WM_MOUSELEAVE`.

## Verificación

Ver [`VERIFICATION.md`](VERIFICATION.md). Las capturas son locales y no se
versionan.

## Notificaciones nativas en Linux

- `notifications/platform_linux.rs` usa `org.freedesktop.Notifications` por D-Bus
  con los mismos silencios, dedupe y límite que Windows. El clic abre el hilo o el
  chat del Bot, y el avatar viaja como imagen local.
- Si no hay servicio de notificaciones, `permission()` lo dice y Settings lo
  muestra; no hay ajuste del sistema que abrir porque cada escritorio tiene el suyo.
