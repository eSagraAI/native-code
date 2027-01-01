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

**Web:** [nativecode.zeryn.pro](https://nativecode.zeryn.pro) · **Sibling projects:** [MemoriuM](https://memorium.zeryn.pro) (memory for CLI agents) · [AgentVault](https://agentvault.zeryn.pro) (secrets vault for agents)

# Native Code

**A bot-focused ADE, fully native.** Resident agents with identity, history
and memory work for you across projects, with built-in email and an encrypted
vault. GPUI interface, Rust logic: no app webview, no React, no Node.js at
runtime (generated HTML documents render in a sandboxed `WKWebView` on macOS
only).

**Windows 10/11 x64** is the main platform. There is a desktop version for
**Linux x86_64** ([install](docs/INSTALL.md#linux)) and **macOS**, Intel and
Apple Silicon ([build and package](docs/INSTALL.md#macos)); their limits are in
[`docs/LIMITATIONS.md`](docs/LIMITATIONS.md).

## Download

**[⬇ Download the latest release](https://github.com/eSagraAI/native-code/releases/latest)**
— per-user NSIS installer (`NativeCode_*_x64-setup.exe`), no admin needed.
The app updates itself from a signed feed. The installer is not
Authenticode-signed yet, so Windows may show a SmartScreen warning.

You need at least one agent CLI installed and signed in
([providers](docs/PROVIDERS.md)). Native Code reuses your CLIs and their
sessions: it sells no tokens and needs no keys of its own.

## What's included

- **Bots first** — resident agents with identity, persistent memory,
  scheduled habits, delegation and living avatars. Each Bot can have several
  conversation threads in folders. ([docs](docs/BOTS.md))
- **Vertical dock** — Bot and thread seats on the right, with the chat
  attached: live replies, permissions, questions and stop without switching
  windows.
- **Inbox "Needs you"** — approvals, questions and Vault requests in one
  place. Agents never grant permissions or resolve their own requests; only
  you enter a secret. ([docs](docs/INBOX.md))
- **Bot desktops** — each Bot chooses where it works: a private or shared
  Linux desktop in Docker, this PC, a cloud sandbox, browser only, or
  nothing. Nothing downloads until you press Download, and using this PC
  needs per-Bot permission. Bots can start, stop and restart their Docker
  desktop (`desktop_start`/`stop`/`restart`) — never this PC.
  ([docs](docs/BOT_DESKTOPS.md))
- **12 agent providers** — Claude Code, Codex, Cursor, Grok Build, OpenCode,
  Antigravity, Pi, omp, fx, Hermes Agent, Devin and Mistral Vibe, plus any
  ACP or OpenAI-compatible engine. ([docs](docs/PROVIDERS.md))
- **Projects, Git and worktrees** — sessions in tabs and panes, editor with
  diffs, built-in terminal and parallel tasks in worktrees.
- **Rooms** — rooms of up to 8 Bots with an optional leader, shared
  instructions and `@` mentions.
- **Versioned memory** — every memory write leaves a revision with history,
  diff and revert with confirmation.
- **Native email** — a real IMAP/SMTP client in Rust, with live sync and
  tools so Bots can read and draft without ever sending without your OK.
  ([docs](docs/EMAIL.md))
- **Encrypted vault** — secrets with AES-256-GCM and DPAPI; agents use them
  with your approval without ever seeing their value. ([docs](docs/VAULT.md))
- **Marketplace and Composio** — connected apps with their real logo and
  status, per-app route (Auto, Direct MCP or Composio) and triggers that
  wake automations with events from your apps.
- **Control layer** — your own MCP servers, skills and instructions,
  injected per turn into every harness without touching any CLI's config.
- **Local voice dictation** — a microphone in the composer transcribes with
  TinyASR on this PC (no cloud), with automatic language detection,
  SHA-256-verified downloadable packs and a rebindable shortcut.
  ([docs](docs/VOICE.md))
- **Computer Use and browser** — native Windows control and a built-in
  browser, with per-thread and per-Bot capabilities and a floating PiP.
  ([docs](docs/COMPUTER_USE.md) · [docs](docs/BROWSER.md))
- **Clear activity** — the agent's internal work folds into one line and the
  reply takes center stage; failures stay in view. Threads a Bot opens and
  its background jobs show as live cards in chat, with status, clock and
  result.
- **Budgets, backup and logs** — spending caps that pause at 100%, encrypted
  `.ncbak` backup with rollback restore, and logs with secrets redacted
  before they touch disk.
- **Local usage and cost** — per-turn token and estimated-cost ledger,
  dashboard and quotas. All local, no automatic telemetry; feedback and reports are optional and only sent by you.
- **Headless CLI** — `run`, `wait`, `status`, `stop`, `export` and
  `automations run` with stable JSON for scripts and other agents.

## Build from source

Needs stable Rust and Node.js 22+ (scripts only). Per-OS details in
[`docs/INSTALL.md`](docs/INSTALL.md).

```bash
npm run dev     # builds and opens the app with isolated dev data
npm run build   # release build
npm run check   # full local CI: fmt, clippy, tests
```

## Documentation

[Architecture](docs/ARCHITECTURE.md) ·
[Development](docs/DEVELOPMENT.md) ·
[Providers](docs/PROVIDERS.md) ·
[Bots](docs/BOTS.md) ·
[Bot desktops](docs/BOT_DESKTOPS.md) ·
[Inbox](docs/INBOX.md) ·
[Email](docs/EMAIL.md) ·
[Voice dictation](docs/VOICE.md) ·
[Vault](docs/VAULT.md) ·
[Releases](docs/RELEASES.md) ·
[Limitations](docs/LIMITATIONS.md) ·
[Privacy](docs/PRIVACY.md) ·
[Verification](docs/VERIFICATION.md) ·
[Contributing](CONTRIBUTING.md) ·
[Security](SECURITY.md) ·
[Changelog](CHANGELOG.md)

## Partners

- **[Malibu](https://malibu.tech/?ref=nativecode)** — Native Code's first free provider: start free with DeepSeek V4.1 Flash, sign in from your browser, no API key to paste and no card.

## License

**MIT** — see [`LICENSE`](LICENSE). Native Code starts from Monocode's native
engine (Rust + GPUI) as an independent base; provenance and notices in
[`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md) and [`NOTICE`](NOTICE). An
independent project, not affiliated with the creators of Monocode or the
owners of the trademarks of the agents it can control.
