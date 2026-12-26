<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/branding/native-code-wordmark-inverse.svg">
    <img src="assets/branding/native-code-wordmark.svg" alt="Native Code" width="380">
  </picture>
</p>

<div align="center">
  <a href="https://cdn.jsdelivr.net/gh/eSagraAI/native-code@main/assets/video/native-code-launch.mp4">
    <img src="assets/video/native-code-launch-poster.jpg" alt="Native Code launch film (43 s)" width="800">
  </a>
  <br>
  <a href="https://cdn.jsdelivr.net/gh/eSagraAI/native-code@main/assets/video/native-code-launch.mp4"><strong>▶ Watch the launch film (43 s)</strong></a>
</div>

[Español](README.md) · **English** · [Português (Brasil)](README.pt-BR.md) · [简体中文](README.zh-CN.md)

# Native Code

**Native Code** is a fully native agent development environment (ADE, _Agent
Development Environment_): the interface is drawn with **GPUI** and all the
logic lives in **Rust**. There is no webview, React, Tauri or Node.js at
runtime. Since 0.2.0 it is a **bot-focused** ADE: resident agents with
identity, history and memory take center stage, with a built-in email client
and encrypted vault — everything you need in one native app.

Native Code starts from Monocode's native engine (Rust + GPUI) as an independent
base and evolves in its own repository. The web app, the Tauri shell and the
legacy components not yet adapted (mobile app and remote host) are **not**
part of this public repository; they will be addressed in phase F4. Provenance
and license obligations are documented in
[`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md).

> **Status and target platform**
>
> The **active target is Windows 10/11 x64**; macOS and Linux are kept as
> **future ports** for when the app is ready. The internal rebranding (F0)
> is already applied: `native-code-*` crates, `native-code` binary, app id
> `ai.esagra.nativecode`, `ai.esagra.nativecode/native-code.db` paths and
> "Native Code" texts. The visual identity (F1) is its own: `N_` icon, logo,
> default graphite blue theme and Windows assets documented in
> [`docs/BRANDING.md`](docs/BRANDING.md). The editor and settings JS bundles
> are regenerated deterministically with `npm run editor:build` from
> [`scripts/editor-tools`](scripts/editor-tools/README.md) (F2). The GPUI fork
> is pinned to upstream and its patches are materialized from
> [`scripts/gpui-fork`](docs/GPUI_FORK.md) (F3). The components pending from
> F4 keep the allowlist from
> [`docs/adr/0007-nomenclatura-y-datos-native-code.md`](docs/adr/0007-nomenclatura-y-datos-native-code.md).
> See [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md) and
> [`docs/VERIFICATION.md`](docs/VERIFICATION.md) for the real verification
> status.

## Contents

- [What's included](#whats-included)
- [Requirements](#requirements)
- [Quick start](#quick-start)
- [Commands](#commands)
- [Basic usage](#basic-usage)
- [Agent providers](#agent-providers)
- [Data and configuration](#data-and-configuration)
- [Repository structure](#repository-structure)
- [Workflow and local CI](#workflow-and-local-ci)
- [Documentation](#documentation)
- [Brand and identity](#brand-and-identity)
- [Attribution and license](#attribution-and-license)

## What's included

- **Sessions in tabs and panes**: each tab is a conversation with an
  agent; you can split the workspace to see several sessions at once.
- **12 agent providers**: Claude Code, Codex, Cursor, Grok Build,
  OpenCode, Antigravity, Pi, omp, fx, Hermes Agent, Devin and Mistral Vibe. Native
  Code reuses the installed CLIs and their signed-in sessions; it does not sell tokens or
  require its own keys.
- **Projects, Git and worktrees**: conversations organized by project, file
  tree, editor with highlighting and diffs, Git changes, commits and worktrees
  for parallel tasks.
- **Built-in terminal** and file finder.
- **Markdown, Mermaid and interactive visuals**: `mermaid` diagrams are
  rendered in Rust and agents can publish interactive visuals (native GenUI: charts,
  sortable tables, controls, diagrams, 3D scenes) inside the conversation.
- **Computer Use (Windows) and built-in browser with per-thread and per-Bot
  capabilities**: native Computer Use on Cua Driver 0.81.1 (MIT) with a non-intrusive
  background mode by default, settings with status/doctor/verified installation,
  `computer_*` tools via MCP/CLI, live stream PiP and
  `Inherit/On/Off` controls per thread and per Bot; the built-in browser shares the same
  capability model and surface (hub/tab and Bot panel). See
  [`docs/COMPUTER_USE.md`](docs/COMPUTER_USE.md) and
  [`docs/BROWSER.md`](docs/BROWSER.md).
- **Bots front and center**: resident agents with their own identity that
  work across projects. Their chat is a first-class conversation, with full
  history after restart, an editable profile (name, role, projects, model and
  harness), persistent memory with an FTS5 index, animated avatars with states
  (Idle, Thinking, Working, Waiting, Blocked and Done), scheduled habits and
  background delegation. See [`docs/BOTS.md`](docs/BOTS.md).
- **Native email**: a real IMAP/SMTP client in Rust, with no MCP or connector
  dependency: multiple accounts with TLS, local SQLite cache, sanitized HTML
  reading, and tools for Bots to read and draft mail, never sending without
  your explicit confirmation. Credentials live in the vault. See
  [`docs/EMAIL.md`](docs/EMAIL.md).
- **Built-in encrypted vault**: secrets encrypted at rest with AES-256-GCM,
  master key protected by Windows DPAPI or a passphrase. Agents can use a
  secret with your explicit approval without ever seeing its value. See
  [`docs/VAULT.md`](docs/VAULT.md).
- **Marketplace and Composio**: a 34-app catalog in the rail; the
  Composio key lives in the Vault and each app picks its route (Auto,
  Direct MCP or Composio). Gmail through Composio works end to end.
- **Local usage and cost**: a per-turn ledger of tokens and estimated
  cost, a dashboard with today/7d/30d ranges and breakdowns by model,
  agent, day and harness, and a redesigned quota popover. All local,
  no telemetry.
- **A new Dot-style face**: flat surfaces, a Bots sidebar with search,
  filters, a hero card for the pinned Bot and dense rows, a chat with a
  minimal topbar, per-turn meta line, NEW separator and pill composer.
  Bloub avatars are alive: they breathe, blink, follow your cursor and
  respect `reduce-motion`.
- **Organized Bots and projects in view**: persistent pinned Bots and
  collapsible categories, a first-class **Projects & threads**
  destination with search, filters and per-project cards, and a live
  launched-thread card with status, duration and direct access to the
  thread.
- **Polish and performance**: three-step first-run onboarding, actionable
  empty states across the app, consistent focus and keyboard handling in
  modals and overlays, and a measured performance refactor with
  before/after probes across the sidebar, Markdown, transcript and store
  queries.
- **MCP, skills and instructions control layer**: Native Code keeps its
  own MCP server registry (stdio/HTTP, secrets only as `vault:`
  references) and injects servers per turn into Claude Code, Codex,
  OpenCode, Pi, omp and ACP without writing into any CLI's config;
  skills and instructions are unified and deduplicated across library,
  project and harness. Settings → MCP is redesigned with clean rows,
  per-server health and latency, and grouped CLI discovery.
- **Managed CLIs and custom engines**: Claude Code, Codex, OpenCode, Pi
  and omp can be downloaded pinned to known versions and verified by
  SHA-256, without touching your PATH; and you can add any ACP or
  OpenAI-compatible engine without code changes, with local Ollama and
  LM Studio detection and secrets only as vault references.
- **Full connectors, quota fallback and headless CLI**: the entire
  Composio catalog is cached locally and searchable from the
  Marketplace, with multiple accounts per app; when a model runs out of
  quota, the turn retries once on your chosen backup harness and model
  (and automations gain an `onLimit` policy); and the new headless CLI
  (`run`, `wait`, `status`, `stop`, `export`, `automations run`) lets
  scripts and other agents drive Native Code with stable JSON output.
- **Installer and auto-update**: per-user NSIS installer, no administrator
  needed, and automatic updates from a signed feed (Ed25519/Minisign) with
  hash and signature verification before installing. See
  [`docs/RELEASES.md`](docs/RELEASES.md).
- **Inbox, notes, automations and remote connections**: the SSH client is
  in the engine, but the legacy remote host is not included in this repository and
  the connections are not operational; see
  [`docs/REMOTE_ACCESS.md`](docs/REMOTE_ACCESS.md) and phase F4.
- **Mobile link**: the protocol and the TLS transport live in
  `crates/mobile-link`; the Expo/React Native app is not included in this
  repository until it is adapted and verified in F4.

The detailed architecture is in [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

- **Rooms and social chat**: rooms of up to 8 Bots with an optional
  leader, shared instructions and `@` mentions that route to the Bots
  you name, with loop protection; and in chat, reactions, pinned
  messages, Markdown/JSON export and branching a conversation from any
  message.
- **Versioned Bot memory and thread notes**: every memory write leaves
  an immutable revision with snapshots, a history with diffs and
  confirmed revert; and each thread can carry its own notes, travelling
  as context when the thread runs or resumes.
- **Connected-app triggers and native images**: automations wake up on
  app events via Composio (new email, issue, payment), deduplicated and
  with the payload treated as untrusted, polling only while an
  `app_event` automation is active and the app is open; and agents and
  Bots generate and edit images with native tools (OpenAI, OpenRouter,
  Gemini), keys only as `vault:` references.
- **Needs you inbox and per-Bot threads**: everything waiting on you —
  approvals, questions, Vault requests and Bot cards — in one place,
  answerable without opening each chat; agents cannot grant permissions
  or resolve their own requests by default, and a secret is only ever
  typed by you. And each Bot can hold multiple conversation threads in
  folders, each with its own session.
- **Conversational, proactive Bots**: live progress notes, a
  current-step activity card, per-Bot proactivity policy with quiet
  hours and note limits, and Windows toasts carrying the Bot's current
  name and avatar.
- **Budgets, encrypted backup and safe logs**: global and per-Bot
  spending caps with a warning and automatic pause at 100%; an
  AES-256-GCM encrypted `.ncbak` backup of threads, Bots, memory,
  skills and settings with rollback-safe restore; sandbox API keys in
  the encrypted Vault; and persistent diagnostic logs with secrets
  redacted before they touch disk.
- **Status language and measured performance**: one visual vocabulary
  (Running/Waiting/Needs you/Failed…) and premium process cards across
  the app; scrolling a 10,000-row thread drops from 6.41 ms to 1.92 ms
  per frame, with window CPU down 66%.

- **Bot desktops**: each Bot chooses where it works — Automatic, a
  private or shared Linux desktop in Docker, this PC, a cloud sandbox,
  browser only, or nothing — with the image pinned by digest and
  SHA-256, CPU/memory limits, idle stop, and nothing downloading until
  you press Download. Bots no longer use this PC just because Computer
  Use is on: each one needs its own permission, plus a separate one
  for unattended turns.

## Requirements

| Tool | Version | Notes |
| --- | --- | --- |
| **Node.js** | 22+ (24 recommended) | Only for the development, packaging and check scripts. **No** `npm install` is needed at the root: it has no npm dependencies. |
| **Rust** | Recent stable (`rustup`) | Required to build and run the app. You need `cargo`, `rustc`, `rustfmt` and `clippy`. If `cargo` is in `%USERPROFILE%\.cargo\bin` but not on `PATH`, the scripts detect it; to use it manually, add it to `PATH`. |
| **At least one agent** | — | Install and sign in to a supported CLI (see [`docs/PROVIDERS.md`](docs/PROVIDERS.md)). |

Dependencies per operating system (details in [`docs/INSTALL.md`](docs/INSTALL.md)):

- **Windows 10/11 x64 (active target)**: Rust MSVC toolchain and Visual
  Studio Build Tools with the "Desktop development with
  C++" workload (`link.exe` linker and `rc.exe` resource compiler for the icon).
- **macOS and Linux (future ports)**: the code and scripts are kept,
  but they are not a work or verification target until the app is
  ready. The legacy instructions (Xcode, X11/Wayland/D-Bus libraries, etc.)
  remain as a reference in [`docs/INSTALL.md`](docs/INSTALL.md).

## Quick start

**Windows 10/11 x64**: download the installer from
[GitHub Releases](https://github.com/eSagraAI/native-code/releases/latest)
(`NativeCode_0.2.0_x64-setup.exe`, per-user NSIS, no administrator needed).
The app updates itself from a signed feed. The installer is not yet
Authenticode-signed, so Windows may show a SmartScreen warning.

You can also build it from the repository root:

```bash
# Builds in the native-dev profile, packages (on macOS) and opens the app with an isolated
# development database. Type "r" + Enter to rebuild and restart.
npm run dev

# Builds in release. On macOS it generates "Native Code.app"; it does not open the app.
npm run build

# Node.js script tests (they do not require Rust; those that need cargo or
# rustc are marked as skipped if they are not installed).
npm test
```

To open a specific project in development:

```bash
npm run dev -- --cwd /path/to/project
```

> **Separate data**: development uses `Native Code Development/native-code.db`;
> release uses `ai.esagra.nativecode/native-code.db`. Native Code does not read or
> automatically modify Monocode data: if you want to open the legacy
> database, do so explicitly with `--legacy-data` or `--legacy-db PATH`. More
> details in [Data and configuration](#data-and-configuration).

## Commands

| Command | What it does |
| --- | --- |
| `npm run dev` | Builds the binary with the `native-dev` profile, packages it on macOS and runs it with development data. Accepts arguments after `--` (`--cwd PATH`, `--fixture`, `--chat-fixture`, `--visual-fixture`, `--native-code-data`…). |
| `npm run build` | Builds in the `release` profile; on macOS it builds the `.app` bundle with a local ad-hoc signature. It does not launch the app. |
| `npm test` | Runs the script tests (`scripts/*.test.mjs`) with `node --test`. |
| `npm run branding` | Regenerates `icon.png`, `icon.ico`, `icon.icns`, the menu bar template and the embedded icon from the SVGs in `assets/branding/` (requires Edge/Chrome). |
| `npm run editor:build` | Regenerates `native-editor.js`, `native-format.js`, `editor-palettes.json`, `settings-arcade.js` and `native-editor.LICENSE.txt` from `scripts/editor-tools` (requires `npm ci --prefix scripts/editor-tools` once). |
| `npm run editor:check` | Checks without npm dependencies that the editor sources and the versioned bundles match `sources.lock.json` and that the license is present. `npm run check` already runs it. |
| `npm run gpui:check` | Verifies offline that `vendor/gpui-pre*` and the patches match `scripts/gpui-fork/local.lock.json`; integrated into `npm run check`. |
| `npm run gpui:sync` | GPUI fork materializer (`node scripts/gpui-fork/sync.mjs verify` rebuilds and compares against the vendor; see [`docs/GPUI_FORK.md`](docs/GPUI_FORK.md)). |
| `npm run check` | Full local check: repository hygiene, editor bundle and GPUI fork drift, script and Rust tests (`cargo fmt`, strict `clippy` and `native-code-core` and `native-code-gpui` tests). Requires Rust. |
| `npm run check:fast` | Repository hygiene + editor bundle drift + GPUI fork + script tests, without Rust. Useful for fast iterations or machines without a toolchain. |
| `npm run check:scripts` | Only the Node.js script tests. |
| `npm run check:repo` | Hygiene only: required files, no workflows, Rust includes and Markdown links. |
| `npm run hooks:install` | Configures Git to use the versioned hooks in `.githooks/` (`pre-push`). |

Packaging and performance scripts:

- `node scripts/package-native.mjs <macos|linux|windows> <binary> <output> [arch]`
  packages an already built binary (requires `NATIVE_CODE_VERSION` with an
  `x.y.z-preview.N` version). See [`docs/INSTALL.md`](docs/INSTALL.md).
- `scripts/perf/` contains utilities to measure frames and CPU during streaming
  (see [`scripts/perf/README.md`](scripts/perf/README.md)).

Useful binary options (`native-code`):

```text
native-code [--cwd PATH] [--dev-data | --native-code-data | --native-code-db PATH]
            [--legacy-data | --legacy-db PATH]
            [--fixture | --chat-fixture | --visual-fixture]
            [--check-data]
native-code --version
native-code visual docs
native-code visual check --input file.js
native-code visual show --input file.js --title "Title"
```

- `--dev-data` opens the isolated development database.
- `--native-code-data` opens the installed desktop database.
- `--native-code-db PATH` opens a specific database.
- `--legacy-data` / `--legacy-db PATH` explicitly open the legacy
  Monocode database (`com.monocode.desktop/monocode.db`) or a given path.
- `--check-data` validates and lists the database in read-only mode and exits.
- `--fixture`, `--chat-fixture` and `--visual-fixture` add sample data
  **only** with `--dev-data`.

## Basic usage

1. Install and sign in to at least one CLI agent
   ([`docs/PROVIDERS.md`](docs/PROVIDERS.md)).
2. Open a project folder.
3. Choose an agent and send a message. Each tab is a session; use the
   pane controls to split the space and work in parallel.
4. Providers that are not installed appear disabled with an installation
   hint; a missing one does not block the others.

Notable commands and features:

- `/operator`: enables controlled app access so the agent can
  create sessions, move them to folders, read and write notes or manage
  worktrees. Verification and details are in the code
  (`crates/native-code-core/src/app_access/`).
- `/visualize`: requests an interactive visual in an idle local conversation
  (see [`docs/VISUALS.md`](docs/VISUALS.md)).
- **Bots**: chats with persistent per-project memory, a summary tab with a
  contribution calendar, subagents, documents and an optional *heartbeat* to
  check activity when the app is open.
- **Mermaid**: fenced `mermaid` blocks in Markdown are previewed
  natively, with a source code view and copy
  ([`docs/MERMAID.md`](docs/MERMAID.md)).
- **Settings**: providers (binary paths), appearance, notifications,
  connections and app preferences.

## Agent providers

Native Code orchestrates the CLIs you already use and respects their authentication. The table of
transports and the installation/sign-in instructions for the 12
providers are in [`docs/PROVIDERS.md`](docs/PROVIDERS.md). In summary:

- Per-provider transports: `stream-json` (Claude Code), app-server
  (Codex), HTTP/SSE (OpenCode), ACP (Cursor, Grok Build, Antigravity, fx, Hermes
  Agent, Devin, Mistral Vibe) and RPC (Pi, omp).
- The model catalog, permissions, plan mode, questions, compaction, rewind and
  MCP are managed from the engine (`crates/native-code-core/src/provider/`).
- Local builds do not require Native Code keys or services.

## Data and configuration

**Development** (`npm run dev`, `--dev-data`) on Windows (active target):

| Platform | Directory |
| --- | --- |
| Windows | `%LOCALAPPDATA%\Native Code Development\` |
| macOS (future port) | `~/Library/Application Support/Native Code Development/` |
| Linux (future port) | `$XDG_DATA_HOME/Native Code Development/` or `~/.local/share/Native Code Development/` |

The database is `native-code.db` inside that directory. The
`NATIVE_CODE_DATA_DIR` environment variable overrides the development directory.

**Release** (binary built in release; on macOS the `Native Code.app` bundle):

- Opens `ai.esagra.nativecode/native-code.db` inside the user's application
  data directory (on Windows `%APPDATA%`; on macOS
  `~/Library/Application Support/`; on Linux `$XDG_DATA_HOME` or
  `~/.local/share`).
- On macOS, the bundle indicates the data mode in `Info.plist` with the
  `NativeCodeDataMode` key (`native-code-data` or `dev-data`).

**Data migration**: F0 adopts a clean break. Native Code does not read, move or
overwrite `Monocode Development` or `com.monocode.desktop/monocode.db`. To
inspect or reuse previous data, the legacy database is opened
explicitly with `--legacy-data` or `--legacy-db PATH`; the original app's web
preferences are only read in that compatibility mode. The decision and its
allowlist are in
[`docs/adr/0007-nomenclatura-y-datos-native-code.md`](docs/adr/0007-nomenclatura-y-datos-native-code.md).

**Native preferences**: they are stored next to the database in a
`*.gpui.sqlite3` file (for example `native-code.db.gpui.sqlite3`). The
`monocode.*` keys from the original web storage are only read as compatibility when
opening the legacy database.

**Other paths**: sessions and Bot state, notes, habits and automations
live in the same SQLite database; auxiliary files (for example
`heartbeat.json` or `remote-machines.json`) are stored in the app's data
directory.

## Repository structure

```text
.
├── crates/
│   ├── native-code-core/     Rust engine with no UI dependency (providers, SQLite,
│   │                      Git, files, accounts, remote, inbox, orchestration…)
│   ├── native-code-gpui/     GPUI shell + root Cargo workspace (Cargo.toml/lock)
│   └── mobile-link/       TLS/QUIC transport for the mobile link
├── vendor/
│   ├── gpui-pre/          GPUI 0.3.9 (Zed snapshot) with local patches
│   └── gpui-pre-*/        Platform backends (apple, linux, macos, windows)
├── assets/branding/       SVG logo, ICO/ICNS/PNG icons and entitlements
├── crates/native-code-gpui/assets/
│                          Icons, palettes, embedded JS bundles and licenses
├── scripts/               dev/build-native, check*, hooks, packaging, perf
│   ├── editor-tools/      Separate Node project to regenerate editor bundles (its own npm ci)
│   └── gpui-fork/         Pinned upstream, patches and GPUI fork materializer
├── docs/                  Documentation, ADRs, guides and third-party licenses
├── .github/               PR and issue templates (no workflows)
├── .githooks/             Optional pre-push hook (local CI)
├── package.json           Root Node.js scripts (the tools project has its own package.json)
├── LICENSE / NOTICE       MIT license and third-party notices
└── CHANGELOG.md           Change history
```

See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for each crate's
responsibility and [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) for the
workflow.

## Workflow and local CI

- `main` is the stable, integrated branch. `dev` is the daily development branch.
- Small changes go straight to `dev`; large features use
  short-lived `feat/<scope>` branches that are integrated into `dev` via PR.
- Integrations and stabilizations go from `dev` to `main` with a PR that
  uses the integration template (`.github/PULL_REQUEST_TEMPLATE/integration.md`).
- **There are no GitHub Actions**: _Actions_ are disabled and there is no
  `.github/workflows/`. All CI is local with `npm run check` (or
  `npm run check:fast` if there is no Rust) and, optionally, the
  `npm run hooks:install` hook.

The full rules, templates and conventions are in
[`CONTRIBUTING.md`](CONTRIBUTING.md) and
[`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md).

## Documentation

| Document | Contents |
| --- | --- |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | Crates, Cargo workspace, providers, persistence, packaging and technical debt. |
| [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) | Environment, commands, branch workflow, local CI, tests and conventions. |
| [`docs/ROADMAP.md`](docs/ROADMAP.md) | F0–F6 phase plan with scope, acceptance criteria and PR strategy. |
| [`docs/VERIFICATION.md`](docs/VERIFICATION.md) | Honest record of what is verified and what is pending, with the real results of the last run. |
| [`docs/PROVIDERS.md`](docs/PROVIDERS.md) | Installation and access for the 12 agent providers. |
| [`docs/BOTS.md`](docs/BOTS.md) | Bots: identity, memory, habits, heartbeat and delegation. |
| [`docs/EMAIL.md`](docs/EMAIL.md) | Native IMAP/SMTP email client and agent tools. |
| [`docs/VAULT.md`](docs/VAULT.md) | Encrypted vault: secrets agents use without seeing. |
| [`docs/RELEASES.md`](docs/RELEASES.md) | NSIS installer, signed feed and auto-update. |
| [`docs/INSTALL.md`](docs/INSTALL.md) | Building and installing from source per operating system. |
| [`docs/TODOS.md`](docs/TODOS.md) | Native to-dos: model, board, `todos.*` actions, linked threads, Notes migration and screenshots. |
| [`docs/ARTIFACTS.md`](docs/ARTIFACTS.md) | Native artifacts: types, publishing from threads, cards, viewer, versions and limits. |
| [`docs/BROWSER.md`](docs/BROWSER.md) | Built-in browser, CDP tools, PiP, annotations and security. |
| [`docs/SANDBOXES.md`](docs/SANDBOXES.md) | Cloud sandboxes: providers, connection, tools, CLI/MCP and limits. |
| [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md) | Known limitations of the imported base. |
| [`docs/REMOTE_ACCESS.md`](docs/REMOTE_ACCESS.md) | Status of the SSH/host connections and the mobile link; debt and F4 plan. |
| [`docs/VISUALS.md`](docs/VISUALS.md) | Interactive visuals API for agents and interpreter limits. |
| [`docs/MERMAID.md`](docs/MERMAID.md) | Native rendering of Mermaid diagrams and its limits. |
| [`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md) | Code origin, what is kept and license commitments. |
| [`docs/adr/`](docs/adr/) | Architecture decision records (ADR 0001–0007). |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | How to contribute, branches, PRs and reviews. |
| [`SECURITY.md`](SECURITY.md) | How to report vulnerabilities. |
| [`CHANGELOG.md`](CHANGELOG.md) | Changes per version. |
| [`NOTICE`](NOTICE) | Third-party component and trademark notices. |
| [`docs/licenses/`](docs/licenses/) | Third-party license texts (GPUI Apache-2.0, Mermaid MIT). |
| [`docs/BRANDING.md`](docs/BRANDING.md) | Visual identity, palette, assets and icon regeneration. |
| [`docs/GPUI_FORK.md`](docs/GPUI_FORK.md) | Patch inventory for `vendor/gpui-pre*` and update procedure. |

## Brand and identity

F0 completed the internal rebranding according to
[ADR 0007](docs/adr/0007-nomenclatura-y-datos-native-code.md):

- `native-code-core`, `native-code-gpui`, `native-code-mobile-link` crates;
  `native-code` binary (`native-code.exe` on Windows);
- `NATIVE_CODE_*` environment variables (`NATIVE_CODE_DATA_DIR`,
  `NATIVE_CODE_VERSION`, `NATIVE_CODE_UPDATER_*`, `NATIVE_CODE_SIGNING_IDENTITY`,
  providers and performance);
- app id `ai.esagra.nativecode`, development directory
  `Native Code Development` and `native-code.db` database;
- `Native Code.app` bundle, `NativeCode_*` installer and visible
  "Native Code" texts; `--version` shows `Native Code <version>`.

The visual identity (F1) uses its own `N_` symbol: a geometric N with a
cyan-blue diagonal and a terminal cursor. The SVGs, multi-resolution icons and
palette are in [`assets/branding/`](assets/branding/) and
[`docs/BRANDING.md`](docs/BRANDING.md); `npm run branding` regenerates the
rasterized assets.

Legacy matches remain only in the ADR 0007 allowlist:
legal attribution and history, explicit data/preferences compatibility,
mobile/host components and protocol pending from F4, GPUI fork attribution
comments (F3) and attribution comments in the
`scripts/editor-tools` sources. The regenerated bundles expose `nativeCode*` and
`NativeArcade` with no legacy global names.

## Attribution and license

- **MIT** license: see [`LICENSE`](LICENSE). The original Monocode copyright
  notice is kept alongside Native Code's and the contributors'.
- Third-party component notices (GPUI/Zed, Mermaid, icons, editor
  bundles, sound recipes, etc.): [`NOTICE`](NOTICE) and [`docs/licenses/`](docs/licenses/).
- Provenance and commitments: [`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md).

Native Code is an independent project and is not affiliated with, endorsed or
sponsored by the creators of Monocode or by the owners of the trademarks
of the agents it can control. Provider names and logos are
trademarks of their respective owners.
