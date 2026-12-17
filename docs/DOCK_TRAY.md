# Dock superior y bandeja del sistema

El dock superior es una **ventana flotante independiente** de Native Code, no
un overlay dentro del workspace: aparece siempre encima de las demás ventanas
en la parte superior central de la pantalla y sigue visible cuando Native Code
se oculta a la bandeja o pierde el foco.

## Qué muestra

- **Hilos activos**: los mismos agentes vivos del sidebar (trabajo en curso,
  aprobaciones pendientes y recién terminados) con título, proyecto, actividad,
  tiempo transcurrido y acciones para abrir o parar cada hilo.
- **Bots**: avatar, nombre y estado de cada Bot; un clic selecciona el Bot del
  composer rápido y otro envío directo a su conversación sin abrir el workspace.
- **Modo píldora**: botón para colapsar/expandir; en píldora muestra resumen,
  avatares de los Bots y un clic para volver a abrir.
- **Tema**: respeta los tokens de la app (oscuro/claro), radio 18, borde con
  acento suave, sombra y glass coherente con popovers/PiP.

## Ventana y foco

- `WindowOptions`: `WindowKind::PopUp` (Win32 `WS_EX_TOOLWINDOW | WS_EX_TOPMOST`),
  `focus: false` (se muestra con `SW_SHOWNOACTIVATE`), `is_movable: true`,
  `window_background: Transparent`, `app_id: ai.esagra.nativecode.dock`.
- Se abre en la parte superior central del monitor primario (`visible_bounds`),
  se reposiciona/redimensiona según el contenido y se arrastra desde la
  cabecera con `window.start_window_move()`.
- `Shell::sync_top_dock` mantiene la ventana viva siempre que `top_dock` esté
  activo (y la elimina al desactivar la preferencia). Con `top_dock_autohide`,
  en reposo la ventana se encoge a una zona invisible en el borde superior
  central; al entrar el puntero se expande al dock real (tarjeta o píldora) y,
  al salir, vuelve a ocultarse tras 350 ms si no hay trabajo ni el composer
  tiene el foco. Así se puede abrir el dock y hablar con un Bot sin ocupar
  pantalla ni robar foco. El borde DWM del popup se desactiva con
  `DWMWA_BORDER_COLOR` para que la zona oculta y la píldora no muestren un
  marco alrededor de la ventana transparente.

## Bandeja de Windows

- Icono propio en el área de notificación (`NativeCode::Tray`) con
  `Shell_NotifyIconW`; tooltip con hilos/Bots activos.
- Menú contextual: hilos activos (abrir), Bots (abrir su chat), mostrar/ocultar
  Native Code y salir de verdad.
- Clic izquierdo: alterna mostrar/ocultar la ventana principal. Al ocultar se
  conservan hilos, terminales y procesos hijo; un aviso `NIF_INFO` explica que
  la app sigue viva.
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

## Archivos

- `crates/native-code-gpui/src/shell/top_dock.rs` — `TopDockView`, ventana
  flotante, acciones del Shell y fixture `--dock-fixture`.
- `crates/native-code-gpui/src/tray.rs` — icono/menú Win32 y comandos.
- `crates/native-code-gpui/src/shell/tray_icon.rs` — integración con Shell.
- `crates/native-code-gpui/src/settings/preferences.rs` y
  `settings/pages/general.rs` — preferencias y controles.

## Verificación

Ver [`VERIFICATION.md`](VERIFICATION.md) (sección «Dock superior y bandeja,
2026-12-17»). Captura: `docs/screenshots/dock-dark.png`.
