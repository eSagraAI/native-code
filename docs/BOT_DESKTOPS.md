# Dónde trabaja cada Bot

Cada Bot tiene un lugar de trabajo: el sitio donde ocurren sus acciones de
pantalla. Se elige en **Bot → Settings → Where \<Bot\> works** y el valor por
defecto para todos está en **Settings → Bot desktops**.

| Opción | Qué usa el Bot |
| --- | --- |
| **Automatic** (por defecto) | Navegador integrado para la web y un escritorio Linux en Docker para apps. Este PC solo si el Bot lo tiene permitido. |
| **Private desktop** | Un contenedor propio: `native-code-bot-<id>`. |
| **Shared desktop** | Un contenedor para todos: `native-code-shared-vm`. Un Bot maneja la pantalla cada vez. |
| **This PC** | Computer Use sobre el Windows del usuario ([`COMPUTER_USE.md`](COMPUTER_USE.md)). |
| **Cloud sandbox** | Solo las herramientas `sandbox_*` ([`SANDBOXES.md`](SANDBOXES.md)). |
| **Browser** | Solo el navegador integrado ([`BROWSER.md`](BROWSER.md)). |
| **Off** | Sin navegador, escritorio ni sandbox. Sigue pudiendo chatear y trabajar con archivos. |

El Bot usa siempre las mismas herramientas `computer_*`. Native Code decide a
qué pantalla van; el modelo no elige contenedores ni puertos.

## Política

`desktops/place.rs::plan` es una función pura: recibe la elección del Bot, el
valor global, las capacidades, si hay alguien delante y el estado de Docker, y
devuelve qué herramientas existen y una lista ordenada de destinos.

- **La necesidad se ve en la herramienta, no en el texto.** `browser_*` es web,
  `computer_*` es escritorio y `sandbox_*` es nube. No se buscan palabras clave
  en el mensaje. Un turno que solo conversa no arranca nada.
- **Automatic** prueba el escritorio privado y después el compartido. Si ya hay
  tantos privados encendidos como permite el límite (`max_private`, 3 por
  defecto), va directo al compartido y lo explica en la nota `PRIVATE_FULL`.
  El tercer destino es este PC, y solo existe con el permiso del Bot. Las
  herramientas `sandbox_*` aparecen si hay un proveedor conectado.
- **Fallback fiable sin caché vieja.** Antes de elegir destino, el router
  refresca el estado de Docker si la última lectura tiene más de 20 s o no
  existe; una lectura obsoleta se trata como `Unknown` (no como «Docker caído»)
  para no elegir este PC por error ni saltarse el límite de privados.
- **Mensajes cuando falta algo.** Si Docker no está disponible y el Bot no puede
  usar este PC, la nota `HOST_NOT_ALLOWED` (o `HOST_DISABLED` si Computer Use
  global está apagado) dice qué ajuste falta; no se concede el PC. En turnos
  desatendidos con `allowHost` pero sin `hostUnattended`, la nota `HOST_UNATTENDED`
  explica por qué no se usa este PC.
- **Una elección explícita no se cambia sola.** Si se eligió Docker y Docker
  está apagado, la primera llamada explica qué hacer. No salta a este PC.
- Cuando Automatic usa otro destino, la respuesta de la herramienta dice cuál y
  por qué (`Working on this PC.` + el motivo de Docker). Las notas de política
  que no explican el destino elegido no se añaden al éxito de un escritorio
  Docker.

### Permisos sobre este PC

Este PC nunca es un valor por defecto global: un `host` guardado como valor
global se lee como `automatic`. Hay dos permisos por Bot, ambos desactivados:

1. **Use this PC when no desktop is available** (`allowHost`): Automatic puede
   terminar en este PC. Elegir **This PC** equivale a darlo.
2. **Also when nobody is there** (`hostUnattended`): también en turnos sin nadie
   delante.

Un turno está **atendido** solo si responde a un mensaje que el usuario escribió
en el chat del propio Bot. Heartbeats, hábitos, automatizaciones, webhooks,
mensajes de otras apps por Inbox, delegaciones, rooms y los hilos que abre un
Bot son desatendidos. Un mensaje desatendido no se une a un turno atendido en
marcha, porque heredaría sus permisos.

Además hace falta que Computer Use esté activado, y sus reglas siguen igual:
segundo plano por defecto y sin primer plano salvo que el usuario lo permita.
Las plantillas de Bots no exportan ni el lugar ni estos permisos.

> **Cambio respecto a 0.8.0.** Antes, activar Computer Use daba este PC a todos
> los Bots. Ahora cada Bot lo necesita permitido. Los hilos normales del usuario
> no cambian. Los rosters antiguos se leen sin migración: sin campo
> `workplace`, el Bot hereda el valor global y no toca este PC.

### Un Bot en otra máquina

Usa primero la pantalla de su máquina, si ambos permisos lo admiten. Si no, su
escritorio Docker de aquí. Este PC exige **Use this computer's screen when you
are here** en **Runs on**, que viene apagado y no hereda los permisos de esta
sección; en trabajo desatendido nunca se ofrece.

### Capacidades

`Capability::Desktop` (`desktop`, "Bot desktops") se suma al modelo de
[`COMPUTER_USE.md`](COMPUTER_USE.md) con override por Bot y valor global
activado. No aparece en el menú de un hilo, porque solo los Bots tienen
escritorio. `computer` sigue siendo solo global: es el interruptor de este PC, y
el permiso por Bot vive en `workplace`.

## La imagen

`native-code-cua:<driver>-<hash>`; el hash cubre el Dockerfile y los scripts, así
que cualquier cambio produce otra etiqueta. No se descarga sola: hay que pulsar
**Download** en Settings o ejecutar `native-code bot-desktop build`.

| Pieza | Elección |
| --- | --- |
| Base | `trycua/xfce-cua`, fijada por digest: Xfce, TigerVNC, noVNC y supervisord ya integrados (MIT) |
| Driver | Cua Driver 0.87.0 para Linux, el mismo que Computer Use, verificado por SHA-256 (x86_64 y arm64) |
| Añadidos | `nc-driver.sh` (sesión MCP por Bot con `--legacy-mcp`), `nc-handoff.sh` (cambio de Bot) y `nc-health.sh` (healthcheck) |

Se partió de una imagen ya mantenida en vez de montar Xfce, VNC y supervisord
desde Debian: son menos piezas propias que actualizar, y el digest la hace igual
de reproducible. El contexto está en
[`crates/native-code-core/src/desktops/image/`](../crates/native-code-core/src/desktops/image).
Para construirla a mano:

```sh
cd crates/native-code-core/src/desktops/image
docker build -t native-code-cua:manual \
  --build-arg DRIVER_VERSION=0.87.0 \
  --build-arg DRIVER_SHA256_AMD64=cfa4e0088dd8d75933021a1335cbec99a426407a6001dcbfb1a716ba798eab64 \
  --build-arg DRIVER_SHA256_ARM64=dd5edb532a7ce8b3697eb6ae3f4f3ef4cb17d09e2d13910e73fe57e2cb2ac409 .
```

La app solo usa la etiqueta que calcula ella; la manual sirve para probar
cambios. Ocupa unos 2 GB.

## Los contenedores

- **Límites**: 2 CPU y 3 GB por defecto, 2048 procesos, `no-new-privileges` y
  todas las capabilities fuera salvo `SETUID` y `SETGID`, que el init necesita
  para pasar al usuario de escritorio.
- **Red**: el visor se publica solo en `127.0.0.1`, en un puerto libre y con una
  contraseña aleatoria por contenedor.
- **Datos**: `/home/cua` es un volumen (`<contenedor>-home`) con el perfil del
  navegador y las sesiones. `/workspace` es una carpeta normal de este equipo,
  bajo `<datos>/desktops/`, y sobrevive aunque se borre el escritorio.
- **Vida**: arranca con la primera llamada que lo necesita (o con
  `desktop_start`), se para tras 15 minutos sin uso, con `desktop_stop` o al
  cerrar la app. Política `on-failure:3`. `desktop_stop` y `desktop_restart`
  solo paran/reinician el contenedor: conservan el volumen `/home/cua` y la
  carpeta `/workspace/<bot>`.
- **Cambios**: si cambian la imagen o los límites, el contenedor se recrea en el
  siguiente arranque, cuando nadie lo usa. Los datos se conservan.
- **Propiedad**: cada contenedor lleva etiquetas con el directorio de datos que
  lo creó. Native Code no lista, para ni borra ningún otro, aunque coincida el
  nombre.

### Escritorio compartido

La pantalla se reparte con una cola justa. Una llamada espera hasta 40 s y
después devuelve quién la tiene y el puesto en la cola; repetirla conserva el
puesto. El turno se libera al terminar, con `desktop_release`, tras 45 s sin uso
o a los 5 minutos si alguien espera. `desktop_stop` y `desktop_restart` se
niegan mientras haya otra sesión conectada o alguien en la cola, e indican
quién (por ejemplo `ADA on the shared desktop`).

Al cambiar de Bot se cierran las apps que abrió el anterior
(`nc-handoff.sh`). Si no se pueden cerrar, el siguiente no recibe la pantalla.
Cada Bot tiene su carpeta (`/workspace/<bot>`) y su propio `HOME`, por lo que los
perfiles del navegador no se mezclan. `desktop_exec` no necesita la pantalla y
funciona mientras otro Bot la usa.

La misma cola ordena dos chats del mismo Bot sobre su escritorio privado.

## Herramientas

Además de `computer_*`, un turno con escritorio recibe:

- `desktop_status`: dónde está, qué carpeta comparte, estado de energía, último
  uso, cola, límites (inactividad y privados), entrada permitida y por qué está
  parado. No arranca nada.
- `desktop_start`: arranca o confirma el destino que corresponde a este turno
  según su `Workplace`/política, con el mismo fallback que una llamada de
  escritorio (en Automatic: privado → compartido → este PC solo si está
  permitido). Es idempotente y nunca arranca ni toca este PC.
- `desktop_stop`: para el contenedor del turno sin borrar datos. En el
  escritorio compartido solo si ninguna otra sesión/Bot lo está usando; si está
  ocupado devuelve un error claro con el nombre de quien lo usa y no mata
  trabajo. En turnos con este PC se niega y nunca apaga el PC.
- `desktop_restart`: reinicia el escritorio del turno conservando datos y las
  mismas reglas de propiedad/cola que `desktop_stop`; al terminar reconecta el
  driver del turno. Nunca reinicia este PC.
- `desktop_exec {command, timeout?}`: bash dentro del escritorio.
- `desktop_release`: suelta la pantalla.

Las tres herramientas de energía se auditan (`desktop_start`, `desktop_stop`,
`desktop_restart`) con destino, resultado y si el turno era desatendido, sin
argumentos ni texto. En un turno que acaba usando este PC (Computer Use),
`desktop_stop` y `desktop_restart` fallan con un mensaje explícito y
`desktop_start` informa de que no hay nada que arrancar; ninguna llama a Docker
ni a Computer Use sobre el PC.

En X11 el driver hace en segundo plano los clics sobre elementos y la escritura
en campos. Las teclas, los atajos, el desplazamiento y el puntero necesitan
primer plano **dentro del escritorio del Bot**. **Full keyboard and mouse** (Settings → Bot
desktops) lo permite. Está desactivado por defecto porque se pidió no habilitar
`foreground` sin consentimiento; nunca afecta a la pantalla del usuario.

## Interfaz

- **Tarjeta del Bot**: siete opciones con su estado, descripción, avisos de lo
  que falta, imagen en vivo y botones para abrir, reiniciar, parar o arrancar.
- **Cabecera del chat**: un icono con el lugar y un punto mientras el escritorio
  está encendido. Lleva a la tarjeta.
- **Lista de Bots**: un icono junto al nombre mientras tiene un escritorio
  encendido, o mientras tiene la pantalla compartida.
- **PiP**: el mismo de Computer Use, con la pantalla del escritorio y un botón
  para abrirlo.
- **Settings → Bot desktops**: Docker, imagen, valor por defecto, límites, lista
  de escritorios y actividad reciente. Los de Bots borrados se quedan en la
  lista; no se eliminan solos.

**Open** abre noVNC en el navegador del usuario, para mirar o tomar el control.
La contraseña va en el fragmento de la URL, que el navegador no envía al
servidor.

## CLI

```text
native-code bot-desktop status [--json]
native-code bot-desktop build
native-code bot-desktop start <bot-id>|shared
native-code bot-desktop stop|restart <nombre>
native-code bot-desktop remove <nombre> --yes
```

Habla con Docker directamente y funciona con la app cerrada. Dentro de un turno,
las herramientas `desktop_*` también están en `native-code computer …`.

Variables de entorno: `NATIVE_CODE_DOCKER_PATH` apunta a otro `docker`;
`NATIVE_CODE_DOCKER_PREFIX` cambia el prefijo de los contenedores en una
instancia aislada de desarrollo.

## Auditoría

`<datos>/desktops/audit.jsonl` guarda cada acción: hora, Bot, sesión, destino,
herramienta, resultado y si era un turno desatendido. Incluye `desktop_exec`,
`desktop_start`, `desktop_stop` y `desktop_restart` (también los rechazos, por
ejemplo intentar apagar en un turno con este PC). No guarda el texto escrito,
los comandos ni los argumentos. Rota a los 2 MB y las últimas entradas se ven
en Settings.

## Problemas con Docker

| Estado | Qué hacer |
| --- | --- |
| Docker missing | Instalar Docker Desktop, o el motor en Linux. |
| Docker is off | Arrancar Docker Desktop o el servicio. |
| Docker is slow | El motor no respondió en 25 s. Suele estar arrancando. |
| Docker problem | Contenedores Windows en vez de Linux, o usuario fuera del grupo `docker`. |
| Needs download | Pulsar **Download**. |

## Límites conocidos

- **El aislamiento del escritorio compartido es cooperativo.** Todos los Bots
  usan el mismo usuario Linux; con `desktop_exec` uno puede leer la carpeta de
  otro. Para separarlos de verdad, usar escritorios privados.
- **El contenedor tiene red.** Puede salir a Internet y llegar a servicios de
  este equipo por `host.docker.internal`.
- **El Bot conserva sus herramientas de siempre.** Este ajuste gobierna las
  pantallas. La terminal y los archivos del proveedor siguen en este PC, según
  los permisos del Bot.
- **Firefox avisa de protección reducida** dentro del contenedor: sin espacios de
  nombres de usuario no puede usar todo su sandbox. El límite es el contenedor.
- **Instabox**: su API crea, arranca y comparte el escritorio gráfico de un
  sandbox, y eso es lo que ofrece `sandbox_desktop`. No publica clics ni teclado
  por REST, solo por su propio MCP dentro de la máquina, así que `computer_*` no
  se dirige allí.
- **"Este PC" es solo Windows x64**, igual que Computer Use. El backend Docker
  detecta el motor en Windows, macOS y Linux, pero solo se ha probado en Windows
  con Docker Desktop.

## Pruebas

```sh
# Docker simulado: política, cola, nombres, permisos, limpieza y CLI
cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core \
  --profile native-dev --lib desktops::
# Docker real, con contenedores native-code-test-* que se borran al acabar.
# Construye la imagen del driver fijado si falta y cubre también
# desktop_start / desktop_stop / desktop_restart y el rechazo en compartido ocupado.
cargo test --manifest-path crates/native-code-gpui/Cargo.toml -p native-code-core \
  --profile native-dev --lib desktops::real -- --ignored --nocapture
```
