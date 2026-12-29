# ADR 0008 — Host propio en Rust para máquinas remotas

- **Estado:** Aceptada
- **Fecha:** 2026-12-29
- **Decisores:** proyecto Native Code
- **Fase relacionada:** F4

## Contexto

Ajustes → Connections sabía conectar por SSH con un *host* remoto que este
repositorio no contenía: el bootstrap descargaba un paquete Node.js de los
releases del proyecto original. La fuente heredada en TypeScript dependía de
unos doscientos módulos de una aplicación web ya retirada y no compilaba.

El objetivo es que un Mac o un Linux sean una máquina más de Native Code: sus
sesiones, archivos, Git, navegador y escritorio, y Bots que viven allí y siguen
trabajando con el PC apagado.

## Decisión

1. **Un host nativo en Rust**, `crates/native-code-host`, que reutiliza
   `native-code-core` (transportes de los agentes, Git, archivos, Computer Use,
   navegador, web). La máquina remota no necesita Node.js.
2. **Un solo host para macOS y Linux.** Solo cambia el gestor del servicio:
   agente de launchd, servicio de usuario de systemd o, si no hay systemd
   utilizable, un proceso separado.
3. **El host solo escucha en `127.0.0.1`.** Se llega a él por un túnel SSH. SSH
   autentica la máquina y al usuario; un token propio autentica cada escritorio
   emparejado y se puede revocar por separado.
4. **El host es dueño de sus sesiones** y las guarda en su SQLite. El
   escritorio sincroniza por revisiones, así que perder la conexión no para ni
   duplica trabajo.
5. **Las acciones de la app se piden al escritorio.** Un Bot remoto que crea una
   tarea o pregunta algo deja una llamada en el host; el escritorio la recoge
   por el túnel y la ejecuta con los permisos que ese Bot ya tiene. El host no
   recibe claves, cuentas ni una copia de esas reglas. El Vault, los sandboxes,
   las imágenes y los MCP de la app siguen el mismo camino. La única excepción es
   el valor de un secreto que apruebas para un comando: viaja en esa llamada, se
   usa en ese comando y no se guarda.
6. **El dueño de la máquina decide.** Admitir Bots y usar el escritorio son dos
   permisos del host, ambos apagados al instalar.
7. **Los paquetes salen de los releases propios**, con SHA-256 y versión
   comprobados antes de ejecutar nada.
8. **Sin GitHub Actions; paquetes locales.** `scripts/package-host.sh` compila y
   empaqueta el host en macOS o Linux (con `--arch` para la otra arquitectura),
   que no se pueden compilar en Windows. Los cuatro paquetes (`darwin-x64`,
   `darwin-arm64`, `linux-x64` y `linux-arm64`) se juntan en una carpeta local
   (`dist/host` por defecto) y `npm run release` exige que estén todos,
   verifica su SHA-256 y los publica. `scripts/check-repo.mjs` rechaza cualquier
   workflow.

## Consecuencias

- **Positivas:** mismo código de agentes en local y en remoto; un binario de
  unos 10 MB sin dependencias; nada del proyecto original en la instalación.
- **Negativas:** una release necesita los cuatro paquetes del host compilados
  antes en equipos propios (un Mac Intel y un Linux x64, con la otra
  arquitectura cruzada) y copiados a `dist/host`. `npm run release` se detiene
  si falta alguno o si su SHA-256 no coincide.
- Los paquetes de macOS llevan firma ad hoc. No importa en la instalación por
  SSH, porque `curl` no marca la cuarentena; bajarlos con un navegador sí
  mostraría el aviso de Gatekeeper.
- La programación de hábitos y *heartbeats* sigue en el escritorio: con la app
  cerrada no empieza ninguno nuevo, aunque lo ya empezado termina.

## Alternativas consideradas

- **Recuperar el host en TypeScript:** exigía mantener Node.js en remoto y una
  segunda implementación de cada agente.
- **Ejecutar cada orden por SSH, sin host:** el trabajo moriría con la conexión.
- **Abrir un puerto en la red con TLS propio:** duplica lo que SSH ya resuelve y
  expone la máquina.
- **Compilación cruzada desde Windows:** el SDK de Apple no lo permite.
- **GitHub Actions para compilar el host:** contradecía el CI local del
  [ADR 0004](0004-ci-local-sin-actions.md) y los minutos de macOS se facturan
  aparte. El host se compila en los equipos propios.

## Referencias

- [`docs/REMOTE_ACCESS.md`](../REMOTE_ACCESS.md) — guía, protocolo y seguridad.
- [`docs/RELEASES.md`](../RELEASES.md) — paquetes en cada release.
