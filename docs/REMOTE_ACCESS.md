# Conexiones remotas y enlace móvil

Native Code tiene dos vías de acceso complementarias al escritorio:

1. **Conexiones remotas por SSH** hacia una máquina remota donde corre un
   proceso *host* (`host/` en el proyecto original).
2. **Enlace móvil** entre el escritorio y la app Expo/React Native
   (`mobile/`), usando el protocolo y cifrado de `crates/mobile-link`.

> **Estado actual (base inicial, foco Windows).** Ninguna de las dos vías está
> verificada de extremo a extremo en esta base. El cliente SSH del motor y
> `crates/mobile-link` se conservan y compilan; la fuente de `host/` y la app
> `mobile/` se recuperaron del upstream para no perderlas, pero tienen deuda
> pendiente que se aborda en la fase **F4** de [`ROADMAP.md`](ROADMAP.md).

## 1. Conexiones remotas (SSH + host)

### Qué hay en el repositorio

- `crates/native-code-core/src/remote/`: cliente SSH, detección de plataforma
  remota, bootstrap, túnel de puertos, protocolo y almacén de máquinas
  (`remote-machines.json` en el directorio de datos).
- `crates/native-code-gpui/` y `crates/native-code-core/src/store/remote*`: UI y
  persistencia de conexiones remotas heredadas.
- `host/`: instantánea completa del host remoto original en TypeScript/Node.js
  (`cli.ts`, `server.ts`, `engine.ts`, `store.ts`, `providers.ts`, `service.ts`,
  `bootstrap`, pruebas `*.test.ts`, empaquetado `build.mjs`/`package.mjs`).

### Estado real del host

`host/` **no es compilable de forma autónoma todavía**:

- Importa alrededor de doscientos módulos TypeScript de la antigua aplicación
  web (`../src/integrations/harness/...`, `../src/features/connections/...`,
  `../src/features/sessions/...`, `../src/platform/...`, etc.), que se retiraron
  al crear la base nativa. Sin esos módulos, `tsc`/esbuild no resuelven las
  importaciones.
- Los scripts `host:build`, `host:package`, `host` y `test:host` del
  `package.json` original no están en la raíz de Native Code, y las
  dependencias npm de herramientas (`typescript`, `esbuild`, `vitest`,
  `@types/node`) no están instaladas en la raíz (que es libre de dependencias).
- `host/build.mjs` y `host/package.mjs` asumen la raíz del repositorio y leen la
  versión del `package.json` raíz.
- El motor de escritorio todavía **descarga el host de los releases del proyecto
  original**: `crates/native-code-core/src/remote/ssh.rs` construye una URL
  `https://github.com/hardbeat920/monocode/releases/download/v{version}/...`.
  Eso no es aceptable para una instalación propia y debe sustituirse en F4.
- El bootstrap y los comandos esperan rutas y nombres heredados
  (`~/.monocode-host`, `monocode-host`, `monocode-host.mjs`, servicio
  `monocode-host.service`, tarea/ACL de Windows, etc.).
- `scripts/test-remote-ssh.py`, la prueba de integración con un `sshd`
  desechable, no se recuperó en la limpieza inicial; hay que adaptarla y
  devolverla en F4.

Detalles del snapshot y de sus dependencias en
[`host/README.md`](../host/README.md).

### Qué habría que hacer (F4)

La decisión está planificada en F4 y debe quedar en un ADR:

- **Opción A — host TypeScript autónomo**: extraer a un paquete propio los
  módulos compartidos que necesita `host/` (protocolo, *harness* de
  proveedores, modelos), añadir su `package.json`/`tsconfig`/lockfile,
  reincorporar los scripts de build/empaquetado y las pruebas. Mantiene Node en
  la máquina remota, pero no en el escritorio.
- **Opción B — reescribir el host en Rust**: elimina Node también en remoto y
  reutiliza tipos/protocolo del motor, a cambio de más trabajo inicial.

En cualquiera de las dos:

1. Publicar el host desde infraestructura propia (releases de Native Code o
   instalación firmada), con verificación de integridad; eliminar la URL
   heredada de `ssh.rs`.
2. Aplicar los nombres de F0 a rutas, binarios y servicios, con plan de
   migración para instalaciones existentes.
3. Adaptar `scripts/test-remote-ssh.py` y ejecutar en Windows la prueba de túnel
   loopback (`remote::ssh::tests::loopback_transport_preserves_host_and_reconnects`,
   marcada para requerir variables `NATIVE_CODE_TEST_*`).
4. Verificar el flujo completo (emparejar, conectar, reconectar, revocar,
   desinstalar) y documentarlo.

## 2. Enlace móvil (`crates/mobile-link` + `mobile/`)

### Qué hay en el repositorio

- `crates/mobile-link/`: biblioteca Rust del protocolo de enlace (QUIC y TLS
  1.3 mutuo), transporte, *transcript* y FFI para iOS/Android. Es dependencia de
  `native-code-core` y forma parte del workspace Cargo.
- `mobile/`: app Expo/React Native (~Expo 57, React Native 0.86) con su propio
  `package.json`, `package-lock.json`, `app.json`, rutas en `src/app/`, pruebas
  en `tests/` y módulo nativo local `modules/monocode-link`.
- `mobile/scripts/build-native-link.mjs`: compila `crates/mobile-link` para iOS
  (Xcode) y Android (NDK) y copia las librerías al módulo Expo.
- En el escritorio: ajustes y UI de acceso móvil en `crates/native-code-gpui/` y
  `crates/native-code-core/`.

### Estado real y deuda

- La app móvil **no se compila ni se prueba** en el `npm run check` raíz; es un
  proyecto npm independiente. En Windows no se puede compilar iOS (requiere
  Xcode 27.1+ y SDK de iOS según el README original); Android requiere Android
  Studio, emulador/dispositivo, NDK y Rust.
- Identificadores y textos heredados en `mobile/app.json` y código:
  `name`/`slug` `monocode-mobile`, `owner: hardbeat920`, bundle identifier
  `com.hardbeat920.monocode-mobile`, scheme `monocode`, nombre visible
  `Monocode`, permisos y textos en inglés. Se actualizarán en F4 (el README
  original se conserva en inglés con una nota de estado en español).
- El `MonocodeLink.podspec` apunta a `https://github.com/hardbeat920/monocode.git`
  como `source`; hay que cambiarlo al repositorio propio en F4.
- `mobile/vitest.config.ts` incluye `../tests/mobile/**/*.test.ts`, pero esa
  carpeta se retiró con las pruebas web; la única prueba que había
  (`tests/mobile/watchFrames.test.ts`) importaba modelos del escritorio React
  eliminados. La suite móvil necesita un ajuste en F4.
- `mobile/scripts/generate-native-transcript-assets.mjs` usa Playwright
  resolviéndolo desde el `package.json` raíz (`../package.json`), que ya no
  tiene dependencias; es un script de generación de assets, no de runtime.
- Funciones descritas por el README original (emparejamiento con código de un
  solo uso de 15 minutos, claves privadas en llavero del SO/SecureStore,
  NAT-PMP/UPnP, puerto UDP **38416**, refresco de workspace, chat, cambios Git,
  cuentas de proveedor): todo eso está **sin verificar en esta base**. El
  escritorio debe seguir encendido y accesible en red para el móvil.

### Qué habría que hacer (F4)

1. Renombrar identificadores, copy y configuración; actualizar `podspec`,
   permisos y URLs.
2. Ajustar la suite de tests móvil y verificar que compila la app en la
   plataforma disponible (Android desde Windows; iOS queda para un Mac).
3. Probar el emparejamiento y el flujo básico contra el escritorio Windows;
   documentar lo que no se haya podido probar (por ejemplo, iOS).
4. Revisar la seguridad del protocolo y del almacenamiento de claves con una
   pasada específica y actualizar esta guía.

## 3. Seguridad y datos

- No guardes claves privadas, códigos de emparejamiento ni credenciales de
  firma en el repositorio. Respeta [`SECURITY.md`](../SECURITY.md).
- Las builds locales de escritorio no activan el *updater* ni servicios de
  Native Code; las conexiones remotas y el host descargan código de terceros si
  se usan hoy (URL heredada del upstream), por lo que **no deben considerarse
  listas para producción** hasta completar F4.
- Los nombres de archivos y rutas de datos remotos (`remote-machines.json`,
  `~/.monocode-host`, etc.) son heredados; su renombrado y migración se
  abordarán en F4.

## 4. Referencias

- [`ROADMAP.md`](ROADMAP.md) — F4 y criterios de aceptación.
- [`host/README.md`](../host/README.md) — estado del snapshot del host.
- [`mobile/README.md`](../mobile/README.md) — guía original de la app móvil
  (inglés, con nota de estado en español).
- [`ARCHITECTURE.md`](ARCHITECTURE.md) — ubicación de los módulos.
- [`LIMITATIONS.md`](LIMITATIONS.md) y [`VERIFICATION.md`](VERIFICATION.md) —
  qué está probado y qué no.
