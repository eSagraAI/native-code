# Fork gestionado de GPUI (`vendor/gpui-pre*`)

Documento de inventario y actualización del fork vendorizado de GPUI (F3,
2026-12-15). La política está en el
[`ADR 0006`](adr/0006-gestion-fork-gpui.md). `vendor/gpui-pre*` no es la fuente
de verdad de los cambios locales: los cambios locales viven como parches en
`scripts/gpui-fork/patches/` y el árbol de `vendor/` se materializa a partir de
ellos.

## Instantánea upstream fijada

No se vendoriza el repositorio monorepo de Zed directamente, sino los cinco
crates publicados `gpui-pre*` **0.3.9**, cuyo manifiesto declara la instantánea
`zed@93d745668805029476e6d7fbb19652116fed51de`:

| Crate upstream | Versión | SHA-256 del `.crate` |
| --- | --- | --- |
| `gpui-pre` | 0.3.9 | `34f61c1cfd36fc9c436af09308c963822ae27a45a84feb21a77ba5c9e051f1c0` |
| `gpui-pre-apple` | 0.3.9 | `b52f58893fe1a0836464428dfad2b5eaf42c9c303a9638f4c2aced5a69072a15` |
| `gpui-pre-linux` | 0.3.9 | `e28213c3fde6f13e91ba0b74b90cbaadec9373e36a031eda98561d31059870f3` |
| `gpui-pre-macos` | 0.3.9 | `c7c988b7e49775cc8542dbe48d5a10e073d8e898a023ef3ff3d24f33363e9863` |
| `gpui-pre-windows` | 0.3.9 | `513d4f0fc7d596d3bdef2a73a524ffb83dabc95bf484f2855a698e7f431290a9` |

Las URLs, versiones y hashes están en `scripts/gpui-fork/upstream.lock.json`.
Los hashes se verifican al descargar; si cambian, el materializador falla antes
de tocar el repositorio.

## Parches locales

Los parches completos están en `scripts/gpui-fork/patches/<crate>.patch`
(formato unificado, rutas `a/` y `b/` relativas a la raíz del crate). El
materializador además aplica dos políticas que no son parches de texto:

- elimina `Cargo.lock` y `examples/` de cada crate extraído (los ejemplos y sus
  assets no se distribuyen; se enlazan al snapshot de Zed en `README.md`);
- copia `examples/image/exif-orientation-rotate-180.jpg` a
  `tests/assets/exif-orientation-rotate-180.jpg` antes de borrar `examples/`
  para conservar el fixture de la prueba de orientación EXIF.

### `gpui-pre`

| Archivo | Cambio local | Motivo |
| --- | --- | --- |
| `Cargo.toml`, `Cargo.toml.orig` | Quita `scap`, vacía la feature `screen-capture` y elimina los `[[example]]` y `Cargo.lock` | Seguridad/licencia (`zed-scap` prohibido) y limpieza de ejemplos upstream. |
| `build.rs` | `compile_error!` si se activa `screen-capture` | Guarda de seguridad que impide compilar captura de pantalla. |
| `README.md`, `src/_accessibility.rs` | Enlaces a los ejemplos del snapshot de Zed en vez de rutas locales | Los ejemplos se omiten del vendor; documento actualizado. |
| `src/app.rs` | `clear_sprite_atlases`, `take_asset`, `notify_paint`/`notify_windows` | Control de memoria de atlases, eviction de imágenes y repintado sin relayout para animaciones. |
| `src/app/context.rs` | `Context::notify_paint` | API para invalidar solo pintura. |
| `src/window.rs` | `notify_paint`, `invalidate_view_paint`, `layout_views`, `take_layout_views`/`replace_layout_views`, `view_layout_dirty`, `set_content_zoom`/`content_zoom`, mapeo de eventos con zoom, `content_zoom` en `scale_factor`/viewport/IME, aviso de redraw reentrante | Zoom de interfaz completo (layout, pintura e IME) y optimización de frames de animación sin relayout. |
| `src/platform.rs`, `src/app/test_context.rs` | `SystemNotification::image: Option<PathBuf>` y sus literales en las pruebas | Permite que un toast muestre la imagen del remitente (avatar de un Bot). |
| `src/interactive.rs` | `PlatformInput::unzoomed(zoom)` | Invierte el zoom de coordenadas de puntero, rueda, pinch, touch y drop. |
| `src/platform.rs` | `Atlas::clear`, `Atlas::tiles`/`tile`, `clear()` en atlas de plataforma, zoom en `bounds_for_range`/`character_index_for_point`/IME, fixture EXIF movido a `tests/assets` | Diagnóstico/limpieza de atlases y coordenadas correctas con zoom. |
| `src/elements/div.rs` | `role_cursor()` para roles accesibles clicables | Cursor de mano en controles accesibles sin cursor explícito. |
| `src/elements/img.rs` | `ImageSource::evict(cx)` | Libera sprites GPU de una imagen al quitarla del asset system. |
| `src/elements/list.rs` | `WheelGlide` y scroll suave por notch de rueda (`wheel_glide_frame`) | Evita saltos bruscos de rueda; respeta trackpads y movimiento reducido. |
| `src/scene.rs` | `backdrop_blur_marker`/`backdrop_blur_sigma` | Marcador compartido por renderers para popovers con blur de fondo. |
| `src/svg_renderer.rs` | `parse_svg_without_images` (sin resolver file/URL/data, incluido SVG anidado); elimina 4 tests upstream que necesitan fuentes no incluidas | Parseo seguro de SVG generado/Mermaid y tests portables sin fixtures de fuentes. |
| `src/gpui.rs`, `src/frame_stats.rs` | Módulo `pub mod frame_stats` y contadores opt-in de frames/vistas | Diagnóstico de repintados y rendimiento; inactivo por defecto salvo `enable()`. |
| `src/window.rs` (`dispatch_event`) | `PlatformInput::MouseExited` actualiza `mouse_position` con la posición de salida | Evita que el hit-test y la reconciliación de hover del siguiente frame vuelvan a marcar como hovered el elemento que el puntero acaba de abandonar (auto-hide del dock en Windows). |
| `src/window/a11y.rs`, `src/element.rs`, `src/window.rs` | Un id de accesibilidad repetido, un foco sin registrar o un segundo foco se registran con `log::warn!` (una vez por id, con la ruta del elemento) en vez de `panic!` en builds con `debug_assertions`; `activate_a11y`/`repeated_element_ids` en `test-support` | Con un lector de pantalla o cualquier cliente UI Automation conectado, un id repetido cerraba la app entera. Lo cubren `gpui_fork_tests.rs` y el recorrido de Settings en `settings/layout_tests.rs`. |
| `src/app/async_context.rs`, `src/window.rs` | `AsyncApp::notify_window` para tamaño, posición, activación, visibilidad, hover, insets y botones de ventana: si la app ya se está actualizando, el aviso se ejecuta justo después y relee el estado; `TestAppContext::simulate_window_resize_during_update` | Win32 avisa de forma síncrona al mover, mostrar o activar una ventana; esos avisos se perdían con «RefCell already borrowed». |
| `src/window.rs` (`on_input`), `src/app/test_context.rs` | La entrada que llega mientras la app está prestada (un diálogo modal que bombea mensajes, un procedimiento de ventana anidado) se encola y se entrega en orden al liberar el `RefCell`; `TestAppContext::simulate_input_during_update` | Esos eventos se perdían con «RefCell already borrowed» y ensuciaban el log en cada diálogo nativo. |
| `src/text_system/line_layout.rs` | `frame_stats::count/add` en shaping | Métricas del coste de layout. |
| `src/view.rs` | Nombres de tipo de vista siempre disponibles para `frame_stats`; contadores de vistas renderizadas/reutilizadas | Diagnóstico de reutilización de vistas. |

### `gpui-pre-apple`

| Archivo | Cambio local | Motivo |
| --- | --- | --- |
| `src/gpui_apple.rs` | `pub mod metal_atlas` | Expone diagnósticos de memoria del atlas al host. |
| `src/metal_atlas.rs` | Contadores `AtlasMemory`/`atlas_memory()`, contabilidad de tiles/texturas y `clear()` | Diagnóstico y liberación de memoria GPU. |
| `src/metal_renderer.rs` | Source-over alpha, backdrop blur con `MPSImageGaussianBlur`, edge fades, text reveal, rounded clipping, compositing de fondos de proyecto y Haze, edge fades horizontales/laterales, text reveal, shadow clipping, `PresentStats`, logs de main-thread, presupuesto de buffers/instancias y reutilización de texturas | Paridad de composición con la UI nativa y rendimiento/estabilidad macOS. |
| `src/shaders.metal` | Shaders de backdrop blur/composición, shadow clipping, máscaras de grupo y gradientes | Implementación Metal de los efectos anteriores. |
| `src/text_system.rs` | Snap de pesos CoreText a múltiplos de 100 y caché acotada (512) de fuentes dimensionadas | Corrige selección de pesos variables y evita recomputar deltas por run. |
| `vendor/gpui/src/platform.rs` | Fixture EXIF apunta al fixture retenido en `gpui-pre/tests/assets` | Los ejemplos upstream no están en el vendor. |

### `gpui-pre-linux`

| Archivo | Cambio local | Motivo |
| --- | --- | --- |
| `Cargo.toml`, `Cargo.toml.orig` | Quita `zed-scap`/`scap`, `package.metadata.cargo-shear` y `scap?/x11`; deja `screen-capture = ["gpui/screen-capture"]` | Seguridad/licencia. |
| `src/linux/x11/window.rs` | `map_requested` y escritura de `_NET_WM_STATE` como propiedad antes de `MapWindow` | EWMH: una ventana aún no mapeada debe declarar su estado inicial como propiedad. |

### `gpui-pre-macos`

| Archivo | Cambio local | Motivo |
| --- | --- | --- |
| `Cargo.toml` | Permite `deprecated` para `cocoa` en el crate vendorizado | Las dependencias path no aplican el cap de lints de crates.io; mantiene build limpio. |
| `src/display_link.rs` | `CVDisplayLinkIsRunning`, `is_running()`, `display_id()` y reinicio real del link si CoreVideo lo paró | Recupera ventanas sin frames tras eventos de sistema. |
| `src/window.rs` | `FrameTicks`/`FrameDemand`, suscripción y reinicio de display link, `recover_unshown_frames`/nudge de ventana, yield durante live resize, `DropProbe`, logs de main thread, trabajo diferido de cierre | Corrige ventanas que dejan de repintar tras un drop/resize y reduce bloqueos de `nextDrawable`; incluye utilidades de diagnóstico. |

### `gpui-pre-windows`

| Archivo | Cambio local | Motivo |
| --- | --- | --- |
| `Cargo.toml`, `Cargo.toml.orig` | Quita `zed-scap`/`scap`, metadata `cargo-shear` y dependencia opcional | Seguridad/licencia. |
| `build.rs` | Registra los shaders `backdrop_blur` y `backdrop_composite` | Compila los HLSL nuevos para los popovers translúcidos. |
| `src/directx_renderer.rs` | `BackdropBlur`, `BackdropScratch`, `blur_backdrop`, `draw_quads_over_backdrops`, texturas perezosas con caducidad | Paridad con el backdrop blur de Metal; mantiene el render target y las texturas bajo control. |
| `src/events.rs` | `WM_MOUSEACTIVATE` devuelve `MA_NOACTIVATE` para ventanas con `WS_EX_NOACTIVATE`; `WM_MOUSELEAVE` emite `PlatformInput::MouseExited` con la posición real del cursor fuera de la ventana | Permite overlays que no roban foco al hacer clic (dock) y que `on_hover(false)` funcione al salir del dock en Windows. |
| `src/window.rs` | `WindowKind::PopUp` usa `WS_POPUP` (y `WS_THICKFRAME` si redimensionable); `resize` usa `SWP_NOACTIVATE` y `SWP_NOZORDER`; `activate()` pide el foreground sin `SetActiveWindow` previo y solo usa el fallback de Alt si falla | Elimina el marco negro de los popups transparentes y evita que redimensionar el dock/streams robe foco o reordene la ventana. |
| `src/platform.rs` | `ExplorerApartment`/`ExplorerItem`, `open_target_in_explorer` con COM en hilo de trabajo, normalización de rutas Git y tres pruebas | `Reveal` en Explorer desde workers seguros, con manejo correcto de apartamentos COM. |
| `src/system_notifications.rs` | `<image placement="appLogoOverride">` cuando la notificación trae `image`, `file_uri` (URI `file:` a partir de una ruta absoluta: ASCII especial escapado, Unicode literal) y dos pruebas | Avatar del Bot en el toast; una app sin paquete solo puede referenciar ficheros locales, y Windows resuelve rutas Unicode sin codificar. |
| `src/shaders.hlsl` | `BackdropParams`, `backdrop_blur_*` y `backdrop_composite_*` | Shaders HLSL del blur/composición con bordes redondeados. |

### Estado de los parches

Todos los parches anteriores están cubiertos por pruebas o por la verificación
manual de Windows; no se retiró ninguno en F3. Los comentarios «Modified by
Monocode» se conservan como atribución del origen de los cambios (allowlist del
[`ADR 0007`](adr/0007-nomenclatura-y-datos-native-code.md), punto 5). No se
introducen dependencias nuevas en el vendor: `zed-scap` sigue eliminado.

## Comandos

Todos los comandos se ejecutan desde la raíz del repositorio:

```sh
# Comprobación offline (sin red), integrada en `npm run check`
npm run gpui:check

# Descarga los crates fijados, verifica SHA-256, aplica parches y compara
# el resultado con vendor/gpui-pre* (necesita red; no toca el repositorio)
node scripts/gpui-fork/sync.mjs verify

# Materializar una instantánea limpia / con parches en un directorio temporal
node scripts/gpui-fork/sync.mjs extract build/gpui-upstream
node scripts/gpui-fork/sync.mjs materialize build/gpui-next
```

`npm run gpui:check` usa `scripts/gpui-fork/local.lock.json` (hashes de los
parches y de los 194 archivos de `vendor/`) y falla si alguien edita `vendor/`
sin actualizar parches/manifiesto. `sync.mjs verify` es la comprobación fuerte:
reconstruye el fork desde cero y exige coincidencia byte a byte (normalizando
CRLF/LF) con el árbol versionado.

## Procedimiento de actualización

1. **Revisar el upstream:** descargar la nueva versión de los cinco crates
   `gpui-pre*` desde crates.io, comprobar su procedencia y anotar versión,
   `zed_rev`, URL y SHA-256 en `scripts/gpui-fork/upstream.lock.json`.
2. **Extraer la base limpia:**

   ```sh
   node scripts/gpui-fork/sync.mjs extract build/gpui-upstream
   ```

3. **Intentar aplicar los parches actuales:**

   ```sh
   node scripts/gpui-fork/sync.mjs materialize build/gpui-next
   ```

   Si un parche falla, resolver el conflicto en `build/gpui-next/<crate>` (o
   aplicar con `git -C build/gpui-next/<crate> apply --reject <patch>`) y dejar
   el resultado revisado; `vendor/` no se toca hasta terminar.
4. **Llevar el resultado revisado a `vendor/`**, manteniendo las políticas de
   ejemplo/Cargo.lock/EXIF descritas arriba, y regenerar parches y manifiesto:

   ```sh
   node scripts/gpui-fork/sync.mjs export build/gpui-upstream
   npm run gpui:check
   node scripts/gpui-fork/sync.mjs verify
   ```

5. **Verificar seguridad y build completo:**

   ```sh
   npm run check
   ```

   Deben pasar `dependency_guard.rs` (rechaza `zed-scap`) y la prueba de
   `vendor/gpui-pre/build.rs` incluida en `scripts/native-dependencies.test.mjs`.
6. **Prueba manual de Windows** (objetivo activo): arrancar la app con datos
   aislados y comprobar (a) escritura/atajos y IME en el composer, (b)
   portapapeles, (c) título de ventana/controles, (d) escalado/zoom de la
   interfaz y (e) renderizado de popovers translúcidos, bordes redondeados,
   scroll suave y transiciones. Registrar el resultado en
   [`VERIFICATION.md`](VERIFICATION.md).

## Guardas de seguridad y licencias

- `crates/native-code-gpui/dependency_guard.rs` rechaza `zed-scap` en cualquier
  forma; se ejecuta en cada build de la app.
- `vendor/gpui-pre/build.rs` falla con `compile_error!` si se activa la feature
  `screen-capture`; `scripts/native-dependencies.test.mjs` lo prueba con
  `rustc`.
- Los crates conservan `LICENSE-APACHE` (Apache-2.0) y `NOTICE`/`docs/licenses`
  conservan la atribución a Zed Industries; los parches locales se documentan
  aquí sin ocultar su origen.
