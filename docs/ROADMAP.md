# Hoja de ruta de Native Code

Plan de evolución de la base nativa (Rust + GPUI) desde la importación inicial
hasta una aplicación propia, estable y distribuible, y de ahí a la versión 1.0.
Las fases **F0–F6** ordenaron la construcción; el **camino a v1.0** ordena lo que
queda. Cada fase o hito tiene alcance, criterios de salida y riesgos, y se trabaja
en ramas cortas con PRs hacia `dev`.

> **Estado de partida (integración inicial).** `main` contiene la base nativa
> limpia de web/Tauri. La verificación real de esta base está en
> [`VERIFICATION.md`](VERIFICATION.md).

## Estrategia de plataformas

- **Windows 10/11 x64 es la referencia.** El desarrollo, la comprobación y el
  empaquetado se centran en Windows; es la plataforma con más verificación real.
- **Linux x86_64** tiene versión de escritorio desde el 29 de diciembre de 2026
  ([`INSTALL.md`](INSTALL.md#linux)). Se verifica en contenedores, no en un PC con
  escritorio y GPU reales.
- **macOS** (Intel x86_64 y Apple Silicon arm64, 12.3 o posterior) tiene versión
  de escritorio desde el 29 de diciembre de 2026
  ([`INSTALL.md`](INSTALL.md#macos)). Se probó en un Mac Intel; la ejecución en
  Apple Silicon, la firma Developer ID con notarización y la actualización real
  desde el feed siguen pendientes.
- **Móvil y host son complementarios.** `crates/mobile-link` conserva el
  transporte con la app móvil; `mobile/` sigue fuera del árbol público y sin
  adaptar. `native-code-host` es operativo en macOS y Linux desde el 29 de
  diciembre de 2026
  ([`ADR 0008`](adr/0008-host-propio-para-maquinas-remotas.md)).
- Todo lo que se desarrolla debe compilar y funcionar en los tres escritorios. Lo
  que no se pudo verificar en cada plataforma se declara en
  [`LIMITATIONS.md`](LIMITATIONS.md) y [`VERIFICATION.md`](VERIFICATION.md).

## Cómo se trabaja el roadmap

1. Cada fase se divide en PRs pequeños con prefijo de alcance
   (`feat/f0-…`, `fix/f0-…`, `docs/f0-…`) que se integran en `dev` con la
   plantilla normal.
2. Cuando una fase o un hito estable cumple sus criterios, se abre un PR de
   integración `dev → main` con la plantilla
   `.github/PULL_REQUEST_TEMPLATE/integration.md` y squash merge.
3. Tras integrar, se resincroniza `dev` con `main` (ver
   [`DEVELOPMENT.md`](DEVELOPMENT.md#flujo-de-ramas)).
4. No se mezclan fases en un mismo PR salvo dependencia justificada. Si una
   decisión cambia la arquitectura, se añade o actualiza un ADR en
   [`docs/adr/`](adr/).
5. Cada fase actualiza [`VERIFICATION.md`](VERIFICATION.md), `CHANGELOG.md` y la
   documentación afectada.

## Resumen

| Fase | Tema | Estado |
| --- | --- | --- |
| **F0** | Rebranding interno | Completada (2026-12-15, ADR 0007) |
| **F1** | Identidad visual y diseño | Completada (2026-12-15) |
| **F2** | Tooling del editor | Completada (2026-12-15) |
| **F3** | Fork GPUI gestionado | Completada (2026-12-15) |
| **F4** | Remoto, host, móvil y proveedores | En curso: host y remoto hechos; app móvil y verificación en vivo de proveedores, pendientes |
| **F5** | Releases y updater sin Tauri | Completada (2026-12-20); releases con feed firmado publicadas desde v0.9.0 |
| **F6** | Calidad, rendimiento y ports | En curso: ports de macOS y Linux hechos; verificación desigual |
| **Hito 0** | Confiar | En curso |
| **Hito 1** | Presencia | Planificado |
| **Hito 2** | Siempre encendido | Planificado |
| **Hito 3** | Diferencia | Planificado |

---

## F0–F3 — Base propia (completadas el 2026-12-15)

- **F0, rebranding interno.** Nomenclatura, corte limpio de datos y allowlist en
  el [`ADR 0007`](adr/0007-nomenclatura-y-datos-native-code.md).
- **F1, identidad visual.** Símbolo `N_`, logotipo claro/oscuro, iconos de Windows
  y tema por defecto en [`BRANDING.md`](BRANDING.md).
- **F2, tooling del editor.** Regeneración reproducible de los bundles del editor
  desde `scripts/editor-tools/` (`npm run editor:build` y `editor:check`).
- **F3, fork GPUI gestionado.** Inventario, parches, materializador y
  procedimiento de actualización en [`GPUI_FORK.md`](GPUI_FORK.md) y
  [`ADR 0006`](adr/0006-gestion-fork-gpui.md).

---

## F4 — Remoto, host, móvil y proveedores (en curso)

**Objetivo:** dejar operativas y propias las conexiones remotas y el enlace móvil,
y verificar los proveedores de agentes.

**Hecho:**

- `crates/native-code-host` (Rust) sustituye al host heredado, se instala por SSH
  desde los releases propios en macOS y Linux, y los Bots pueden vivir en esas
  máquinas ([`REMOTE_ACCESS.md`](REMOTE_ACCESS.md)).
- Selector de máquina remota en el composer y paridad de capacidades para los
  Bots remotos.

**Pendiente:**

1. Completar en un MacBook la
   [lista de comprobación](REMOTE_ACCESS.md#4-lista-de-comprobación-en-tu-macbook):
   agentes reales, navegador y Computer Use con los permisos concedidos.
2. Móvil: actualizar `mobile/` con la marca Native Code (app id, slug, scheme,
   permisos, textos) y revisar su README.
3. Ajustar la suite de tests móvil (sustituir la prueba que dependía del
   escritorio React eliminado por una prueba de protocolo o fixture).
4. Verificar el enlace con `crates/mobile-link` y el escritorio (Android desde
   Windows; iOS cuando haya un Mac). Si una plataforma no se puede probar,
   documentarlo como pendiente.
5. Pasada de verificación en vivo en Windows de los proveedores instalables,
   registrando fecha, versión y resultados en [`VERIFICATION.md`](VERIFICATION.md).
6. Documentar y acotar permisos, descubrimiento de modelos y limitaciones reales
   en [`LIMITATIONS.md`](LIMITATIONS.md).

**Criterios de salida:** ninguna URL ni descarga apunta al proyecto original; el
host se construye desde el repositorio; la app móvil compila al menos para la
plataforma que se pueda probar; matriz de proveedores verificada en vivo o con
limitaciones claras.

**Riesgos:** la app iOS no se compila en Windows.

---

## F5 — Releases y updater sin Tauri (completada; firma de código pendiente)

**Estado:** completada el 2026-12-20. Versión única en `package.json`, instalador
NSIS por usuario, portable, paquetes de Linux y macOS, feed `latest.json` firmado
con clave Ed25519/Minisign propia, updater nativo y `npm run release` (con
`--dry-run`); detalle en [`RELEASES.md`](RELEASES.md). La primera release con feed
firmado fue **v0.9.0** (2026-12-29) y la primera multiplataforma **v0.9.1**.

**Pendiente (se retoma en el Hito 0):** firma Authenticode real de Windows (hoy
el instalador sale sin firmar y SmartScreen avisa), firma Developer ID con
notarización de macOS (hoy ad-hoc: cada build cambia de identidad y macOS vuelve
a pedir permisos) y firma GPG de los paquetes de Linux. Los tres flujos están
implementados y probados con herramientas simuladas.

---

## F6 — Calidad, rendimiento y ports (en curso)

**Hecho:** `npm run check` como CI local; app de escritorio para macOS y Linux
(empaquetada desde el 29 de diciembre de 2026); rendimiento medido en Windows
(0,08–0,16 % de CPU en reposo, transcripts guardados por filas) en
[`PERFORMANCE.md`](PERFORMANCE.md); los tests de GPUI que fallaban desde hacía
tiempo y los flakes en paralelo están corregidos (rama
`feat/trust-quality-security-onboarding`); perfil release con LTO thin y una
unidad de código (ejecutable 131 122 176 B frente a 139 361 280 B de la v0.9.5,
−5,9 %; los paquetes del host remoto se compilan sin LTO).

**Pendiente:**

1. Arranque por debajo de 1,5 s de CPU: medido en release con LTO el 2027-01-01
   en 2,06–2,36 s con perfil ya usado y 3,92–4,09 s en la primera ejecución con
   onboarding; el CPU restante está en hilos de plataforma/GPU (DirectX/
   DirectWrite/GPUI) y en la animación de onboarding, no en los servicios de la
   app (ver [`PERFORMANCE.md`](PERFORMANCE.md#lto-y-arranque-en-release-2027-01-01-hito-0)).
2. Separar el shell del chat (ítems 17 y 18 del rendimiento).
3. Verificación real en macOS (Apple Silicon, notificaciones, atajo global) y en
   Linux (escritorio real con GPU, Wayland, KDE, GNOME).
4. Mantener al día [`LIMITATIONS.md`](LIMITATIONS.md) y
   [`VERIFICATION.md`](VERIFICATION.md).

**Criterios de salida:** `npm run check` en verde salvo pruebas `#[ignore]`
documentadas; ningún fallo de severidad alta sin issue o plan; rendimiento medido
en builds release.

---

## Camino a v1.0

El 31 de diciembre de 2026 se comparó Native Code con las tres apps de chat con
agentes más activas del momento (OpenMausBot, OpenBot y Rakazo). Native Code es el
único entorno de desarrollo de agentes (proyectos, worktrees, editor, terminal) y
el único nativo sin Electron, pero le faltan cuatro cosas que las otras dan por
sentadas: seguir funcionando con la app cerrada, móvil y canales de chat, voz y
una instalación firmada.

**Principio de ordenación:** primero confianza (que se instale y que lo anunciado
sea verdad), después la paridad con la categoría, y solo al final lo que nadie más
tiene. No se persigue la paridad función por función.

### Hito 0 — Confiar (v0.10)

**Objetivo:** que la app se instale sin avisos y que cada función publicada esté
probada de verdad.

| Elemento | Estado |
| --- | --- |
| Firma de código: Authenticode, Developer ID con notarización, GPG de Linux | Pendiente (requiere certificados del mantenedor) |
| Verificación en vivo, por plataforma, de lo ya construido (Telegram, conectores con cuentas reales, claves de búsqueda de pago, triggers de Composio, Instabox, micrófono real, Computer Use en macOS y X11) | Pendiente |
| Calidad: tests de GPUI que fallaban, flakes en paralelo, arranque y LTO | En curso: tests y flakes corregidos y LTO thin activo (ejecutable −5,9 %); arranque medido en 2,06–2,36 s (perfil usado) y 3,92–4,09 s (primera ejecución), objetivo <1,5 s no alcanzado |
| Guardar los transcripts por bloques | Hecho |
| Seguridad: las escrituras de conectores pasan por una tarjeta de aprobación; `backup.export` genera la passphrase y la guarda en el Vault; MCP y CLI identifican la sesión que llama al Inbox; export e import del Vault en la interfaz | Hecho (rama `feat/trust-quality-security-onboarding`); las tools MCP directas (GitHub, Google Workspace) no pasan por la tarjeta y `backup.restore` no lee solo la entrada del Vault |
| Onboarding: «describe tu Bot» con revisión previa y packs de equipo | Hecho (misma rama; 5 packs, sin comandos `bots.*` de app/CLI) |
| Documentación al día (este roadmap, limitaciones e inconsistencias) | Hecho (misma rama) |

**Criterios de salida:** instalador sin aviso en Windows y macOS; suite de GPUI
sin tests rodos; matriz de verificación en vivo por sistema operativo; arranque
por debajo de 1,5 s.

**Riesgos:** coste anual de los certificados; hardware para Apple Silicon y
Wayland; la velocidad de integración explica la deuda de verificación, así que el
ritmo de funciones nuevas baja hasta cuadrar lo existente.

### Hito 1 — Presencia (v0.11)

**Objetivo:** que los Bots lleguen al usuario donde esté.

- Cierre a bandeja, arranque con el inicio de sesión y recuperación de horarios
  perdidos: la ventana se cierra y los Bots siguen.
- Telegram probado en vivo, con notas de voz, imágenes y aprobaciones con botones.
- Discord y Slack como canales de chat (funcionan sin IP pública).
- Voz saliente local (TTS) y conversación hablada, reutilizando el dictado local.
- Documentos HTML de los Bots en Windows y Linux con el renderizador nativo.
- Aplicación compañera móvil que comparta `native-code-core`.

**Criterios de salida:** primer Bot en menos de tres minutos; Bots activos con la
ventana cerrada; bucle de voz sin red.

### Hito 2 — Siempre encendido (v0.12)

**Objetivo:** que los Bots sigan trabajando con el escritorio cerrado.

- Servicio sin ventana que ejecute el planificador, los bridges, los webhooks,
  Telegram, MCP, el CLI y la sincronización de correo (requiere ADR).
- Semántica de horarios: solapamientos, recuperación tras apagado y límite de
  duración.
- Relay propio para webhooks públicos, push y WhatsApp por la API oficial.
- El host remoto programa los hábitos del Bot que vive en él.
- Más proveedores de sandbox y `computer_*` dirigido a un sandbox.
- Backup automático a S3 o WebDAV.

**Criterios de salida:** webhook público sin configuración manual; horarios
recuperados tras un apagado.

**Riesgos:** es el cambio arquitectónico de mayor riesgo del plan; el core ya es
independiente de la UI y el host reutiliza esa separación.

### Hito 3 — Diferencia (v0.13 a v1.0)

**Objetivo:** lo que solo un entorno de desarrollo de agentes puede ofrecer.

- Bots que trabajan en el repositorio: revisión de PRs en el Inbox con diff, y
  tarea → worktree → propuesta con checkpoint.
- Capa de control 2.0: overrides de MCP por Bot e hilo, catálogo remoto de skills
  firmado y «aprender mirando».
- Encaminamiento automático en salas y plantilla de coordinador.
- Equipos portables en Markdown.
- Computer Use por Bot y en macOS y Linux, con aprobaciones para enviar, pagar o
  borrar.
- Transporte OpenAI-compatible con tools.
- Cadena de modelo de respaldo y presupuesto por Bot.
- Correo como canal de entrada y OAuth2 para Gmail y Outlook.

**Criterios de salida para la 1.0:** una PR revisada por un Bot de punta a punta;
los cuatro hitos cerrados y verificados en los tres escritorios.

---

## Dependencias entre fases e hitos

- **F4 → F5:** el release del host y el updater comparten firma y feed.
- **Hito 0 → resto:** sin firma y sin verificación, lo que venga después no se
  puede distribuir con confianza.
- **Cierre a bandeja (Hito 1) → servicio sin ventana (Hito 2):** el primero es la
  solución barata; el segundo depende de separar el shell del chat (F6).
- **Relay (Hito 2) → WhatsApp y push móvil:** la API oficial de WhatsApp exige
  una URL pública.
