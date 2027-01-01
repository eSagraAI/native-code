<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/branding/native-code-wordmark-inverse.svg">
    <img src="assets/branding/native-code-wordmark.svg" alt="Native Code" width="380">
  </picture>
</p>

<div align="center">
  <a href="https://cdn.jsdelivr.net/gh/eSagraAI/native-code@main/assets/video/native-code-launch.mp4">
    <img src="assets/video/native-code-launch-poster.jpg" alt="Vídeo de lanzamiento de Native Code (43 s)" width="800">
  </a>
  <br>
  <a href="https://cdn.jsdelivr.net/gh/eSagraAI/native-code@main/assets/video/native-code-launch.mp4"><strong>▶ Ver el vídeo de lanzamiento (43 s)</strong></a>
</div>

**Español** · [English](README.en.md) · [Português (Brasil)](README.pt-BR.md) · [简体中文](README.zh-CN.md)

**Web:** [nativecode.zeryn.pro](https://nativecode.zeryn.pro) · **Proyectos hermanos:** [MemoriuM](https://memorium.zeryn.pro) (memoria para agentes CLI) · [AgentVault](https://agentvault.zeryn.pro) (bóveda de secretos para agentes)

# Native Code

**Un ADE enfocado en bots, completamente nativo.** Agentes residentes con
identidad, historial y memoria trabajan por ti entre proyectos, con correo y
vault cifrado integrados. Interfaz GPUI, lógica Rust: sin webview de app, sin
React, sin Node.js en tiempo de ejecución (los documentos HTML generados se
renderizan en un `WKWebView` aislado solo en macOS).

**Windows 10/11 x64** es la plataforma principal. Hay versión de escritorio para
**Linux x86_64** ([instalar](docs/INSTALL.md#linux)) y para **macOS** Intel y
Apple Silicon ([compilar y empaquetar](docs/INSTALL.md#macos)); sus límites
están en [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md).

## Descarga

**[⬇ Descargar la última release](https://github.com/eSagraAI/native-code/releases/latest)**
— instalador NSIS por usuario (`NativeCode_*_x64-setup.exe`), sin administrador.
La app se actualiza sola con un feed firmado. El instalador aún no lleva firma
Authenticode, así que Windows puede mostrar un aviso de SmartScreen.

Necesitas al menos un agente CLI instalado y con sesión iniciada
([proveedores](docs/PROVIDERS.md)). Native Code reutiliza tus CLIs y sus
sesiones: no vende tokens ni requiere claves propias.

## Qué incluye

- **Bots protagonistas** — agentes residentes con identidad, memoria
  persistente, hábitos programados, delegación y avatares vivos. Cada Bot
  puede tener varios hilos en carpetas. ([docs](docs/BOTS.md))
- **Dock vertical** — asientos de Bots e hilos a la derecha, con chat unido:
  respuesta en vivo, permisos, preguntas y parar sin cambiar de ventana.
- **Inbox «Needs you»** — aprobaciones, preguntas y peticiones del Vault en
  un solo sitio. Los agentes no conceden permisos ni resuelven lo suyo; un
  secreto solo lo introduces tú. ([docs](docs/INBOX.md))
- **Escritorios por Bot** — cada Bot elige dónde trabaja: escritorio Linux
  privado o compartido en Docker, este PC, sandbox en la nube, solo navegador
  o nada. Nada se descarga sin pulsar Download, y usar este PC exige permiso
  por Bot. Los Bots arrancan, paran y reinician su escritorio Docker
  (`desktop_start`/`stop`/`restart`) sin tocar nunca este PC.
  ([docs](docs/BOT_DESKTOPS.md))
- **12 proveedores de agentes** — Claude Code, Codex, Cursor, Grok Build,
  OpenCode, Antigravity, Pi, omp, fx, Hermes Agent, Devin y Mistral Vibe,
  más cualquier motor ACP u OpenAI-compatible. ([docs](docs/PROVIDERS.md))
- **Proyectos, Git y worktrees** — sesiones por pestañas y paneles, editor con
  diffs, terminal integrado y tareas en paralelo en worktrees.
- **Rooms** — salas de hasta 8 Bots con líder opcional, instrucciones
  compartidas y menciones con `@`.
- **Memoria versionada** — cada escritura de memoria deja una revisión con
  historial, diff y revert con confirmación.
- **Correo nativo** — cliente IMAP/SMTP real en Rust, con sync en vivo y
  tools para que los Bots lean y redacten sin enviar nunca sin tu OK.
  ([docs](docs/EMAIL.md))
- **Vault cifrado** — secretos con AES-256-GCM y DPAPI; los agentes los usan
  con tu aprobación sin ver nunca su valor. ([docs](docs/VAULT.md))
- **Cuenta opcional de Native Code** — identidad opcional con OIDC autoalojado
  (Zitadel; Google o GitHub en la página de login) para conectar tus máquinas
  y usar el relay. Los tokens viven cifrados en el Vault y todo funciona igual
  en local si eliges **Continue in local** o cierras sesión.
  ([docs](docs/ACCOUNTS.md))
- **Marketplace y Composio** — catálogo de apps conectadas con su logo real
  y estado, ruta por app (Auto, Direct MCP o Composio) y triggers que
  despiertan automatizaciones con eventos de tus apps.
- **Capa de control** — servidores MCP, skills e instrucciones propios,
  inyectados por turno en cada harness sin tocar la config de ningún CLI.
- **Dictado de voz local** — micro en el composer para transcribir con
  TinyASR en este PC (sin nube), detección automática de idioma, packs
  descargables verificados por SHA-256 y atajo reasignable.
  ([docs](docs/VOICE.md))
- **Computer Use y navegador** — control nativo de Windows y navegador
  integrado, con capacidades por hilo y por Bot y PiP flotante.
  ([docs](docs/COMPUTER_USE.md) · [docs](docs/BROWSER.md))
- **Búsqueda web y lectura de páginas** — DuckDuckGo + lector HTTP integrado
  funcionan sin configurar nada; Brave, Serper, Tavily, Exa, TinyFish,
  Firecrawl y Jina Reader se pueden elegir en Settings → Web con la clave en el
  Vault, y el chat muestra los resultados en una tarjeta nativa.
  ([docs](docs/SEARCH.md))
- **Actividad clara** — el trabajo interno del agente se resume en una línea
  plegada y la respuesta es la protagonista; lo que falla sigue a la vista.
  Los hilos que abre un Bot y sus trabajos en segundo plano aparecen como
  tarjetas vivas en el chat, con estado, reloj y resultado.
- **Presupuestos, backup y logs** — topes de gasto con pausa al 100 %,
  copia `.ncbak` cifrada con restauración con rollback y logs con secretos
  redactados antes de tocar disco.
- **Uso y coste local** — ledger por turno de tokens y coste estimado,
  dashboard y cuotas. Todo local, sin telemetría automática; feedback e informes opcionales que tú envías.
- **CLI headless** — `run`, `wait`, `status`, `stop`, `export` y
  `automations run` con JSON estable para scripts y otros agentes.

## Compilar desde el código

Requiere Rust stable y Node.js 22+ (solo para scripts). Detalle por sistema
en [`docs/INSTALL.md`](docs/INSTALL.md).

```bash
npm run dev     # compila y abre la app con datos de desarrollo aislados
npm run build   # compila en release
npm run check   # CI local completa: fmt, clippy, tests
```

## Documentación

[Arquitectura](docs/ARCHITECTURE.md) ·
[Desarrollo](docs/DEVELOPMENT.md) ·
[Proveedores](docs/PROVIDERS.md) ·
[Bots](docs/BOTS.md) ·
[Escritorios por Bot](docs/BOT_DESKTOPS.md) ·
[Inbox](docs/INBOX.md) ·
[Correo](docs/EMAIL.md) ·
[Dictado de voz](docs/VOICE.md) ·
[Búsqueda web](docs/SEARCH.md) ·
[Vault](docs/VAULT.md) ·
[Cuenta](docs/ACCOUNTS.md) ·
[Releases](docs/RELEASES.md) ·
[Limitaciones](docs/LIMITATIONS.md) ·
[Privacidad](docs/PRIVACY.md) ·
[Verificación](docs/VERIFICATION.md) ·
[Contribuir](CONTRIBUTING.md) ·
[Seguridad](SECURITY.md) ·
[Changelog](CHANGELOG.md)

## Socios

- **[Malibu](https://malibu.tech/?ref=nativecode)** — el primer provider free de Native Code: empieza gratis con DeepSeek V4.1 Flash, login por navegador, sin API key que pegar y sin tarjeta.

## Licencia

**MIT** — ver [`LICENSE`](LICENSE). Native Code parte del motor nativo
(Rust + GPUI) de Monocode como base independiente; procedencia y avisos en
[`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md) y [`NOTICE`](NOTICE). Proyecto
independiente, sin afiliación con los creadores de Monocode ni con los
propietarios de las marcas de los agentes que puede controlar.
