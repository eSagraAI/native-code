# Origen y atribución

Native Code es un proyecto **independiente** que parte del motor nativo
(Rust + GPUI) de Monocode (`https://github.com/hardbeat920/monocode`),
Copyright (c) 2026 Nick, publicado bajo licencia MIT.

## Qué se conserva de la base

- `crates/native-code-core/` — motor: proveedores, persistencia SQLite, cuentas,
  Git/archivos, conexiones remotas, inbox, automatizaciones y servicios
  compartidos.
- `crates/native-code-gpui/` — shell de escritorio nativo en GPUI.
- `crates/mobile-link/` — enlace con la app móvil (transporte y empaquetado).
- `vendor/gpui-pre*` — framework GPUI 0.3.9 fijado y parcheado (Apache-2.0),
  materializado desde `scripts/gpui-fork/` (upstream y parches versionados; ver
  [`GPUI_FORK.md`](GPUI_FORK.md)).
- `scripts/` de desarrollo, empaquetado y rendimiento del binario nativo.
- Recursos de marca: los logotipos, iconos y SVG actuales de
  `assets/branding/` y `crates/native-code-gpui/assets/native-code.png` son obra
  propia de Native Code bajo la licencia MIT del repositorio (ver
  [`BRANDING.md`](BRANDING.md)); sustituyen a los recursos heredados en F1.
- Icono de proveedor de Mistral Vibe:
  `crates/native-code-gpui/assets/mistral-vibe.svg` procede de la extensión de
  Zed de `mistral-vibe` (`distribution/zed/icons/mistral_vibe.svg`,
  https://github.com/mistralai/mistral-vibe), Copyright Mistral AI, bajo
  Apache-2.0; la licencia se distribuye en
  [`licenses/LICENSE-MISTRAL-VIBE-APACHE`](licenses/LICENSE-MISTRAL-VIBE-APACHE).
  El icono se pinta monocromo con el color de tinta del tema, como el resto de
  marcas de proveedor.
- `scripts/editor-tools/`: subconjunto de fuentes y generadores del editor y de
  los ajustes adaptado de la base original (MIT) para regenerar los bundles sin
  React ni la app web; las licencias de dependencias embebidas se distribuyen
  en `crates/native-code-gpui/assets/native-editor.LICENSE.txt`.
- Avatares de Bots: port nativo del sistema de avatares
  [`bloub`](https://github.com/meowsora/bloub) (MIT, Copyright (c) 2026
  Jérémy Perret / MeowSora; adapta Bloub v0.7.0 con arte original de
  NorbertBodziony). Las 6 texturas de cuerpo plush viven en
  `crates/native-code-gpui/assets/bloub/` y las 14 formas planas, 16
  expresiones y estados de animación se portaron a matemática de geometría en
  `crates/native-code-core/src/bloub.rs`; la licencia está en
  [`docs/licenses/LICENSE-BLOUB-MIT`](licenses/LICENSE-BLOUB-MIT).
- Logos de las apps conectadas (`crates/native-code-gpui/assets/connectors/`):
  marcas de sus dueños, usadas solo para identificar cada app. Los vectores se
  normalizan a un lienzo cuadrado de 24×24 y proceden de:
  - [`gilbarbara/logos`](https://github.com/gilbarbara/logos) (CC0-1.0):
    airtable, asana, bitbucket, confluence, discord, dropbox, figma, gitlab,
    gmail, google_workspace, googlecalendar, googledrive, jira, microsoft_365,
    microsoft_teams, paypal, slack, supabase, todoist, trello y zoom.
  - [`simple-icons`](https://github.com/simple-icons/simple-icons) 16.41.0
    (CC0-1.0): azuredevops, box, calendly, clickup, github, googledocs,
    googlesheets, hubspot, intercom, linear, notion, quickbooks, salesforce,
    sentry, stripe, vercel y zendesk.
  - [`pheralb/svgl`](https://github.com/pheralb/svgl) (MIT, Copyright (c) 2022
    Pablo Hdez): outlook; la licencia está en
    [`docs/licenses/LICENSE-SVGL-MIT`](licenses/LICENSE-SVGL-MIT).

- Computer Use en Windows integra **Cua Driver 0.81.1** de
  [`trycua/cua`](https://github.com/trycua/cua/tree/main/libs/cua-driver)
  (MIT, Copyright (c) 2025 Cua AI, Inc.) como proceso externo opcional que se
  descarga bajo demanda con verificación SHA-256; la licencia está en
  [`docs/licenses/LICENSE-CUA-DRIVER-MIT`](licenses/LICENSE-CUA-DRIVER-MIT).
  No se incluye ni usa la extensión `cua-perception` (AGPL).
- Los escritorios de los Bots se construyen, solo si el usuario lo pide, sobre la
  imagen pública `trycua/xfce-cua` del mismo proyecto (MIT) y su Cua Driver para
  Linux. Native Code no redistribuye la imagen; el software de terceros que
  contiene (Debian, Xfce, TigerVNC, noVNC, Firefox) conserva sus licencias.

Los avisos legales completos de terceros están en [`NOTICE`](../NOTICE) y en
[`docs/licenses/`](licenses/).

## Qué NO forma parte de este repositorio

- La aplicación web React (`src/`), el shell Tauri (`src-tauri/`), las pruebas
  web (incluida `tests/mobile/watchFrames.test.ts`, que importaba modelos del
  escritorio React) y los flujos de GitHub Actions del proyecto original.
- El historial de Git original y las ramas remotas del proyecto original.
- El frontend y los generadores de la app web React que arrastraban más código
  del necesario. En su lugar, `scripts/editor-tools/` conserva el subconjunto
  mínimo y propio para regenerar los bundles versionados en
  `crates/native-code-gpui/assets/` con sus licencias.
- La infraestructura de publicación y actualizaciones (feed R2, firma con CLI
  de Tauri, workflows de release) y el script de prueba SSH
  `scripts/test-remote-ssh.py` (se adaptará al recuperar el host en F4).
- Los componentes heredados aún sin adaptar: la app móvil Expo/React Native
  (`mobile/`) y el host remoto Node.js/TypeScript (`host/`). Se mantienen fuera
  del árbol público (`.gitignore`) hasta abordarlos en F4; ver
  [`REMOTE_ACCESS.md`](REMOTE_ACCESS.md).
- Los módulos TypeScript compartidos que necesitaría `host/` para compilar
  (`src/integrations/harness/`, `src/features/connections/model/`, etc.).

## Compromisos de licencia

- `LICENSE` mantiene el aviso de copyright original de Monocode y añade el de
  Native Code.
- `NOTICE` conserva la atribución de GPUI/Zed, mermaid-rs-renderer, Hugeicons,
  iconos/temas, bundles CodeMirror/Lezer/Prettier, recetas de sonido Cuelume y
  las modificaciones heredadas del framework.
- Las licencias Apache-2.0 de GPUI y de mermaid-rs-renderer (MIT) se distribuyen
  en `docs/licenses/` y se copian en los paquetes que generan los scripts de
  empaquetado. La licencia Apache-2.0 del icono de Mistral Vibe también vive
  en `docs/licenses/LICENSE-MISTRAL-VIBE-APACHE`. La licencia MIT de Bloub para
  los avatares de Bots está en `docs/licenses/LICENSE-BLOUB-MIT`.

## Identificadores

F2 recuperó la regeneración determinista de los bundles del editor y de ajustes
en `scripts/editor-tools/` (`npm run editor:build`), con globals `nativeCode*` y
`NativeArcade`, licencias generadas y comprobación de deriva
(`npm run editor:check`).

F1 sustituyó los recursos visuales provisionales por la identidad propia de
Native Code (`assets/branding/native-code-*.svg`, `icon.ico`, `icon.icns`,
`icon.png` y el icono embebido `crates/native-code-gpui/assets/native-code.png`).
El antiguo `Assets.car` y `monocode.png` se eliminaron; el icono Liquid Glass de
macOS 26 se generará al verificar ese port. En la evolución posterior se
retiró el borde interior claro de los SVG de marca y se reemplazaron los
avatares pixelados heredados por los de `open-bot-avatar` con seis estados;
en la fase P3 se sustituyeron por el port nativo de Bloub (plush + planos).

F0 completó el rebranding interno según el
[ADR 0007](adr/0007-nomenclatura-y-datos-native-code.md): crates
`native-code-core`, `native-code-gpui`, `native-code-mobile-link`, binario
`native-code`, variables `NATIVE_CODE_*` y app id `ai.esagra.nativecode`. Los
identificadores originales (`monocode-*`, `MONOCODE_*`, `dev.usemono.gpui`, etc.)
solo permanecen en atribución, historial, compatibilidad explícita y los
componentes `mobile/`/`host/` pendientes de F4 (excluidos del árbol público),
según la allowlist del ADR 0007.
