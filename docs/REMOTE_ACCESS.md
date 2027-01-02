# Conexiones remotas y enlace móvil

Native Code llega a otros equipos por dos vías:

1. **Máquinas remotas**: un Mac, un Linux o un Windows con *Native Code Host*.
   En macOS y Linux la app lo instala y usa por SSH; en Windows se descarga el
   paquete del host y se empareja por el relay. Sus sesiones, archivos y Git se
   manejan desde aquí y los Bots pueden vivir allí.
2. **Enlace móvil** entre el escritorio y la app Expo/React Native heredada
   (no incluida en este repositorio), con el protocolo de `crates/mobile-link`.

## Add a machine

Guía para añadir un MacBook, un Linux o un Windows y crear un Bot que viva en
él.

### 1. Prepara el equipo

**En un Mac** (macOS 12 o posterior, Intel o Apple Silicon):

1. Abre **Ajustes del Sistema → General → Compartir** (*System Settings →
   General → Sharing*), activa **Sesión remota** (*Remote Login*) y permite tu
   usuario.
2. Deja la sesión iniciada en el escritorio del Mac: el host es un agente de tu
   sesión. Mientras un agente trabaja, el host evita el reposo por inactividad;
   cerrar la tapa sí duerme el Mac.

**En un Linux** (glibc 2.28 o posterior, x64 o arm64; por ejemplo Debian 10,
Ubuntu 20.04 o RHEL 8 en adelante; Alpine no vale):

1. Instala y arranca un servidor SSH, por ejemplo
   `sudo apt install openssh-server`. Hacen falta también `tar`, y `curl` o
   `wget`.
2. Sirven un PC, un servidor o un contenedor con `sshd` y una carpeta personal
   persistente. Con systemd, el host arranca con la máquina. Sin él, por ejemplo
   en un contenedor, funciona como proceso separado y hay que volver a pulsar
   **Reconnect** después de cada reinicio.

**En Windows** (Windows 10/11 x64):

1. Descarga `native-code-host-windows-x64.zip` de la release de la misma
   versión que la app (o compílalo con `scripts/package-host-windows.ps1`),
   comprueba su `.sha256` y descomprímelo en una carpeta tuya, por ejemplo
   `%USERPROFILE%\.native-code-host`.
2. Ejecuta `native-code-host.exe service install` (opcional
   `--port PUERTO`). Arranca el host ahora y lo registra en
   `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` para que arranque con
   cada inicio de sesión, sin permisos de administrador. `service status`,
   `service restart` y `service uninstall` lo gestionan.
3. Empareja el equipo por el relay (pasos abajo): **Settings → Connections →
   Add machine → Connect through the relay**, pega la clave pública de
   `native-code-host.exe relay key`, copia el comando `relay enroll` que muestra
   la app y ejecútalo en Windows. Después reinicia el servicio:
   `native-code-host.exe service restart`.

**En todos:** instala allí al menos un agente (Claude Code, Codex…) e inicia su
sesión. Native Code no copia cuentas ni claves de este PC. Git es necesario para
los proyectos, y Chrome, Edge, Brave o Chromium para el navegador de los Bots.

**Red:** los dos equipos en la misma red local, o en una privada como Tailscale.
La prueba es sencilla: si `ssh usuario@equipo` funciona en una terminal de este
PC, funcionará en Native Code. No hay que abrir ningún puerto más.

### 2. Añádelo

En macOS y Linux se añade por SSH; un host Windows se empareja por el relay
(ver **Por el relay** más abajo).

1. **Settings → Connections → Add machine → Connect over SSH.**
2. **SSH target**: `usuario@equipo`, una IP o un alias de `~/.ssh/config`. El
   nombre, el puerto y la clave privada son opcionales; sin ellos se usan tu
   configuración y tu agente SSH.
3. La primera vez se muestra la huella del equipo. Compruébala en él con
   `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` antes de aceptarla.
   Después se piden la contraseña, la frase de la clave o el segundo factor si
   hacen falta. Nada de eso se guarda.
4. Native Code detecta el sistema, descarga el host de la release de su misma
   versión, comprueba su SHA-256, lo instala en `~/.native-code-host`, arranca
   el servicio y empareja este PC.

La máquina aparece como **Connected** con su sistema, la versión del host y sus
agentes. Desde su menú se puede reconectar, actualizar o reparar, desconectar y
quitar.

**Alternativa sin SSH desde la app.** Si ya tienes el host y un túnel o un proxy
HTTPS propio, ejecuta allí `~/.native-code-host/bin/native-code-host pair --name
"Mi PC"` (en Windows, `native-code-host.exe pair --name "Mi PC"`) y usa
**Connect by URL** con la URL y el código. El código vale una vez y caduca a
los 10 minutos. Solo se aceptan `https://` o `http://127.0.0.1`.

**Por el relay (sin abrir puertos ni VPN).** Si el host ya está instalado en la
máquina remota y quieres llegar a ella desde cualquier red (es la vía del host
Windows, que no tiene instalación automática por SSH):

1. En la máquina remota ejecuta `~/.native-code-host/bin/native-code-host relay
   key` en macOS/Linux o `native-code-host.exe relay key` en Windows (o
   `native-code-host relay key` si está en el `PATH`). Imprime la clave pública
   del host; no muestra ninguna clave privada.
2. En este PC, con sesión iniciada en **Settings → Account**, ve a
   **Settings → Connections → Add machine → Connect through the relay**. Pon un
   nombre (opcional) y la clave pública que acabas de ver; pulsa **Register**.
3. La app registra la máquina en el relay y muestra **una sola vez** el comando
   `native-code-host relay enroll --id <uuid> --token <token>` (en Windows,
   `native-code-host.exe relay enroll …`). Cópialo con **Copy command** y
   ejecútalo en la máquina remota. El token no se vuelve a mostrar.
4. Arranca o reinicia el host allí (`native-code-host serve`, o reinicia su
   servicio: `native-code-host service restart`; en Windows,
   `native-code-host.exe service restart`). Si hay `relay.json`, `serve` se
   conecta al relay automáticamente; `serve --relay` lo fuerza y `serve
   --no-relay` lo desactiva.
5. La máquina aparece en **Relay machines** con su estado online/offline y, en
   **Connections**, como máquina emparejada. La primera llamada
   (`environment.describe`) fija el `environmentId` del host; a partir de ahí
   todo el RPC viaja cifrado de extremo a extremo con la clave pública fijada.
6. Para quitarla: en **Relay machines → Remove** (revoca el token en el relay y
   borra la copia local) o en la máquina, **Remove → Remove from relay**. Para
   desvincular solo esa máquina sin tocar el relay: `native-code-host relay
   unlink` en el host.

El host mantiene el servidor local (`127.0.0.1`) y el relay a la vez; SSH,
Tailscale y **Connect by URL** siguen funcionando igual. `native-code-host relay
status` muestra el estado sin secretos. Si revocas el dispositivo del relay en
el host (`devices revoke`), el host deja de conectar hasta que vuelvas a
emparejar la máquina. El relay por defecto es `https://relay.nativecode.zeryn.pro`;
se puede cambiar con `NATIVE_CODE_RELAY_URL` o `relay enroll --url`.

### 3. Da permiso a los Bots

En los detalles de la máquina hay dos permisos, ambos apagados al principio:

- **Let Bots live and work here**: los Bots asignados pueden usar allí shell,
  archivos, Git, web y navegador con tu usuario.
- **Allow Computer Use**: los Bots a los que además se lo permitas uno a uno
  pueden ver la pantalla y usar ratón, teclado y apps.

Para Computer Use en un Mac:

1. Pulsa **Install driver**. El host descarga Cua Driver 0.87.0 y verifica su
   SHA-256.
2. Pulsa **Ask on the Mac** y, delante del Mac, activa **CuaDriver** en
   **Ajustes del Sistema → Privacidad y seguridad → Accesibilidad** y en
   **Grabación de pantalla**. macOS no permite conceder esto a distancia.
3. Pulsa **Check again** hasta ver **Ready**.

### 4. Crea el Bot

1. En el perfil de un Bot nuevo o existente, **Runs on** → elige la máquina.
2. Su carpeta es `~/Native Code/Bots/<id>/workspace`. Para que trabaje en otras,
   abre la carpeta como proyecto de esa máquina y asígnasela en **Projects**.
3. Si quieres que use el escritorio, activa **See and control its desktop**, y
   **Also when nobody is there** si también debe hacerlo en hábitos,
   *heartbeats* o encargos de otros Bots.
4. Pruébalo: «Ejecuta `uname -a` y dime en qué carpeta estás», «Abre
   example.com y dime el título», «Abre Calculadora y suma 2 y 2».

5. Si vas a dejar que use la pantalla de **este PC**, activa **Use this
   computer's screen when you are here**. Viene apagado y solo vale mientras
   hablas con él.

### 5. Abre un thread tuyo en la máquina

No hace falta un Bot. En un thread nuevo, el selector **Environment** del
composer (junto a Access) lista este PC, las máquinas con su estado y, si los
usas, los sandboxes:

1. Elige la máquina y una carpeta que ya hayas abierto en ella, o **Choose a
   folder…** para buscarla. Con teclado: flechas, `→` para entrar y `Enter`.
2. El thread sigue en la misma pestaña, con lo que hubieras escrito y adjuntado.
   Si el agente elegido no está instalado allí, se cambia por uno que sí.
3. El selector enseña el nombre de la máquina, y avisa si pierde la conexión.

Reglas:

- Solo se mueve un thread **vacío**. Después del primer mensaje se queda donde
  empezó; el menú lo dice y para trabajar en otro sitio se abre uno nuevo.
- Máquina y sandbox se excluyen: un thread remoto no se enlaza a un sandbox.
- Una máquina apagada, desconectada o sin agentes aparece, pero no se puede
  elegir. Con un host antiguo se puede, con el aviso de actualizarlo.
- **Let Bots live and work here** no se exige a tus threads: ese permiso limita
  a los Bots, y el thread lo abres tú con el acceso que ya diste a este PC al
  emparejarlo. A cambio, un thread tuyo no tiene Computer Use remoto.
- La máquina de un Bot se elige en su perfil, no aquí.

### 6. Quítalo

- **Disconnect** cierra el túnel. Lo que corre allí sigue.
- **Remove** revoca el acceso de este PC y lo quita de la lista. Si la máquina
  no responde se avisa y no se quita a ciegas; el acceso se puede retirar allí
  con `native-code-host devices` y `native-code-host devices revoke ID`.
- Para desinstalar el host, en la máquina (macOS o Linux):

  ```sh
  ~/.native-code-host/bin/native-code-host service uninstall
  rm -rf ~/.native-code-host
  ```

  En Windows (PowerShell):

  ```powershell
  native-code-host.exe service uninstall
  Remove-Item -Recurse -Force "$env:USERPROFILE\.native-code-host"
  ```

  Borra también sus conversaciones. Las carpetas de `~/Native Code/Bots` se
  conservan; bórralas aparte si ya no las quieres. En un Mac, retira CuaDriver
  de Privacidad y seguridad si lo activaste.

## 1. Cómo funciona

La decisión y sus alternativas están en el
[ADR 0008](adr/0008-host-propio-para-maquinas-remotas.md).

| Pieza | Dónde |
| --- | --- |
| Host (macOS, Linux y Windows) | `crates/native-code-host` |
| Cliente SSH, túnel, instalación y almacén de máquinas | `crates/native-code-core/src/remote.rs` y `remote/` |
| Sesiones remotas y puentes en el escritorio | `crates/native-code-gpui/src/runtime/remote.rs` y `remote/bridge.rs` |
| Dónde corre cada Bot | `crates/native-code-core/src/bot/machine.rs`, `crates/native-code-gpui/src/bots/machine.rs` |
| Página Connections | `crates/native-code-gpui/src/settings/pages/connections.rs` |

```text
Windows                                 Mac, Linux o Windows
Native Code ── túnel SSH/relay ─► 127.0.0.1:3774  native-code-host
   │  POST /rpc con token                     ├─ sesiones en host.db
   │                                          ├─ agentes (Claude Code, Codex…)
   ◄── llamadas a la app (puentes) ───────────┴─ shell, Git, navegador, Cua Driver
```

### Protocolo

- `POST /pair {code}` cambia un código de un solo uso por un token.
- `POST /rpc` recibe `{version, environmentId, method, params}` con
  `Authorization: Bearer`. El `environmentId` identifica la instalación: si
  cambia, el escritorio se niega a seguir.
- Los métodos cubren entorno, proyectos, modelos, sesiones, adjuntos, Git,
  procesos, Bots, permisos, auditoría, Computer Use y revocación. La lista está
  en `crates/native-code-host/src/rpc.rs`.
- `sessions.sync` devuelve solo lo cambiado desde la última revisión; lo grande
  llega por partes.
- Cada orden lleva un identificador. Repetirla tras un corte no la ejecuta dos
  veces.

### Con el PC apagado

Las sesiones pertenecen al host, así que un turno empezado sigue sin el PC, y al
volver se sincroniza. Un mensaje escrito sin conexión espera en este PC y se
entrega una sola vez. Si el host se reinicia a mitad de un turno, ese turno se
marca como interrumpido; no se repite solo.

### Qué puede usar un Bot en una máquina

| | |
| --- | --- |
| En la máquina | Shell, archivos, Git, procesos, web, navegador (con Chrome, Edge, Brave o Chromium) y Computer Use con los dos permisos. |
| En este PC, por el puente | Acciones de la app con las mismas reglas que el Bot tiene aquí, preguntas, tarjetas, To-dos, artefactos, correo, integraciones, Vault, sandboxes en la nube, imágenes, los servidores MCP de la app y su escritorio Docker. |
| Con un permiso más | La pantalla de este PC: **Use this computer's screen when you are here**, Computer Use activo aquí y alguien hablando con el Bot. |
| No disponible | Operator y orquestación, las skills y las instrucciones globales de este PC, y las claves de búsqueda web configuradas aquí: la web y el navegador son los de la máquina. |

Lo que va por el puente necesita la app abierta y conectada. Sin ella el Bot
recibe un error claro y sigue con lo demás. Las capacidades (Browser, Computer
Use, Vault, sandboxes…) se resuelven aquí, igual que para un Bot local. Tus
threads remotos usan los mismos servicios, salvo los de escritorio.

| Servicio | Qué se queda aquí | Qué viaja a la máquina |
| --- | --- | --- |
| Vault | La bóveda, la búsqueda y la tarjeta donde apruebas, que dice en qué máquina se usará | El valor aprobado, solo al ejecutar `vault_exec`: el host lo pone en una variable o un archivo temporal, borra el valor de la salida y no lo guarda ni lo da al agente |
| Sandboxes | Las claves de los proveedores y las llamadas a su API | Resultados y archivos: `localPath` se lee y escribe en la máquina, dentro de la carpeta de trabajo, sin sobrescribir y hasta 8 MiB |
| Imágenes | Las claves y la generación | La imagen de partida que envía el Bot y las generadas, con su SHA-256 comprobado |
| MCP de la app | Los servidores, sus claves y sus procesos, que corren en este PC | Las listas de herramientas y los resultados. Un servidor de archivos ve los de este PC, no los de la máquina |
| Escritorio | El contenedor Docker del Bot o, con permiso, este PC | Capturas y texto de la ventana |

Cambiar **Runs on** conserva la identidad, el alma, la memoria y los hábitos.
Las conversaciones se quedan donde ocurrieron y vuelven si el Bot regresa; al
continuar un hilo en otro sitio recibe un resumen de lo anterior.

### Límites conocidos

- Los hábitos, *heartbeats* y automatizaciones se programan en este PC: con la
  app cerrada no empieza ninguno nuevo. Uno que ya corría termina en la máquina,
  aunque aquí conste como interrumpido.
- Con la máquina sin conexión no se ve su conversación guardada.
- Si dejas una máquina sin conexión cuyo chat no se había abierto en esta
  sesión, el Bot llega al nuevo sitio sin resumen.
- Al agotar el límite de uso de un agente, el mensaje falla; no se reanuda solo.
- El panel **Work** de un Bot no muestra documentos de chats remotos.
- Computer Use en Linux no se ofrece por esta vía. Para eso está el
  [escritorio Docker del Bot](BOT_DESKTOPS.md).
- La instalación automática por SSH (**Add machine → Connect over SSH**) solo
  existe para macOS y Linux. Un host Windows se descarga de la release y se
  empareja por el relay (**Connect through the relay**) o por URL; la app no
  instala ni actualiza sola un host Windows. `service` en Windows usa el inicio
  de sesión del usuario (`HKCU\...\Run`), no un servicio del sistema: el host
  arranca al iniciar sesión.
- Vault, sandboxes, imágenes, MCP y escritorio necesitan un host de esta versión
  o posterior. Con uno anterior el Bot sigue con lo de siempre y la app pide
  actualizarlo.
- Las aprobaciones del Vault valen para la conversación abierta: al cerrarla,
  moverla o reiniciar la app hay que aprobar otra vez.
- Un servidor MCP que necesite archivos o programas de la máquina debe
  configurarse allí, en el propio agente.

### Datos y servicio en la máquina

Todo está en `~/.native-code-host` en macOS y Linux (carpeta 0700, archivos
0600) o en `%USERPROFILE%\.native-code-host` en Windows (hereda la ACL del
perfil del usuario): `host.db`, `attachments/`, `host.log` y
`runtime/<versión>/`; en macOS y Linux también `bin/native-code-host`, que
apunta a la versión activa.

- **macOS**: agente `~/Library/LaunchAgents/ai.esagra.native-code-host.plist`.
- **Linux**: `~/.config/systemd/user/native-code-host.service` con
  `loginctl enable-linger`. Si no se puede activar, la app lo avisa y muestra la
  orden que hay que ejecutar.
- **Windows**: valor `Native Code Host` en
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` con
  `"<ruta>\native-code-host.exe" serve --port <puerto>`, creado por
  `service install` sin permisos de administrador. El host arranca al iniciar
  sesión y `serve` conecta el relay automáticamente si existe `relay.json`.

Si existía el host heredado (`~/.monocode-host`), la instalación detiene su
servicio y el nuevo añade sus proyectos la primera vez. Las conversaciones
antiguas se quedan en sus archivos: esa carpeta no se toca ni se borra.

```text
native-code-host pair [--name NOMBRE] [--json]
native-code-host connection-info
native-code-host service install|status|restart|uninstall
native-code-host devices [revoke ID]
native-code-host allow|deny bots|computer
native-code-host audit [N]
native-code-host --version
```

### Compilar y probar sin una release

`scripts/package-host.sh` compila y empaqueta en un Mac o un Linux. Con
`--arch arm64` o `--arch x64` compila la otra arquitectura: en un Mac Intel
`darwin-arm64` tras `rustup target add aarch64-apple-darwin`; en Linux x64
`linux-arm64` tras `rustup target add aarch64-unknown-linux-gnu` e instalar
`gcc-aarch64-linux-gnu` y `g++-aarch64-linux-gnu` (en un contenedor
`ubuntu:20.04` tarda unos 3 min y el binario pide glibc 2.30+: Ubuntu 20.04+,
Debian 11+ o RHEL 9+). En macOS el host se compila con
`MACOSX_DEPLOYMENT_TARGET=12.3`, el mismo mínimo que la app. Para que el
paquete x64 arranque en cualquier
distribución de Linux, compílalo en un contenedor con glibc 2.28 (p. ej.
`almalinux:8`); si necesitas glibc 2.28 en arm64, usa `almalinux:8` con
`--platform linux/arm64` (emulado con qemu, mucho más lento). En Windows x64,
`powershell -ExecutionPolicy Bypass -File scripts/package-host-windows.ps1 --out
dist/host` compila en release sin LTO con el mismo perfil que `package-host.sh`,
comprueba `--version` y deja `native-code-host-windows-x64.zip` (con
`native-code-host.exe`, `LICENSE`, `NOTICE` y
`docs/licenses/LICENSE-CUA-DRIVER-MIT`) y su `.sha256`. En Windows también se
pueden hacer los paquetes de Linux en un contenedor Linux con Docker Desktop
(no hace falta toolchain de Windows). No hay CI en la nube: los cinco paquetes
(`darwin-x64`, `darwin-arm64`, `linux-x64`, `linux-arm64` y `windows-x64`) se
compilan en tus equipos y `npm run release` los toma de `dist/host` (o
`--host-packages`), comprueba que están todos y verifica su SHA-256 antes de
publicar (ver [`RELEASES.md`](RELEASES.md)).

Para que la app instale el host por SSH en vez de descargarlo de la release
(macOS/Linux), ábrela con la carpeta de los paquetes:

```powershell
$env:NATIVE_CODE_HOST_PACKAGE_DIR = 'C:\ruta\a\dist\host'
```

El paquete viaja entonces por la propia conexión SSH y se comprueba igual. Las
pruebas del host son `cargo test --manifest-path crates/native-code-gpui/Cargo.toml
-p native-code-host`; `tests/ssh.rs` se salta en Windows si no defines
`NATIVE_CODE_TEST_SSH_TARGET`, y `scripts/test-host-ssh.sh` añade máquinas Linux
reales por SSH en contenedores (con systemd, con systemd sin servicios de usuario
y sin systemd).

## 2. Enlace móvil (`crates/mobile-link`)

### Qué hay en el repositorio

- `crates/mobile-link/`: biblioteca Rust del protocolo de enlace (QUIC y TLS
  1.3 mutuo), transporte, *transcript* y FFI para iOS/Android. Es dependencia de
  `native-code-core` y forma parte del workspace Cargo.
- La app Expo/React Native (`mobile/`) se ha excluido del árbol público
  (`.gitignore`) porque aún no está adaptada ni verificada; se recuperará en F4.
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

## 3. Seguridad

- **SSH**: se usa el `ssh` del sistema con verificación de la clave del equipo
  siempre activa. No se reenvían ni el agente SSH ni X11. Las contraseñas se
  piden en la app y no se guardan.
- **Instalación**: solo desde los releases de `eSagraAI/native-code` por HTTPS.
  Antes de ejecutar nada se comprueban el SHA-256 y la versión. El SHA-256 viaja
  en la misma release: protege de descargas dañadas, no de una cuenta de GitHub
  comprometida.
- **Host**: escucha solo en `127.0.0.1` y rechaza peticiones de páginas web. Los
  códigos de emparejamiento valen una vez, caducan a los 10 minutos y tienen
  límite de intentos. Guarda solo el SHA-256 de códigos y tokens.
- **Este PC**: el token de cada máquina está en `remote-machines.json`, en la
  carpeta de datos privada de la app. No aparece en listados, registros ni
  copias visibles.
- **Bots**: hacen falta el permiso de la máquina y el del Bot. Los agentes corren
  con tu usuario de allí y no están aislados del resto de tu cuenta: los
  permisos limitan las herramientas que ofrece Native Code, no lo que un shell
  puede leer. Usa una cuenta aparte del sistema si quieres esa barrera.
- **Puente**: solo un turno en marcha puede llamar, por la conexión autenticada
  de su dispositivo, y solo a los servicios que este PC ofreció a ese turno. Hay
  topes de tiempo, de llamadas a la vez y de 12 MiB por mensaje.
- **Vault desde una máquina**: un agente no puede pedir el valor de un secreto.
  El host lo recibe con un permiso que aprobaste en esa conversación y para un
  comando. Aun así, ese comando ve el secreto, y un equipo comprometido también
  podría verlo en ese momento: aprueba solo para máquinas de confianza.
- **Registro**: `native-code-host audit` muestra emparejamientos, revocaciones,
  cambios de permisos y cada uso de Computer Use y del Vault, sin el contenido.
- Lo que llega de una máquina remota se trata como no fiable: sus respuestas se
  validan y nunca amplían los permisos de un Bot.

## 4. Lista de comprobación en tu MacBook

- [ ] Sesión remota activada y `ssh usuario@mac` funciona desde Windows.
- [ ] **Add machine → Connect over SSH**: la huella coincide con la del Mac y la
      máquina queda en **Connected** con su versión de macOS.
- [ ] En los detalles aparecen los agentes instalados e iniciados en el Mac.
- [ ] **Disconnect** y **Reconnect**. Reinicia el Mac, inicia sesión y comprueba
      que vuelve sin reinstalar nada.
- [ ] Permite Bots, crea uno con **Runs on: tu Mac** y pídele `uname -a`, crear
      un archivo y un `git status` en un proyecto asignado.
- [ ] Encárgale algo de varios minutos, cierra Native Code, vuelve a abrirlo:
      debe estar el resultado, una sola vez.
- [ ] Pídele un To-do y una pregunta: aparecen en Windows.
- [ ] Con Chrome en el Mac, pídele el título de una web.
- [ ] Activa Computer Use, instala el driver, concede Accesibilidad y Grabación
      de pantalla y pídele que use Calculadora.
- [ ] En un thread nuevo, **Environment → tu Mac → Choose a folder…**: el
      selector enseña el Mac, el borrador sigue ahí y `pwd` responde desde él.
- [ ] Pide al Bot que use un secreto del Vault en un comando: la tarjeta nombra
      el Mac y la salida no enseña el valor.
- [ ] Pídele una imagen, una herramienta de un MCP de la app y, si tienes
      proveedor, subir un archivo a un sandbox.
- [ ] Desactiva Computer Use: el Bot deja de poder usar la pantalla.
- [ ] Devuelve el Bot a **This computer** y otra vez al Mac: sus chats siguen.
- [ ] **Remove → Revoke and remove**, y `native-code-host devices` en el Mac ya no
      muestra este PC.

## 5. Referencias

- [`adr/0008-host-propio-para-maquinas-remotas.md`](adr/0008-host-propio-para-maquinas-remotas.md)
- [`BOTS.md`](BOTS.md) y [`COMPUTER_USE.md`](COMPUTER_USE.md)
- [`RELEASES.md`](RELEASES.md) — paquetes del host en cada release.
- [`ROADMAP.md`](ROADMAP.md) — F4 y lo que queda del enlace móvil.
- [`ATTRIBUTION.md`](ATTRIBUTION.md) — procedencia y componentes excluidos.
- [`VERIFICATION.md`](VERIFICATION.md) — qué está probado y qué no.
