# Changelog

Todos los cambios relevantes de Native Code se documentan en este archivo.

El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y
el proyecto usa [Versionado Semántico](https://semver.org/lang/es/).

## [Unreleased]

## [0.9.61] - 2027-01-02

### Added

- **Windows host.** `native-code-host` now builds and runs natively on Windows
  x64 (MSVC): `relay key|enroll|status|unlink`, loopback `serve`, relay over
  WSS with `native-tls` (SChannel), Ctrl+C/close handling, detached start and
  Win32 process termination, and `service install|status|restart|uninstall`
  backed by the per-user `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
  entry (no administrator rights needed; the host starts at sign-in and `serve`
  enables the relay automatically when `relay.json` exists).
  `scripts/package-host-windows.ps1` builds and packages
  `native-code-host-windows-x64.zip` plus its `.sha256`, and the release flow
  now requires and publishes it alongside the macOS/Linux host packages. SSH
  automatic install from the app remains macOS/Linux; Windows hosts pair
  through **Add machine → Connect through the relay** (or Connect by URL).

### Fixed

- **Connected-app direct MCP servers now reach every local turn as native
  tools.** GitHub, Google Workspace and Cloudflare direct servers from the
  connectors service are appended to `TurnControl.mcp` (when the `connectors`
  capability is on, with registry servers winning name collisions), so the
  deferred `native_code_mcp` gateway lists them in `find_tools`/`call_tool`
  for omp, Pi, OpenCode and ACP instead of only Claude/Codex/ACP receiving
  them through the separate connectors environment. Credentials stay in
  per-turn environment bindings and never appear in `.mcp.json`, argv or the
  gateway config; Claude, Codex and ACP skip duplicate direct entries.

### Removed

- **Settings → Mobile no longer links to the Monocode iPhone TestFlight beta or
  starts a new Monocode phone pairing.** The "Get the iPhone app" and
  "Pair phone" buttons (and their QR dialog) are gone; the page only remains
  when the desktop already has paired phones, to keep managing them.

## [0.9.6] - 2026-01-02

### Added

- **Relay rate limiting and quotas (security hardening).** `services/relay`
  now enforces in-memory sliding-window limits with temporary progressive
  backoff (never a permanent ban): 120 HTTP requests/min per resolved client
  IP, 30 machine mutations/min per account, escalating per-IP auth-failure
  backoff (20 failures/min, 30 s → 300 s, reset on success) on `/v1/me` and
  `/v1/relay/client`, 30 host WebSocket attempts/min per machine-token hash
  plus the per-IP limit, 50 machines per account (`403 machine_limit`,
  `Store::count_machines`), and frame quotas of 6000/min per socket and
  12000/min per account across reconnects (close `1008`). Rate-limited
  responses are `429 {"error":"rate_limited","message":"..."}` with
  `Retry-After`. Client IPs come from `ConnectInfo<SocketAddr>`; only
  loopback/private peers may supply `X-Forwarded-For` (first valid address)
  or `X-Real-IP`. All limits are documented in `docs/CLOUD.md` and
  configurable through `RATE_LIMIT_*` and `MAX_MACHINES_PER_ACCOUNT`.
- **Remote access through the relay (phase 3).** `native-code-host` can now
  pair with the Native Code relay and the desktop talks to paired machines over
  the existing end-to-end encrypted tunnel in `native-code-cloud-protocol`,
  while SSH, Tailscale and **Connect by URL** stay as fallbacks. Host CLI:
  `relay key [--rotate]`, `relay enroll --id --token [--url]`, `relay status`
  and `relay unlink`; `serve` connects to the relay automatically when
  `relay.json` exists (`--relay` forces it, `--no-relay` disables it), with
  WebSocket ping/backoff and terminal handling for revoked/removed machines.
  The host stores the relay key and enrollment with private permissions and
  never prints or logs tokens or decrypted bodies. Desktop: Settings →
  Connections → **Add machine → Connect through the relay** registers the host
  public key, pins it locally and shows the one-time `relay enroll` command;
  a **Relay machines** group lists `GET /v1/machines` with online/last-seen
  and removes machines with confirmation. `Connections` gains the relay
  transport (`RelayLink`) with pinned-key verification, request multiplexing,
  per-method timeouts and error classification (`unreachable` for offline,
  re-auth for 401, terminal for 403/404/4003/1009), and resolves the host
  environment id on the first `environment.describe`. Covered by loopback
  relay/host E2E tests, core unit tests and GPUI widget tests. Not yet verified
  against the live relay or on Linux/macOS in this change.
- **Direct Cloudflare MCP connector (API token, no Composio key).** The curated
  catalog adds **Cloudflare** (`cloudflare`, Developer) with
  `DirectSupport::Cloudflare`, backed by the official remote MCP server
  `https://mcp.cloudflare.com/mcp`. The API token is stored in the encrypted
  Vault as `Cloudflare API token` (tags `connectors` and `cloudflare`) through
  `save_cloudflare_token` / `forget_cloudflare_token` / `cloudflare_token`, with
  single-line 20–4096-character validation and actionable Vault errors.
  Detection prefers the Vault token over `CLOUDFLARE_API_TOKEN` and
  `CF_API_TOKEN`, exposes `cloudflare_ready` / `cloudflare_source` /
  `cloudflare_hint` (never the token), and injects
  `DirectServer::Http` `cloudflare` with
  `NATIVE_CODE_CONNECTORS_CLOUDFLARE_TOKEN` into the per-turn MCP config for
  Claude, Codex, ACP/control without putting the secret in argv. Cloudflare
  never needs a Composio API key: with a token and Auto/Direct it runs direct;
  Auto without a token falls back to Composio only when a key/account exists;
  Direct without a token stays Direct and returns an actionable hint. The new
  **Test** action performs a real MCP `initialize` → `notifications/initialized`
  → `tools/list` probe (JSON or SSE, 8 s timeout, max 4 pages, redacted
  errors). Marketplace → Apps adds a Cloudflare token card (masked field,
  Save/Forget/Test, status badge, link to Cloudflare API tokens) in Connection
  settings and the app detail, plus the shared Auto/Direct/Composio selector.
  OAuth 2.1 + DCR metadata was verified but browser sign-in is not
  implemented yet. See `docs/CONNECTORS.md` and `docs/VERIFICATION.md`.
- **Private, editable account profile.** Account surfaces mask the email by
  default (`a•••@g•••.com`; first letter of local part and domain + TLD,
  `•••` for invalid addresses) across the sidebar/rail, Settings → Account and
  the signed-in onboarding card. Settings → Account adds a **Show email**
  switch (eye icon, persisted in `<data dir>/profile.json`, off by default) and
  the sidebar account row adds a reveal/hide eye button; accessible labels and
  tooltips never carry the full address while it is hidden. Signed-in Settings
  → Account is now a premium hero card (large ringed avatar, resolved name,
  masked email, session badge) with **Edit profile**: display name (trimmed,
  1–60 characters, empty = IdP name) and photo (**Change photo** through the
  native dialog, PNG/JPG/JPEG/WebP ≤ 10 MB, validated as a real image;
  **Remove photo** back to the IdP picture or initials), Save/Cancel and inline
  feedback. Overrides live in `<data dir>/profile.json` and
  `<data dir>/avatars/` (unique filename per change for cache-busting), apply
  immediately to sidebar/rail, Settings and onboarding, and never mutate the
  IdP `CloudProfile` or request new scopes. See `docs/ACCOUNTS.md`.
- **Optional Native Code account (local-first).** First-run onboarding now
  starts with an Account step offering **Sign in** (OIDC Authorization Code +
  PKCE S256 against the self-hosted Zitadel at `auth.nativecode.zeryn.pro`,
  with Google/GitHub on its hosted login) or **Continue in local**; existing
  users who completed `onboarding-v1` are not interrupted. Settings → Account
  shows sign-in progress/errors, the signed-in profile, **Manage account** and
  **Sign out**; the sidebar/rail footer shows the same shared state and opens
  Settings → Account. Tokens, expiry and profile live only in the encrypted
  Vault entry `Native Code account`; startup does no network when signed out
  and only refreshes in the background when a signed-in token is near expiry.
  Configuration comes from `NATIVE_CODE_AUTH_ISSUER`,
  `NATIVE_CODE_AUTH_CLIENT_ID` (defaults to the hosted desktop public client
  `406546000908388355`), `NATIVE_CODE_RELAY_URL` and the test-only
  `NATIVE_CODE_AUTH_REDIRECT_PORT`. Nothing about chats or usage is sent;
  relay calls beyond optional `/v1/me` validation belong to the relay thread.
  See `docs/ACCOUNTS.md` and `docs/PRIVACY.md`.
- **Self-hosted cloud API and E2E relay (`nativecode-relay`).** New shared
  `native-code-cloud-protocol` crate (X25519 + HKDF + AES-256-GCM tunnel with a
  pinned host key, `welcome` proof, encrypted request/response frames and
  tested limits) and standalone `services/relay` Rust service (Zitadel JWT
  verification through OIDC/JWKS with refetch on unknown `kid`, Postgres
  machine registry storing only token hashes, `/v1/health`, `/v1/me`,
  `/v1/machines` and `/v1/relay/*` WebSocket pairing with bounded queues and
  fixed connection caps), with Dockerfile, `docs/CLOUD.md` and ADR 0009. The
  relay never parses frames; desktop/host transport wiring is phase 3.
- **Human approval for connector writes.** `connectors_execute` actions that
  create, modify, send or delete data now pause on a native in-app approval card
  (Allow once / Deny) inside the calling session turn; only an explicit Allow
  once runs the action, once. Deny, cancel, a 300 s timeout or the end of the
  turn (including Stop) return `NOT EXECUTED` without executing. `confirm: true`
  is accepted and ignored, and a call without a session turn fails closed.
  Remote turns show the card on the desktop; CLI/MCP and Codex tool timeouts are
  raised to 540 s. Direct GitHub/Google Workspace MCP tools keep relying on
  their own provider permissions.
- **Per-session identity for external CLI/MCP clients.** A `native-code` CLI or
  MCP process started inside a turn inherits the turn's `NATIVE_CODE_APP_*`
  capability and the app treats it as that session (own scope; it cannot resolve
  its own requests). If the app no longer accepts the capability the lookup fails
  closed instead of falling back to the external grant.
- **`backup.export` generates and stores its passphrase.** The operator action
  now accepts only `{path}`: the app generates a strong CSPRNG passphrase, stores
  it in the encrypted Vault as `Native Code backup <yyyy-mm-dd HH:MM>` (archive
  path in the notes) and returns only `{path, bytes, vaultEntry}`. A supplied
  `passphrase` is rejected without being echoed; if the Vault is not ready the
  action fails with an actionable error and exports nothing. A failed export
  removes the Vault entry it created.
- **Vault export and import in Settings → Vault.** A "Move your vault" group adds
  Export (masked passphrase + confirmation, native save dialog, background
  execution, success/error notice) and Import (native open dialog, masked
  passphrase, confirmation step before merging, notice with added/skipped
  counts), with one line explaining that this moves a vault between Windows,
  macOS and Linux.
- **Describe your Bot and ready-made team packs.** Bot creation and onboarding
  add a deterministic "Describe your Bot" flow that turns a free-text
  description into an editable draft (name, role, mascot, color, instructions)
  reviewed and confirmed before anything is saved, plus 5 team packs (DevOps,
  Email, Research, Release, Support) that preview three Bots and a room before
  applying. No network or LLM call is used.
- **Thin LTO for release builds.** `[profile.release]` now uses
  `lto = "thin"` and `codegen-units = 1`; `scripts/package-host.sh` opts the
  remote host packages out (linux-arm64 is built under qemu).

### Changed

- **Compact web search, page reads and background job cards.** Grouped web
  searches collapse to a single 30 px row (icon, "Searched the web", result
  count, first query/domain and a subtle chevron) and expand to dense
  single-line result rows; snippets stay behind **Show snippets** and long
  previews, guides or raw text behind **Show details**. Individual
  `web_search`, `web_fetch` and `web_docs` cards start as one compact row
  (favicon, title, host/query, state) and reveal their details on click.
  Background job reports and live running cards in the transcript are a single
  32 px row (title, state, duration or exit code) with command/output (up to
  80 lines) only while expanded and a two-line failure note. The composer's
  running-in-background ledge uses 28 px rows with three visible before
  scrolling, while the Workers popover keeps the full list with commands. All
  cards keep keyboard focus rings, `aria-expanded`, reduced-motion handling and
  clickable source URLs.
- **Desktop sign-out revokes the refresh token (best effort).**
  `CloudAccounts::sign_out` now calls `POST {issuer}/oauth/v2/revoke`
  (`token`, `token_type_hint=refresh_token`, `client_id`, ~3 s timeout)
  before deleting the Vault session and ignores network/5xx/timeout failures
  so local sign-out always completes (the UI runs it on a background thread).
  Tokens are never logged or included in error messages.
- **Premium Native Code account surfaces and OIDC polish.** Onboarding's
  Account step, Settings → Account and the sidebar/rail account row now share
  premium cards and controls (brand emblem, subtle signing spinner, clear
  signed-out / signing-in / error / signed-in hierarchy, Manage account and
  Sign out, focus rings and accessible labels) while keeping **Continue in
  local** always available and doing no network when signed out. The
  authorization URL now sends `ui_locales=en` by default (override
  `NATIVE_CODE_AUTH_UI_LOCALES`), and the loopback callback page is a styled
  "You can close this tab" card with a matching error state. See
  `docs/ACCOUNTS.md`.
- **Roadmap and docs rewritten against the real state.** `docs/ROADMAP.md`
  records F0–F6 status and the path to v1.0 with Hitos 0–3; `LIMITATIONS.md`,
  `ARCHITECTURE.md`, `MCP.md`, `BOTS.md`, `PROACTIVITY.md`, `INBOX.md`,
  `CLI.md`, `ASK_SCREEN.md`, `EMAIL.md`, `CONNECTORS.md`, `BACKUP.md` and
  `VAULT.md` were updated (mobile is documented as planned, not verified; the
  updater and row-block transcripts are described as implemented; connector
  writes document the approval card; Vault export/import and the backup
  passphrase-in-Vault flow are documented).
- **Connectors guidance for models** (tool specs, bridge instructions, CLI
  hints) tells the agent to call a write once, wait for the approval card and
  never ask the user to confirm with `confirm: true`.
- **`docs/PERFORMANCE.md`** records the LTO build measurements and the startup
  CPU profile.

### Fixed

- **Windows sign-in browser open** no longer goes through
  `cmd /C start "" "<url>"`, which mangled quoted OAuth authorize URLs (the
  `&` query separators and the extra quotes reached the shell as a file path,
  showing a Windows "cannot find the file" dialog). `open_browser_url` now
  calls `ShellExecuteW` directly, which also fixes connector OAuth links that
  carry query parameters.
- **Backup summary message count** now reads `bot_blocks` for sessions stored in
  row blocks and only falls back to `blocks_json` for legacy sessions without a
  row marker.
- **Stale `store::bots` tests** now write row-block history (or clear the row
  marker for the legacy blob case) instead of relying on `blocks_json` being
  read for new sessions.
- **GPUI test suite**: fixed the long-failing composer motion, Bot automation
  and Bot chat image tests; made the login-shell test robust across shell
  families; removed the parallel flakes in `shell::app_commands` and the GPUI
  scheduler.
- **Browser integration test determinism**: turn-credential-aware grant tests
  in `external_bridge` no longer depend on ambient `NATIVE_CODE_APP_*` variables
  inherited when tests run inside a Native Code turn.
- **GPUI test isolation in a single serial process**: test shells no longer
  install the process-wide connectors and email services, so later email and
  marketplace tests no longer inherit a previous test's directory and state.
- **Startup after an unclean shutdown**: the external grant liveness probe now
  uses a 60 ms loopback timeout instead of 250 ms, removing a ~200 ms wall-time
  stall on startup when a dead `external-access.json` was left behind.

## [0.9.5] - 2026-12-31

### Added

- **Voluntary feedback and opt-in crash reports.** Settings → **Privacy &
  feedback** adds a **Voluntary reports** toggle (off by default) and a manual
  **Send feedback** dialog showing exactly what will be sent, including the
  full random anonymous install id (UUID v4 persisted at
  `<data>/install_id`). Feedback is also reachable from the sidebar/icon rail,
  the Help menu, the command palette and **Report a problem** in Diagnostics.
  When the toggle is on, the panic hook saves a sanitized marker at
  `<data>/crash/last-crash.json` (secrets redacted, home directory and user
  name stripped, bounded with visible truncation) and the next launch offers a
  non-blocking prompt whose backtrace and log tail are fully shown and
  editable before **Send report**; **Don't send** and **Turn off voluntary
  reports** delete the marker. Nothing is sent automatically, requests never
  retry and no GitHub issues are created by the app.
- **`docs/PRIVACY.md`** documents the no-automatic-telemetry stance, the
  cookieless self-hosted Umami analytics on `zeryn.pro`, the exact feedback
  and crash payloads (schema 1), the single endpoint constant
  (`feedback::ENDPOINT`, overridable with `NATIVE_CODE_FEEDBACK_URL`),
  retention and how to disable it.
- **Usage dashboard subscriptions (local only).** The Usage dashboard now
  shows a Subscriptions card with the plan or key detected for Claude Code,
  Codex CLI, OpenCode Go, Devin and Pi. It reads only local credential/config
  files, never calls provider endpoints, never prints tokens, and refreshes on
  open/focus and when its files' stat signature changes; the ledger totals
  also refresh live while the dashboard is open.
- **Usage dashboard polish.** Overview shows an "Unpriced turns excluded" chip
  when needed, totals include Priced/Unpriced turns cards, unpriced breakdown
  rows carry a "No list price" badge and "Unpriced" instead of `$0`, and
  controls have visible focus rings and state labels.

### Changed

- **Privacy copy** in the READMEs now says "no automatic telemetry; feedback
  and reports are optional and only sent by you" instead of "no telemetry".
- **Pricing coverage.** Added documented list prices for Claude Opus 5.6 and
  Sonnet 5.6 (Anthropic, 2026-12-21), Claude Mythos 5/5.1/5.2, Gemini 4
  Carbon/Neon/Hydrogen, current OpenCode Go catalog rows (Qwen4 Max, LongCat
  2.5, Hy4.1 Flash, Kimi K3.2 Flash, Muse Ember 1.1, SubQ Savant, free
  contributor tiers), OpenDesign Router's DeepSeek V4.1 Flash Eco and Kimi K3.2
  Flash Eco, and Malibu's routed/uncensored snapshots. `PricingTable::price_for`
  now resolves provider routes, dotted Claude ids, `-latest`/8-digit/4-digit
  snapshot suffixes (only when a valid date and the base exists) and the
  unambiguous harness aliases `opus` and `codex`.

### Fixed

- **Single instance per data directory.** Launching Native Code again while an
  instance already owns the same data directory no longer opens the store,
  builds a second Shell, registers global shortcuts or overwrites
  `external-access.json` with a dead endpoint. The second process asks the
  running window to restore and come forward, then exits with code 0. The lock
  is a named mutex on Windows and an `flock` lock file on macOS/Linux, keyed by
  the resolved data directory, so development and installed data stay
  independent of each other and crashed runs release their lock automatically.
  The external-access grant is now replaced atomically (unique temp + rename)
  and never overwrites a grant whose loopback endpoint still accepts
  connections. Updater relaunches and Settings restarts keep working because
  they start the new process only after the old one exits.


## [0.9.4] - 2026-12-31

### Added

- **Proactive update notice.** When the signed feed advertises a newer
  release, Native Code shows an in-app update card in the notification stack
  with release highlights, a collapsible notes list, a primary **Update now**
  action with live download/install progress, clear errors with **Try again**,
  and **Later** to silence that version. Dismissals persist per version and a
  manual check in Settings that confirms a newer release resurfaces the card
  (a failed or up-to-date check keeps it dismissed); the card shares the same
  updater state as Settings and the sidebar row. Builds without a native
  installation stay quiet, and window focus refreshes a stale check at most
  every 30 minutes.
- **In-app email send approval.** Pressing Send opens an approval sheet with
  From, To, Cc, Bcc, Subject and a body preview; only "Send now" actually
  sends (Back or Escape returns to the composer). It follows OpenBot's
  send-approval card while agent tools still cannot send or permanently delete
  mail.
- **Message pagination, per-account image preference and quoted bodies.** The
  list loads 100 rows per page with Load more and shows the total in the
  header; Settings → Email adds an "Always show remote images" toggle per
  account; reply and forward fetch the original body before quoting it.

### Changed

- **Bots are now Botijos.** The avatar system is a native Rust port of
  [Botijo](https://github.com/zamarrowski/botijo) 0.4.0 (MIT, © Sergio
  Zamarro), replacing Bloub and its 45 embedded textures. Every Bot is a shape
  (18), a pair of eyes (6) and a finish (9: gloss, matte, pearl, glass, flat,
  line, plush, crochet and fuzz) painted with its own colour, and moves on
  springs, so any state flows into the next one.
- **Avatars react to what the Bot is doing**: they think, work, talk while a
  reply is being written, listen while you dictate, ask with a badge when they
  need you, celebrate a finished turn and shake off a failed one. They look at
  a nearby pointer and hop when hovered. Reduced motion keeps one still drawing
  per state.
- **New avatar editor** in the Bot menu and the Bot settings: a live preview to
  play with, reactions to try, a shuffle button, and one group of options at a
  time (cast, shape, eyes, finish, mood) above the colours.
- Saved mascots migrate on their own: every id from earlier releases resolves
  to a distinct Botijo, and expressions become moods. `mascot` also accepts
  `botijo:<shape>/<eyes>/<finish>` with an optional `~<state>`, in the app
  tools, room and template formats and on the phone.
- **Conversation polish.** Plain note cards now share the elevated surface and
  semantic state language of job cards (icon tile, tone chip, clamped body with
  Show more); the prompt disclosure has a focus ring; attachment photos lift on
  hover; image tiles open from the keyboard with a visible focus ring; and file
  chips use the bubble's ink tint.

### Fixed

- **Integrated Email loads, refreshes and deletes reliably.** Every folder
  sync now reconciles its cached rows against the server (`UID SEARCH ALL`),
  dropping messages that were moved, expunged or deleted elsewhere; opening a
  vanished message prunes its stale row and reports that it is no longer on
  the server instead of failing as a bodyless message. Gmail's All Mail
  (`\All`, localized names such as "Todos") is recognised as Archive, folder
  names are decoded from IMAP's modified UTF-7 for display, and unread totals
  and navigation badges count each message once across INBOX, labels and All
  Mail instead of summing duplicated folder counters.
- **Trash, restore and permanent delete.** Moving a message uses `UID MOVE`
  when the server advertises it (COPY + `\Deleted` + EXPUNGE otherwise),
  refreshes both source and target counters, and archiving on All Mail servers
  removes the message from the current folder instead of copying it into All
  Mail. Trash offers Restore and a confirmed permanent Delete; `#`/Delete
  inside Trash asks for confirmation before deleting.
- **Sender avatars show up.** Avatar photo lookup is no longer gated on the
  remote-images switch, falls back from Gravatar to the domain favicon when no
  photo exists (validating image bytes before caching), and the reading pane
  resolves its sender even when it is not in the visible list.
- **Reading errors keep the message usable.** A failed body download shows an
  inline error with a Retry button; clicking the selected row retries instead
  of doing nothing.
- **User messages with image attachments wrap inside the chat.** A single-row
  prompt in the chat layout now measures a definite bubble width (capped at
  36rem), so a photo no longer lets the text grow past the column and clip off
  the left edge of the window.
- **Long background job reports keep their premium card.** Interjection rows
  split across transcript chunks are rejoined before decoding, so jobs with a
  long command or output no longer fall back to a plain notice; turn phases,
  the activity panel and the Workers popover use the same split-aware reader.
- **Re-entrant platform input is queued instead of dropped.** Input arriving
  while the GPUI app is borrowed (for example a native modal dialog pumping
  messages) is delivered in order once the update ends, instead of logging
  `RefCell already borrowed` and losing the events.


## [0.9.3] - 2026-12-31

### Fixed

- **Bot delegation launches start without opening the thread.** The cached
  read-only store connection registered session identities only when it
  opened, so a session created later (such as a Bot's `sessions.start`) made
  `Conversation::load` fail with `Session no longer exists` while reading its
  follow-ups, leaving the accepted prompt in its draft block until the thread
  became visible. Readers now resolve and remember missing session handles
  from the database, so Bot starts, hidden `sessions.send` steers and Bot
  delegation dispatch run without a tab or visibility event.

### Added

- **On-device dictation in Bot chats.** The Bot composer now shows the same
  microphone button and live dictation status as the thread composer, inserts
  the transcript into the Bot's own input without sending it, cancels with
  Esc and respects the dictation preference and shortcut.

## [0.9.2] - 2026-12-30

### Added

- **On-device speech-to-text dictation (TinyASR).** A microphone button in the
  chat composer dictates into the focused composer without sending the message:
  live partials, stop by click or end-of-turn/Silero VAD, Esc cancels without
  touching the draft, and errors explain missing microphones or denied
  permissions. Text is inserted at the cursor and stays editable.
- **Speech models on demand.** Pinned TinyASR Zipformer INT4 packs
  (`en-es-it-pt` by default, plus every other pack) and shared Silero VAD,
  tinylid and tinypar files download on demand from the pinned Hugging Face
  revision into `<data>/stt/models`, verify the compressed (and measured
  uncompressed) SHA-256 before installing, retry transient failures, work
  offline afterwards, show progress and disk usage, and can be deleted per pack
  or all at once. Automatic language detection uses tinylid. Licensing and
  attribution: TinyASR (Apache-2.0), Silero VAD (MIT), YODAS v3 (CC BY 3.0).
- **Settings → Voice and a rebindable dictation shortcut.** Toggle dictation,
  choose automatic or explicit language, manage speech packs and storage, and
  rebind or disable `Chat: Toggle Dictation` (Ctrl/⌘+Alt+V by default) from
  Voice or Keybindings. Dictation can also be disabled entirely.
- **Native microphone capture across desktops.** cpal uses WASAPI on Windows,
  CoreAudio on macOS (with `NSMicrophoneUsageDescription` and the audio-input
  entitlement) and ALSA on Linux (`libasound2-dev` at build time); audio is
  downmixed and resampled to 16 kHz mono off the UI thread.
- **Malibu is the first free preset in onboarding and Settings → Providers.**
  **Start free with Malibu** signs in with RFC 8628 browser device auth
  (`POST /v1/auth/device/start` / `poll`), stores the scoped `mp_...` key only
  in the encrypted Vault, reads the live `GET /v1/models` catalog including
  `free_access` tiers, picks a tier-aware free default (`gpt-6-luna-free`
  for Test Drive signups, `deepseek-v4.1-flash-1214-free` when available),
  shows available and locked free routes with the tier reason, and offers
  refresh, reconnect and disconnect. Device sign-in sends `ref=nativecode` in
  the start request; sign-in links and the **Malibu Console**
  upgrade link carry the Native Code referral parameter (`ref=nativecode`)
  while preserving the device-flow query parameters. Tool-calling threads and Bots run through
  the managed Pi harness: Native Code merges a `malibu` provider into
  `~/.pi/agent/models.json` idempotently (with a one-time backup, other
  providers untouched and an `apiKey` that interpolates `$MALIBU_API_KEY`) and injects
  `MALIBU_API_KEY` from the Vault when spawning Pi/omp. Offline, denied,
  expired, invalid-grant, quota-exhausted and locked-model states are reported
  with recoverable messages.

### Changed

- **On-demand Windows vsync frames (P2-4):** the GPUI Windows vsync thread
  now waits for a frame request instead of flushing and invalidating every
  visible window at display refresh forever, cutting release idle CPU from
  2.19 % to 0.08 % empty and from 1.56–2.06 % to 0.16 % with 10 chats, while
  frame-triggered animations and input keep redrawing. Release startup CPU in
  the first 6 s dropped from 4.39 s to 2.25–2.31 s (still above the 1.5 s target).
- **Row-block transcript storage with backup and repeatable migration
  (P0-3 step 3 / P1-14):** shared conversations now move from one
  `blocks_json` blob to indexed `bot_blocks` rows after a
  `.pre-row-blocks.bak` backup. Tail saves update only changed rows and use a
  trigger-maintained revision guard; a legacy `blocks_json` written by an older
  reader still falls back to the blob path. 15 MB streaming saves measured
  0.3 ms median / 0.4 ms max in `native-dev` (previously 175.8 ms baseline).
- **Fewer idle wakes with loaded chats (P2-4/P2-5):** Ask and Vault requests
  now wake conversations through a bounded notification channel instead of
  polling every 450 ms/2 s (2 s visible / 30 s hidden safety timer); machines
  only invalidate the UI when their paired picture changes; the Bot scheduler
  tick no longer redraws Bot views for its transient busy flag. Added a
  regression test asserting session subscriptions return to baseline after
  200 open/close cycles.
- **Virtualized Inbox list and list measurements (P2-2):** `Inbox::list_view`
  now renders items through `ListState`/`list` (only visible rows are built),
  matching Email. Probe tests with 200 messages and 1,000 items assert bounded
  row building and measure worst frame times of 1.89 ms (Email) and 2.75 ms
  (Inbox) in the test window.
- **Hidden browser polling stopped (P2-4):** `BrowserView` and `BrowserPip` wake
  their 16 ms polling task with a bounded channel when shown and park it while
  hidden instead of waking every 500 ms.
- **Incremental Bot chat updates (P1-7):** Bot transcripts now take the tail
  rebuild path for streaming tool bursts and continuation prose. A tail update
  rebuilds the previous source message together with the new one, replacing
  transient actions/activity rows instead of duplicating them, and Bot tool rows
  stay in the activity trail with bounded display rows; Bot prose and attachment
  manifests keep the full group rebuild. `NATIVE_CODE_PERF_BOT`
  opens a Bot chat at launch for replay profiling; `NATIVE_CODE_PERF_BOT_FULL`
  forces the previous full-turn rebuild as the comparison baseline in debug
  builds.
- **Serialized room and card row writes (P1-3):** Bot rooms and Bot chat cards
  apply updates in memory and commit through per-session background write queues
  (`runtime/row_queue.rs`). Jobs run in order, failed jobs stay at the queue head
  and retry while the error is shown in the room or chat, and room session
  creation, transcript loading and card reconciliation no longer take the store
  lock on the interface thread. `append_room_row` uses the in-memory rows.
- **Remaining UI-thread store access and development warning (P1-5):** To-dos
  writes, Inbox view-state saves, room session deletion and conversation
  capability/backdrop updates move off the interface thread; the Thread tools
  menu reads capability overrides cached on the conversation. Development
  builds log a once-per-site warning when `locked()` runs on the UI thread
  outside a shrinking allowlist.
- **Incremental transcript phases and turn caches (P0-1 steps 3-5):** the chat
  transcript keeps a cached phase scan (`Activity`) that extends only the tail
  message on streaming patches, plus per-turn aggregates (`TurnCache`) and an
  incremental phase summary, so tool bursts no longer rebuild the whole tool
  group or rescan the turn on every update. Tail-only patches rebuild just the
  changed message and refresh the phase header and rail tail in place; reveal
  frames reuse the same tail path. The replay CLI accepts `REPLAY_TOOLS` and
  `REPLAY_TOOL_KB` to generate 16 KB tool bursts for profiling.
- **Background job cards redesigned.** A running job and its result now share one
  card: an icon for the kind of work (shell, build, checks, tests, search, Git,
  JavaScript, process, agent) with its live state on the corner, a title, one
  readable line (the test counts, Cargo's `Finished` line, the last thing it
  printed or the command without its `cd`/`export` setup), how long it took and
  its state. A failed job shows its first error and exit code without opening it.
  Opening a card, also with the keyboard and also while the job runs, shows when
  it started, its duration, the whole command or script and its output. Durations
  go from launch to result and are left out when a time is missing. A script sent
  to the background keeps its own title and code instead of reading "Eval js".
  Launched thread cards use the same surface, state badge and progress line, and
  nothing moves under reduced motion.
- **Performance audit follow-up (P0-1, P0-2, P0-3, P1-1, P1-2, P1-4, P1-5, P1-6, P1-8, P2-2, P2-4, P2-5, P2-6, P3-2, P3-3):**
  the transcript caches parsed tool facts (`ToolFacts`, `Arc<ToolCall>`) and reuses them
  across rebuilds, phases, web groups, activity panels, launch cards and git turns;
  streaming updates coalesce into one patch per frame without crossing finish,
  approval, question, delivery, config or worktree boundaries. Bots read spending
  budgets from the in-memory overview, refresh after usage is recorded, notify only
  when a tick changes state and re-check budgets in the background before launching
  a scheduled run. Projects & threads releases the store between snippet loads and
  caches turn snippets by `updated_at` in the settings sidecar; turn receipts update
  only that sidecar (`session_account_id` / `save_turn_info`), and the command
  palette ranks file matches with a top-40 heap on a background worker. A dedicated
  read-only SQLite connection serves history, paging, snippets, budgets and other
  reads; capabilities are cached per focused thread/Bot and the send budget gate
  reads an in-memory overview; blob transcript saves merge and encode off the writer
  lock with a ticket checked before `BEGIN IMMEDIATE` commit. Per-session
  subscriptions are dropped when a session closes, hidden Browser/PiP/chat polling
  backs off, Email's message list is virtualized, Inbox caches its filtered rows,
  and diagnostics now log silent busy seconds, the last UI operation on stalls,
  slow store holders/waiters and tool-row parse counts; host CPU/memory pressure
  works on Windows and Linux, Linux file watches skip ignored trees, hover/health
  caches are bounded to 256 entries, SQLite writers use WAL with
  `synchronous=NORMAL` and a 64 MiB page cache and reuse decoded blocks while
  `PRAGMA data_version` is unchanged, and window-state saves coalesce over 250 ms
  in production.
- **macOS packaging metadata and entitlements:** `assets/branding/Entitlements.plist`
  no longer requests `com.apple.security.cs.allow-jit` or
  `com.apple.security.cs.allow-unsigned-executable-memory`; hardened-runtime
  builds need no extra entitlements (QuickJS is interpreter-only, Metal shaders
  compile through the system service, and WebKit runs content out of process).
  `scripts/package-host.sh` now targets macOS 12.3 for both host architectures,
  matching the app's `LSMinimumSystemVersion`.
- **Docs describe the macOS WebKit usage accurately:** the app UI has no
  webview, while generated Bot HTML documents render in an opaque,
  non-persistent `WKWebView` on macOS (the only `WebKit.framework` linkage);
  Windows and Linux keep the text fallback. `objc2-web-kit` carries a comment
  mapping every enabled feature to `bots/html.rs`.

### Fixed

- **One card per started thread.** Steering a thread, or an agent following it up
  in a later turn, updates the card it already has instead of adding another
  "started a thread" card, on the desktop and on the phone. A session that two
  threads of a Bot worked with is kept as one launch, with the times and result
  the app had learned about it.
- **Web searches no longer pile up.** Searches in a turn share one card unless
  something you can read stands between them: a background job, reasoning,
  another tool or commentary folded away with the work no longer splits them.
  Asking the same query again in the turn counts on the card that has it, a
  search that worked on a second try is not reported as failed, and another page
  of the same query keeps its own results instead of being hidden as a repeat.
  The empty "Ran a tool" line above a search card is gone.
- **Job reports without a command are recognized when their output has
  parentheses;** they used to read "Background job sent an update".
- **Consecutive web searches no longer pile up as repeated cards.** The
  transcript now groups consecutive `web_search` calls into one compact,
  collapsed-by-default group (`N web searches · M results`) with query chips,
  duplicate-query deduplication (`×N`) and running/completed/failed/cancelled
  states; expanding it keeps every search's results and **Show N more
  results** fold. The disclosure is keyboard accessible with a visible focus
  ring, wraps on narrow widths and respects reduced motion.
- **Repeated identical `web_search` queries reuse a short-lived cache** in
  `WebService::search` (provider, normalized query, limit, offset and
  freshness; 64 entries for 5 minutes). Errors are never cached and saving
  Settings → Web clears it.

## [0.9.1] - 2026-12-29

### Añadido

- **Versión de escritorio para macOS** ([`docs/INSTALL.md`](docs/INSTALL.md#macos)):
  la app nativa en macOS 12.3 o posterior, para Intel x86_64 y Apple Silicon
  arm64.
  - **AppKit** para la bandeja en la barra de menús (`NSStatusItem`), la barra
    de menús y atajos Cmd, los semáforos nativos, los paneles flotantes, el
    dock y el icono del Dock que recupera la ventana oculta. Notificaciones por
    Notification Center.
  - **Atajo global** con HIToolbox (sin permiso de Accesibilidad) y **Ask the
    screen** con ScreenCaptureKit (o `CGDisplayCreateImage` antes de macOS 14)
    y su permiso de Grabación de pantalla, con botón **Allow…** en Ajustes y
    explicación si falta.
  - **Vault** con el Llavero de macOS; DPAPI y el llavero de Linux siguen igual.
  - **Empaquetado**: `scripts/package-macos.sh` y `scripts/package-native.mjs
    macos` generan `.dmg` y `.zip` con firma ad-hoc, o `.app.tar.gz` firmado con
    Developer ID y notarizado. `npm run release -- --macos-packages` los publica
    y añade el objetivo `darwin-*-app` al feed solo si está notarizado. El
    bundle arregla las rutas de licencias, declara `LSMinimumSystemVersion` 12.3
    y `NSAppleEventsUsageDescription`, y se lanza sin launcher.
  - **Updater**: reconoce la app instalada (Developer ID → se actualiza con el
    `.app.tar.gz`; ad-hoc → avisa y enlaza a la descarga) y pide mover la app a
    Aplicaciones si macOS la ejecuta translocada.
- **Versión de escritorio para Linux x86_64** ([`docs/INSTALL.md`](docs/INSTALL.md#linux)):
  la misma app nativa en X11 y Wayland, desde Ubuntu 22.04, Debian 12 o Fedora 41.
  - Paquetes `.deb`, `.AppImage` y tarball con icono y entrada de menú,
    generados por `scripts/package-linux.sh` o dentro de `scripts/linux/Dockerfile`.
    `npm run release -- --linux-packages dist/linux` los firma y los añade al feed;
    sin esa opción la release de Windows no cambia.
  - **Vault** protegido por el llavero del escritorio, o por una passphrase maestra
    si no hay llavero. DPAPI sigue igual en Windows.
  - **Dock**, **Ask the screen** y su atajo global en X11; **bandeja** y
    **notificaciones** por D-Bus. Lo que el escritorio no permite no se ofrece.
  - **Updater**: AppImage y `.deb` se actualizan desde el feed firmado; el tarball,
    o un feed sin paquete de Linux, avisa de la versión nueva y dónde descargarla.

### Corregido

- La lista de worktrees salía vacía con un Git anterior a 2.36, que no conoce
  `git worktree list -z`.
- Ask the screen mostraba la captura con el rojo y el azul cambiados, también en
  Windows. La imagen que recibía el agente ya era correcta.

## [0.9.0] - 2026-12-29

### Añadido

- **Tarjetas premium para las tools web nativas** (`web_search`, `web_fetch`
  y `web_docs`, en `crates/native-code-gpui/src/transcript/tools/web.rs`):
  cabecera con icono, consulta o página, proveedor, contador, formato y
  duración; resultados con glifo de sitio, título, URL legible, snippet a 3
  líneas y enlaces clicables; lista plegable de 3 en 3 cuando es larga y
  `next_offset` al pie; lectura de página con título, URL final, «Open page»,
  vista previa Markdown renderizada (encabezados, listas, negritas, código),
  «Show more»/«Show less», rango de caracteres, palabras, notas y paginación;
  estados de carga con esqueleto animado (estático con `reduce-motion`), vacío,
  error humano con CTA **Open Settings → Web** cuando falta clave o proveedor,
  y cancelado; `web_docs` como tarjeta mínima plegable. La card entiende el
  JSON del core, respuestas dobladas/envueltas (CLI `{"tool","text"}`,
  `content` MCP, JSON-RPC, string doblemente codificado), alias camelCase,
  errores JSON completados y resultados de `web_search` en texto numerado;
  nunca muestra el antiguo mensaje críptico «without parseable results».
- **Inbox con Gitea** ([`docs/INBOX.md`](docs/INBOX.md)): nuevo proveedor
  `gitea` para instancias propias (por ejemplo en una VPS accesible por
  Tailscale), con la misma integración que GitHub/GitLab en la página Inbox y
  en **Settings → Inbox → Services**: URL base con barra final o subruta
  (`/gitea/`), token de acceso validado con `GET /api/v1/user` y guardado en
  `gitea-config.json` (cabecera `Authorization: token <token>`), detección del
  repo por remoto Git cuando coincide el host, issues y pull requests (asignados
  y con review pedida en **Needs my attention**), detalle, hilo con comentarios
  y reviews, publicación de comentarios, archivos y diff del PR, estados
  open/closed/merged, labels, assignees, draft, mergeable y paginación
  `page`/`limit` con `Link`/`X-Total-Count`. Errores 401/404 claros, glifo
  propio `inbox-gitea`, fila en Settings y triggers de automatización
  `gitea` (`issue_opened`, `pull_request_opened`).
- **Máquinas remotas: añade tu Mac o un Linux**
  ([`docs/REMOTE_ACCESS.md`](docs/REMOTE_ACCESS.md)): **Settings → Connections →
  Add machine** instala por SSH un host propio, escrito en Rust y sin Node.js,
  desde los releases de Native Code y con SHA-256 comprobado. Muestra sistema,
  versión, agentes y estado, y permite reconectar, actualizar, desconectar y
  revocar. Funciona en macOS (Intel y Apple Silicon) y Linux (x64 y arm64).
- **Bots que viven en otra máquina** ([`docs/BOTS.md`](docs/BOTS.md)): el nuevo
  ajuste **Runs on** lleva un Bot a tu Mac o Linux. Trabaja allí con su propia
  carpeta, shell, archivos, Git, web y navegador, y sigue aunque cierres el PC.
  Las acciones de la app siguen pasando por este PC con los mismos permisos.
- **Elige la máquina al abrir un thread**
  ([`docs/REMOTE_ACCESS.md`](docs/REMOTE_ACCESS.md)): el selector
  **Environment** del composer lista este PC, tus máquinas con su estado y los
  sandboxes. Un thread vacío se mueve a una carpeta de la máquina sin perder lo
  escrito, y el selector enseña dónde corre de verdad.
- **Un Bot remoto usa lo mismo que uno local**: Vault, sandboxes, imágenes, los
  MCP de la app y su escritorio Docker, sin copiar claves a la máquina. La
  tarjeta del Vault dice dónde se usará el secreto. Usar la pantalla de este PC
  desde otra máquina es un permiso aparte, apagado al principio.
- **`localPath` en `sandbox_upload` y `sandbox_download`**: mueve archivos de la
  carpeta de trabajo sin pasar su contenido por el agente.
- **Computer Use en un Mac remoto**
  ([`docs/COMPUTER_USE.md`](docs/COMPUTER_USE.md)): con permiso de la máquina y
  del Bot, ambos apagados al principio, y guía para Accesibilidad y Grabación de
  pantalla.
- **Telegram por Bot con @BotFather** ([`docs/TELEGRAM.md`](docs/TELEGRAM.md),
  [`docs/BOTS.md`](docs/BOTS.md)): cada Bot puede vincular su propio bot de
  Telegram desde **Settings → Telegram** con token enmascarado validado con
  `getMe`, guardado solo en el Vault cifrado (tag `telegram`), nunca en
  SQLite, logs, errores, transcripts ni acciones. Long polling por conexión
  (`getUpdates` con offset y dedupe persistidos en
  `<datos>/telegram/telegram.db`), manejo de 401/409 (`deleteWebhook` solo con
  consentimiento), 429 `retry_after` y backoff de red; el runner arranca con
  la app, se reconcilia al cambiar conexiones o archivar Bots y se para al
  salir/desconectar. Emparejamiento con código de un solo uso y deep link
  `https://t.me/<username>?start=<code>` (`/start <code>` / `/pair <code>`);
  chats desconocidos se rechazan en backend con respuesta neutra; lista de
  chats vinculados y desvincular. Comandos `/start`, `/help`, `/new` (nuevo
  hilo), `/status` y `/stop`. El texto normal entra al hilo del Bot como turno
  interno con tarjeta `telegram` visible y envoltorio de datos no confiables;
  la respuesta del Bot vuelve solo al chat que originó el turno, troceada a
  4096 caracteres (las respuestas de la UI no se reenvían). Acciones
  `telegram.status/connect/disconnect/chats/unlink_chat/regenerate_code` con
  scoping Bot/Operator, CLI `native-code telegram docs|<acción>` y estado de
  conexión en el perfil del Bot.
- **Proactividad seleccionable con líder, seguimiento y avisos**
  ([`docs/PROACTIVITY.md`](docs/PROACTIVITY.md),
  [`docs/BOTS.md`](docs/BOTS.md)): nueva página **Settings → Proactivity** con
  toggle maestro opt-in, pestañas Temas (fechas límite, respuestas, próximos
  pasos e ideas), Seguimiento (Pendientes/Historial, filtro por agente,
  limpieza con confirmación, abrir/marcar hecha/descartar), Avisos (zona
  horaria local con DST, ventana 09:00–19:00 y nivel Quiet/Normal/Frequent),
  Fuentes (chats/hilos, memoria/notas/tareas, email si está conectado y
  automatizaciones, con permisos heredados del Bot) y selector de agente líder
  más miembros. El scheduler ejecuta comprobaciones ocultas con modelo de
  triaje sobre fragmentos mínimos, coordina a varios agentes de forma
  determinista (el líder gana duplicados), aplica dedupe a 3 días, cooldown,
  topes diarios y de pendientes por nivel, y entrega cada aviso como mensaje no
  leído del Bot con notificación de escritorio diferida por horario y quiet
  hours; las ideas se guardan sin aviso. Persistencia retrocompatible en
  `proactivity` y `proactivity-board` (`serde(default)`), acciones
  `proactivity.list|propose|complete|dismiss|clear`, y la configuración
  existente del Bot se reetiqueta como **Chat narration** sin migrar datos.
- **Cabeceras HTTP y multiturno real en motores OpenAI-compatible**
  ([`docs/PROVIDERS.md`](docs/PROVIDERS.md),
  [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)): `engines.json` admite
  `headers` opcionales en motores OpenAI-compatible (de forma retrocompatible:
  ausente = vacío, no se serializa si está vacío), con validación de nombres,
  valores y cabeceras reservadas del transporte. Los valores sensibles deben
  ser referencias `vault:<entrada>` y se resuelven al construir la petición
  (`chat/completions` y `/models`), sin guardar ni imprimir secretos en
  `engines.json`, logs o errores. Settings → Providers edita las cabeceras como
  pares `Name=value` separados por `;`. El transporte OpenAI-compatible envía
  ahora el mensaje `system` seguido de todo el historial multiturno
  (`user`/`assistant` en orden, mapeado desde el transcript interno y acotado a
  256 KiB desde el turno más reciente), en lugar del resumen textual stateless;
  se mantienen streaming, adjuntos, métricas, manejo de errores y el error
  explícito ante `tool_calls`. Desbloquea pasarelas con cabeceras como
  `X-CE-Free-Only` / `X-CE-Pin-Offer` sin depender de un YAML externo.
- **Onboarding con motores personalizados y tiers gratuitos**
  ([`docs/PROVIDERS.md`](docs/PROVIDERS.md),
  [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)): el paso de proveedor del
  primer arranque lista los motores `custom:*` configurados (con insignia
  **Free tier** cuando corresponde), detecta servidores locales gratuitos
  (Ollama/LM Studio) y permite crear un **Free API tier** OpenAI-compatible
  desde el propio onboarding con base URL, modelo, cabeceras opcionales y clave
  Vault opcional, sin requerir ningún CLI integrado instalado. Conserva las
  rutas actuales de CLIs, instalación gestionada, detección y catálogo de
  modelos; los motores custom cargan modelos con `models_for_engine` y el
  proveedor/modelo elegido se persiste como `default_provider`/`default_models`.
  El resolvedor de chats nuevos (`NewChatChoice`) acepta harness ids `custom:*`
  para que el primer hilo use el motor elegido.
- **Marketplace unificado: Apps, Skills y Plantillas** ([`docs/CONNECTORS.md`](docs/CONNECTORS.md), [`docs/SKILLS.md`](docs/SKILLS.md), [`docs/AUTOMATIONS.md`](docs/AUTOMATIONS.md)):
  nueva cabecera con pestañas Apps / Skills / Templates, búsqueda, filtros por
  colección o categoría, orden conmutable, estados de carga/error/vacío y
  detalle con migas de pan y acción principal. **Apps** conserva todo el flujo de
  conectores (Composio, MCP directo, cuentas, backend y ajustes de conexión) y
  añade orden Curated / A–Z / Connected first, tarjeta con acceso a detalle,
  vista de detalle con conexión, cuentas, backend, metadatos, uso y apps
  relacionadas. **Skills** muestra el catálogo real de la biblioteca instalada y
  las skills de proyecto/personales descubiertas (`skills/catalog.rs`):
  activar/desactivar global, instalar/actualizar desde archivo o carpeta con
  preview, desinstalar con confirmación y detalle con instrucciones Markdown y
  recursos. **Templates** expone las plantillas de automatización
  (`automations/templates.rs`): búsqueda, categorías, popular, detalle con
  prompt y calendario, y **Use template** abre el editor precargado. Selectores
  estables, foco de teclado visible, `role`/`aria` y rejillas responsive 3/2/1
  columnas en claro y oscuro.
- **Búsqueda web y lectura de páginas integradas** ([`docs/SEARCH.md`](docs/SEARCH.md)):
  nuevas tools nativas `web_search`, `web_fetch` y `web_docs`, inyectadas por el
  bridge `native_code_web` (`web-mcp` / `native-code web …`) en Claude, Codex y
  ACP, con `cli_hint` para los transportes sin MCP. Una instalación nueva
  funciona sin configurar nada con **DuckDuckGo** + el **lector HTTP
  integrado** (sin API key). Proveedores de búsqueda: DuckDuckGo, Exa MCP
  (tier gratuito), Brave Search, Serper, Tavily, Exa, TinyFish y Firecrawl;
  de lectura: HTTP integrado, Firecrawl (tier gratuito), Tavily, Exa, Exa MCP
  (tier gratuito) y Jina Reader (tier gratuito). **Settings → Web** elige
  proveedor, guarda solo referencias `vault:<entry>` (rechaza secretos
  literales), muestra estado, prueba la conexión con **Test** y permite volver
  a los valores gratuitos. El lector integrado aplica protección SSRF
  (bloquea loopback, redes privadas, link-local/metadata y rangos reservados,
  revalida cada redirección y filtra direcciones en la resolución DNS),
  límites de tiempo y tamaño, y convierte HTML en Markdown sin HTML crudo. El
  chat muestra una tarjeta nativa con proveedor, estado, resultados
  enlazables, vista previa y errores claros. `<datos>/web.json` se incluye en
  las copias `.ncbak`. Los servidores MCP SearxNG y Crawl4AI existentes siguen
  intactos.
- **Carga perezosa de MCP en harnesses sin ToolSearch nativo**
  ([`docs/MCP.md`](docs/MCP.md)): nuevo gateway compacto
  `native-code mcp-gateway` (`crates/native-code-core/src/mcp_gateway.rs`) que
  expone solo `find_tools` y `call_tool` y mantiene los esquemas upstream fuera
  del contexto hasta que se usan. Sustituye la inyección directa de servidores
  lazy en Pi, omp, ACP (excepto motores ACP personalizados) y OpenCode v1;
  Claude y Codex conservan su ToolSearch/tool_search nativo y OpenCode v2 usa
  Code Mode con `codemode` explícito por servidor. La config del gateway es
  content-addressed (`<datos>/control/mcp/gateway-<hash>/config.json`) y solo
  guarda nombres de variables de binding, nunca secretos; si falta ejecutable o
  `data_dir` o falla el staging, hay fallback a inyección directa.
- **Registro MCP**: campos aditivos `lazyTools` global (por defecto `true`,
  ausente en ficheros antiguos = `true`) y `toolLoading` por servidor
  (`lazy`/`eager`), sin subir `version`; `mcp.list`/`mcp.update` y la UI los
  exponen. Settings → MCP añade el toggle «Load tools on demand» y el selector
  por servidor «Tools: On demand / Always loaded».
- **Auditoría de contexto**: `native-code context audit --json '{...}'`
  (`context_audit.rs`) mide instrucciones, catálogo de skills, servidores
  lazy/eager, modo de entrega por harness, alma/memoria/diario de un Bot y,
  con `"probe":true`, los esquemas MCP reales frente al coste fijo del gateway.
  Sin Vault desbloqueado, los servidores con `vault:` se cuentan con transporte
  placeholder y se listan en `unresolvedServers`.
- **Operador y tool `app` compactos**: la tool `app` MCP ya no embebe el
  catálogo `HELP` (~14 KB) en su descripción; `action:"help"` lo sirve
  localmente bajo demanda. El prompt de Operator se reduce y viaja por la capa
  de control (system prompt/instrucciones preparadas) en harnesses con control.
- **Estabilidad de bridges**: `interact`, `browser`, `computer`, `sandbox`,
  `vault`, `email`, `image` y `connectors` comparten `turn_hub::TurnHub`
  (listener loopback por proceso, secreto/token estable por sesión y hook de
  cierre solo para la generación dueña del turno), de modo que el entorno del
  turno es estable entre turnos de la misma sesión y el pool `parked` puede
  reutilizar procesos en caliente.

### Cambiado

- **Marketplace superfluido: filas flex, derivados cacheados y sin trabajo ajeno**
  (`crates/native-code-gpui/src/marketplace/`,
  `crates/native-code-gpui/src/shell/app_views.rs`,
  `scripts/perf/marketplace-run.ps1`): Apps, Skills y Templates dejan de usar la
  rejilla CSS de Taffy, que re-medía cada tarjeta varias veces por frame, y
  dibujan filas flex equivalentes; filtro, orden, conteos, secciones visibles e
  índices de búsqueda en minúsculas se cachean por
  instantánea/consulta/categoría/orden y sólo se recalculan cuando cambian;
  reabrir Marketplace con el mismo contexto ya no relanza conectores ni skills;
  la vista se incrusta en el Shell con caché de vista para que los repintados
  ajenos no la reconstruyan; las colecciones largas de Skills se paginan de 60
  en 60 con **Show N more**; y el ancho medido ya no provoca un doble render
  inicial. Medido con `scripts/perf/marketplace-run.ps1` (2500 apps remotas y
  300 skills, datos aislados): draw medio 252 → 6,5 ms en `native-dev` y 5,4 ms
  en release, peor 1881 → 39 ms, CPU del hilo principal 69 % → 17 %, CPU total
  del proceso 57,8 → 6,9 s y scroll/hover de Apps ~12 ms. Ver
  [`docs/VERIFICATION.md`](docs/VERIFICATION.md).
- **Marketplace virtualizado y sin rejillas CSS de Taffy**
  (`crates/native-code-gpui/src/marketplace/`,
  `crates/native-code-gpui/src/primitives.rs`,
  `crates/native-code-gpui/src/bots/`, `onboarding.rs`,
  `settings/widgets.rs`, `usage_dashboard.rs`, `visuals.rs`,
  `scripts/perf/marketplace-run.ps1`): la página de Marketplace pasa a una
  lista virtualizada por filas (`ListState` + `list()`): solo se construyen y
  miden las filas cercanas al viewport, incluidas filas de tarjetas de Apps,
  Skills y Templates, cabeceras de sección, avisos, toolbar y pie; cambiar
  consulta/categoría/orden/pestaña/columnas reconstruye el modelo barato de
  filas y reinicia la lista. Las rejillas CSS `.grid()`/`.grid_cols()`
  restantes de la app (Bots machine/workplace, onboarding, Settings
  segmentado, usage dashboard y visuals `Node::Grid`) se sustituyen por filas
  flex equivalentes mediante `primitives::grid_row/grid_rows`. El arnés de
  perfilado admite filtrar temas y anchos del tour por separado y el tour de
  `skill-detail` elige la skill ya cargada. Medido con
  `scripts/perf/marketplace-run.ps1` en `native-dev` aislado: el peor frame
  de tecleo de búsqueda en Apps baja de 24,62 a 6,66 ms (media 18,38 → 3,91
  ms), hover/scroll de Apps ~2,5–4 ms, el `AVERAGE` de `draw` de 7,00 a
  2,70 ms y la CPU total del proceso de 7,41 a 4,41 s. Ver
  [`docs/VERIFICATION.md`](docs/VERIFICATION.md).
- **Sin GitHub Actions; paquetes del host locales en la release**
  ([`docs/RELEASES.md`](docs/RELEASES.md),
  [ADR 0008](docs/adr/0008-host-propio-para-maquinas-remotas.md)): se elimina
  `.github/workflows/host.yml` y `scripts/check-repo.mjs` vuelve a rechazar
  cualquier workflow (ADR 0004). `scripts/package-host.sh` compila también la
  otra arquitectura (`darwin-arm64` desde un Mac Intel y `linux-arm64` desde
  Linux x64); `npm run release` toma los cuatro paquetes de `dist/host` (o
  `--host-packages <carpeta>`), exige que estén todos y verifica su SHA-256
  antes de publicar.
- **Projects & threads rediseñado** ([`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)):
  una sola columna de proyectos en lugar de dos tarjetas de alturas distintas
  con huecos. La cabecera dice en una frase qué está pasando, los filtros pasan
  a un control segmentado con contadores y la búsqueda resalta lo encontrado.
  Cada hilo es una fila con título, última respuesta, modelo, rama y hora;
  al pasar el ratón o enfocarla aparecen archivar/restaurar y el menú. Los
  proyectos sin hilos activos se agrupan aparte y los archivados se abren desde
  un botón, sin avisos repetidos. Los proyectos largos enseñan los primeros
  hilos y `Show N more`. Teclado: `/` o `Ctrl+F` para buscar, flechas, Inicio y
  Fin entre hilos, `Esc` limpia la búsqueda y el filtro. Solo se construyen las
  filas cercanas a la pantalla.
- **Memoria y contexto de Bots** ([`docs/BOTS.md`](docs/BOTS.md)):
  `memory::within_budget` colapsa duplicados cercanos vivos (Jaccard ≥ 0,85;
  gana una copia fijada frente a una sin fijar y, entre iguales, la más
  reciente; siempre sobrevive una copia fijada) y omite historial tachado no fijado
  en ficheros estructurados; los ficheros legacy sin duplicados siguen siendo
  byte-idénticos dentro del presupuesto. El alma se limita a 12 000 caracteres
  con marcador de truncado.
- **Brief de rotación**: `rotation_brief_with_plan` incluye el plan actual de
  la sesión (título, progreso, pasos y detalle del paso activo), elimina
  bloques de código de intercambios antiguos, deduplica y corta por palabra;
  el umbral de rotación usa `CompactionPolicy::for_kind(kind).enter`.
- **ACP**: el bloque de control viaja una vez por sesión (`systemPrompt` con
  `mode:"append"` si el agente lo anuncia; si no, antepuesto al primer prompt)
  y solo se reenvía si cambia o tras compactar, en lugar de repetirse en cada
  `session/prompt`.
- **Catálogo de skills**: presupuesto total de 16 KiB con descripciones
  adaptativas y recuento de skills omitidas; `context::estimate_tokens` añade
  recargo acotado para Unicode y código denso manteniendo ASCII a 4 chars/token.
- **Bridges internos**: `serve` usa `TurnHub::authorize_with` (token de sesión
  en tiempo constante + puerta de turno activo) y los default por turno
  (`default_cwd` de Vault, sandbox por defecto) viajan en metadatos del turno.

### Corregido

- **La tarjeta de `web_search`/`web_fetch` ya no muestra «The search finished
  without parseable results»**: además de aceptar los sobres reales con los
  que llega `call.output`, el límite de salida guardada de las tools web sube
  a 160 KiB para que un `web_fetch` máximo no pierda la cabecera del JSON, y
  las respuestas de texto plano se presentan como resultados o extracto
  legible en vez de caer en un mensaje críptico.
- La app ya no se cierra cuando llega un parche del transcript más allá de las
  filas cargadas (un turno fallido, paralelo o una ventana reemplazada): el
  parche se descarta con aviso y la conversación recarga la transcripción desde
  la base de datos.
- Un thread remoto cuya máquina no responde se reintentaba sin pausa al abrirlo;
  ahora lo hace cada tres segundos.
- **Projects & threads**: un hilo que espera una aprobación aparece como
  `Needs input` y no como `Running`, y `Esc` en la búsqueda la limpia en vez de
  cerrar la página.
- Los puertos y tokens de `interact`, `computer`, `sandbox`, `vault`, `email`,
  `image` y `connectors` ya no cambian en cada turno, evitando invalidar la
  clave del pool `parked` y la caché de prompt de procesos reutilizados.

## [0.8.3] - 2026-12-27

### Añadido

- **Control de energía de los escritorios de Bot** ([`docs/BOT_DESKTOPS.md`](docs/BOT_DESKTOPS.md)):
  nuevas tools `desktop_start`, `desktop_stop` y `desktop_restart`, idempotentes
  y guiadas por el `Workplace`/política del turno (privado → compartido → este
  PC solo si está permitido por Bot). `desktop_stop` y `desktop_restart`
  conservan `/home/cua` y `/workspace/<bot>`, se niegan si otra sesión/Bot usa el
  escritorio compartido indicando quién es, y **nunca tocan este PC**. En turnos
  con host (`This PC`) `desktop_stop`/`desktop_restart` fallan y `desktop_start`
  informa de que no hay nada que arrancar. `desktop_status` amplía su salida con
  estado de energía, último uso, cola/posición, límites de inactividad y de
  privados y motivo si está parado, sin arrancar nada. Las tres tools quedan
  auditadas en `audit.jsonl` (también los rechazos) y expuestas por
  `computer_bridge` (MCP/CLI), guías e instrucciones.
- **Automatic más fiable y explicativo** ([`docs/BOT_DESKTOPS.md`](docs/BOT_DESKTOPS.md)):
  el router refresca el estado de Docker cuando la caché está obsoleta (sin
  decidir el fallback con datos viejos), respeta el límite de privados
  (`private_full`) y explica en notas por qué falta destino (`HOST_NOT_ALLOWED`,
  `HOST_DISABLED`, `HOST_UNATTENDED`, `PRIVATE_FULL`). Las notas que no explican
  el destino elegido ya no ensucian la primera respuesta cuando Automatic usa un
  escritorio Docker.
- **Rastro de los cuelgues en Windows y Linux** ([`docs/LOGS.md`](docs/LOGS.md)):
  el log indica cuándo deja de responder la interfaz, cuánto dura y qué esperó
  más de 250 ms por la base de datos.
- **Hilos abiertos por un Bot visibles en el chat**
  ([`docs/BOTS.md`](docs/BOTS.md)): la tarjeta de sesión lanzada aparece en
  cuanto el Bot abre el hilo (también mientras sigue trabajando), anima el
  cambio de estado con anillo y barra viva, muestra proyecto/modelo, estado,
  tiempo y error, y abre el hilo con clic o Enter/Espacio. Con movimiento
  reducido pinta el estado final sin animar.
- **Trabajos en segundo plano como tarjetas en el chat**
  ([`docs/BOTS.md`](docs/BOTS.md)): cada tarea viva muestra una tarjeta con
  spinner, comando y reloj; al completarse, fallar o pararse, su resultado
  queda en el chat —también en chats de Bot— como tarjeta desplegable con
  comando, salida acotada, código de salida y copia, ocultando los informes
  intermedios ya reemplazados. La bandeja «Running in background» sobre el
  compositor se mantiene y adopta el mismo acabado.
- **Lenguaje visual unificado para interacciones con el usuario**
  (`interaction_ui.rs`): `ask_user`, peticiones de Vault (nuevo secreto o
  entrada existente, siempre enmascarada), aprobaciones, preguntas del
  proveedor, **Needs you**, tarjetas de plan y trabajos comparten material de
  cristal, jerarquía de cabecera, botones con anillo de foco visible, pills de
  estado, filas de opción y respeto a `reduce-motion`; las ventanas estrechas
  compactan márgenes y envuelven acciones sin solapes.

### Cambiado

- **Cua Driver 0.87.0** ([`docs/COMPUTER_USE.md`](docs/COMPUTER_USE.md)):
  pin subido de 0.81.1 a la última release `cua-driver-rs-v0.87.0` (ZIP
  `5a0ceb79…`, `cua-driver.exe` `4b90fd6b…`, `git_sha 58fd2cf726de`; hashes
  Linux x86_64/arm64 actualizados en la imagen `native-code-cua:0.87.0-*`).
  Adaptado al contrato nuevo sin perder tools de Native Code: arranque con
  `--legacy-mcp` desde 0.82.0 (la superficie packed por defecto solo lista
  `apps`/`computer`/`browser`), `computer_press_key` con `press_key` +
  `modifiers` (retirado `hotkey`), `computer_move_cursor` sobre `hover`,
  `computer_verify` evaluado en Native Code sobre `get_window_state`
  (`elements`) y `computer_zoom` recortado localmente en JPEG (captura
  display-only que no invalida tokens), y `computer_steps` traduce
  `double_click`/`right_click`/`hotkey`/`move_cursor` al `run_steps` exacto de
  0.87.0 (sin búsqueda por rol/nombre ni `wait_for`/`expect`). Manifiesto
  `bounded` actualizado al registro vigente (las tools retiradas impiden cargarlo
  en 0.87.0), `doctor --json` y `tools/list` verificados con el binario real.
- **Needs you y plan rediseñados**: la bandeja muestra lista agrupada con
  estado seleccionado, detalle con contexto y acciones con sus atajos; el plan
  sobre el compositor muestra progreso, paso actual, secciones plegables y
  estados `Now`/hecho, y se puede plegar desde el teclado.
- **Aprobaciones y preguntas del proveedor** usan la misma tarjeta que el
  resto de interacciones, con detalle monoespaciado desplazable, pager,
  cuenta atrás y acciones que responden a clic y teclado.

### Rendimiento

- **Arranque y barra lateral con historiales grandes**
  ([`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md),
  `crates/native-code-core/src/store/shared.rs`): los datos de cada hilo
  (título, fecha, worktree, cola, borrador…) se leen de un índice propio en vez
  de recorrer la conversación entera, y las claves antiguas de Bots se buscan
  una sola vez por base, no en cada arranque. Con 165 hilos y 266 MB, listar
  hilos baja de 253 ms a 0,2 ms y el primer frame de 1,9 s a 0,8 s. La primera
  apertura crea el índice y tarda unas décimas más, una sola vez.
- **Escribir en hilos largos bloquea menos la interfaz**
  (`crates/native-code-gpui/src/runtime/persistence.rs`): cada guardado escribe
  la conversación una vez en lugar de tres (de 105 a 76 ms con 5 MB) y, durante
  el streaming, los guardados se espacian según lo que cuestan, hasta 5 s. Los
  mensajes aceptados y el final del turno se siguen guardando al momento; un
  cierre brusco puede perder hasta esos últimos 5 s de texto en streaming.
- **Needs you no relee los chats de Bot que no han cambiado**
  (`crates/native-code-gpui/src/shell/needs_you.rs`): antes cargaba cada minuto
  el historial completo de cada chat cerrado. Además suelta el candado del
  almacén entre chats: antes leía todos los historiales pendientes con un solo
  `MutexGuard`, bloqueando al resto de la app durante segundos.
- **Marketplace sin clones ni catálogo reconstruido por frame**
  (`crates/native-code-gpui/src/marketplace/`): la instantánea de conectores se
  comparte con `Arc` en lugar de clonar todo el catálogo en cada `render`, y el
  catálogo curado de respaldo se construye una sola vez (`OnceLock`) en vez de
  en cada frame animado de carga. Búsqueda, orden, conteos y agrupación de Apps
  trabajan con referencias y solo clonan la vista previa visible; Skills
  filtra/ordena con referencias (`filter_skill_refs`) y solo copia las tarjetas
  que se dibujan, en lugar de clonar todas las skills (con sus instrucciones)
  varias veces por render.
- **Enviar un prompt deja de esperar al almacén**
  (`crates/native-code-gpui/src/composer_completion.rs`,
  `shell.rs`, `shell/bots.rs`, `bots/mod.rs`,
  `crates/native-code-core/src/bot.rs`, `runtime/persistence.rs`):
  `prepare_prompt` solo toma el candado si el texto menciona una nota;
  `active_capabilities` resuelve el Bot propietario desde el roster en memoria
  (antes `Roster::load` releía y normalizaba todo el roster en cada update del
  Shell); el guardado del roster normaliza y serializa fuera del candado;
  `bot_track_sessions` suelta el candado por sesión y el guardado del contexto
  ya no lo retiene durante la escritura del historial.
- **Guardar hilos largos toca menos historial**
  (`crates/native-code-core/src/store/shared/blocks.rs`): `blocks::merge` ya no
  proyecta el historial ya guardado antes del delta; cuenta sus filas sin crear
  texto ni clones de salida de herramientas y solo proyecta/edita la cola
  afectada. Probe `store::perf_probes::probe_streaming_saves_of_a_long_thread`
  (`native-dev`): 1 MB de 20,9 a 16,2 ms por guardado con el candado cogido;
  5 MB de 114,5 a 93,9 ms.

### Corregido

- **Crash al lanzar una sesión desde un Bot con Projects & threads abierto**
  (`crates/native-code-gpui/src/bots/host.rs`, `bots/panels.rs`,
  `shell.rs`): `call_work`/`app_call_ready` actualizaban el Shell mientras
  `Bots` seguía prestado y el refresco de Projects & threads leía
  `hidden_session` de nuevo (`cannot read native_code::bots::Bots while it is
  already being updated`). Esos efectos, `group_launch`, las tarjetas de
  automatización y el navegador flotante se difieren al final del ciclo de
  efectos; `project_thread_ids` calcula los hilos ocultos de una sola pasada
  (`Bots::hidden_sessions`). Test de regresión:
  `bots::tests::app_launch_with_projects_view_open_does_not_reenter_bots`.
- **Computer Use: fricciones al día con Cua Driver 0.87.0**
  ([`docs/COMPUTER_USE.md`](docs/COMPUTER_USE.md)): mensajes de error y guía
  alineados con los ajustes reales («Stay in the background» / «Full input»),
  pistas accionables para `screenshot_context_missing`, `background_unavailable`
  con el texto nuevo del driver y el contrato de `run_steps`; `computer_desktop`
  admite `metadataOnly` y las capturas imprimen `revision` y `capture_id`. La
  integración real en Windows con 0.87.0 y el escritorio Linux en Docker pasan
  de nuevo, incluido el modo Bounded que fallaba con el manifiesto anterior.
- **Actividad viva al hacer steering a un Bot** (`transcript.rs`): el grupo
  activo respeta el turno en curso y el prompt de steering deja de truncar los
  pasos; los pasos y el indicador de actividad siguen visibles mientras el Bot
  continúa trabajando, se unan antes o después de que el Bot hable.
- **Cierres inesperados** ([`docs/GPUI_FORK.md`](docs/GPUI_FORK.md)):
  - abrir un correo con imágenes remotas;
  - lanzar una automatización desde un Bot, pulsar **+** en la barra de un Bot o
    archivar desde Settings un Bot con trabajo delegado;
  - tener un lector de pantalla u otro cliente de accesibilidad activo cuando
    dos controles compartían identificador. Se corrigen los dos casos
    encontrados en Settings, y otro futuro se registra sin cerrar la app.
- **Avisos de ventana perdidos en Windows**: activar, mover, mostrar o cambiar
  el tamaño de una ventana mientras la app se actualizaba descartaba el aviso
  («RefCell already borrowed» en el log) y podía dejar foco, hover o medidas
  desfasados.
- **Tarjetas de automatización repetidas en un chat de Bot**: pausar o eliminar
  la automatización actualiza todas sus copias, no solo la última.

### Eliminado

- **Thread notes**: se quitaron el panel del chat normal y de Bots, la
  inyección `<thread_notes>` en el prompt, las acciones `sessions.notes.*`
  (app, CLI/MCP y grant externo), `thread_notes_list`/`thread_notes_add`, el
  comando `native-code thread-notes` y su documentación. Los ajustes
  `thread-notes:<id>` que ya existieran en SQLite permanecen inertes y ya no
  se borran al eliminar el hilo.

## [0.8.2] - 2026-12-27

### Añadido

- **Email en vivo con IMAP IDLE** ([`docs/EMAIL.md`](docs/EMAIL.md),
  `crates/native-code-core/src/email/live.rs`): la sincronización deja de
  depender del botón refrescar o de abrir la vista. Un worker por cuenta
  mantiene INBOX en IDLE (keepalive RFC 2177, reconexión con backoff
  exponencial y sonda TCP al recuperar la red), cae a polling de 60 s si el
  servidor no anuncia IDLE o lo rechaza, reintenta al volver la app/foco o
  tras suspender el equipo, maneja vault bloqueado sin bucle caliente, evita
  syncs duplicadas y se cierra limpiamente al salir. Los cambios de correo,
  flags y estado emiten eventos reactivos que refrescan la vista Email y los
  contadores sin pulsar Actualizar; el refresco manual sigue disponible como
  acción opcional.
- **Icono de Email con correo sin leer**: el icono del rail Focused y de la
  navegación classic muestra un badge con el total de no leídos (99+ a partir
  de 100), aclara el icono y actualiza aria/tooltip, sin mover el layout ni
  provocar saltos. Se alimenta de los eventos de sync y de las acciones
  locales (leído/no leído, archivar, borrar, cambiar o quitar cuentas) y se
  reconcilia con `EmailService::total_unread()` al arrancar.
- **Vídeo de presentación en los READMEs**: póster y acceso al launch film (43 s, 16:9, 1080p60) en los cuatro idiomas. El MP4 optimizado (<10 MB) y el póster viven en `assets/video/` y se sirven por jsDelivr.
- **Coordinación y steering entre Bots e hilos**: `sessions.send`,
  `bots.send`, `threads_send`, `native-code send`, `run --bot --mode` y el
  bridge externo aceptan `mode` (`auto`/`steer`/`queue`) y devuelven un estado
  explícito (`queued`/`steered`/`delivered`/`failed`) con `messageId`,
  `duplicate` y `steerUnavailable?`. Si el harness no permite steering o el
  turno no es apto, el mensaje se encola de forma durable y visible en vez de
  fallar. El composer de Bot y Salas expone **Steer**/**Queue** con foco
  visible, y las tarjetas de delegación/sala, la cola del Bot y los informes
  de hilo muestran los estados en vivo. Campos nuevos con `serde(default)`,
  sin migración destructiva.

### Cambiado

- **Dock nuevo** ([`docs/DOCK_TRAY.md`](docs/DOCK_TRAY.md),
  `crates/native-code-gpui/src/shell/dock/`): sustituye al dock superior por
  uno vertical a la derecha de la pantalla, con el diseño y el movimiento del
  agent dock de OpenBot y código propio.
  - Cada Bot tiene su asiento; los hilos aparecen mientras trabajan, esperan o
    acaban de terminar. Un solo distintivo dice qué pasa.
  - Un clic abre el chat al lado, unido al dock: mensajes, respuesta en vivo,
    permisos, preguntas, cambio de chat y parar. Enviar ya no trae la ventana
    principal al frente.
  - Los resultados terminados salen en tarjetas junto a su asiento. En reposo, el
    dock se recoge tras una franja que se ilumina si alguien te espera.
  - Se puede reordenar, mover a lo alto de la pantalla, quitar y añadir Bots, y
    preguntar por la pantalla desde un asiento. Todo funciona con teclado y
    respeta el movimiento reducido.
  - La parte transparente de la ventana deja pasar los clics a la app de detrás.
  - Desaparece el modo píldora, y con él la preferencia `top_dock_collapsed`.
- **Actividad del chat rediseñada**
  (`crates/native-code-gpui/src/transcript/{activity_row,connectors,notices,phases}.rs`):
  la respuesta del agente manda y el trabajo interno queda en una línea discreta.
  - Búsquedas, lecturas, comandos y background jobs se resumen juntos y se
    despliegan al pulsar, también mientras el agente trabaja. Desaparecen las
    tarjetas «N background jobs» con sus comandos en bruto.
  - Lo que falla sigue a la vista: un background job con error se queda fuera
    del resumen y dice por qué, y un turno plegado indica cuántos pasos fallaron.
  - El trabajo en apps conectadas siempre se ve, con su logo real y una frase
    corta («Gmail Searching mail…», «GitHub Couldn't update issue»). La petición
    y la respuesta están al abrir la fila, con **Copy details**.
  - En los chats de Bots, las apps usadas y los jobs fallidos aparecen junto a la
    respuesta; el resto sigue en su panel de actividad.
  - Las líneas plegables del chat se manejan con teclado y muestran el foco.
  - El ajuste **Collapse tool groups** pasa a ser **Show steps while working**,
    desactivado por defecto. El valor guardado del anterior no se conserva.
- **Logos reales de las apps conectadas**: 39 vectores de marca sustituyen a los
  glifos aproximados en el chat y en Marketplace, con cinco nuevos (Outlook,
  Microsoft Teams, Google Workspace, GitLab y Azure DevOps).
- **Entrega y steering de mensajes a conversaciones en curso**:
  `sessions.send` ya no rechaza un hilo ocupado: inyecta en el turno activo
  cuando el harness admite steering o encola en la cola durable de follow-ups
  (nunca duplica con el mismo `requestId`). `threads_send`/`bots_send`
  externos y `native-code send` comparten la misma semántica; los envíos
  `unattended` siguen sin prestar permisos de usuario. `bots.send` admite
  steering en la misma cadena de delegación o sala, sustituyendo el eslabón
  anterior sin cruces.
- **Cliente Email rediseñado** (`crates/native-code-gpui/src/email/`): tres
  paneles con sidebar de cuentas/carpetas y estado real del worker
  (`Live`/`Polling`/`Reconnecting…`/`Vault locked`), lista más calmada con
  avatares, búsqueda y filas sin saltos, panel de lectura con cabecera,
  toolbar agrupada, adjuntos como tarjetas y tipografía de lectura, estados
  vacíos/carga/error coherentes con Settings, y composer como hoja centrada.
  Todos los controles tienen foco de teclado visible; se conserva toda la
  funcionalidad y los atajos existentes. Textos en inglés.
- **Settings rediseñado de arriba abajo**: las 23 páginas comparten un solo
  sistema de componentes, con la navegación en cinco grupos cortos, una línea de
  ayuda como mucho por ajuste y más aire. El detalle pasa a tooltips, las
  acciones secundarias a un menú **⋯** por fila y lo técnico a desplegables
  cerrados. Todos los ajustes siguen disponibles y se guardan igual; algunos
  nombres son más claros («Bounded» → **Limited**, «Background only» → **Stay in
  the background**, «Full input» → **Full keyboard and mouse**, «Listen on LAN» →
  **Allow your network**).
- **Terminología Bot en toda la app**: la interfaz, las acciones y herramientas externas (`bots.*`, sin alias legacy `monos.*`), el protocolo de móvil, los archivos de datos y la documentación usan ahora `bot`/`bots` en lugar de `mono`/`monos`. `bots.list` devuelve la clave `bots`. Los datos existentes se migran de forma segura e idempotente al abrir: roster (`mono-roster` → `bot-roster` y clave `monos` → `bots`), ajustes y recibos, tablas SQLite `mono_transcripts`/`mono_turns`/`mono_blocks`, bloques `monoCard`/`monoSpawnedSessions`/`monoHabit`/`monoSessionCompletion`, automatizaciones (`monoId` → `botId`), workspace, rutas `cwd` de sesiones y carpetas `monos/`/`codex-monos/` → `bots/`/`codex-bots/`. Los backups con `monos/` se admiten y restauran migrados. `monocode`/`com.monocode` y los términos tipográficos (`monoespaciado`, `monocromo`) no cambian.

### Corregido

- **Reintentos de delegación con `threadId`**: continuar una cadena con el
  mismo `requestId` reutiliza el eslabón ya aceptado (guardado en
  `Delegation.requestId`) en vez de incrementar el salto y encolar o inyectar
  un duplicado. Un steering rechazado o un mensaje descartado queda `failed`
  con error visible y Retry/Discard; los eslabones anteriores se marcan
  superseded para que ninguna respuesta llegue al destinatario equivocado.
- **Settings ya no va a tirones**: en cada frame se volvían a leer la red, la
  base de datos y todos los hilos, y las listas largas construían filas que no
  se ven. Ahora ese trabajo se hace solo cuando algo cambia. En la misma máquina
  y con los mismos datos, cambiar de página baja de 10,1 a 5,0 ms, el scroll de
  Skills de 35 a menos de 6 ms y el hover de 50 a menos de 8 ms por frame.
- **Diálogos y foco en Settings**: los diálogos de webhooks y copias usan el fondo
  de cristal común (antes se leía la página a través) y el anillo de foco solo
  aparece al usar el teclado.
- **Needs you**: un Bot vuelve a ver solo sus propias peticiones pendientes y las
  de sus proyectos. Desde el cambio de terminología podía ver las de otros Bots.
- **Settings → Usage**: la tarjeta de presupuesto global vacía ya no se estira a lo alto de la ventana. GPUI reutilizaba en sondas sin restricción una medición de texto envuelta a ancho 0 (pasada min-content); ahora una sonda sin ancho no reutiliza layouts envueltos.

## [0.8.1] - 2026-12-25

### Añadido

- **Dónde trabaja cada Bot** ([`docs/BOT_DESKTOPS.md`](docs/BOT_DESKTOPS.md)):
  cada Bot elige entre Automatic, escritorio Linux privado o compartido en
  Docker, este PC, sandbox en la nube, solo navegador o nada. El valor global
  está en Settings → Bot desktops.
  - Las herramientas `computer_*` van solas al escritorio que toca, con
    `desktop_status`, `desktop_exec` y `desktop_release` como apoyo.
  - Imagen propia fijada por digest y SHA-256, contenedores con límites de CPU y
    memoria, parada por inactividad, healthcheck y recreación al cambiar de
    imagen. Nada se descarga sin pulsar Download.
  - En el escritorio compartido maneja la pantalla un Bot cada vez, con cola
    justa y cierre de sus apps al cambiar.
  - Tarjeta en los ajustes del Bot con estado e imagen en vivo, icono en la
    cabecera del chat y en la lista de Bots, PiP y página de Settings.
  - CLI `native-code bot-desktop` y registro de acciones sin textos ni comandos.
- **Escritorio gráfico de Instabox**: herramienta `sandbox_desktop` para
  instalarlo, arrancarlo y compartir un enlace temporal, de solo lectura por
  defecto. Probada contra un servidor simulado, no contra el servicio real.

### Cambiado

- **Los Bots ya no usan este PC solo porque Computer Use esté activado.** Cada
  Bot necesita su permiso, y otro aparte para los turnos sin nadie delante
  (heartbeats, automatizaciones, webhooks, Inbox, delegaciones). Los hilos
  normales no cambian.
- **Ventana flotante (PiP) premium para navegador y Computer Use
  (2026-12-25)**
  (`crates/native-code-gpui/src/{floating_pip,browser_pip,computer_pip}.rs`,
  `docs/{ARCHITECTURE,VERIFICATION}.md`):
  - **Superficie de cristal**: radio 18 px, backdrop blur del chat con el
    marcador nativo de popovers/modales en macOS/Windows (fill translúcido
    oscuro y tarjeta opaca en claro), borde hairline con highlight interior
    superior, sombras en capas (ambiental, direccional y de contacto) y tinte
    de acento + glow fino solo cuando el PiP está en vivo/trabajando; en reposo
    queda neutro. `clamp_rect`, `FloatingPipState` y los ids de debug no
    cambian.
  - **Cabecera de 40 px**: icono (globo/ventana) en chip redondeado con
    spinner mientras carga, título semibold de 12 px y subtítulo útil truncado
    (host/URL en navegador; app y ventana objetivo en Computer Use), pill de
    estado (`LIVE`/`WORKING`/`LOADING`/`PAUSED`/`READY`/`ERROR`/`IDLE`) con
    punto animado en el reloj compartido y quieto con reduced-motion, botones
    fantasma de 28 px con tooltip, aria-label y anillo de foco, y zona de
    arrastre con cursor grab/grabbing y atenuación mientras se arrastra.
  - **Cuerpo y estados**: marco de pantalla redondeado (radio 12 px) con
    scrims suaves arriba/abajo, placeholders consistentes con icono en anillo,
    título, hint y acciones reales (Reintentar y Abrir en sidebar en errores
    del navegador; Abrir en settings en Computer Use; abrir en sidebar en
    vacío), spinner en el reloj compartido y fade de 180 ms solo al montar el
    primer frame (sin reasignar ni clonar píxeles por render).
  - **Pie y resize**: barra translúcida de 28 px sobre el scrim inferior con
    punto + etiqueta semántica, separador, URL monoespaciada (navegador) o
    detalle de acción (Computer Use) y acción rápida real «abrir en sidebar»
    (más reintento en error del navegador); chevron fino en la esquina
    (hit area 26 px) que se realza en hover y borde/glow de acento mientras se
    redimensiona. La geometría persistida y los eventos públicos
    `BrowserPipEvent`/`ComputerPipEvent` se conservan; `shell.rs` no requiere
    cambios.
  - Tests nuevos de tokens/contraste AA (oscuro y claro, peor fondo posible
    tras el cristal, el chip, el frame y el pie), mapeo de estados a pills,
    subtítulos y heading de ambos PiP; los tests previos de geometría,
    serialización, arrastre/cierre sin robo de foco siguen pasando.

### Corregido

- **Controles de reaccionar y fijar en chats Mono** (Bots): se integran en la
  propia fila de acciones del mensaje (con hueco reservado para que el hover no
  desplace los iconos) en lugar de flotar encima de copiar/guardar/citar; en el
  chat clásico el anillo flotante pasa al lado opuesto de la fila de acciones.
- **Anillo de foco con teclado en filas transparentes** (menú de Settings,
  ítems de menú…): `primitives::focus_ring` pasó de sombra drop rellena a
  sombra inset de 2 px, así que al enfocar con el teclado se ve un anillo y no
  un bloque blanco sólido.
- El PiP de Computer Use mostraba el rojo y el azul intercambiados.
- **omp**: ya puedes cambiar de preset varias veces con `/modelpreset switch`
  en un hilo nuevo sin enviar antes un mensaje al modelo ni perder la sesión.

## [0.8.0] - 2026-12-25

### Añadido

- **Lenguaje único de estado y tarjetas premium de procesos/background jobs
  (2026-12-25)**
  (`crates/native-code-core/src/transcript/notice.rs`,
  `crates/native-code-gpui/src/{status,theme,fixtures}.rs`,
  `crates/native-code-gpui/src/transcript/{notices,activity_panel}.rs`,
  `crates/native-code-gpui/src/transcript.rs`,
  `crates/native-code-gpui/src/conversation/background_tasks.rs`,
  `crates/native-code-gpui/src/monos/{mod,panels,thread_ui,cards,rooms,floating}.rs`,
  `crates/native-code-gpui/src/shell/top_dock.rs`,
  `crates/native-code-gpui/src/todos/ui.rs`,
  `crates/native-code-gpui/src/automations/editor.rs`,
  `docs/{ARCHITECTURE,VERIFICATION}.md`):
  - **Tarjeta de proceso premium**: las tarjetas de `Background job` y procesos
    supervisados muestran un anillo de estado (check/ring, spinner animado si
    Running, x si Failed, cancel si Cancelled), el título humano derivado del
    comando (`Cargo check`, `Cargo test`, `npm run build`…, con fallback al
    nombre del job), subtítulo con nombre del job y reloj tabular, chip
    semántico (`Completed`, `Failed · exit 1`, `Running · 0:42`, `Cancelled`),
    fila de comando monoespaciada con copiar al hover y badge de exit code,
    resumen inteligente colapsado con líneas clave (`test result`, `Finished`,
    errores/panic o última línea útil), barra y preview de últimas líneas
    mientras Running, y salida plegable acotada con scroll, resaltado sutil de
    errores/warnings y «Showing last N lines» cuando se trunca. Botones con
    Enter/Espacio, foco visible, `aria-expanded` y `reduce-motion`.
  - **Agrupación**: varias tarjetas de background jobs consecutivas se agrupan
    en una tarjeta-grupo compacta (`N background jobs · M completed · K
    running…`) con anillo de estado general y «Expand all»/«Collapse all»,
    manteniendo cada job individual accesible y desplegable por separado.
  - **Primitivas compartidas** (`status.rs`): `State`
    (Running/Waiting/Needs you/Completed/Failed/Cancelled/Idle), tonos AA,
    chips, dot animado, spinner en anillo, iconos, reloj `m:ss`/`h:mm:ss`,
    duración, tiempo relativo y mapeo de estados de Bots/hilos/notices; se
    aplican en sidebar y filas de hilos/Bots (con tiempos tabulares), cabecera
    del chat, tarjeta `Activity · N steps`, tarjetas de delegación/lanzamiento,
    rooms, ledge de background tasks, dock/floating (color de estado), To-dos y
    estados de automatizaciones.
  - **Workers / procesos**: nuevo botón y popover en la cabecera del chat Mono
    con tareas en segundo plano activas (`background.tasks`, con reloj real) y
    notices recientes de jobs/procesos del transcript (estado, exit code y
    comando); abrir un job reciente despliega su detalle en el transcript y una
    tarea viva vuelve al shelf del composer. Los datos ausentes (duración de
    un job terminado, tiempo de un notice sin `sent_at`) no se inventan.
  - Tests nuevos/actualizados: parser core (títulos derivados y highlights),
    `status.rs` (contraste AA en oscuro/claro, relojes y mapeos), GPUI de
    render/agrupación/expandir-colapsar/timer estático/copiado, y snapshot de
    Workers.

### Rendimiento

- **Rendimiento medido de UI, arranque y transcript grande (2026-12-25)**
  (`scripts/perf/{README.md,frame-run.ps1,fake-claude-stream.rs}`,
  `crates/native-code-gpui/src/{frame_log.rs,main.rs,pulse.rs,conversation.rs,reflow_motion.rs,shell.rs,shell/live_agents.rs,shell/top_dock.rs,transcript.rs,transcript/measurements.rs,transcript/follow_tests.rs}`,
  `crates/native-code-core/src/{connectors/direct.rs,computer/driver.rs,computer/service.rs}`,
  `docs/{VERIFICATION,ARCHITECTURE}.md`):
  - **Medición reproducible en Windows**: `frame_log` lee la CPU del hilo
    principal con `GetThreadTimes` (antes `main=?` fuera de macOS), registra
    los hitos `First frame started/presented … ms after process start` y
    contadores de renders raíz por frame; `scripts/perf/frame-run.ps1`
    automatiza los modos `stream`, `scroll`, `fixture`, `idle` y `startup`,
    con lanzador `.exe` del replay (`fake-claude-stream.rs`), `PROCESS`
    (RSS/privado/CPU) y `WINDOW_CPU` de la ventana medida. `scripts/perf/README.md`
    documenta ambos harnesses (`.sh` en macOS y `.ps1` en Windows).
  - **Hilo grande y scroll**: `TranscriptView::response_actions` ya no clona
    `source[..end]` por cada fila `Actions` (antes cada render/medida de una
    acción copiaba el prefijo completo del transcript, cuadrático en hilos de
    10 000 filas); `response_rows` delega en un rango compartido y
    `response_prose` calcula la prosa sobre `&source[rango]`. Las alturas de
    filas `Plain`, `Actions` y `WorkLine` clásico se retienen entre frames con
    una firma de estado (prompt expandido/clampeado, `before_user`/`live_card`
    en Mono, búsqueda activa) además de las de Markdown/Tool/Phase; los
    `Actions` completos y `WorkLine` clásico dejan de medirse en cada frame de
    scroll. A/B con el mismo binario base: scroll del fixture de 10 000 filas
    pasa de `draw=6,41 ms`/`busy=93,2 %` a `1,92 ms`/`28,0 %` y la CPU de la
    ventana de `5,94 s` a `2,03 s` en 6 s (−66 %).
  - **Streaming y reloj compartido**: `pulse` expone `ride`: cada update de
    contenido avanza bucles y callbacks en el mismo frame y pospone el timer
    (`CONTENT_GRACE`), eliminando frames de animación separados; `Glide` de
    `reflow_motion` pide pintado al reloj compartido en vez de
    `request_animation_frame`. `TopDockView` deja de leer `Conversation` y
    `TranscriptView` durante `render` (lo que suscribía la ventana flotante a
    cada token): cachea un snapshot plano de hilos/Bots refrescado fuera de
    draw por el observador de `Shell`, el tick del dock y la apertura. A/B
    intercalado con replay a 25 Hz: 61,3→48,4 fps de media, frames `paint`
    30,4→13,6/s y renders del dock ~30→13/s; la CPU de ventana queda en
    ~18,8 % en ambos (el trabajo de layout/pintado del transcript manda); en
    segundos sin animaciones de follow el render de `Shell` queda en ~26/s
    (25 updates + 1 tick de estado) y el dock ya no sigue cada token.
  - **Arranque**: `DetectInput::from_process` busca `gh`, `uvx` y `gcloud` en
    una sola pasada con `read_dir` (el escaneo anterior hacía ~583 `is_file`
    sobre 11 extensiones de `PATHEXT` en Windows: 60–79 ms → 9 ms).
    `ComputerService::start` usa descubrimiento rápido sin lanzar
    `cua-driver --version` y completa la versión en un hilo
    `nc-computer-probe` (49 ms → 0 ms en el hilo de UI). En el log de
    desarrollo: `Shell constructed` 181→53 ms en frío y 141→38 ms en caliente;
    primer frame presentado 1042→797 ms en frío y 902→757 ms en caliente.
  - **Benchmarks y regresión**: `transcript::patch` (probe existente)
    1,16→0,94 ms; `markdown_stream` y los probes de `store` quedan en su
    variación normal. Tests nuevos:
    `transcript::measurements::tests::prompt_and_action_rows_keep_their_heights_across_layout_epochs`,
    `transcript::follow_tests::response_prose_matches_cloned_rows_without_copying_them`,
    `pulse::tests::content_frames_advance_loops_once_and_postpone_the_timer`,
    `connectors::direct::tests::path_lookup_reads_each_directory_once_and_keeps_order`.

### Corregido

- **Tests preexistentes de GPUI en verde: layout del transcript, Settings y
  aislamiento de To-dos en paralelo (2026-12-25)**
  (`crates/native-code-gpui/src/{transcript.rs,transcript/chat_actions.rs,transcript/history.rs,shell/settings.rs,conversation.rs}`,
  `crates/native-code-core/src/{store.rs,store/shared.rs,store/todos.rs,todos.rs,session_plan.rs}`,
  `docs/VERIFICATION.md`):
  - **Layout del transcript**: `message_decorations` ya no monta una fila vacía
    de 30 px bajo cada mensaje; solo se monta cuando hay chips o badge Pinned,
    la paleta/menú está abierto o el puntero está sobre la fila dueña de las
    decoraciones (la última de prosa/prompt), registrada en
    `HoveredRow.decorated`. Sin chips/Pinned, los controles de hover se pintan
    en overlay absoluto para no alterar la altura de la fila. Se restauran la
    altura idéntica pendiente→entregado
    (`mono_pending_messages_show_thinking_and_keep_the_same_height_on_delivery`),
    el espaciado compacto de 4 px entre burbujas steer
    (`mono_steered_bubbles_align_and_stay_together_after_the_answer_and_reload`)
    y los tests clásicos de notificación, clamp de mensajes largos y reemplazo
    de trabajo cerca del viewport. El hover de un WorkLine ya no monta los
    controles en otra fila ni desplaza el mensaje a mitad de clic
    (`mono_meta_line_reports_steps_memory_and_duration_and_opens_activity`).
    `closing_shrink` contabiliza también el slack nuevo absorbido por el
    viewport para no volver a animar el cierre de trabajo.
  - **Settings**: el test de Escape de MCP usa el formulario en línea actual
    (`settings-mcp-form-name`) en vez del antiguo modal de gestión; el test de
    navegación incluye `settings-nav-diagnostics` (las 21 secciones de
    `Section::ALL`).
  - **Flake paralelo de `shell::app_commands::tests`**: los listeners de To-dos
    dejan de ser un `CHANGE_LISTENERS` global por proceso; cada `Store` tiene su
    propio registro (`subscribe_todo_changes` / `notify_todo_changes`) y
    `Conversation` se suscribe al suyo. Las mutaciones de un test ya no
    despiertan tareas GPUI de otro test (el scheduler detectaba actividad de
    otro hilo y abortaba). `Store` y `session_plan` notifican solo su store; el
    test de `session_plan` comprueba que otro store no recibe el ping.
- **API keys de Sandbox Providers en el Vault cifrado, no en `providers.json`
  (2026-12-25)**
  (`crates/native-code-core/src/sandbox/{config,service,adapters/mod,tools,integration_tests}.rs`,
  `crates/native-code-core/src/sandbox_bridge.rs`,
  `crates/native-code-gpui/src/{shell,conversation}.rs`,
  `docs/{SANDBOXES,ARCHITECTURE,VERIFICATION}.md`):
  - La API key de Instabox se guarda como entrada del Vault (`Instabox API key`,
    tags `sandbox` y `provider:instabox`) creada/actualizada con `VaultService`;
    `providers.json` solo persiste metadatos no secretos (`enabled`, URLs,
    región, template y la referencia `key_entry_id`) y nunca serializa
    `api_key`. El campo vacío del formulario mantiene la key guardada y
    desconectar borra la entrada del Vault.
  - Los ficheros `providers.json` antiguos con `api_key` en claro (y las configs
    en memoria con `ProviderConfig::with_key`) se migran al cargar/guardar de
    forma idempotente, sin duplicar entradas, y se reescriben atómicamente sin
    el secreto. Las llamadas HTTP resuelven la key del Vault en memoria solo
    durante la petición y mantienen la redacción de errores.
  - El arranque inicializa el Vault antes que sandbox; si el Vault no está
    listo o es legacy con passphrase, guardar/operar devuelve errores
    accionables. El CLI local `native-code sandbox ...` abre el Vault DPAPI
    hermano (`<datos>/vault`) en lugar de leer claves del JSON.
  - Tests con directorios temporales y `VaultService`: guardado sin secreto en
    JSON, migración legacy, borrado al desconectar y actualización sin
    duplicados; los tests de integración de adaptadores usan un Vault de test.
- **Reacciones y fijado del transcript: una sola pareja por mensaje y visible
  solo al hacer hover (2026-12-25)**
  (`crates/native-code-gpui/src/transcript.rs`,
  `crates/native-code-gpui/src/transcript/chat_actions.rs`,
  `crates/native-code-gpui/src/transcript/follow_tests.rs`,
  `crates/native-code-gpui/src/conversation.rs`,
  `docs/VERIFICATION.md`):
  - **Sin duplicado en chats de Bot/Mono**: las decoraciones solo se adjuntan a
    la última fila de contenido real del mensaje (`Body::Plain` del prompt o
    `Body::Markdown` de la respuesta), nunca a la cabecera `WorkLine` ni a
    `Phase`, `Tool`, `Reasoning`, `Progress`, `Activity` o `LiveStep`. Un
    comentario assistant oculto (`mono_prose_hidden`) cuya única fila era la
    cabecera del turno deja de pintar una pareja extra de reaccionar/fijar; los
    chips de reacciones y el badge «Pinned» siguen visibles.
  - **Controles solo en hover**: los botones circulares de reaccionar y fijar
    (`message-reaction-add-*`, `message-pin-toggle-*`) se muestran mientras el
    mensaje (o su fila de acciones) está bajo el puntero, y permanecen si el
    puntero pasa a los propios botones o mientras la paleta de reacción o el
    menú contextual del mensaje siguen abiertos. La fila reserva su altura
    para no mover el layout; funciona igual en Mono y en el chat clásico.
  - **Regresión**: test GPUI
    `mono_hidden_comment_keeps_one_hover_revealed_decoration_pair` y test
    clásico actualizado para hacer hover antes de clicar y comprobar que el
    menú contextual mantiene los controles anclados.
- **To-dos de planes de sesión en worktrees: ámbito, proyecto estable y cierre
  al eliminar el worktree (2026-12-25)**
  (`crates/native-code-core/src/{project_scope,worktree_management,app_access,session_plan,store}.rs`,
  `crates/native-code-core/src/store/shared.rs`,
  `crates/native-code-gpui/src/{shell/settings,monos/tests}.rs`,
  `docs/{TODOS,ARCHITECTURE,VERIFICATION}.md`):
  - **Ámbito por worktree**: `ProjectScope` resuelve si una ruta es un proyecto
    asignado o un worktree suyo mediante los worktrees registrados en Git, la
    convención `<proyecto>-worktrees/...` o la sesión vinculada (su
    `worktree_cwd`/cwd); los To-dos de plan conservan `session_id`, así que
    siguen siendo gestionables (list/read/update/complete/delete) aunque el
    worktree ya se haya eliminado. `todos.list` acepta filtrar por un worktree
    y un filtro por proyecto raíz incluye los To-dos de sus worktrees; otro
    proyecto o una ruta arbitraria fuera siguen rechazados.
  - **Proyecto estable**: los pasos nuevos de `session_plan` creados desde un
    hilo en un worktree guardan como `project` la ruta del proyecto raíz (si se
    identifica); si no, mantienen el cwd. Los To-dos existentes con ruta de
    worktree siguen resolviéndose por el punto anterior.
  - **Cierre automático**: al eliminar un worktree
    (`worktree_management::remove_and_detach` sobre
    `Store::detach_worktree`, también desde Settings), los To-dos
    `session-plan` abiertos de las sesiones vinculadas pasan a `done` con
    `completedAt` (incluidas sesiones borradas en el mismo flujo);
    `session_plan::load` refleja el plan completado. No se tocan To-dos
    manuales ni planes de worktrees vivos.
- **Las notificaciones de un Bot llevan su nombre, no el título guardado de su
  chat (2026-12-24)** (`crates/native-code-gpui/src/{shell/notifications,
  monos/notifications,conversation/title}.rs`):
  - El toast de un Bot (su chat y sus ejecuciones de hábitos) se titula con el
    nombre actual del Bot. Antes usaba el título de la sesión, que conserva el
    nombre que tenía el Bot al crear el chat (p. ej. «MonoInvader»). Los hilos
    normales, incluidos los que lanza un Bot, siguen usando su propio título.
  - La cabecera del chat de un Bot y los avisos dentro de la app muestran
    también el nombre actual; el título guardado en la base no se modifica.

### Añadido

- **Presupuestos de gasto globales y por Bot con aviso y pausa automática
  (2026-12-25)**
  (`crates/native-code-core/src/{usage_ledger/{mod,budget},store/{usage_budget,usage_ledger},app_access}.rs`,
  `crates/native-code-gpui/src/{budget_ui,usage_footer,usage_dashboard,conversation,runtime}.rs`,
  `crates/native-code-gpui/src/shell/{budgets,automation_runs,app_commands,mobile_host,notifications,settings}.rs`,
  `crates/native-code-gpui/src/{monos/{budgets,scheduler,profile,delegation,external,rooms,host},settings/{mod,model,pages/{mod,usage}}}.rs`,
  `docs/{ARCHITECTURE,USAGE,VERIFICATION}.md`):
  - **Modelo persistente (`usage-budgets`, versión 1):** tope global y overrides
    por Bot (`botId` estable), periodo diario/semanal (lunes) o mensual local,
    importe USD, umbral de aviso (1–100 %, 80 % por defecto) y marcadores
    `warnedPeriod`/`pausedPeriod`/`resumedPeriod` por periodo. El ledger añade
    `agent_id` con migración `ALTER TABLE` idempotente; las filas antiguas se
    siguen contabilizando por el nombre del Bot. Los datos y ajustes existentes
    no se modifican.
  - **Cálculo desde el ledger:** el gasto del periodo se agrega con SQL sobre
    `usage_ledger` (global y por Bot); los turnos sin datos de tokens se
    excluyen y los modelos/categorías sin precio quedan como `unpriced_turns`
    sin inventar coste cero. Periodo nuevo = gasto y marcadores nuevos.
  - **Aviso y pausa:** al cruzar el umbral se muestra banner en Usage (popover
    y dashboard), en el perfil del Bot y en Settings → Usage, más un toast
    discreto; se emite una sola vez por periodo. Al alcanzar el 100 % se pausa
    el ámbito: `Budget exceeded: …` bloquea nuevos mensajes/turnos en el chat,
    el dock/móvil, webhooks, delegaciones/salas y las acciones de app/CLI
    (`sessions.start`/`sessions.send` de Operator y Bots, `monos.send`,
    `bots.send`), y los hábitos, heartbeats y automatizaciones del Bot (o
    globales) no arrancan mientras esté pausado. El usuario puede subir el tope
    o reanudar manualmente el periodo actual; editar un tope vuelve a aplicarlo.
  - **UI y API:** nueva sección Settings → Usage para crear/editar/eliminar
    topes globales y por Bot, con barras de progreso, restante USD, estados
    vacíos y controles accesibles en el tema monocromo; barra y aviso también
    en el popover de uso y en el perfil del Bot. Acciones opcionales de
    Operator: `budgets.list` (solo lectura) y `budgets.set` (crear/editar,
    `remove`, `resume`).
- **Logs de diagnóstico persistentes y redactados, con Settings → Diagnostics
  (2026-12-25)**
  (`crates/native-code-gpui/src/{app_log,main,runtime,browser,computer_pip,email/mod}.rs`,
  `crates/native-code-gpui/src/settings/{model,pages/diagnostics}.rs`,
  `crates/native-code-gpui/src/shell/{app_commands,external_commands,mobile_host,ask_screen,notifications}.rs`,
  `crates/native-code-gpui/src/monos/host.rs`,
  `crates/native-code-core/src/{app_access,mono/api,mono/bridge}.rs`,
  `docs/{LOGS,ARCHITECTURE,VERIFICATION}.md`):
  - La app escribe `logs/native-code.log` en su carpeta de datos (respeta
    `NATIVE_CODE_DATA_DIR`, `--dev-data` y dev vs. instalada), con formato
    `fecha hora nivel módulo mensaje`, rotación por tamaño (5 MiB × 5 archivos)
    y escritura fuera del hilo UI mediante cola acotada + hilo dedicado.
  - Redacta tokens, API keys, passwords, cookies, cabeceras `Authorization`/
    `Set-Cookie`/`X-Api-Key`, credenciales en URLs, JWT y bloques PEM antes de
    escribir; un hook global de pánicos escribe pánico, ubicación y backtrace
    de forma síncrona.
  - Registra arranque/cierre, errores de turno/proveedor y fallback, fallos de
    bridge/email/sandbox/browser/computer y errores graves de UI.
  - Settings → Diagnostics abre la carpeta o el último log y copia un resumen
    con versión, SO, estado del logger y últimas 200 líneas redactadas. La
    acción `app logs.path {}` (CLI/MCP/Operator, solo lectura) devuelve
    `{path,file}`. Detalle en `docs/LOGS.md`.
- **Copia de seguridad y restauración cifradas en un solo `.ncbak` (2026-12-25)**
  (`crates/native-code-core/src/backup/{mod,format,collect,restore,tests}.rs`,
  `crates/native-code-gpui/src/settings/pages/backup.rs`,
  `crates/native-code-gpui/src/settings/{model,mod,pages/mod}.rs`,
  `crates/native-code-gpui/src/{main,shell/settings}.rs`,
  `crates/native-code-core/src/{app_access,mono/api,mono/bridge}.rs`,
  `crates/native-code-gpui/src/shell/app_commands.rs`,
  `docs/BACKUP.md`):
  - **Formato `.ncbak` v1**: magic + cabecera JSON clara (formato, versión,
    KDF, nonce, tamaños, resumen y checksum) + AES-256-GCM con clave derivada
    por PBKDF2-HMAC-SHA256 (600 000 iteraciones, sal y nonce aleatorios por
    exportación), reutilizando `vault::crypto`; la cabecera completa es AAD,
    hay SHA-256 del archivo comprimido y de cada miembro, y se rechazan
    limpiamente archivos corruptos, truncados, con datos extra, con passphrase
    incorrecta o de versión futura («Update Native Code»). Límites: 512 MiB,
    256 MiB por archivo, 20 000 miembros.
  - **Contenido**: snapshots consistentes con `VACUUM INTO` de
    `native-code.db` (hilos/mensajes, artefactos, automatizaciones, notas) y
    `native-code.db.gpui.sqlite3` (ajustes, preferencias, roster de Bots,
    To-dos, ledger); `monos/<id>/` (SOUL, MEMORY, DIARY, hábitos,
    heartbeat, memoria temática y journal de revisiones), `skills-library/`,
    ajustes (`engines.json`, `mcp-servers.json`, `images.json`,
    `remote-machines.json`, `connectors/connectors.json`,
    `webhooks/webhooks.db`) y fondos/imágenes generadas. **Excluidos**:
    `vault/`, `provider-accounts/`, `sandbox/`, `external-access.json`,
    `mobile-access.json`, `monos/<id>/workspace/`, checkpoints, perfiles de
    navegador/computer, runtimes, correo y cachés; los ajustes incluidos solo
    viajan dentro del contenedor cifrado (nunca en claro).
  - **Restauración atómica**: verificación/extracción en staging, manifiesto
    autenticado contra la cabecera, comprobación de SHA-256 por archivo, swap
    con journal y rollback (los datos previos se restauran ante cualquier
    fallo) y recuperación automática de un swap interrumpido al arrancar. La UI
    y `backup.restore` preparan la restauración en `.backup-pending/` y el
    arranque la aplica antes de abrir el store (las bases abiertas no se
    reemplazan en caliente); la API `backup::restore` la aplica de inmediato
    para herramientas offline/tests.
  - **Settings → Backup & Restore**: página monocroma y accesible con creación
    (diálogo nativo de guardar + passphrase con confirmación, campos
    enmascarados y limpiados), restauración con selector nativo,
    previsualización (fecha, tamaño, hilos, mensajes, Bots, artefactos,
    archivos, versión), aviso explícito de que sustituye los datos actuales,
    estados de progreso/error/éxito, banner de restauración pendiente con
    *Restart now* / *Discard restore* y cierre con Escape.
  - **Acciones de operador**: `backup.inspect`, `backup.export` y
    `backup.restore` en el puente `app`/MCP solo con permiso de operador
    (validación de ruta absoluta y passphrase; `inspect` permitido en solo
    lectura). Guía y límites en `docs/BACKUP.md`.
- **Avatar del Bot y logo de Native Code en los toasts de Windows (2026-12-24)**
  (`crates/native-code-gpui/src/{monos/avatar,notifications/platform_windows}.rs`,
  `vendor/gpui-pre{,-windows}`, `docs/{BOTS,GPUI_FORK,LIMITATIONS,VERIFICATION}.md`):
  - El toast de un Bot muestra su avatar en reposo (forma o personaje, color y
    expresión), generado como PNG en `<datos>/notification-avatars/`.
  - El AppUserModelID de la app registra el logo de Native Code (`IconUri`)
    para la cabecera de los toasts y los ajustes de notificaciones.
  - `gpui::SystemNotification` gana `image: Option<PathBuf>`; solo Windows la
    muestra (`appLogoOverride`), macOS y Linux la ignoran.
- **Bots conversacionales y proactivos sin ruido (2026-12-24)**
  (`crates/native-code-core/src/mono/proactivity.rs`,
  `crates/native-code-gpui/src/monos/proactive.rs`,
  `crates/native-code-gpui/src/{runtime.rs,transcript.rs,transcript/progress.rs,transcript/activity_panel.rs,monos/panels.rs}`,
  `docs/{BOTS,ARCHITECTURE,VERIFICATION}.md`):
  - **Progreso en vivo**: nueva acción/tool `chat.note {text, kind?:"progress"}`
    (app, MCP y CLI) que publica notas cortas (1–200 caracteres, redactadas)
    como filas `mono-card` tipo `progress` escritas y persistidas por el runtime
    del turno. En el chat son burbujas discretas que se pliegan en «N updates»
    al terminar el turno (botón accesible por clic, Enter y Espacio; una nota
    suelta queda como burbuja) y respetan reduced motion; en móvil se muestran
    como `notice`. `cards.list` no las mezcla con las tarjetas y una nota final
    no oculta las acciones de la respuesta.
  - **Tarjeta de actividad en vivo**: el paso actual del turno («Leyendo…»,
    «Ejecutando…» y el objetivo si aplica) se actualiza desde los eventos de
    tools y se expande al panel de actividad con clic o teclado; sin spinner ni
    shimmer con reduced motion.
  - **Política por Bot**: `proactivity: off | milestones | narrated` (por
    defecto `milestones`), `notesPerTurn` (1–5, por defecto 3) y `quietHours`
    (`{from,to}` local, cruza medianoche), editables en Settings → Messages,
    por `monos.create`/`monos.update` y en plantillas portables; guía generada
    en las instrucciones del Bot (`## Progress and follow-ups`). Los rechazos
    de `chat.note` se responden como `posted:false` con motivo.
  - **Seguimientos**: guía para ofrecer `chat.card` tipo `choices` al cerrar un
    turno largo; solo se mantiene pendiente una oferta de respuestas a la vez.
  - **Avisos proactivos con mensaje**: webhooks, eventos de app y runs de
    automatización llegan con un mensaje breve del Bot junto a su tarjeta
    (fallos siempre; éxitos de automatización solo en `narrated`; cooldown de
    10 min por Bot y origen, sin notificación en quiet hours); las tarjetas de
    hábitos/heartbeats sin texto también se entregan y los heartbeats esperan
    fuera del horario de silencio. Las tarjetas de automatización retiran la
    anterior del mismo id y las retiradas no se refrescan.
  - Tests core y GPUI deterministas (notas, plegado, actividad viva, política,
    quiet hours, avisos, dedupe, persistencia de notas en el runtime y
    reduced-motion).
- **Varios hilos de conversación por Bot organizados en carpetas (2026-12-24)**
  (`crates/native-code-core/src/mono/{threads,api,bridge,delegation,work}.rs`,
  `crates/native-code-core/src/mono.rs`,
  `crates/native-code-gpui/src/monos/{threads,thread_ui,mod,host,panels,profile,delegation,scheduler,notifications,files,tests}.rs`,
  `crates/native-code-gpui/src/shell/top_dock.rs`,
  `docs/{BOTS,ARCHITECTURE,VERIFICATION}.md`):
  - Modelo `BotThread` (id, título, carpeta, timestamps, no leídos, estado
    `idle`/`working`/`waiting`/`blocked`, archivado, preview, sesión, cursor
    leído y pendientes) y `ThreadFolder` por Bot o global; persistidos en el
    roster (`mono-roster`). Migración compatible: un roster anterior se
    normaliza a un único hilo `main` que conserva su sesión, leídos y reportes;
    el chat original no se puede archivar y absorbe salas, hábitos, heartbeats
    y webhooks.
  - Cada hilo tiene su propia sesión y clave de chat (`bot` o `bot/thread`),
    se carga en paralelo con los demás y hereda harness, modelo y permisos del
    chat principal sin elevar acceso. Se reconcilian documentos y launches de
    todos los hilos; `Launch.thread` devuelve cada informe al hilo que lo
    originó. El estado del Bot en rail/dock agrega sus hilos y las
    notificaciones abren el hilo de la sesión notificada.
  - Acciones `monos.threads.list/create/rename/archive/move` y
    `monos.threads.folders.list/create/rename/delete` (validación de campos y
    límites en `mono/api.rs`, recibos idempotentes por `requestId`, rechazo de
    mutaciones sobre Bot archivado); `monos.send` acepta `botThread` para
    entregar en un hilo del destinatario y las tarjetas/respuestas de
    delegación viven en el hilo de cada Bot. Archivar un hilo mueve mensajes
    internos, reportes y delegaciones entrantes en espera al principal y
    conserva el historial y los mensajes propios del usuario para restaurar.
  - UI monocroma: selector de chat en la cabecera del Bot, sección **Chats**
    del perfil (con archivados y **Restore**/**New chat**), lista de chats y
    carpetas plegables por Bot en el sidebar (título, preview, no leídos,
    actividad, contador de carpeta, estado «Empty folder», búsqueda por título)
    y menús para crear, renombrar, mover, archivar, restaurar y gestionar
    carpetas con edición inline de nombres.
  - Tests core de migración, estado por hilo, archivado, carpetas y validación
    (`mono::threads::tests`), y tests GPUI de chats simultáneos con sesiones
    propias, acciones/archivado/restaurado/carpetas y delegación por hilo.
    Documentado en `docs/BOTS.md` y `docs/ARCHITECTURE.md`.
- **Needs you: un inbox de todo lo que espera respuesta** (2026-12-24)
  (`crates/native-code-core/src/needs_you.rs`,
  `crates/native-code-gpui/src/{needs_you.rs,shell/needs_you.rs,monos/needs_you.rs,conversation/needs_you.rs}`,
  `docs/INBOX.md`):
  - Reúne aprobaciones y preguntas del harness, `ask_user`, peticiones del
    Vault y tarjetas `choices` de los Bots, agrupadas por Bot o hilo, con
    contexto, antigüedad, respuesta en el sitio y salto al hilo.
  - Entrada en el rail y el sidebar con contador, `Ctrl/Cmd+Shift+I`, menú
    View, command palette y fila en el top dock; las peticiones que antes no
    avisaban generan notificación.
  - `inbox.list` e `inbox.resolve` en la herramienta `app`, MCP
    (`inbox_list`, `inbox_resolve`) y CLI (`native-code inbox`).
  - Por defecto los agentes no pueden conceder permisos ni contestar: solo
    denegar, elegir una sugerencia o descartar, y nunca lo suyo. El ajuste
    **Let agents answer Needs you** lo amplía; un secreto solo lo introduce el
    usuario.

## [0.7.0] - 2026-12-23

### Añadido

- **Memoria de Bots: revisiones inmutables, historial, diff y revert (P2-5)
  (2026-12-23)** (`crates/native-code-core/src/mono/memory/revisions.rs`,
  `crates/native-code-core/src/mono/memory.rs`,
  `crates/native-code-core/src/mono/{api,bridge}.rs`,
  `crates/native-code-gpui/src/monos/{host,memory_ui,mod}.rs`,
  `docs/{BOTS,USAGE,ARCHITECTURE,CLI,VERIFICATION}.md`):
  - Cada escritura de memoria (`memory.add/replace/remove/pin/fit`, cambios de
    tema y `memory.revert`) registra una revisión inmutable en
    `<datos>/monos/<id>/memory/revisions.sqlite3` con id, timestamp, acción,
    origen (`agent`/`user`/`api`), tema/archivo, entrada afectada, snapshots
    previos y posteriores y sus hashes. Rotación acotada a las 200 revisiones
    más recientes, sin tocar nunca los archivos vivos.
  - APIs `memory.history {topic?,limit?}` (fecha, acción, origen, entrada y
    diff simple `added`/`removed`), `memory.show_revision {id}` (snapshots
    completos), `memory.diff {id}` y `memory.revert {id}` (restaura el snapshot
    previo de forma atómica, registra una revisión `revert` con
    `reverted_from` y es idempotente si el archivo ya está restaurado).
  - Escrituras serializadas con lock de proceso y reintentos hash-check; un
    revert concurrente con una escritura no corrompe el archivo ni el journal.
  - UI del panel Memoria del Bot con pestañas **Facts**/**History**; el
    historial muestra fecha, acción, origen, archivo, entrada y diff simple con
    botón **Revert** y confirmación modal. Las ediciones de la UI registran
    origen `user` y los usos del agente `agent`.
  - Tests core de revisiones, revert/idempotencia, rotación a 200 y
    concurrencia básica; test GPUI de historial + revert con confirmación.
- **Notas por hilo independientes de la memoria del Bot (P2-5)
  (2026-12-23)** (`crates/native-code-core/src/thread_notes.rs`,
  `crates/native-code-core/src/store/thread_notes.rs`,
  `crates/native-code-core/src/{app_access,external_bridge,headless_cli}.rs`,
  `crates/native-code-gpui/src/{shell/app_commands.rs,shell/external_commands.rs,conversation/thread_notes.rs,conversation.rs,runtime.rs,monos/host.rs,monos/bridge.rs}`,
  `docs/{BOTS,USAGE,MCP,CLI,ARCHITECTURE}.md`):
  - Acciones `sessions.notes.list/add/update/delete {sessionId, ...}` con
    límites (1–500 caracteres, máximo 50 notas, dedupe normalizado), secretos
    redactados y tags de contexto neutralizados; persistidas por sesión en
    `thread-notes:<sessionId>` y limpiadas al borrar el hilo.
  - Tool MCP `thread_notes_list`/`thread_notes_add`, CLI headless
    `native-code thread-notes list|add|update|delete` con `--json`/`--grant`, y
    soporte en la app CLI/Operator.
  - Panel monocromo plegable **Thread notes** sobre el composer del chat con
    lista, añadir, editar y eliminar; las notas viajan como bloque compacto
    `<thread_notes>` al ejecutar o retomar el hilo.
  - Tests core de CRUD/aislamiento por sesión/límites/contexto y test GPUI del
    panel de notas (alta, edición y borrado).
- **Acciones sociales y de conversación en el chat (P2-6)**
  (`crates/native-code-core/src/transcript/{annotations,export}.rs`,
  `crates/native-code-core/src/store/chat.rs`,
  `crates/native-code-gpui/src/transcript/chat_actions.rs`,
  `crates/native-code-gpui/src/transcript.rs`,
  `crates/native-code-gpui/src/conversation.rs`,
  `crates/native-code-gpui/src/conversation/mono.rs`,
  `crates/native-code-gpui/src/shell.rs`,
  `crates/native-code-gpui/src/shell/quick_open.rs`,
  `crates/native-code-gpui/src/quick_open.rs`,
  `docs/{ARCHITECTURE,VERIFICATION}.md`):
  - **Reacciones**: paleta corta (`👍 ❤️ 😄 🎉 👀 ✅`) en mensajes de usuario y
    asistente/Bot; persistencia por mensaje y autor (`ChatMeta`/`Reaction` en
    `chat-meta:<sesión>`), chips monocromos bajo la burbuja con contador,
    toggle, hover/foco visible, activador `smile` y acciones en el menú
    contextual del mensaje.
  - **Fijar**: pin/desfijar persistente con indicador «Pinned» en el mensaje,
    botón en las acciones del mensaje y barra superior de mensajes fijados que
    salta al mensaje y lo resalta temporalmente (expandiendo páginas antiguas
    si hace falta).
  - **Exportar**: Markdown y JSON desde el menú del hilo (`Thread tools`) y
    command palette, con diálogo nativo de guardado; incluye harness, modelo,
    fechas ISO/epoch, cwd, adjuntos referenciados por ruta, reacciones por
    autor, fijados y origen de rama. También «Copy as Markdown/JSON» al
    portapapeles. El export se construye desde el transcript persistido
    completo y omite payloads de herramientas.
  - **Ramificar**: «Branch conversation from here» en el menú contextual del
    mensaje crea un hilo nuevo en el mismo proyecto y harness/modelo, con
    ajustes saneados y nueva sesión de proveedor (`provider_id` vacío),
    transcript sembrado con las filas hasta el mensaje + aviso estructurado
    `branch-origin`, título `(branch) …` sin prefijos duplicados, origen
    persistido (`branch-origin:<sesión>`) y anotaciones copiadas/desplazadas.
    Las tools copiadas son contexto histórico y no se reejecutan; en chats de
    Bot el hilo nuevo recibe el transcript/contexto como hilo normal. El Shell
    abre la rama y `Monos` reenvía el evento cuando nace desde un chat de Bot.
- **Automatizaciones: disparadores de eventos de apps conectadas (Composio
  Triggers v3.1) (2026-12-23)** (`crates/native-code-core/src/app_events.rs`,
  `automations.rs`, `connectors/{composio,service,trigger_cache,types}.rs`,
  `mono/automations.rs`,
  `crates/native-code-gpui/src/{shell/automation_runs.rs,monos/{mod,cards,host}.rs,automations/{editor,trigger_menu}.rs}`,
  `docs/{AUTOMATIONS,CONNECTORS,WEBHOOKS,ARCHITECTURE,VERIFICATION}.md`):
  - **Trigger `app_event`**: `AutomationTrigger` admite `app`, `event` (slug
    Composio), `triggerConfig` (objeto ≤ 16 KiB), `account` (cuenta
    multi-etiqueta), `filter` (`ruta=valor`, `!=`, `&&` o texto) y `notifyBot`,
    con validación retrocompatible; `claim_event`/`automation_event_claims`
    deduplican por `app_event:<instancia>:<deliveryId>` y envuelven el payload
    como datos no confiables.
  - **Suscripción idempotente**: reconcilia instancias Composio al
    crear/activar/pausar/eliminar (`POST /trigger_instances/{slug}/upsert`,
    `PATCH`/`DELETE /trigger_instances/manage/{id}` con 404/409/410 tolerados),
    resuelve la cuenta conectada, detecta cambios de configuración para
    reemplazar la instancia anterior, persiste errores con backoff y encola
    borrados durables (`app_event_cleanup`).
  - **Entrega**: polling cada 30 s de `POST /internal/trigger/logs` (endpoint
    del CLI oficial) como fallback viable ante un receptor local no público,
    con solapamiento y dedupe por `eventKey`, log de últimas 50 entregas
    redactadas (`app_event_deliveries`) y tarjeta `app_event` en el chat del
    Bot cuando `notifyBot` + `monoId` (respeta `onLimit` y permisos
    existentes).
  - **UI y catálogo**: selector de app/tipo/cuenta usando catálogo cacheado de
    conectores y `trigger-cache.json` (TTL 24 h), config y filtro editables,
    badge/errores de suscripción, «Test» con evento sintético local, «Retry» y
    últimas entregas; trigger «App event» en el menú de triggers.
  - **Docs y verificación**: `docs/AUTOMATIONS.md` nuevo; endpoints reales,
    payload V3 y límites documentados en `CONNECTORS.md`; notas cruzadas en
    `WEBHOOKS.md`/`ARCHITECTURE.md`; tests core con `MockTransport`/backend
    falso y test GPUI del editor.
- **Salas de Bots (Rooms)** (`crates/native-code-core/src/mono/room.rs`,
  `crates/native-code-core/src/mono.rs`, `mono/api.rs`, `mono/bridge.rs`,
  `external_bridge.rs`, `crates/native-code-gpui/src/monos/rooms.rs`,
  `monos/mod.rs`, `monos/host.rs`, `monos/external.rs`,
  `conversation/mono.rs`, `docs/{BOTS,ARCHITECTURE,VERIFICATION}.md`):
  - `MonoGroup` persistido en `Roster.groups` (nombre, avatar Bloub, hasta 8
    miembros no archivados, líder opcional, instrucciones compartidas ≤4000
    caracteres, sesión de transcript oculto y libreta `requests`), con
    validación y limpieza de miembros borrados/archivados/líderes huérfanos.
  - APIs `monos.groups.list/read/create/update/delete` (alias CLI/externo
    `bots.groups.*` y tools MCP `bots_groups_*`), idempotentes por recibo.
  - Enrutado de sala: sin `@` responde el líder (si falta, aviso en el
    composer); `@Nombre`/`@slug`/id envía a los mencionados con el mecanismo
    real del Bot (`Message.room`, outbox, cola y permisos propios);
    instrucciones compartidas inyectadas como prefijo de contexto en cada
    turno participante; anti-bucle por atribución sin re-dispatch y
    `MAX_ROOM_HOPS = 4`.
  - Transcript único de sala con burbujas del usuario y tarjetas
    `room-message` por Bot (avatar/nombre/color, streaming/estado vivo, Stop
    por Bot, respuesta atribuida), vista de sala monocroma con estado vacío,
    composer «Message room», sección **Rooms** en el sidebar (hover/teclado) y
    editor modal para crear/editar/eliminar salas con confirmación.
  - Tests core (modelo/validación/enrutado/anti-bucle/instrucciones) y GPUI
    (APIs, enrutado sin/con `@`, respuestas atribuidas sin bucles, Stop,
    hop fuera de rango, render de sala/mensajes de cada Bot, editor/sidebar y
    borrado con confirmación).
- **Generación y edición de imágenes para agentes y Bots (P1-6)
  (2026-12-23)** (`crates/native-code-core/src/image/{mod,config,providers,service,tools,tool_spec,tests}.rs`,
  `image_bridge.rs`, `tool.{rs,presentation.rs}`, `provider.rs`,
  `provider/{acp,perf_probes}.rs`, `crates/native-code-gpui/src/{runtime.rs,cli.rs,shell.rs}`,
  `settings/{model.rs,mod.rs,pages/{mod.rs,images.rs}}`,
  `transcript/{tools.rs,tools/image.rs,activity_panel.rs,transcript.rs}`,
  `docs/{IMAGES,ARCHITECTURE,VERIFICATION}.md`):
  - **Tools nativas** `generate_image` e `edit_image` (más `image_docs`) en un
    motor de imágenes nuevo: parámetros `prompt`, `size` (`1024x1024`,
    `1536x1024`, `1024x1536`, `auto`…), `n` (1–4, acotado por
    `max_per_call`) y fuentes de edición `image` (ruta local, `file://`, id
    generado `img-…` o `generated:<id>`) o `artifact` (artifact nativo de tipo
    `image`). Devuelve referencias compactas con `id`, `path`, `url` local,
    MIME, dimensiones, proveedor, modelo y tamaño.
  - **Proveedores HTTP mínimos configurables**: OpenAI Images
    (`/images/generations` y `/images/edits` multipart), OpenRouter
    (`/chat/completions` con `modalities: ["image","text"]`) y Google Gemini
    (`generateContent` con `responseModalities`), con timeouts (15 s conexión,
    120 s por petición), respuestas acotadas, límites de 20 MiB / 8192 px /
    40 MP, redacción de la clave en errores y mensajes accionables. La API key
    se referencia como `vault:<entrada>` y se resuelve desde el Vault cifrado;
    las claves literales se rechazan.
  - **Settings → Images**: nueva sección monocroma con habilitación (apagada
    por defecto y sin tools si no hay proveedor), proveedor, modelo por
    defecto, referencia de Vault, base URL opcional y límites `1–10` imágenes
    por turno y `1–4` por llamada, con guardado atómico en
    `<datos>/images.json`.
  - **Almacenamiento y tarjeta en el chat**: normalización a PNG/JPEG/WebP y
    guardado estable por hash de contenido en `<datos>/generated/`. Hilos y
    Bots muestran una tarjeta premium con estados loading/error/cancelled/ok,
    chips de proveedor/modelo/tamaño, imagen renderizada, botones **Open** (visor
    de imágenes nativo) y **Download** (diálogo nativo), fuera del plegado de
    trabajo y del panel de actividad del Bot; el contador por turno vive en el
    bridge y devuelve errores accionables al agotarse.
  - **Bridge, CLI y proveedores**: MCP `native_code_image` (`image-mcp`) y
    `native-code image docs|generate|edit` con capability efímera por turno;
    inyección en Claude, Codex, ACP, pista CLI para Pi/omp/OpenCode/Grok/fx y
    reconocimiento del CLI de respaldo en la presentación de tools y tarjetas.
  - **Tests y documentación**: tests core contra servidor HTTP local
    (configuración, los tres proveedores, multipart, límites, errores
    redactados, almacenamiento y artifacts), tests del bridge MCP/CLI, tests
    GPUI del formulario de Settings y de la tarjeta en hilos y Bots; guía nueva
    [`docs/IMAGES.md`](docs/IMAGES.md) y actualizaciones de
    `docs/ARCHITECTURE.md` y `docs/VERIFICATION.md`.

## [0.6.0] - 2026-12-23

### Añadido

- **Conectores: catálogo completo de Composio cacheado y multi-cuenta
  (2026-12-23)** (`crates/native-code-core/src/connectors/{catalog,catalog_cache,composio,service,types,tools,tool_spec}.rs`,
  `connectors_bridge.rs`, `crates/native-code-core/src/tool/connectors.rs`,
  `crates/native-code-gpui/src/marketplace/mod.rs`,
  `crates/native-code-gpui/src/transcript/tools/connector.rs`,
  `docs/{CONNECTORS,ARCHITECTURE,VERIFICATION}.md`):
  - **Catálogo remoto cacheado**: `ComposioClient::list_toolkits` pagina
    `GET /toolkits?limit=1000&cursor=...`, normaliza slug/nombre/descripción/
    categoría mapeada/logo https y lo guarda atómicamente en
    `<datos>/connectors/catalog-cache.json` (versión 1, TTL 24 h). El snapshot
    combina curados destacados primero + resto ordenado, sin duplicar slugs
    curados; `snapshot_with_catalog_refresh` refresca solo si falta/expira y
    hay API key, y mantiene la última caché o solo curados sin red, reportando
    `catalogError`/`catalogStale`.
  - **Marketplace → Apps**: la vista por defecto y las categorías muestran los
    curados; la búsqueda alcanza todo el catálogo combinado con curados
    primero, sección **Results** acotada a 60 tarjetas y total de
    coincidencias; estados de carga (skeleton + refresco inline), error de
    catálogo con **Retry**, vacío y pista de catálogo/API key; tarjetas remotas
    con monograma/acento deterministas y CTA Connect usando el flujo OAuth
    existente.
  - **Multi-cuenta por app**: `GET /connected_accounts` conserva todas las
    cuentas del toolkit; `AppView.composioAccounts` (`AccountView`) expone
    id/etiqueta/alias/displayName/estado/active; la cuenta activa se prefiere
    desde `connectors.json → active_accounts` (no secreto) y cae a la primera
    activa. `connect_with_alias` / `connectors_connect {app, alias?}`
    etiqueta la nueva cuenta en el Connect Link (`alias` documentado, 1..80
    caracteres) y la deja como preferida. `set_active_account` valida etiqueta
    o id y persiste el id; el popover muestra cuentas con insignia **Active**,
    permite cambiar la activa y añadir otra con campo de etiqueta +
    **Connect another**.
  - **Ejecución y tools**: `execute_action(..., account)` /
    `connectors_execute {..., account?}` resuelven etiqueta o id activos,
    rechazan cuentas inactivas/desconocidas listando las disponibles y envían
    `connected_account_id`; `connectors_list` devuelve `accounts`,
    `account`/`account_id` y metadata `catalog`, con búsqueda en el catálogo
    completo y `limit` acotado (30 por defecto con filtro, máx. 100). El
    bridge/MCP directo y el CLI exponen `account`/`alias` en schemas, ayuda y
    guía; la tarjeta de tool del chat muestra la etiqueta de cuenta opcional.
  - Tests con `MockTransport`: paginación/deduplicación del catálogo, caché/
    TTL/offline/corrupción, combinación curados+remotos, cuentas múltiples,
    selección activa persistida, `account` por etiqueta/id, alias en Connect
    Link y ejecución de apps remotas; tests GPUI de búsqueda remota con
    curados primero, estados de catálogo y popover de cuentas.

- **Descarga y actualización gestionada de CLIs de proveedor (P1-12)
  (2026-12-23)** (`crates/native-code-core/{runtimes.rs,runtime-lock.json,provider.rs}`,
  `harness_updates.rs`, `crates/native-code-gpui/src/{provider_runtimes.rs,onboarding.rs,shell.rs,shell/settings.rs,shell/onboarding.rs}`,
  `settings/{mod.rs,data.rs,pages/providers.rs,layout_tests.rs}`,
  `docs/{PROVIDERS,ARCHITECTURE,VERIFICATION}.md`):
  - **Manifiesto fijado** `runtime-lock.json` (`schema: 1`, `windows-x64`)
    compilado con `include_str!` para Claude Code `2.1.357`, Codex `0.180.0`,
    OpenCode `2.6.7`, Pi `1.11.0` y omp `19.8.11`, con URL HTTPS oficial,
    SHA-256, tamaño, formato (`zip`/`raw`), entrada del ejecutable y feed de
    releases. Hashes contrastados con `SHASUMS`/`SHA256SUMS` y metadatos de
    GitHub; el resto de proveedores mantiene su pista manual documentada.
  - **Instalador** en `<datos>/runtimes/<kind>/<version>/`: descarga `ureq` con
    progreso y timeouts, verificación obligatoria de tamaño y SHA-256, extracción
    zip/tar.gz segura (rechaza path traversal, unidades, symlinks, duplicados,
    cifrado, ZIP64, CRC inválido y límites de tamaño), publicación atómica,
    marcador `.native-code-runtime.json`, limpieza de staging/versiones antiguas
    y errores legibles. Sin modificar el CLI del sistema ni el `PATH`.
  - **Precedencia y estado:** `binary_paths` > `NATIVE_CODE_<ID>_BINARY` >
    runtime gestionado > PATH/instalaciones habituales; Settings y onboarding
    muestran `Managed CLI vX`, `System CLI`, `Custom path` o
    `Environment override`. El updater legado de harness omite proveedores con
    runtime gestionado.
  - **Actualizaciones:** caché diaria `runtime-updates.json` (24 h, comprobación
    al arrancar), botones **Check for updates**/**Install**/**Update**/**Retry**
    con progreso, éxito o error en Settings → Providers y onboarding; offline
    conserva resultados y marca caché; una release upstream más nueva que el pin
    solo se informa.
  - **Tests deterministas** con servidor HTTP local (descarga+zip con progreso,
    hash incorrecto, zip malicioso, symlink, raw, actualización, caché
    diaria/offline), precedencia de resolución y tests GPUI de UI.
- **CLI headless sobre el grant server para scripts y CI (2026-12-23)**
  (`crates/native-code-core/src/headless_cli.rs`,
  `crates/native-code-gpui/src/cli.rs`,
  `crates/native-code-gpui/src/shell/external_commands.rs`,
  `crates/native-code-gpui/src/monos/external.rs`):
  - Nuevos subcomandos `native-code run`, `wait`, `status`, `stop`, `export` y
    `automations run` que hablan con la app en marcha mediante el grant
    existente (`external-access.json`), sin listeners nuevos ni duplicar lógica:
    reutilizan `sessions.*`, `events.wait`, `bots.*` y añaden
    `automations.read`/`automations.run` (reutilizando el servicio y
    `launch_automation` de Automations).
  - `run` crea un hilo o envía a un Bot (`--bot <id|name>`) con `--wait` y
    `--timeout`; `wait` usa long-polling de `events.wait`; `status` lista
    hilos y Bots en marcha (`--all` incluye inactivos y `bots.list` expone
    `busy`); `stop` llama a `sessions.stop`; `export` pagina `sessions.read`
    (incluidos mensajes largos con `charOffset`) y escribe Markdown y/o JSON;
    y `automations run <id> [--wait]` lanza y espera la ejecución.
  - `--json` emite un único objeto JSON estable (éxito y error) y códigos de
    salida 0 éxito, 1 error, 2 uso, 3 timeout y 4 app no disponible (con
    mensaje claro y `--grant` / `NATIVE_CODE_MCP_GRANT`).
  - Tests deterministas con mock del cliente en `headless_cli.rs`, validación
    de `automations.*` en `external_bridge/tests.rs`, dispatch de Automations y
    `busy` de Bots en la app, y documentación en `docs/CLI.md` enlazada desde
    `docs/MCP.md` y `docs/ARCHITECTURE.md`.
- **Fallback de modelo/cuenta al agotar cuota y política `onLimit`
  (2026-12-23)** (`crates/native-code-core/src/{agent,usage,automations}.rs`,
  `mono.rs`, `mono/{template,automations,api}.rs`, `mono/bridge.rs`,
  `external_bridge.rs`, `app_access.rs`,
  `crates/native-code-gpui/src/{runtime.rs,conversation.rs,automations.rs,
  automations/editor.rs,shell/automation_runs.rs,monos/*.rs}`,
  `docs/{USAGE,PROVIDERS,BOTS,VERIFICATION}.md`):
  - `FallbackTarget { harness, model, model_settings, effort }` persistente en
    `Settings` de hilo y en `Mono` de Bot, con normalización, validación contra
    catálogo y export/import en plantillas de Bots.
  - Clasificación ampliada de errores de cuota (`insufficient_balance`, `usage
    limit`, `quota`, límites de plan) sin confundir HTTP 429 transitorios.
  - Reintento único por turno con target de respaldo, aviso discreto en el
    transcript (`Usage limit reached on X; using Y as fallback for this turn.`),
    sin bucle y sin modificar el modelo seleccionado del hilo; la contabilidad
    del turno se atribuye al modelo que respondió.
  - Selector `Fallback on quota limit` (harness+modelo+effort) en el menú de
    modelo del hilo y en el panel/perfil del Bot.
  - `Automation.onLimit: "queue" | "skip" | "fallback"` (default `skip`, que
    conserva el comportamiento previo), validado en APIs y editable en el editor
    de automatizaciones; el runner reprograma, salta con motivo visible o usa el
    fallback del Bot (`queue`/`skip`/`fallback`).

- **Motores personalizados: ACP y OpenAI-compatible sin tocar código
  (2026-12-23)** (`crates/native-code-core/src/engines.rs`,
  `provider/openai.rs`, `provider/acp.rs`, `catalog.rs`, `app_access.rs`,
  `crates/native-code-gpui/src/settings/pages/providers.rs`,
  `pickers.rs`, `runtime.rs`):
  - `<datos>/engines.json` versionado (`version: 1`) con motores ACP
    (`command`/`args`/`env`, resolución de binario como los proveedores fijos)
    y OpenAI-compatible (`base_url` + `model` + `api_key` opcional). Validación
    estricta sin secretos literales: `api_key` y variables sensibles deben ser
    referencias `vault:<entrada>`.
  - Harness `custom:<slug>` en `models.list`, `sessions.start`, model picker y
    Settings → Providers. ACP reutiliza `provider/acp.rs` (streaming, tool
    calls, permisos, preguntas, MCP); OpenAI-compatible usa un cliente mínimo
    con streaming SSE de texto/razonamiento y uso, sin herramientas/MCP.
  - Detección local en segundo plano de Ollama (`127.0.0.1:11434`) y LM Studio
    (`127.0.0.1:1234`) con timeout corto y acción «Add local engine»/«Configure».
  - Sección **Custom engines** en Settings → Providers con lista, Add/Edit/Test/
    Remove (confirmación inline), estados `Testing…`/`Connected…`/error, test
    ACP (`initialize`+`session/new`) o `/v1/models`, y escaneo local.
  - Tests de core con servidor HTTP local y fixture ACP mínimo, validación,
    resolución de modelos, detección local, más tests GPUI del formulario y del
    picker custom.
  - Docs actualizadas en `docs/PROVIDERS.md`, `docs/ARCHITECTURE.md`,
    `docs/VERIFICATION.md`. Límites documentados: sin remoto/móvil/
    automatizaciones/subsessions, sin compact/rewind/btw para custom, y
    OpenAI-compatible es solo chat.

- **Settings → MCP: rediseño premium, agrupado de CLIs y feedback transitorio
  (2026-12-23)** (`crates/native-code-gpui/src/settings/pages/mcp.rs`,
  `settings/widgets.rs`, `settings/mod.rs`, `settings/layout_tests.rs`,
  `popover.rs`):
  - Cabecera limpia (título, subtítulo corto, `Add server` primario, refrescar
    como icono con tooltip y toggle global `MCP tools` compacto), sin párrafos
    redundantes ni banner verde permanente. Avisos transitorios inline
    (`Role::Status`/`Role::Alert`, autodesaparición) y errores accesibles.
  - Registro en filas limpias: nombre semibold, badge sutil `Enabled`/`Disabled`
    con punto (clicable para activar/desactivar el servidor), badge `Native
    Code`, meta truncada con tooltip, salud clicable (`OK · n tools · ms` /
    `Not tested` / `Failed` con detalle en tooltip) y acciones compactas: `Test`,
    `Edit` y menú `…` con `Remove` (popover accesible con teclado y foco).
  - «Discovered in CLIs» colapsable por defecto con contador en el título y
    agrupada por nombre de servidor: una fila por nombre con chips de
    proveedores (`Claude`, `Codex`, `OpenCode`…), scopes (`user`/`local`…),
    `Name collision` solo si aplica, un `Import` por fila e `Import all` al
    expandir. Estados vacíos con CTA real (`Add server` / `Refresh`).
  - Foco inicial en el campo Nombre y retorno al disparador al cerrar el
    formulario; focus ring, `aria_label`, `aria_expanded`, `tab_index` y
    `Menu`/`MenuItem` en todos los controles; el popover respeta
    `reduce_motion`.
  - Tests GPUI de botones/label, cabecera, salud, menú `…`, descubrimiento
    colapsado/agrupado (sin duplicar `xkit`), estados vacíos con CTA y tests
    unitarios de agrupado y badge de fallo.

- **Capa de control propia de Native Code para MCP, skills e instrucciones
  (2026-12-23)** (`crates/native-code-core/src/{mcp_registry,control}.rs`,
  `mcp.rs`, `agent.rs`, `provider.rs`, `provider/{acp,pi,opencode}.rs`,
  `mono/{api,bridge}.rs`, `app_access.rs`,
  `crates/native-code-gpui/src/settings/pages/{mcp,instructions}.rs`,
  `settings/{mod,model,data,management,preferences}.rs`,
  `shell/{settings,app_commands,settings}.rs`, `monos/host.rs`,
  `runtime.rs`, `docs/{MCP,SKILLS,ARCHITECTURE,VERIFICATION}.md`):
  - **Registro MCP Native Code** en `<datos>/mcp-servers.json` (versionado,
    toggle global, transporte stdio/http, timeout, `vault:<entry>` en
    env/headers, validación estricta y rechazo de secretos literales). Ya no se
    escriben configs de CLIs desde Settings → MCP.
  - **CRUD y test por app access** (`mcp.list/add/update/remove/test/import`)
    para Bots, Operator y CLI, con handshake MCP real por stdio y HTTP
    (`initialize` + `tools/list`), latencia, nº de tools, error legible y caché
    en memoria. Importación desde configs de Claude/Codex/Cursor/OpenCode/Pi/omp
    con origen visible; secretos literales se mueven al Vault o se omite el
    servidor con aviso.
  - **Inyección efímera por turno** para todos los harnesses: Claude
    (`--strict-mcp-config` + merge de servidores CLI no colisionantes +
    `--mcp-config`), Codex (`-c mcp_servers.*` + `env_http_headers`), ACP
    (`mcpServers` en `session/new|load|resume`), OpenCode
    (`OPENCODE_CONFIG_CONTENT` inline y `serve` propio por hilo), Pi (extensión
    temporal `pi.registerMcpServer` vía `-e`) y omp (plugin temporal con
    `.mcp.json` vía `--plugin-dir`). Secretos por variables de entorno efímeras, nunca en
    argv/JSON/logs/prompts. Bridges internos `native_code_*` intactos y
    `text_only` sin control.
  - **Skills unificadas**: biblioteca Native Code + descubrimiento
    proyecto/usuario/harness deduplicado por nombre, con `disabledSkills` del
    Bot. Catálogo compacto en Claude/Codex/ACP; OpenCode recibe skills
    materializadas content-addressed bajo `<datos>/control/skills-<hash>/` vía
    `skills` inline (máxima precedencia); Pi/omp usan `--no-skills` +
    `--skill` explícitos.
  - **Instrucciones unificadas**: ajuste global en Settings → Agent
    instructions, toggle de proyecto y vista previa; composición de
    `AGENTS.md`/`CLAUDE.md`/`.cursorrules` (raíz→directorio actual, dedupe por
    contenido) omitiendo lo que cada harness ya lee nativo (Claude omite
    CLAUDE.md; Codex/OpenCode omiten AGENTS.md; Pi/omp reciben todo con
    discovery desactivado; ACP lo antepone al prompt). Reglas/soul/memoria de
    Bots siguen por su camino existente.
  - **Settings → MCP** rediseñado (tema monocromo, sin listas pesadas): toggle
    global, filas de registro con salud/tools/latencia, acciones Test,
    Enable/Disable, Edit, Remove, formulario stdio/http con ayuda Docker
    (`searxng`, `crawl4ai`), y sección compacta «Discovered in CLIs» con
    Import/Import all y marca de colisión de nombres.
  - Tests de core y GPUI para payloads por harness, colisiones, importación,
    handshake real stdio/HTTP local, staging sin ensuciar el proyecto, UI de
    MCP/instrucciones y acciones `mcp.*`.

### Cambiado

- **Computer Use simplificado a toggle global On/Off (2026-12-23)**
  (`crates/native-code-core/src/capabilities.rs`,
  `crates/native-code-gpui/src/settings/{mod,model,pages/computer}.rs`,
  `shell/{settings,hub_tests}.rs`, `conversation.rs`, `monos/{mod,panels}.rs`,
  `docs/{COMPUTER_USE,ARCHITECTURE,VERIFICATION}.md`):
  - Se eliminaron de Settings → Computer Use los grupos `Threads` y `Bots`
    (`capability-threads`/`capability-bots`), las filas por hilo/Bot
    (`capability_row`/`capability_choice`), la entrada de búsqueda
    `capability-overrides` y la carga de hilos/overrides en
    `SettingsContext`/`shell/settings.rs` (mejora de rendimiento al abrir
    Settings).
  - `Capability::Computer` y `CapabilityOverrides.computer` se retiraron del
    modelo: Computer Use depende solo de `computer_use_enabled`. Los datos
    antiguos con `"computer":"on|off"` se leen sin error y se ignoran. El menú
    **Tools** del hilo y el perfil del Bot conservan los overrides de Browser,
    Cloud Sandboxes, Vault, Email y Connectors.
  - Settings → Computer Use queda con el toggle global de Computer Use,
    controles globales restantes y **Advanced** colapsado (driver global,
    doctor, instalación/actualización, preview y procedencia).

### Corregido

- **Los botones de Settings siempre pintan su etiqueta visible (2026-12-23)**
  (`crates/native-code-gpui/src/settings/widgets.rs`,
  `settings/{layout_tests,management,notification_preferences}.rs`,
  `settings/pages/*.rs`, `accounts/ui.rs`, `marketplace/mod.rs`,
  `monos/{floating,mod,profile,skills}.rs`,
  `shell/{remote_projects,thread_popup}.rs`,
  `conversation/{accounts,remote,remote_plans}.rs`,
  `transcript/remote_plans.rs`, `usage_footer.rs`,
  `usage_footer/resets.rs`, `popover.rs`):
  - `button_base` construye el `Stateful<Div>` con `role Button` +
    `aria_label` y añade siempre el hijo de texto del label; se añadieron
    helpers explícitos para icono delante (`secondary_button_with_leading`,
    `primary_button_with_leading`) y botón solo-icono con nombre accesible
    (`secondary_icon_button`). Se auditaron todas las llamadas a
    `secondary_button`/`primary_button` del crate: eliminados los `.child`
    de texto duplicado, los textos dinámicos (`Connecting…`, `Trust host and
    continue`, `Update Host`, `Waiting for browser…`, etc.) se pasan como
    label, los iconos que precedían al texto pasan al helper leading y los
    botones solo-icono conservan su `aria_label`; las etiquetas accesibles
    descriptivas distintas del texto visible se mantienen con `.aria_label()`.
  - Corrige los botones vacíos de Settings → MCP y los de Vault/Webhooks y
    otras páginas que no añadían `.child(label)`.
  - Test GPUI `buttons_paint_their_visible_label_in_the_rendered_tree` que
    verifica que el label de `secondary_button("x","Refresh",false,false)` (y
    primarios/leading) se dibuja en el árbol renderizado con tamaño no nulo, y
    que un botón solo-icono no pinta el texto de su aria label.
  - `MenuAction` admite `debug_selector` opcional para conservar selectores de
    acciones dentro de menús (`settings-mcp-remove-<name>`).

## [0.5.0] - 2026-12-23

### Añadido

- **Webhooks entrantes para despertar Bots y automatizaciones (2026-12-22)**
  (`crates/native-code-core/src/webhooks/`, `webhooks_bridge.rs`,
  `automations.rs`, `mono/{api,automations}.rs`, `app_access.rs`,
  `crates/native-code-gpui/src/settings/pages/webhooks.rs`,
  `settings/model.rs`, `shell/{webhooks,app_commands,settings}.rs`,
  `monos/{mod,cards,profile,host,tests}.rs`,
  `automations/{trigger_menu,editor}.rs`, `automations.rs`,
  `docs/WEBHOOKS.md`, `docs/ARCHITECTURE.md`, `docs/BOTS.md`,
  `docs/VERIFICATION.md`):
  - **Registro persistente y secretos en Vault**: SQLite
    `<datos>/webhooks/webhooks.db` con URL opaca `whk_…` no adivinable,
    destino Bot/automation, plantilla con variables del payload, timestamps y
    última entrega/estado/error; el secreto `whsec_…` es una entrada del Vault
    (`VaultService::peek` para verificar sin reescribir el fichero) y nunca
    aparece en SQLite, logs, listados, transcripts ni tools.
  - **Receptor HTTP local**: `POST /webhooks/<public_id>` en
    `127.0.0.1:38471` (configurable, fallback efímero si el puerto está
    ocupado; LAN `0.0.0.0` solo opt-in explícito con aviso). Límites de
    cuerpo/cabeceras/timeouts/concurrencia, JSON y texto; firma HMAC-SHA256
    estilo GitHub (`X-Hub-Signature-256`) y genérica
    (`X-Webhook-Signature`/`X-Webhook-Token`) con comparación en tiempo
    constante; `401` uniforme sin filtrar si el id existe; idempotencia
    (`X-GitHub-Delivery`/`Idempotency-Key` 24 h, hash del cuerpo 10 min);
    rate limit 60/min; log de las últimas 50 entregas con payload redactado
    y acotado; self-test firmado real.
  - **Disparo**: a Bots por la misma vía que sus turnos (`deliver_webhook`
    interno con envoltorio anti prompt-injection, tarjeta `webhook` en el
    chat, notificación al completar y permisos del chat sin elevación) y a
    automatizaciones con nuevo trigger `kind: "webhook"` + `event` que
    reutiliza `claim_event`/`automation_event_claims` sin dobles ejecuciones
    y añade el payload acotado al prompt del run. Los Bots pueden declarar el
    trigger vía `automations.create/update`.
  - **UI**: Settings → Webhooks (estado del receptor, puerto/LAN, lista,
    URL con copiar, secreto siempre enmascarado con copiar/rotar, modal
    crear/editar, borrar con confirmación, «Send test», entregas recientes y
    navegación/foco/aria); editor de triggers con tipo «Webhook» y campo de
    evento; sección de webhooks en el perfil del Bot y tarjeta de entrega en
    su chat.
  - **Agentes/CLI**: acciones `webhooks.list/read/create/update/delete/
    rotate_secret/test/deliveries` con scoping por Bot/proyectos/eventos
    (nunca devuelven secretos) en Operator, Bots y CLI; guía
    `native-code webhooks docs` con ejemplos `curl` y verificación HMAC en
    Python y Node; ayuda de `native-code app` y `docs/BOTS.md` actualizadas.

- **Vault simple sin fricción + interacción agente↔humano nativa (2026-12-22)**
  (`crates/native-code-core/src/vault/`, `vault_bridge.rs`, `interact.rs`,
  `session_plan.rs`, `store/{session_plan,todos}.rs`,
  `crates/native-code-gpui/src/settings/pages/vault.rs`,
  `conversation/interaction.rs`, `conversation/plan.rs`,
  `shell/new_thread.rs`, `runtime.rs`, `provider.rs`, `provider/acp.rs`,
  `mono.rs`, `visual_bridge.rs`, `docs/VAULT.md`, `docs/VISUALS.md`,
  `docs/ARCHITECTURE.md`):
  - **Vault listo al arrancar**: `vault::init_global` crea un vault DPAPI si no
    existe y `VaultService::start` auto-desbloquea los vaults DPAPI existentes;
    se mantiene AES-256-GCM con nonce fresco y cabecera como AAD, zeroización y
    redacción. Se elimina el auto-lock de la UI normal (`DEFAULT_AUTO_LOCK_MINUTES
    = 0`, `tick()` no-op, `settings.json` legacy ignorado) y el bloqueo/desbloqueo
    manual.
  - **Migración legacy passphrase→DPAPI no destructiva**: si el fichero es un
    vault passphrase antiguo no se reescribe en silencio; Settings → Vault
    muestra una tarjeta puntual que pide la passphrase una sola vez, verifica el
    payload, escribe un backup cifrado (`vault.ncv.passphrase.bak`) y reemplaza
    atómicamente el sobre con la misma clave maestra y los mismos datos envueltos
    con DPAPI. Fallos o passphrase incorrecta dejan el original intacto; tras
    migrar el siguiente arranque auto-desbloquea. Consumidores Email y
    Connectors/Composio siguen usando el vault; Composio guarda/lee su API key
    y tiene test Windows de auto-desbloqueo tras reinicio.
  - **Settings → Vault esencial**: estado `Ready · DPAPI`, toggle de tools,
    búsqueda, alta directa (nombre, tipo, valor enmascarado, notas/tags
    opcionales), lista sin valores y borrado con confirmación inline. Fuera
    bloqueo, passphrase, auto-lock, TTL/handles, revelar/copiar, generador,
    cambio de passphrase y export/import de la UI.
  - **Tarjeta inline de secreto (GenUI)**: `vault_request` (y `ask_user` con una
    pregunta `type:"secret"`) abre una tarjeta nativa anclada sobre el composer
    dentro del hilo/Bot solicitante, no un modal aislado. Permite pegar un valor
    enmascarado que se guarda cifrado en el vault o seleccionar una entrada
    existente sin reescribirlo; Denegar/Escape/timeout limpios, cola `1 of N`,
    foco/teclado/aria/reduced-motion. El agente recibe solo handle/metadatos
    (`RequestDecision::ApproveExisting` añade handles de entradas existentes sin
    duplicar); nunca el valor. Se retira el antiguo `vault_requests.rs`.
  - **Preguntas nativas para todos los harnesses y Bots**:
    `interact.rs` + bridge efímero `native_code_interact` (MCP
    `native-code interact-mcp`, CLI `native-code interact …`) con `ask_user`
    (confirmación sí/no, opción única/múltiple, texto libre, formularios de
    hasta 20 preguntas y «Otro»), `update_plan`, `get_plan` e `interact_docs`.
    El tool call espera la respuesta sin bloquear la UI; el `AskService` resuelve
    cola, cancelación, denegación y timeout. `runtime.rs` arranca el bridge en
    todos los turnos foreground (hilos y Bots); Claude/Codex/ACP reciben MCP e
    instrucciones y Pi/omp/OpenCode/Grok/fx reciben el CLI hint. Las guías de
    agentes y Bots piden preguntar solo ante ambigüedad real o decisión del
    usuario y no preguntar lo obvio.
  - **Plan de sesión encima del composer**: `update_plan`/`get_plan` guardan los
    pasos como **To-dos reales** vinculados al hilo y tag `session-plan` más una
    tabla `session_plans` (título, explicación, secciones y orden). La tarjeta
    colapsable muestra progreso, paso actual, secciones colapsables y checkboxes
    que editan el mismo To-do; `todos::subscribe_changes()` sincroniza en vivo
    con el tablero To-dos y con los agentes. Se oculta sin plan y no ensucia el
    transcript; los planes nativos del proveedor siguen en el transcript.
  - **GenUI por defecto**: la guía de sistema/MCP/CLI de visuales pasa de
    «solo gráficos» a capa de explicación por defecto (arquitectura,
    comparativas, pasos, datos, planes, decisiones, estado de tareas, diagramas,
    tablas y widgets/formularios interactivos). El servidor MCP anuncia la guía
    en `initialize`; Claude/Codex/ACP y Bots la reciben y Pi/omp/OpenCode/Grok/fx
    reciben el descubrimiento CLI. Controles y `visual.send` devuelven la
    respuesta confirmada al agente; `visual_show`/`visual_update` con `id`
    actualizan en vivo; chat, Artifacts y Documents comparten `VisualView`.
  - **Nuevo hilo: selector de proyecto y modo**: `NewThreadDialog` (`Role::Dialog`,
    teclado ↑↓/←→/Enter/Esc, aria, reduced-motion) permite elegir proyecto
    (incluida la opción explícita **Sin proyecto**, sesión real con `cwd = "~"`)
    y modo **Thread** o **Bot** (elige un Bot y abre su chat/workspace real).
    Precarga proyecto/Bot según el contexto (grupo de proyecto, topbar de Bot,
    Bot activo) y recuerda la última elección en
    `Preferences::{new_thread_project,new_thread_mode,new_thread_bot}`. Todos
    los disparadores de New thread (sidebar unificado/clásico, `Ctrl/Cmd+N`,
    `Ctrl/Cmd+T`, menú New Tab, `+` de titlebar, onboarding, estados vacíos,
    Projects & threads) abren el selector; se conservan los flujos internos
    (`ensure_project_session`) y el workspace de Bots. `runtime.rs` resuelve `~`
    al home del usuario solo para el proceso del proveedor.
  - **Tests y verificación**: tests core de Vault (auto-desbloqueo DPAPI,
    migración no destructiva con backup, entrada existente, ausencia de
    auto-lock, consumidor Composio), `interact::` (formas, cancelación/timeout,
    secreto→Vault, plan, bridge loopback), `session_plan::` (persistencia,
    secciones, sincronización To-dos, clear), GPUI de tarjetas de interacción
    (formulario, confirmación, cancelación, secreto nuevo/existente), panel de
    plan (checkboxes, sync bidireccional, ocultar al limpiar) y selector New
    thread (teclado, Sin proyecto real, memoria de preferencia). Resultados
    reales en `docs/VERIFICATION.md`.

- **Ask the screen: atajo global de Windows + captura y envío a hilo/Bot**
  (`crates/native-code-gpui/src/global_hotkey.rs`,
  `ask_screen/{mod,geometry,chooser,capture}.rs`, `shell/ask_screen.rs`,
  `conversation.rs`, `monos/mod.rs`, `settings/{preferences,model,pages/general,pages/keybindings}.rs`,
  `shell/settings.rs`, `docs/ASK_SCREEN.md`):
  - **Atajo global `Alt+Q`** (configurable en Settings → Keybindings como
    `App: Ask the Screen`, activable en Settings → General y persistido en
    `Preferences::ask_screen`): `RegisterHotKey` + `WM_HOTKEY` sobre una
    ventana oculta del hilo de UI, sin polling ni robo de foco en reposo;
    funciona con Native Code en segundo plano/bandeja. Si otro proceso posee el
    atajo, aviso no bloqueante con `Retry` y acceso a Keybindings.
  - **Overlay sobre captura congelada** mult-monitor y DPI-aware (GDI
    `BitBlt` del escritorio virtual en memoria, ventana topmost por monitor,
    ventana de control activa y resto `WS_EX_NOACTIVATE`), con fondo
    oscurecido, arrastre de región, tiradores de redimensionado, mover/redo,
    vista previa, nota opcional de hasta 500 caracteres, `Enter` confirma y
    `Esc` cancela sin enviar. Solo se codifica la región seleccionada; nunca se
    guarda una captura de pantalla completa.
  - **Envío por el pipeline de adjuntos existente** a un hilo regular o chat
    de Bot: chooser rápido con Bot/hilo activo o recientes (máx. 6+6,
    excluyendo archivados/ocultos/chats de Bot/remotos), adopción del PNG en
    los adjuntos del hilo o Bot, apertura y foco del destino
    (`dock_open_thread`/`dock_land_bot`). Un hilo con borrador sin enviar se
    rechaza sin sobrescribirlo; los errores de envío se muestran en el panel.
  - **Privacidad y limpieza**: captura completa solo en memoria; PNG temporal
    con nombre único en `%TEMP%/native-code-ask-screen/`, borrado al enviar,
    cancelar o cerrar y poda de staging abandonado >24 h; sin logs de píxeles
    ni notas.
  - **Tests**: geometría/recorte/DPI mult-monitor, payload PNG y adopción por
    `Store::adopt_attachments`, cancelación (solo evento `Cancel`, nunca envío
    ni archivos temporales), conflicto real de `RegisterHotKey` y liberación,
    parser de atajos, chooser (defaults, filtros y selección), envío de hilo
    con adjunto y rechazo de borrador. Verificación manual en Windows y
    resultados en `docs/VERIFICATION.md` / `docs/ASK_SCREEN.md`.

- **Plantillas portables de Bots/equipos y biblioteca de skills versionadas**
  (`crates/native-code-core/src/mono/template.rs`, `mono/memory.rs`,
  `mono/api.rs`, `mono/bridge.rs`, `skills/library.rs`, `skills.rs`,
  `provider/commands.rs`, `composer.rs`, `provider/{follow_up,opencode}.rs`,
  `crates/native-code-gpui/src/monos/{template,skills,host,mod,panels,profile,categories}.rs`,
  `settings/{mod,data,pages/skills,pages/monos}.rs`, `shell.rs`,
  `shell/settings.rs`, `composer_completion.rs`, `conversation/mono.rs`,
  `runtime.rs`, `docs/{BOTS,SKILLS,ARCHITECTURE,VERIFICATION}.md`):
  - **Plantillas de Bot/equipo v1** (`native-code-bot-template`, JSON portable
    más resumen Markdown opcional): exporta uno o varios Bots con nombre, rol,
    avatar/color, settings de sesiones/modelo/capacidades, SOUL, semillas de
    memoria curadas, skills referenciadas o embebidas y hábitos sin historial.
    No incluye proyectos, workspaces, chats, sesiones, outbox, delegaciones,
    documentos, cuentas ni claves; el esquema rechaza campos desconocidos y
    cualquier secreto detectado en texto (los secretos se redactan/omiten al
    exportar y se rechazan al importar). Los hábitos se importan siempre
    desactivados/pausados.
  - **Importación con preview y conflictos seguros**: `preview_import` detalla
    cada Bot (nombre final, crear/renombrar/reemplazar, rol, avatar, SOUL,
    seeds, hábitos, skills), cada skill (instalar/actualizar/al día),
    referencias no instaladas y hábitos pausados. Por defecto los nombres
    repetidos se renombran (`Nombre 2`, `Nombre 3`, …) y también se deduplican
    nombres repetidos dentro de la plantilla; solo con `overwrite` explícito se
    reemplaza la configuración de un Bot existente conservando su `id`,
    historial, proyectos y documentos. IDs nuevos generados, limpieza de
    carpetas si falla la escritura y roster intacto hasta completar.
  - **Biblioteca de skills instalables** en `<datos>/skills-library`
    (`index.json` + `SKILL.md`/recursos materializados): metadatos name,
    description, version, tags, author/source, entry e instructions/recursos;
    preview antes de instalar desde `.md`, bundle `.json`, carpeta con
    `SKILL.md` o catálogo local; actualización solo al cambiar la versión
    (misma versión con contenido distinto no se sobrescribe); desinstalación
    con confirmación; límites de tamaño/rutas portables y recursos solo texto,
    sin symlinks, binarios ni ejecución automática. El descubrimiento existente
    se conserva y las skills instaladas se añaden con `source: "library"` y
    scope `user` con la precedencia más baja.
  - **Enable/disable por Bot y global**: `Mono.disabledSkills` (opcional,
    normalizado y persistido en el roster) oculta skills del picker `/` del Bot
    y evita su expansión en prompts (`composer::prepare_prompt_for`,
    `provider::prepare_prompt_for`); el toggle global sigue usando
    `disabled_skill_paths`. UI en Settings → Skills (lista instalada con
    versión/estado/fuente, preview, actualizar, desinstalar, toggle, estados
    vacío/carga/error), perfil del Bot, Ajustes del Bot → Skills y modal de
    preview de importación de plantillas; acciones de perfil/menú/categoría y
    Settings → Bots → Templates con diálogos nativos de archivo/guardado.
  - **Acciones app/CLI** `monos.export_template`, `monos.import_template`
    (preview por defecto; aplicar con `preview:false` y `overwrite` explícito),
    `skills.list/preview/install/remove/assign`, con validación y HELP del
    bridge actualizados.
  - **Tests nuevos**: 8 de biblioteca de skills (validación, roundtrip,
    instalación/actualización/desinstalación, carpeta/recursos, bundles,
    catálogo, migración de índice, descubrimiento/precedencia/disable); 7 de
    plantillas (roundtrip Bot y equipo con redacción/privacidad, conflictos
    rename/replace, dedupe interno, esquema/versión/campos creíbles, rechazo de
    secretos, seeds curados, asignación por Bot y persistencia); prompt con
    skills deshabilitadas; validación de acciones; y test GPUI de acciones
    app/CLI de plantillas y skills con asignación por Bot.

- **Automatizaciones para Bots y tarjeta viva en el chat**
  (`crates/native-code-core/src/{automations.rs,mono/automations.rs,mono/api.rs,mono/bridge.rs,mono.rs,tool/presentation.rs}`,
  `crates/native-code-gpui/src/{monos/host.rs,monos/cards.rs,automations.rs,automations/editor.rs,shell/app_views.rs,shell/automation_runs.rs,monos/tests.rs}`):
  - Nuevas acciones `automations.list/read/create/update/pause/resume/run/delete/undo`
    para la capa app de Bots, con validación estricta de campos, `schedule` y
    `triggers` (tiempo y eventos de Inbox), scoping por proyectos asignados o
    workspace del Bot y `runtimeMode` limitado al permiso efectivo del Bot
    (las automatizaciones con un modo superior solo se listan/leen).
  - `create` idempotente por `requestId` (id determinista), `run` rechaza
    automatizaciones ya pendientes/en curso, `delete` guarda snapshot
    restaurable con `undo` (tabla `automation_undo` en el motor), y los runs
    programados (hábitos/heartbeats) no pueden mutar automatizaciones.
  - Tarjeta `mono-card` tipo `automation` viva en el chat del Bot: título,
    disparador, proyecto, estado Activa/Pausada/Eliminada, próxima y última
    ejecución, error reciente y controles reales accesibles (toggle, ejecutar
    ahora, pausar/reanudar, editar en Automations y deshacer tras borrar);
    refresh desde el motor y respeto de `reduce_motion`.
  - Se admite `read-only` como modo de ejecución de automatizaciones en core
    y editor; tests de validación, permisos, scoping, idempotencia, undo,
    render/acciones de tarjeta y apertura del editor.
- **Notificaciones nativas en Windows**
  (`crates/native-code-gpui/src/notifications/{platform.rs,platform_macos.rs,platform_windows.rs,delivery.rs}`,
  `shell/notifications.rs`, `shell.rs`, `shell/classic_surface_tests.rs`,
  `Cargo.toml`):
  - `platform_windows.rs` implementa toasts WinRT reales mediante el puente de
    plataforma de GPUI (AUMID `NativeCode.NativeCode`, `ToastNotificationManager`),
    con comprobación de los switches de Windows (`ToastEnabled` y permiso por
    app), degradación limpia si fallan y apertura de `ms-settings:notifications`.
  - Dedupe y rate-limit (`NotificationGate`: dedupe 15 s por destino+cuerpo,
    intervalo mínimo 1,5 s, máximo 5/minuto), clic que restaura la ventana
    oculta en la bandeja y abre el hilo o Bot correcto, y supresión del globo
    heredado cuando las notificaciones nativas están activas.
  - Tests con el mock de plataforma de GPUI para identidad, dedupe/rate-limit,
    permisos, clics y flujo desenfocado/oculto en bandeja para hilos y Bots.

- **Projects & threads: pulido visual y acciones por hilo**
  (`crates/native-code-gpui/src/projects_threads.rs`,
  `shell/{app_views,session_groups,notifications}.rs`, `shell.rs`,
  `shell/projects_view_tests.rs`,
  `crates/native-code-core/src/store/session_metadata.rs`):
  - Tarjetas de proyecto con superficie y elevación sutil, icono/logo en tile
    de 28 px, nombre semibold, ruta mono truncada con tooltip (sin el prefijo
    verbatim `\\?\` de Windows), contador, chips neutros de resumen
    (`N running`, `N changed`, `N archived`), acciones de nuevo hilo y menú
    visibles al hover/focus y colapso persistente.
  - Filas de hilo con título 14,5 px semibold, chip de estado (`Running`
    animado, `Needs input`, `Error`, `Idle`), chips `Changed`/`Archived`,
    chip-enlace de PR/issue, rama con tooltip, meta compacta con
    modelo/effort/hora relativa, snippet, separadores finos, barra activa y
    acciones `…` al hover; anillo de foco interior visible y respeto de
    `reduce_motion`.
  - Menú contextual por hilo (botón `…`, clic derecho y `F10`/`ContextMenu`)
    con Abrir, Abrir en ventana (popup de hilo), Renombrar… (`F2`, edición
    inline con `Enter`/`Escape`), Parar (solo si está corriendo), Copiar ID de
    sesión, Copiar carpeta de trabajo, Copiar enlace de PR/issue, Archivar o
    Restaurar y Borrar… con confirmación nativa. Teclado en la fila:
    `Enter`/`Espacio` abre, `F2` renombra, `F10` abre el menú y
    `Supr`/`Retroceso` pide confirmación de borrado.
  - Pestaña Archived con chip de estado, Restaurar y borrado definitivo
    confirmado; archivar un hilo corriendo, esperando o con
    worktree/cambios pide confirmación antes de pararlo y moverlo a Archived.
  - Toast `Undo` tras archivar o restaurar (se descarta solo, no tapa los
    controles de ventana y bloquea clics de fondo); contadores, filtros y
    lista se refrescan al instante y el snapshot limpia snippets, slots y
    focos de hilos eliminados.
  - Cabecera con búsqueda en píldora, chips de filtro con contador y estado
    activo, `Open project` fantasma y `New thread` primario, padding compacto
    y rejilla 2→1 columnas; estados vacíos con icono y CTA para sin proyectos,
    sin hilos, proyecto solo con archivados, sin resultados, sin archivados,
    nada corriendo y sin cambios; skeleton mientras no llega el primer
    snapshot.
  - Menú de proyecto con `Collapse project` / `Expand project` además de las
    acciones reales existentes (nuevo hilo, abrir proyecto, worktree/ramas,
    tema, fondo, revelar, editor externo, notificaciones, archivar y borrar).
  - `MobileSessionMetadata.effort` (esquema de escritorio y compartido) lee
    `effort`/`model_settings` para mostrar el effort también en hilos sin
    vista viva.
  - Tests GPUI nuevos/actualizados: menú de hilo (abrir en ventana, copiar,
    archivar/restaurar, undo, borrar en Archived), rename inline y cancelación,
    stop, borrado con confirmación, confirmación al archivar trabajo activo,
    clic derecho, teclado (`F10`/`F2`/`Supr`/`Enter`), menú de proyecto y
    colapso, navegación por rail clásico, skeleton, estados vacíos,
    contadores/filtros/búsqueda y ocultado del prefijo verbatim; core:
    extracción de `effort` en ambos esquemas.

### Cambiado

- **Bots y chat sin chrome duplicado** (`crates/native-code-gpui/src/shell.rs`,
  `shell/{icon_rail_tests,worktrees}.rs`, `monos/{mod,panels,tests}.rs`,
  `conversation/mono.rs`): se elimina el pie `Settings` de la sidebar Focused
  de Bots (queda el icono `icon-rail-settings` del rail, el atajo `Ctrl+,`/
  `Cmd+,`, Settings dentro del perfil del Bot y el pie `rail-settings` del
  layout clásico); la topbar del chat de Bot quita los pills de modelo y effort
  (siguen en el composer) y con ellos los anchors/pickers obsoletos.
- **Tarjetas de delegación Bot→Bot** (`monos/cards.rs`, `transcript.rs`,
  `monos/tests.rs`): separación vertical consistente antes y después de
  mensajes y entre tarjetas contiguas (sin dobles márgenes), rediseño con
  avatares Bloub, chip de estado (`✓ Replied`), cuerpo citado con
  `Show more`/`Show less`, tiempo relativo y acción `Open <Bot> ›`, tonos AA en
  claro/oscuro; entrada con fade/slide/elevación y transición de estado que
  respetan `reduce_motion`, conservan su reloj por id de tarjeta y no se
  re-animan en repintados ni parches de streaming.

### Corregido

- **Hábitos de Bots bajo sus permisos efectivos**
  (`crates/native-code-gpui/src/monos/scheduler.rs`, `monos/tests.rs`,
  `docs/BOTS.md`): los runs de hábito ya no fuerzan `FullAccess`; heredan los
  permisos y el modelo del chat del Bot (o su configuración persistida si el
  chat aún no está cargado), igual que los heartbeats y el trabajo normal del
  Bot. Tests de regresión para todos los modos y para un Bot restringido con
  el chat cerrado.

## [0.4.0] - 2026-12-22

### Añadido

- **Evolución visual estilo Dot para Bots, chat y rail** (`crates/native-code-gpui/src/theme.rs`,
  `atmosphere.rs`, `markdown.rs`, `transcript.rs`,
  `transcript/activity_panel.rs`, `conversation.rs`, `conversation/mono.rs`,
  `send_morph.rs`, `input.rs`, `monos/{mod,avatar,panels,profile,floating,dashboard,categories,tests}.rs`,
  `shell/{icon_rail,sidebar_list,layout,session_groups}.rs`, `shell.rs`,
  `workspace.rs`):
  - Superficies planas (`chat_surface`, `sidebar_surface`), sidebar Focused de
    300 px por defecto y rail de iconos de 52 px con anillos de uso local
    (hoy/semana/mes desde el usage ledger), engranaje de Settings y avatar
    vivo al pie; se conservan todos los destinos reales existentes.
  - Cabecera con buscador en píldora, filtro, botón New y pestañas All/Unread
    con subrayado fino; cabecera Bots con contador, tarjeta hero de 112 px
    para el Bot fijado (avatar 64 px, nombre y rol), cabeceras de sección con
    carpeta y filas densas de 56 px (avatar 38 px, rol truncado, fecha corta
    como «20 dic» y preview del último mensaje).
  - Chat con topbar minimalista (identidad del Bot + nuevo hilo, modelo,
    effort, pin y toggle de panel), columna centrada y fondo plano; línea meta
    por turno (`N pasos · Memory: N saved/forgotten · duración`) clicable para
    desplegar la actividad inline; separador **NEW** antes de la primera
    respuesta no leída; burbuja del asistente grafito y burbuja del usuario con
    el color de identidad del Bot (oscurecido para contraste AA; en hilos
    normales mantiene el acento del tema); markdown 15 px/1.5 y composer en
    píldora con «+», emoji, botón circular blanco de envío y toolbar de modelo/
    effort/access/tools/Environment/medidor de contexto conservada.
  - Avatares Bloub vivos en tarjeta hero, filas del sidebar, topbar, composer,
    rail, perfil y dock: mapeo determinista estado→animación (`idle`,
    `thinking/working`, `waiting`, `blocked`, `error`, `done`, `unread`),
    mirada limitada y suavizada siguiendo el cursor (`gaze_offset`,
    `smooth_gaze`), reacción hover, transiciones con easing, anillo pulsante en
    trabajo/no leídos y pausa con `reduce_motion`; el reloj compartido solo
    corre con la ventana activa y el avatar visible.
  - Tests nuevos/actualizados para hero card, fila de Bot (rol/fecha/preview),
    topbar (identidad/modelo/effort/pin/panel), línea meta (pasos + memoria +
    duración y apertura de actividad), separador NEW, color de burbuja por
    identidad, anillos de uso, avatares vivos (mapeo de estados, mirada con
    signo y clamp, suavizado, transiciones, reduce-motion) y geometría/estilos
    que fijaban la estructura anterior.

- **Onboarding de primer arranque** (`crates/native-code-gpui/src/onboarding.rs`,
  `shell/onboarding.rs`, `main.rs`): modal nativo GPUI centrado en tres pasos
  (proveedor/modelo, conectar apps en Marketplace → Apps y crear el primer hilo
  o Bot) que aparece una sola vez. Persiste `onboarding-v1` en el store y no se
  muestra si ya hay uso (estado de UI guardado, preferencias no por defecto,
  hilos con mensajes o Bots). El paso de proveedor/modelo guarda
  `default_provider`/`default_models`, carga modelos bajo demanda y los botones
  abren destinos reales (Settings → Providers, Marketplace, nuevo hilo, nuevo
  Bot); respeta tema oscuro/claro y reduced motion, gestiona foco inicial y
  devuelve el foco al cerrar.
- **Estados vacíos accionables en toda la app** (`primitives.rs`,
  `shell/sidebar_list.rs`, `monos/mod.rs`, `artifacts/viewer.rs`, `email/*`,
  `marketplace/mod.rs`, `search.rs`, `quick_open.rs`, `project_search.rs`,
  `todos/ui.rs`): componente compartido `EmptyState` + `action_button` con
  icono monocromo, copy accionable y CTA reales para hilos, Bots, To-dos,
  Artifacts, Emails, Connectors y búsquedas sin resultados (global, rápida,
  sidebar, proyecto, email y artifacts). Sin botones muertos: cada CTA crea un
  hilo/Bot, limpia filtros, cambia de ámbito, refresca, abre Settings o vuelve
  al chat.
- **Foco y teclado consistentes en modales y overlays**
  (`primitives::focus_ring`, `modal.rs`, `settings/*`, `vault_requests.rs`,
  `monos/profile.rs`, `theme.rs`): anillo de foco visible en ambos temas;
  Settings restaura el foco previo al cerrar y expone nav/controles como tab
  stops; las confirmaciones (`Prompt`) permiten Tab/Shift+Tab entre botones y
  Enter/Espacio activa el enfocado manteniendo Escape/restauración; Vault
  request y el perfil de Bot añaden focos/roles y devuelven el foco al cerrar o
  hacer clic fuera.
- **Tabla de atajos alineada con el keymap real**
  (`settings/pages/keybindings.rs`, `settings/keymap.rs`): se corrige la fila
  obsoleta «App: New Window» por «Tab: New Claude» y se añaden/mapean
  `Find in Files`, `Toggle Layout`, `Toggle Workspace Style`, `Toggle Floating
  Browser` y `Terminal: Split Right`. Ctrl/Cmd+K sigue siendo Search y
  Ctrl/Cmd+Shift+P Command Palette; no se añade alias Ctrl+K porque Search ya
  ocupa ese atajo.
- **Tests deterministas:** onboarding primera vez vs. después (uso previo,
  preferencia marcada y CTA de Marketplace), estado vacío del sidebar con CTA
  de nuevo hilo/limpiar búsqueda, foco de Settings y de confirmaciones con
  Tab/Enter, y listado real de atajos en Settings → Keybindings.
- **Bots: fijados y categorías** (`crates/native-code-core/src/mono.rs`,
  `mono/api.rs`, `store/monos.rs`, `external_bridge.rs`,
  `crates/native-code-gpui/src/monos/categories.rs`, `monos/mod.rs`,
  `monos/panels.rs`, `monos/host.rs`, `monos/external.rs`):
  - `Mono.pinned` y `Mono.category` persistentes junto a categorías ordenadas
    (`Roster.categories`, con nombre y colapso), con migración/normalización
    compatible con rosters existentes (sin `pinned`/`category` o con
    referencias huérfanas).
  - `monos.update`/`monos.create` aceptan `pinned` y `category` (id/nombre o
    `null`), `monos.list`/`monos.read` los exponen y se añaden
    `monos.categories.list/create/rename/delete/reorder` (también disponibles
    como `bots.categories.*` en la API externa/CLI); Leader sigue usando las
    acciones existentes sin cambios de contrato.
  - Sidebar de Bots con sección **Pinned** arriba, cabeceras de categoría
    colapsables con contador (colapso persistido) y **Uncategorized** al final
    cuando existen categorías; menú contextual de Bot con Fijar/Quitar fijado,
    Mover a categoría ▸ (incluida Nueva categoría…), Renombrar/Eliminar
    categoría, perfil, fondo, archivar/restaurar y eliminar. Pin visible,
    acciones al hover, navegación por teclado (`Enter`/`Space`/`P`/`F10`) y
    menú de categoría con renombrar/reordenar/eliminar.
- **Sidebar de Bots pulido y destino Projects & threads**
  (`crates/native-code-gpui/src/monos/mod.rs`,
  `preview_text.rs`, `projects_threads.rs`, `shell/app_views.rs`,
  `shell/icon_rail.rs`, `shell/sidebar_list.rs`, `shell/project_rail.rs`,
  `shell/title_tabs.rs`, `shell/quick_open.rs`, `app_menu.rs`,
  `settings/keymap.rs`, `workspace.rs`):
  - La columna Focused queda centrada en Bots: avatar Bloub de 38 px, nombre
    semibold, segunda línea con rol/categoría/snippet limpio de la última
    conversación (markdown crudo recortado por `preview_text::plain_preview`,
    truncado con elipsis), hora/fecha relativa, punto de trabajo/no leídos,
    pin visible y acciones de pin/opciones al hover; se elimina la sección
    Projects & threads de la columna y los hilos de un Bot siguen abriéndose
    en su chat.
  - Nuevo destino de primer nivel **Projects & threads** (`AppView::Projects`)
    en el rail de iconos (tooltip y atajo `Ctrl/Cmd+Shift+T`), menú View,
    command palette, navegación clásica y rail compacto: búsqueda, filtros
    Todos/En marcha/Con cambios/Archivados, tarjetas por proyecto con contador
    e hilos con estado, modelo/harness, rama/worktree, última actividad y
    snippet; abrir hilo, nuevo hilo en el proyecto, menú de proyecto y
    proyectos colapsables persistidos. Rejilla de dos columnas que pasa a una
    en ventanas estrechas, estados vacíos accionables y accesibilidad por
    teclado.
  - El layout clásico conserva su sidebar de sesiones con Pinned/Folders,
    renombrado en línea, arrastre y Compact view (que ahora también compacta
    las tarjetas clásicas); la paridad móvil no se toca.
- **Tarjeta viva de hilo lanzado** (`crates/native-code-gpui/src/transcript.rs`,
  `monos/cards.rs`, `shell/monos.rs`, `conversation/mono.rs`,
  `crates/native-code-core/src/mono/work.rs`, `mono.rs`):
  - Los recibos de `sessions.start`/`sessions.send` (CLI `native-code app`,
    shell o herramienta MCP `native_code_app`) se convierten en una tarjeta
    rica en el transcript del chat llamante: «<Bot> started a thread», título,
    proyecto, modelo/harness y fila de estado con punto pulsante/spinner y
    tiempo transcurrido mientras está `working`; al terminar muestra tick
    verde y duración; si falla, estado y error. Clic o `Enter`/`Space` abre el
    hilo; en un chat de Bot navega a su vista de sesión y en el shell abre la
    sesión lanzada.
  - El estado se deriva de la sesión viva y de los metadatos persistidos del
    lanzamiento (`started_at`/`completed_at`/`failed`/`error`) y se refresca
    con los eventos de sesión, deduplicando actualizaciones idénticas y
    recargando resúmenes ocultos al abrir el chat para sobrevivir reinicios.
    Respeta reduced-motion (sin pulsación animada, manteniendo el contador),
    ambos temas monocromos y accesibilidad.
- **Tests y documentación**: tests deterministas nuevos/actualizados en core
  (`mono::tests`, `mono::api`, `mono::work`, `external_bridge`) y GPUI
  (`monos::tests`, `transcript`, `shell::projects_view_tests`,
  `shell::icon_rail_tests`, `shell::session_groups`, `shell::sidebar_list`,
  `shell::tests`); docs `ARCHITECTURE.md`, `VERIFICATION.md` y `CHANGELOG.md`.

### Cambiado

- **CLI y arranque** (`crates/native-code-gpui/src/cli.rs`, `main.rs`): el
  despacho de subcomandos de bridges/MCP (`visual`, `artifact`, `app`,
  `browser`, `sandbox`, `computer`, `vault`, `email`, `connectors`, `mcp` y sus
  variantes `-mcp`) sale de `main.rs` a `cli::run_bridge`, con una tabla única
  de comandos y helpers de salida (`text_client`/`json_client`) que eliminan
  ~250 líneas duplicadas. El análisis de flags de escritorio
  (`cli::parse_launch_args`) devuelve error y sale con código 2 si falta la ruta
  de `--cwd`, `--native-code-db` o `--legacy-db`. El arranque lee
  `Store::sessions()` una sola vez antes de restaurar el workspace (solo lo
  refresca tras sembrar fixtures) en lugar de repetir la consulta para
  recuperar proyecto/cwd.
- **Almacén** (`crates/native-code-core/src/store.rs`,
  `store/session_metadata.rs`, `store/shared.rs`, `store/shared/blocks.rs`,
  `capabilities.rs`): `Store::session_provider_matches` resuelve la
  comprobación de proveedor de una sesión con una consulta puntual (el runtime
  y la persistencia de contexto ya no cargan todas las sesiones/remotas);
  `session_sidebar_metadata` deriva `worktrees` de `mobile_session_metadata`
  (un único recorrido de sesiones+ajustes); `blocks::merge` proyecta cada bloque
  una sola vez y mueve sin clonar el historial no afectado; y
  `Store::session_capabilities_many` lee todos los overrides de un prefijo en
  una sola pasada para que Settings → Computer Use no haga dos consultas y una
  carga de roster por cada una de hasta 50 filas.
- **Transcript y Markdown GPUI** (`transcript.rs`,
  `transcript/activity_panel.rs`, `transcript/history.rs`, `markdown.rs`,
  `markdown_model.rs`): `TranscriptView` cachea `latest_visuals` y solo lo
  recalcula cuando un parche toca filas `visual`; `rebuild_rows` reindexa solo
  los mensajes reconstruidos (`index_messages_from`), omite los escaneos de
  paneles de actividad en chats normales y limita la búsqueda de tools `Agent`
  al turno actual; `mend_stream`/`mend_prose` devuelven `Cow` (sin asignar
  cuando no hay reparación, con escaneo ASCII rápido) y `split_runs`/`word_count`
  evitan dobles pasadas y conteo Unicode innecesario en texto ASCII.
- **Settings** (`shell/settings.rs`): `sync_settings` pasa las preferencias por
  referencia (sin clonar los mapas JSON en cada frame) y `capability_threads`
  resuelve overrides y roster una vez por refresco.
- **Probes de rendimiento acotados**: `store::perf_probes` y
  `transcript::perf_probes` (`--nocapture`) miden consultas de arranque,
  guardado/lectura de sesiones de escritorio, overrides de capacidades,
  parseo/streaming Markdown, visuales y parches del transcript; los números
  antes/después están en `docs/VERIFICATION.md`.

### Corregido

- El arranque de escritorio informa y sale con código 2 cuando falta el
  argumento de `--cwd`, `--native-code-db` o `--legacy-db`, en lugar de entrar
  en pánico con `expect`; un error al leer las sesiones guardadas se comunica
  por stderr con código 1.
- El foco vuelve al control anterior al cerrar Settings, confirmaciones o el
  perfil de Bot; Escape en el perfil de Bot y en overlays deja de perder el
  foco en un control desaparecido.
- `modal::disabled` saca los botones deshabilitados del orden de tabulación.

## [0.3.0] - 2026-12-21

### Añadido

- **Marketplace en el rail de iconos** (`crates/native-code-gpui/src/marketplace/`,
  `shell/icon_rail.rs`, `shell/project_rail.rs`, `shell/app_views.rs`,
  `shell/title_tabs.rs`, `workspace.rs`, `assets/marketplace.svg`):
  - Nuevo destino de primer nivel `AppView::Marketplace` con icono de tienda
    propio, tooltip, estado activo monocromo e insignias coherentes con el
    resto de herramientas; visible en el rail primario del layout Focused, en
    la navegación del sidebar clásico y en el rail compacto colapsado.
  - Pestaña de workspace en el layout Focused, atajo `Ctrl/Cmd+Shift+M`, entrada
    en el menú View y en el command palette (`Open marketplace`).
  - Página **Marketplace** con sección **Apps** (estructura lista para futuras
    secciones de Plantillas de Bots y Skills, sin stubs): cabecera propia con
    contador de apps conectadas, catálogo actual de 34 apps con búsqueda en
    vivo, chips/secciones por categoría, vista previa y See all, rejilla 2→1
    columnas con logos/monogramas, CTA Connect/Connected, popover por app con
    Test/Disconnect y selector Auto/Direct MCP/Composio, skeleton, vacío,
    error con reintento, busy/error por tarjeta y accesibilidad con
    Enter/Espacio, roles, aria y reduced motion.
  - La API key de Composio y su gestión (guardar en el Vault, probar, olvidar)
    más la detección directa viven en el disclosure **Connection settings** de
    la cabecera de Apps; **Add custom** sigue enlazando a Settings → MCP.
  - Settings → Connectors se retira de la navegación: la capacidad global
    **Connector tools** y el enlace **Open Marketplace** quedan en Settings →
    Computer Use junto a los overrides por hilo y Bot.
- **Simplificación visual de Settings** (`settings/widgets.rs`,
  `settings/mod.rs`, `settings/model.rs`, `settings/pages/*`):
  - Cabecera de página compacta con caption de una línea, grupos con tarjeta y
    cabecera corta, filas más densas y navegación más sobria; los subtítulos
    largos de sección se sustituyen por captions breves.
  - Nueva primitiva `disclosure` con `aria-expanded` y estado colapsado por
    defecto: **Advanced** agrupa opciones secundarias/experimentales o
    destructivas en General (dock, bandeja, terminal), Chat (revelado,
    grupos de tools, actividad de Bot, avatar, sesión vacía), Appearance
    (sliders de color y theme file), Computer Use (diagnóstico del motor y
    requisitos), Bots (rail, archivados), Providers (idle agents, hooks,
    entrypoint experimental), Vault (generador, backup, passphrase).
  - Se acortan textos de ayuda y notas en todas las páginas restantes
    (Connections, Mobile, Sandbox, MCP, Skills, Keybindings, Archive,
    Worktrees, Inbox), conservando avisos de seguridad/destructivos breves y
    todos los controles persistidos, sin stubs.
  - Tests GPUI actualizados y nuevos: Marketplace (catálogo, panel de
    conexión, acciones, estados y rejilla), rail/atajo/sidebar clásico/rail
    compacto, enlace Settings → Marketplace, disclosures de General,
    Appearance y Bots, capacidad Connectors en Computer Use y ausencia de
    Connectors en la navegación; docs `ARCHITECTURE`, `CONNECTORS`,
    `CHANGELOG` y `VERIFICATION`.
- **Uso, cuotas y dashboard local de tokens/coste**
  (`crates/native-code-core/src/usage_ledger/`, `store/usage_ledger.rs`,
  `crates/native-code-gpui/src/usage_footer.rs`, `usage_dashboard.rs`,
  `runtime/persistence.rs`, `docs/USAGE.md`):
  - **Ledger local por turno:** `usage_ledger` en el SQLite sidecar nativo
    (esquema de escritorio intacto), idempotente por `(session_id, turn_key)`,
    con sesión, proyecto, Bot/agente, modelo, harness, día local, tokens
    (input/output/cache read/cache creation), mensajes de usuario/asistente,
    flag `has_token_data` y coste estimado en USD. Se alimenta de los
    `Event::Metrics`/`Event::Model` existentes de Codex, Claude, ACP, OpenCode,
    Pi/Omp (y `Event::Metrics` de los frames ya parseados); los turnos sin
    métricas se excluyen de totales y generan la nota dinámica por proveedor.
    Los Bots y sus sesiones lanzadas se etiquetan por nombre.
  - **Precios documentados y configurables:** tabla USD/MTok por modelo con
    fuentes oficiales (Anthropic, OpenAI, xAI, OpenCode Go, Gemini 4 Argon,
    consultadas el 2026-12-20), tarifas estándar de contexto corto y
    `cost_usd = None` si el modelo o una categoría usada no tiene precio
    conocido. Override JSON validado en el ajuste `usage-pricing`
    (`Store::save_usage_pricing_override`) con patch por modelo.
  - **Popover de cuotas rediseñado:** cabecera con logo/nombre del proveedor,
    refrescar y botón de dashboard; filas grandes `Session`/`Daily`/`Weekly`/
    `Monthly` con porcentaje **restante**, barra y `Resets in` humanizado
    (`19 min`, `1 h 37 min`, `30 d 2 h`); estados de carga, conectado, sin
    conexión con explicación y CTA (conectar CLI/refrescar), error con
    reintento; chip con `Connect <proveedor>` en vez de `not connected` seco;
    se conservan cambio de cuenta, resets de Codex, saldo extra y sugerencias.
  - **Dashboard de uso:** modal global accesible desde el botón de gráfico
    (Escape/cierre, foco devuelto), rango Today/7d/30d, coste diario estimado
    con gráfico de barras, totales (tokens sin/con lecturas de caché, tasa de
    aciertos, cache read, cache creation, input sin caché, output, mensajes de
    usuario/asistente), desglose ordenable por Model/Agent/Day/Harness con
    Coste/Proporción/Tokens/Tasa de caché, vacío «No token data yet» y notas
    dinámicas de proveedores sin datos y modelos sin precio.
  - **Tests y docs:** parsing/coste/agregación/idempotencia en core, captura
    por turno en persistencia, formato restante/countdown y render GPUI de
    popover/dashboard; [`docs/USAGE.md`](docs/USAGE.md),
    [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md), `docs/VERIFICATION.md` y
    este changelog.

- **Bots sin proyectos con workspace propio y delegación visible entre Bots**
  (`crates/native-code-core/src/mono.rs`, `mono/delegation.rs`,
  `crates/native-code-gpui/src/monos/delegation.rs`, `monos/host.rs`,
  `monos/cards.rs`, `monos/profile.rs`, `monos/panels.rs`):
  - **Workspace propio por Bot:** todo Bot nuevo nace sin proyectos asignados
    (`apply_mono_fields` ya no hereda los del llamante; la UI de creación del
    rail, sidebar y panel flotante tampoco preasigna el proyecto activo) y usa
    `<datos>/monos/<id>/workspace`, creado on-demand, como cwd de sus chats
    nuevos y proyecto por defecto de `sessions.start/list`, `folders.*`,
    `worktrees.*` y el bridge/app (`Mono::project(None)`, `works_on`,
    `ensure_workspace`). Los chats existentes conservan su cwd. El perfil
    muestra la ruta del workspace con copiar/abrir y el prompt del Bot explica
    su workspace; la cabecera del chat pinta un chip de estado.
  - **Delegación Bot→Bot:** nueva acción `monos.send {id|name, text,
    threadId?}` (resuelve por id o nombre único sin distinguir mayúsculas,
    rechaza el propio Bot y archivados, encola en el outbox con atribución y es
    idempotente). `Message`/`Mono` incorporan metadatos persistentes
    (`MessageDelegation` y libreta `Mono.delegations` con estado
    `sent`/`working`/`replied`/`failed`, texto, respuesta y timestamps).
    Tarjetas premium `delegation`/`delegation-reply` en el transcript con
    avatares Bloub, chip de estado y apertura del chat del otro Bot: el
    destinatario ve «Leader - NativeCode → Correo» y el remitente «Leader -
    NativeCode sent to Correo»; la respuesta se enruta de vuelta («Correo
    replied to Leader - NativeCode») y despierta al remitente con un mensaje
    interno. Las respuestas automáticas no se re-delegan y las cadenas están
    acotadas a 4 saltos (`MAX_DELEGATION_HOPS`), con reconciliación de tarjetas
    y guarda de reentrada en `dispatch`.
  - **Docs y tests:** `docs/BOTS.md`, `docs/ARCHITECTURE.md`,
    `docs/VERIFICATION.md`; tests core de workspace/delegación y tests GPUI de
    creación UI, atribución, render de tarjetas, apertura del otro Bot,
    perfil/workspace, enrutado de respuesta, límite de saltos, anti-bucle,
    idempotencia y persistencia.

- **Conectores nativos (apps conectadas)** (`crates/native-code-core/src/connectors/`,
  `connectors_bridge.rs`, `crates/native-code-gpui/src/settings/pages/connectors.rs`):
  - **Catálogo y backends:** apps como GitHub, Google Workspace (Gmail,
    Calendar, Drive, Docs, Sheets), Slack, Notion, Linear, Jira, Microsoft 365,
    Discord, Figma, Dropbox, Stripe, Trello, Asana, HubSpot, Salesforce, Zoom,
    etc. Composio REST v3.1 como agregador por defecto (toolkits, connected
    accounts, Connect Link OAuth por sesión de tool-router, búsqueda y
    ejecución de tools) con capa HTTP aislada y mockeable; MCP directo para
    GitHub (servidor oficial remoto con `gh auth token`/token de entorno) y
    Google Workspace (`workspace-mcp` con cliente OAuth de Google Cloud y
    detección de ADC/`gcloud`), con fallback automático a Composio.
  - **Vault y Settings → Connectors:** API key de Composio guardada en el Vault
    cifrado (entrada `Composio API key`, nunca mostrada en claro ni escrita en
    logs/config); página nueva con interruptor global, panel de detección
    directa, buscador/filtro por categoría, tarjetas de apps con estado
    (Connected via Composio / Connected (MCP direct) / Not connected), elección
    de backend Auto/Direct MCP/Composio y acciones Conectar/Desconectar/Probar.
  - **Agentes (hilos y Bots):** capability `Connectors` opt-in con overrides
    por hilo y Bot; bridge MCP `native_code_connectors` (`connectors-mcp`) +
    CLI `native-code connectors ...` + guía `connectors docs` con
    `connectors_list/search/execute/connect/test/set_backend`; búsqueda acotada
    (8 por defecto, máximo 20), confirmación obligatoria para acciones de
    escritura/envío/borrado, contenido de apps tratado como no confiable y
    redacción de secretos. Inyección por turno de los servidores MCP directos en
    Claude, Codex y ACP, y `cli_hint` en transportes sin MCP por turno.
  - **Docs y tests:** [`docs/CONNECTORS.md`](docs/CONNECTORS.md) con fuentes y
    límites; tests unitarios/mocks de catálogo, detección directa con binarios
    y entorno falsos, cliente Composio (mocks + loopback), servicio/Vault,
    bridge/inyección y UI de Settings; ARCHITECTURE y VERIFICATION actualizados.
- **Actividad de los Bots inline en el chat y preferencia para ocultarla**
  (`transcript/activity_panel.rs`, `transcript.rs`, `monos/mod.rs`,
  `monos/panels.rs`, `settings/preferences.rs`, `settings/pages/chat.rs`):
  - **Panel por turno:** pulsar el ticker de trabajo o «Show activity» abre y
    cierra una tarjeta de actividad inline al pie de ese turno, sin cambiar el
    sidebar derecho; el estado abierto/cerrado se recuerda por turno y se
    actualiza en vivo mientras el Bot trabaja. Reutiliza las filas existentes
    (`TranscriptView::activity`, `phases.rs`, `tools.rs`, incluido el render de
    tools de conectores) dentro de una lista hija de altura acotada (máx. 280
    px) con scroll propio, sin tocar la virtualización del transcript padre.
  - **Estados y accesibilidad:** cabecera `Activity · N steps` con estado
    general y por paso (running con spinner/shimmer, completed con check,
    failed y cancelled), contador, duración cuando se conoce, detalle
    desplegable, enlaces a ficheros/comandos existentes, foco/teclado
    Enter/Espacio y ARIA (`aria-expanded`, etiquetas), apertura/cierre con
    `Motion`/`Disclosure` respetando `reduce_motion` y paleta monocroma
    claro/oscuro.
  - **Sidebar limpio:** se retiran `OverviewTab::Activity`, `activity_view`, el
    botón `mono-activity`, `overview_previous` y los campos `activity`/
    `activity_turn`; Overview conserva Overview, Sessions, Habits, Documents,
    Changes y Browser, y `TabReveal` sigue siendo el compartido.
  - **Preferencia persistida:** `show_bot_activity` (default `true`, Settings →
    Chat → «Bot activity») se propaga a los chats de Bot; al desactivarla se
    ocultan el botón y el panel inline (el ticker sigue indicando trabajo) y se
    cierran los paneles abiertos. Tests de default, toggle, persistencia,
    apertura/cierre por turno, actualización en vivo, estados y fallback.
- **Tarjetas premium de tools de conectores en el chat**
  (`native-code-core/src/tool/connectors.rs`, `tool/presentation.rs`,
  `native-code-gpui/src/transcript/tools/connector.rs`,
  `transcript/tools/brands.rs`, `activity.rs`):
  - **Resolución en core:** `ToolPresentation.connector` reconoce
    `connectors_execute` (`tool_slug` de Composio por prefijo de toolkit:
    Gmail, Slack, Google Drive/Calendar/Docs/Sheets, Notion, Linear, Jira,
    GitHub, Microsoft 365/Teams, Outlook, Discord, Figma, Dropbox, Stripe...)
    y tools MCP directas (`mcp__github__*`, `github__*`,
    `google_workspace_*`/`mcp__google_workspace__*`), con app/monograma/acento
    y título humano presente/participio por estado (running, completed,
    failed, cancelled). Las apps desconocidas reciben marca neutral derivada
    del prefijo.
  - **Tarjeta en el transcript:** logo existente de la app (tabla propia y
    autocontenida en `transcript/tools/brands.rs`, sin depender de
    `assets/connectors/` ni editar `assets.rs`) o monograma neutral, línea
    `Gmail · Searching mails…` / `Gmail · Searched mails`, spinner/shimmer,
    check/error, duración medida en vivo, detalle colapsable con scroll
    acotado (slug, argumentos y salida resumidos y redactados: nunca JSON
    gigante ni secretos), y resumen de fase `Using/Used Gmail`. Se renderiza
    igual en el chat normal y en el panel inline de actividad.
  - **Tests:** slugs Gmail/Slack/GitHub y MCP directo, los cuatro estados,
    fallback de app desconocida, redacción/límites de argumentos y salida,
    duración, tarjeta y detalle colapsable en el chat y dentro de la
    actividad, y resumen de fase.

### Cambiado

- **Computer Use: Cua Driver actualizado de 0.76.3 a 0.81.1**
  (`crates/native-code-core/src/computer/driver.rs`, `service.rs`, `tools.rs`,
  `tool_spec.rs`, `integration_tests.rs`, docs):
  - **Pin y verificación:** `PINNED_VERSION = "0.81.1"`,
    `RELEASE_TAG = "cua-driver-rs-v0.81.1"` y asset
    `cua-driver-rs-0.81.1-windows-x86_64-binary.zip` (34 385 760 bytes) con
    SHA-256 `32e385fdd8c4ec0af95bb87bf5f1a4552f5d0d98214fb6f6663124b466641471`
    (coincide con `checksums.txt` y `SHA256SUMS`); `cua-driver.exe` extraído
    (36 015 440 bytes, build `feb50f0db820`,
    `git_sha feb50f0db82006a4253d083696acafbe4ed3af5b`) con SHA-256
    `97e38f1f2b24452b6949c0590685e60e3fc27a71fb306e5683abab89a1efd481`
    confirmado por `sha256sum` y por `cua-driver doctor --json`
    (`build.exe_sha256`, `version=0.81.1`, `ok=true`). `MIN_VERSION` sigue en
    `0.76.0`: un 0.76.3 instalado se detecta soportado y con
    `needs_update=true`, y Settings ofrece *Update to 0.81.1* por el mismo
    instalador gestionado (descarga, SHA del ZIP, extracción, SHA del `.exe`,
    reemplazo y doctor).
  - **Contrato revisado 0.76.3 → 0.81.1:** releases intermedias `0.76.6`–
    `0.79.3` revisadas; `--version`, `doctor --json` (`build.{version,exe_sha256,
    git_sha}`, `ok`, `probes[]`) y los `input_schema` de todas las tools legacy
    usadas por Native Code son idénticos. Desde `0.77.0`, `mcp` directo en
    Windows/Linux anuncia la superficie packed (`apps`, `computer`, `browser`,
    `recording`) en `tools/list`, pero los nombres legacy siguen invocables sin
    `--legacy-mcp` (verificado con las tools reales; no se pasa el flag para no
    romper instalaciones 0.76.x). Novedad de salida de 0.81.1: `launch_app`
    añade `app_pid` para apps Store alojadas en `ApplicationFrameHost`;
    `computer_launch` lo muestra y guía a usarlo en `computer_quit`. Fixes de
    0.81.1 disponibles: double-click background cuando `WS_EX_NOACTIVATE`
    mantiene el foreground anterior y pid propio de apps Store alojadas.
  - **Código y tests:** parser de `doctor --json` y decisión de versión
    (`apply_detected_version`) compartidos entre `driver` y `service`; tests
    unitarios de parsing/detección (0.76.3 outdated, 0.81.1 actual, 0.22.2 no
    soportada, doctor con `warn`) y de metadatos/checksums; integración real con
    0.81.1 ampliada a `computer_press_key`, `computer_steps` y
    `computer_verify` en background-only sin robar foco (además de windows,
    snapshot, type, click, modo Bounded y preview), y `app_pid` formateado en
    `computer_launch`. `format_status` usa `PINNED_VERSION` en vez de texto
    fijo.
  - **Docs:** `docs/COMPUTER_USE.md`, `docs/VERIFICATION.md`,
    `docs/ARCHITECTURE.md`, `docs/ATTRIBUTION.md`, `docs/LIMITATIONS.md` y los
    cuatro README actualizados; se documenta que en arranques en frío lentos de
    apps Store empaquetadas la activación puede adelantarse a la restauración
    best-effort de foco (observado igual en 0.76.3 y 0.81.1), mientras las
    acciones background posteriores no roban foco.
- **Settings más compacto y sin la página Connectors**
  (`settings/pages/connectors.rs` → `marketplace/mod.rs`,
  `settings/widgets.rs`, `settings/model.rs`): las tarjetas, filas y cabeceras
  de Settings reducen relleno y texto; el catálogo de conectores y la gestión
  de la clave de Composio se mueven a Marketplace → Apps y Settings conserva
  únicamente la capacidad global (`Connector tools`) con enlace a Marketplace
  y los overrides por hilo/Bot.
- **Revamp visual y UX de Settings → Connectors**
  (`crates/native-code-gpui/src/settings/pages/connectors.rs`,
  `settings/widgets.rs`, `settings/mod.rs`, `assets/connectors/*.svg`,
  `assets.rs`):
  - Cabecera hero con título y subtítulo; barra de búsqueda ancha y redondeada
    con lupa y filtrado en vivo por nombre/descripción/categoría; botón sutil
    **Add custom** que enlaza a Settings → MCP.
  - Catálogo agrupado por categorías con chips, contador real por sección y
    enlace **See all ›**; vista previa de 4 tarjetas por categoría, estado vacío
    limpio por búsqueda/filtro y rejilla flexible de 2 columnas en ancho / 1 en
    estrecho (medida con sonda de layout).
  - Tarjetas ricas con logos de marca vectoriales embebidos para las 34 apps
    del catálogo (fallback a monograma neutro con la inicial para apps
    futuras/desconocidas), nombre en negrita, descripción truncada y CTA
    redondeado **+ Connect** o pastilla verde **✓ Connected** con cuenta/backend.
    Las acciones por app (Test, Disconnect/Disconnect Composio y backend
    Auto/Direct MCP/Composio) viven en un popover anclado sin abarrotar la
    tarjeta; estados busy con spinner/disabled, error por tarjeta, skeleton de
    carga inicial, error de snapshot con reintento y foco/teclado accesible
    (Enter/Espacio, roles, aria, tooltips y reduced motion).
  - Composio: botón **Forget key** (borra la entrada del Vault y la referencia
    local sin red, `ConnectorsService::forget_composio_key`), insignia
    Validated / Validated · N toolkits tras Probar y acceso directo a Vault
    desde el aviso; explicación breve de los modos Auto / Direct MCP / Composio
    en detección directa.
- **Docs de conectores:** nota práctica en [`docs/CONNECTORS.md`](docs/CONNECTORS.md)
  para listar Gmail con `GMAIL_FETCH_EMAILS` usando `verbose: false`,
  `include_payload: false` y `max_results` pequeño (5–10), porque la respuesta
  por defecto supera el límite de 64 KiB del bridge y se trunca (verificado en
  smoke test real).

### Corregido

- **Imágenes adjuntas que no llegaban a los modelos/proveedores**
  (`crates/native-code-core/src/composer.rs`, `provider/attachments.rs`,
  `provider/opencode/client.rs`, `agent.rs`,
  `crates/native-code-gpui/src/runtime.rs`, `conversation.rs`,
  `conversation/mono.rs`, `shell/app_commands.rs`, `shell/external_commands.rs`):
  - **Causa raíz:** `composer::image_mime` solo reconocía `png/jpg/gif/webp`.
    En Windows el portapapeles entrega los recortes/capturas como DIB (`CF_DIB`
    → `.bmp`), y macOS/Linux pueden entregar TIFF/ICO; `prepare_prompt` los
    trataba como archivos binarios (solo texto `Attached file: <ruta>`) y todos
    los transportes filtraban `image_mime(...).is_some()`, así que el bloque
    nativo de imagen nunca se enviaba. Ahora BMP/TIFF/ICO se detectan y se
    decodifican a PNG (mime `image/png`, base64 sin prefijo `data:`) para
    Claude, ACP (Cursor/Grok/Mistral Vibe/Hermes/Devin/Antigravity/fx), Pi/omp
    y OpenCode (data URL solo para formatos convertidos); Codex recibe un PNG
    cacheado por hash en `localImage`. Los formatos nativos siguen pasando sin
    recodificar. Límite de 20 MB y 20 adjuntos validado antes de codificar, y
    el texto `Attached file:` acompaña al bloque nativo sin sustituirlo.
  - **Rutas y persistencia:** follow-up/steer y reintentos conservan los
    adjuntos del mensaje (`decision::Steer`, rechazo de `turn/steer`, fallback
    de reanudación de Codex); el pool `parked` sigue reutilizando el proceso
    con la nueva petición (cada turno con sus propias imágenes); un handoff de
    proveedor que falla antes de `Ready` conserva los adjuntos en
    `Handoff.attachments` y los reenvía con el siguiente turno aceptado; los
    chats de Bot (`mono_dispatch`) envían sus imágenes sin quedarse con
    adjuntos borrador del composer ni dejar adjuntos obsoletos en
    `settings.attachments`; `sessions.send`/`sessions.draft` limpian adjuntos
    heredados; el quick composer instala sus adjuntos ya validados de forma
    síncrona para no perder el primer envío.
  - **Tests:** frames mock reales (Codex/Claude/ACP/Pi/omp + OpenCode parts)
    con BMP, steer/reintento Codex, fallback de resume, reutilización de
    proceso parked en subproceso aislado, chat de Bot y handoff fallido,
    adjuntos del quick composer y del composer de Bot.

- **Navegador integrado bloqueado por un Edge headless huérfano**
  (`native-code-core/src/browser/launch.rs`): tras un cierre abrupto de la app o
  de los tests, el motor headless quedaba vivo reteniendo el perfil aislado y
  los siguientes arranques fallaban con `Edge exited during startup` (código 21
  / perfil bloqueado). Ahora el lanzamiento escribe `browser.pid`, asigna el
  proceso a un Job Object de Windows con `KILL_ON_JOB_CLOSE` (el motor muere al
  morir la app), y al arrancar o tras un fallo reclama el perfil matando solo
  los procesos cuya línea de comandos usa exactamente `--user-data-dir=<perfil>`
  antes de reintentar. Mensaje de error explícito cuando el perfil está
  bloqueado. Tests nuevos para el escaneo de procesos, `browser.pid` y
  recuperación real de un motor huérfano.

## [0.2.0] - 2026-12-20

### Añadido

- **F5 — instalador NSIS propio, feed firmado y auto-update nativo**
  (`scripts/release-native.mjs`, `native-update-lib.mjs`, `version.mjs`,
  `update-key.mjs`, `native-installer.nsi`, `native-code-core/src/app_update`,
  `notifications/updater.rs`):
  - **Versión única y metadatos:** `package.json` es la fuente de versión
    (`0.2.0` como próxima); `npm run version:set -- X.Y.Z` sincroniza Cargo y
    `Cargo.lock`, `npm run version:check` (incluido en `check-repo`) rechaza
    derivas y `build.rs` incrusta versión, `VERSIONINFO` (producto,
    descripción, versión, copyright) e icono en el `.exe` de Windows.
  - **Instalador NSIS por usuario:** `NativeCode_<versión>_x64-setup.exe` en
    `%LOCALAPPDATA%\Programs\Native Code` sin administrador, accesos directos en
    menú Inicio y escritorio, desinstalador y registro de versión; conserva los
    datos del usuario al desinstalar salvo `/DELETEUSERDATA=1` o confirmación
    interactiva; actualización con rollback y relanzamiento; firma Authenticode
    opcional con `signtool` y variables `NATIVE_CODE_AUTHENTICODE_*` (builds
    locales sin firma).
  - **Feed y firma propios:** `latest.json` versionado (`schema: 1`) con
    versión, notas, URL HTTPS, tamaño, SHA-256 y firma del instalador, más firma
    Ed25519/Minisign prehashed sobre el JSON canónico del feed. Clave pública
    incrustada al compilar con `NATIVE_CODE_UPDATER_PUBKEY` (endpoint por
    defecto `releases/latest/download/latest.json`, sobrescribible con
    `NATIVE_CODE_UPDATER_ENDPOINT`); clave privada fuera del repositorio
    (`npm run update:keygen`). Se rechazan feed, firma, hash, tamaño o paquete
    manipulados, y el formato/claves heredados de Tauri.
  - **Updater:** comprueba al arrancar, cada 4 h y bajo demanda; estado en
    Ajustes (comprobando, al día, versión disponible, descarga con porcentaje,
    instalación o error) y aviso discreto en el pie de la barra lateral; descarga
    y verificación en segundo plano, instalación silenciosa con `/UPDATEPID` y
    aviso «Updated to X» una sola vez. Se conserva el parser de `CHANGELOG.md`
    para «What's new» y las notas guardadas del feed.
  - **Release local:** `npm run release -- --dry-run` compila release, empaqueta,
    firma (o usa clave efímera en seco), genera `SHA256SUMS.txt`, `latest.json`
    y `RELEASE_NOTES.md`, y verifica con el ejemplo Rust
    `verify_native_update`; `npm run release` publica con `gh release create`
    sin workflows.
  - **Docs y tests:** [`docs/RELEASES.md`](docs/RELEASES.md), INSTALL,
    DEVELOPMENT, ARCHITECTURE y LIMITATIONS actualizados; tests Rust de
    feed/firma/hash/versionado/parser de CHANGELOG/estados del updater y tests
    Node de versiones, firma, canonicalización, checksums, plantilla NSIS y
    Authenticode.
- **Bots: conversación de primera clase y perfil** (`nc/native-3158682883181696-…`):
  - **El chat del Bot es una conversación real**: al abrir un Bot desde el
    dock, el rail, el popup flotante o la tarjeta del sidebar se aterriza en su
    conversación del workspace (`Monos::open` oculta antes el panel flotante
    si lo hubiera), con historial completo tras reiniciar (test
    `the_bots_history_is_complete_after_a_restart`) y un estado de carga/error
    que nunca deja el panel en blanco (`Monos::chat_pending`: avatar + nombre,
    skeletons mientras carga y «Try again» si falla).
  - **Enviar desde el dock aterriza en el chat**: `Shell::dock_send_bot`
    encola el mensaje y llama a `dock_land_bot` (trae la ventana al frente,
    abre la conversación del Bot y refresca el chrome) para ver el mensaje y
    su respuesta en streaming; ya no abre el panel flotante sin foco.
  - **Un Bot nunca cuenta como «1 thread working»**: nuevo `Monos::owns_session`
    (chat propio, runs de hábitos y sesiones lanzadas) usado por
    `Shell::live_agents`; el trabajo del Bot se lee en su estado
    (`bot_state`: Thinking/Working/Waiting) en el dock y la tarjeta.
  - **Perfil del Bot** (`monos/profile.rs`, popover `mono-profile`): avatar
    Bloub grande con punto de estado, nombre editable en vivo, rol editable,
    proyectos asignados (con quitar), modelo y harness, memoria, actividad
    reciente y acciones (abrir ajustes del Bot, archivar); se abre desde la
    barra superior del chat (`mono-profile-button`) o el menú de la tarjeta,
    se cierra con `Escape` y se aplica al roster al momento.
  - **Rol del Bot** (`Mono.role`, `MAX_ROLE_CHARS = 120`): campo opcional en
    `monos.create`/`monos.update` (CLI/app), en el perfil y en la vista
    `mono_view`; se muestra bajo el nombre en la cabecera del chat, en la
    tarjeta del rail y en el saludo del chat vacío.
  - **Chat vacío con sugerencias**: chips (`mono-greeting-suggestion-…`)
    generados a partir de los proyectos del Bot (`greeting_suggestions`) que
    rellenan el composer y le dan foco al pulsarlos.
  - Tests: `monos::` 8 nuevos (aterrizaje desde flotante, dock send en la
    conversación, `owns_session`, perfil y edición de nombre/rol, historial
    tras reinicio), `conversation::mono` sugerencias, core `mono::` validación
    de `role` y `api`.
- **GenUI nativa en el chat** (`nc/native-4601147708568017-…`): catálogo
  ampliado de componentes interactivos para los visuales de los agentes
  (secciones y grupos plegables, Markdown acotado, tabla ordenable y
  filtrable, gráfico `stacked-bar`, `scatter`, `sparkline`, timeline, diagrama
  de flujo, mockups de app/navegador/móvil/terminal, `diff`, imágenes
  `data:` embebidas, checkbox, radio y `visual.send`); herramientas
  `visual_update` y `visual_remove` con tombstones (solo se dibuja la
  publicación más reciente de cada id); el estado de los controles se recuerda
  por conversación y se reproduce al recargar el transcript; `visual.send`
  envía texto al chat como mensaje de seguimiento tras confirmación.
- **UI/UX OpenBot — fase P4: rediseño del DOCK SUPERIOR** (`nc/native-6326066588187784-…`):
  - **Escala y jerarquía OpenBot** (`shell/top_dock.rs`): ancho máximo 740 px
    (antes 640), radio de tarjeta 28 (antes 20), cabecera de 56 px, filas de
    hilo de 60 px (antes 42) y píldora de 460×56 totalmente redondeada (antes
    420×46). Elevación en capas (sombra ambiental amplia + contacto + hairline)
    sobre la placa translúcida; tipografía más clara (titulares 14.5–15 px
    semibold, secundario 12 px, chip de tiempo con números tabulares).
  - **Cabecera limpia**: marca con punto live + titular en lenguaje natural
    (`2 threads · 1 Bot working`) y segunda línea quieta (`dock_subline`:
    `3 Bots · 1 new reply`); se retiran los chips LIVE y de no leídos (el
    estado se lee en el texto y en los badges de los avatares).
  - **Hilos como tarjetas táctiles**: tile de proyecto de 34 px, punto de
    estado en la segunda línea (`dock_working_dot`: pulso suave sobre el reloj
    `pulse`, fijo bajo `reduce_motion`; ámbar fijo cuando necesita aprobación)
    y acciones circulares de 28 px (parar/popup/abrir) que se iluminan al hover
    de la fila con `group_hover` por hilo.
  - **Bots protagonistas**: chips de 46 px con avatares Bloub de 36 px (antes
    26), anillo de selección de 2 px, badge de no leídos y nombre a 11.5 px;
    la píldora colapsada muestra hasta 4 mascotas de 34 px.
  - **Composer tipo píldora OpenBot**: radio 22, fila `TO` con avatar de 30 px,
    campo de 46 px (texto 14.5 px) y botón circular de 38 px que es **enviar**
    (acento con texto) o **stop** mientras el Bot genera (`working`/`thinking`)
    mediante el nuevo `Shell::dock_stop_bot`.
  - **Comportamiento intacto**: hot zone de 12 px, auto-hide con gracia de
    350 ms, siempre-encima sin robar foco, parar hilo, popup de hilo, abrir en
    app, chat de Bot, multi-instancia, bandeja y ajustes del dock.
  - Tests: `top_dock` 8/8 (nuevos: subline de cabecera, coherencia de métricas
    OpenBot y stop del Bot desde el composer); `cargo fmt --check`,
    `cargo check --all-targets` y Clippy `-D warnings` en verde (ver
    `docs/VERIFICATION.md`).
- **UI/UX OpenBot-grade — fase P4: los Bots como protagonistas del sidebar**
  (`nc/native-5163387381740477-…`), por feedback directo del usuario tras ver
  los avatares Bloub de P3 («se ven muy pequeños; debería ser más OpenBot»,
  referencia openbot.run):
  - **Tarjetas de Bot en el sidebar unificado** (`Monos::rail_card` en
    `monos/mod.rs`): cada Bot pasa de la fila de 32 px con avatar de 16 px a
    una **tarjeta de 60 px con avatar Bloub de 38 px**, nombre en negrita
    (14 px, tinta alta) sobre una **línea de contexto atenuada** (12 px) que
    responde «¿qué hace este Bot?» — estado (`Thinking…`, `Responding…`,
    `Needs your approval`, `Usage limit reached`), si no la última actividad,
    si no el proyecto, si no `No activity yet` (`Monos::rail_subtitle`) — con
    el **tiempo relativo** a la derecha (`artifacts::relative_time`), la
    **insignia de no leídos con contador** que el hover intercambia por la
    acción de opciones, punto de estado sobre el avatar solo cuando el Bot
    piensa/trabaja/espera, y fila activa con superficie destacada y borde
    sutil. Hover, selección, clic, clic derecho, arrastre para reordenar y
    etiquetas aria se conservan.
  - **Sección «Projects & threads» separada y secundaria**: nuevo encabezado
    colapsable (chevron + contador de proyectos + acciones de añadir proyecto
    y filtro) bajo la lista de Bots; proyectos, hilos, Pinned, Folders, nuevo
    hilo por proyecto y filtros Todos/No leídos siguen funcionando en sección
    propia y compacta. El colapso se persiste en
    `Workspace::sidebar_projects_collapsed` (visible por defecto, junto a
    `sidebar_bots_collapsed`); buscar expande siempre la sección y, con ella
    colapsada, `sidebar_navigation_ids` no ofrece hilos al stepping de
    teclado. Estados vacíos: `No bots yet` / `No bots match` /
    `No threads yet` / `No projects match` / `No unread activity`.
  - **Consistencia**: el rail clásico (layout original) conserva sus filas
    compactas de 32 px/16 px ahora en `Monos::rail_row`, y el modo compacto
    (rail de iconos) sigue intacto; la búsqueda filtra ambas secciones con
    encabezados claros.
  - Tests: nuevas pruebas de geometría de la tarjeta (60 px/38 px, nombre,
    contexto, tiempo, punto de estado), del subtítulo por prioridad, del
    colapso de «Projects & threads» con persistencia y stepping, y del orden
    Bots-arriba; actualizado el test de insignia/hover a la nueva píldora de
    contador. Verificación en `docs/VERIFICATION.md`.

- **UI/UX OpenBot/MausBot-grade — fase P3: mascotas Bloub-grade (plush +
  planas) para los Bots** (`nc/native-6584049995024791-…`):
  - **Port nativo de Bloub** (MIT; Copyright (c) 2026 Jérémy Perret / MeowSora;
    adapta Bloub v0.7.0) sin webview, React ni runtime JS:
    `crates/native-code-core/src/bloub.rs` con las 14 formas planas como
    perfiles radiales de 64 muestras con morphing, 16 expresiones, proyección
    de mirada 3D→2D, estados planos/plush con muestreo de pose, los 6
    personajes plush (nexo, vita, cloe, malu, yoshi, fred) y la rampa de tinte
    gris→color; 38 tests.
  - **Render GPUI nativo** (`monos/avatar.rs`, `monos/bloub_assets.rs`): plush
    con las 6 texturas WebP reales embebidas (768×768, tintadas por color del
    Bot; `image` con feature `webp`), ojos vectoriales en cápsulas, contornos
    SVG generados para las formas planas, insignia de notificación, dots de
    pensamiento, `Z` de dormir y animaciones con el reloj `pulse` respetando
    `reduce_motion`; estados del Bot mapeados a estados Bloub. Los 45 archivos
    WebP de Bloub (3 MB) viven en `crates/native-code-gpui/assets/bloub/` con
    `docs/licenses/LICENSE-BLOUB-MIT`.
  - **Selector y compatibilidad**: `monos/panels.rs` añade filas Bloub con
    vista previa en vivo (personajes, formas y expresiones) sobre el selector
    existente; `project_appearance::resolve_mascot_id` resuelve ids heredados
    y actuales (`invader`, `robot`, `skull`, mascotas existentes, etc.) a una
    forma/personaje Bloub determinista y conserva expresión opcional `~`;
    `Mono::normalize` lo usa. `bot_assets.rs`, `assets/bots/`,
    `scripts/bot-avatars/` y `LICENSE-OPEN-BOT-AVATAR-MIT` se retiraron al
    quedar obsoletos; `check-repo` exige ahora `bloub_assets.rs`,
    `assets/bloub/nexo-body.webp` y `LICENSE-BLOUB-MIT`.
  - Tests: core `bloub` 38/38; GPUI `bloub`/`avatar`/`mono` 144/144; suite
    GPUI completa y Clippy estricto en verde (ver `docs/VERIFICATION.md`).

- **UI/UX OpenBot/MausBot-grade — fase P2: delight visual en el chat**
  (`nc/native-7034006530963525-…`):
  - **Backdrops ambientales procedurales** (`native-code-core/src/backdrop.rs`,
    `crates/native-code-gpui/src/backdrops.rs`): seis variantes monocromas y
    tenues (`None`, `Grain`, `Starfield`, `Halftone`, `Topography`, `Mesh`)
    generadas con PRNG propio y deterministas por seed de sesión. La geometría
    se cuantiza por tamaño y se cachea en un `thread_local` acotado (16
    entradas) para no regenerar por frame; el color sale del tema activo y el
    velo sobre imagen de fondo combina intensidades (`combined_intensity`).
    Contraste AA verificado sobre el píxel más fuerte para texto de cuerpo.
    Se eligen en Settings → Appearance (miniaturas por variante + slider de
    intensidad 0..100) y por hilo desde el menú Thread tools con override
    persistido en la base (`inherit` o una variante concreta); un id guardado
    desconocido no pinta nada.
  - **Escala de texto del chat** (`chat_text_scale`, 90..130 % en pasos de 5):
    afecta solo al transcript/contenido (medidas de prompt, markdown, bloques
    de código y tareas) y se normaliza siempre a un paso válido; control en
    Settings → Appearance y persistencia en preferencias.
  - **Temas JSON exportables/importables** (`native-code-core/src/theme_file.rs`,
    `settings/theme_file.rs`): documento versionado (`format`, `version`) con
    tema, paleta del workspace, acento, tono/saturación/luz, paleta de diff,
    backdrop e intensidad, escala de texto y fondo de chat; validación campo
    a campo con errores legibles y rechazo sin mutar preferencias. Export e
    import desde Settings → Appearance con diálogos nativos; `ThemeBackground`
    describe ruta local, efecto, ámbito, opacidades y velo.
  - **Velo del fondo del chat** (`chat_background_dim`, 0..100): control del
    oscurecido de legibilidad sobre la imagen de fondo existente, editable y
    exportable en el tema.
  - Tests: `backdrop` (6: geometría por variante, cache acotada, compuesto de
    anillos del mesh bajo el alfa base, función del velo, contraste AA) y
    `theme_file` (4: round-trip, reset de fondo, paleta desconocida, rango
    inválido) en core; backdrops/theme/preferencias/menú por hilo (13
    dirigidos) y suite GPUI completa en GPUI. Sin atajos de teclado para la
    escala de texto en esta fase.

- **UI/UX OpenBot/MausBot-grade — fase P1: el chat aplica la fundación P0**
  (`nc/native-3330068428681804-…`): la columna centrada de 832 px
  (`theme::COLUMN`, compartida por transcript y composer), la burbuja de
  usuario a la derecha, la tarjeta continua del asistente, las tarjetas
  multimedia de adjuntos, los bloques de código pulidos, el composer en
  píldora con halo de foco monocromo, el botón de envío circular en reposo,
  el placeholder `Message <Bot>`, la pill de modelo/effort, los estados de
  streaming con `working_dots` en la firma de turno y las fases plegables con
  chevron ya existían; P1 cierra las brechas restantes:
  - **Separadores de día en transcripts clásicos** (`transcript/dates.rs`):
    la píldora de día (antes solo en chats Mono) marca ahora cada día nuevo
    sobre el primer prompt de usuario que lo abre, con espaciado de tokens;
    el selector pasa a `day-separator`. Mono conserva su propio sellado y los
    documentos no llevan insignias.
  - **Chip «N steps» en las cabeceras de fase** (`transcript.rs`): `Body::Phase`
    lleva el conteo de pasos plegados y la cabecera muestra un chip compacto
    junto al resumen, con el chevron y la animación que ya existían; un paso
    solitario no muestra conteo y no hay «Show more» duplicado.
  - **Tarjetas de aprobación MausBot** (`conversation/approvals.rs`): cada
    botón lidera con su keycap (A permitir una vez, S permitir en la sesión,
    D denegar) usando la primitiva `keycap`; la tarjeta toma el teclado solo
    cuando el composer está libre (nunca interrumpe al que escribe) y lo
    devuelve al resolverse; Escape vuelve al composer sin decidir; anillo de
    foco monocromo visible; icono con el token semántico `status_warn`;
    alturas, radios y espaciados de tokens; feedback de presión por
    luminancia (`.active()`).
  - **PRESS_SCALE real en el botón de envío** (`send_morph.rs`): el botón
    mantener encoge su superficie pintada a `tokens::motion::PRESS_SCALE`
    alrededor de su centro con la duración `motion::FAST` y vuelve al soltar;
    la caja de layout no se mueve (sin saltos) y reduced-motion salta sin
    animar. Primera adopción de `PRESS_SCALE`: los divs del fork GPUI no
    tienen transform, así que los botones de div usan luminancia.
  - **Skeletons al cargar historial** (`transcript.rs`): mientras llega una
    página antigua, tres barras `skeleton` respiran en el borde superior de la
    columna (quietas con reduced-motion y sin capturar el puntero).
  - **Pill de Bot en la cabecera de pane** (`shell.rs::split_header`): los
    panes Mono muestran la mascota plush + nombre en una píldora, reutilizando
    `pane_mark` (la misma marca de las pestañas de título).
  - Tests nuevos: press-scale de `send_morph` (2), aprobaciones (3: keycaps,
    teclado A/S/D/Escape, foco solo con composer libre), separadores de día
    clásicos (2), chip de pasos (1) y skeletons de historial (1).
  - Límites documentados: no existe modo incógnito/privacidad ni acción de
    buscar en la cabecera del chat (no se inventaron en una fase de UI); no
    hay vista de varios Bots en un hilo (cada Bot tiene su propia
    `Conversation`), así que el coworking de P1.8 no aplica.

- **Rendimiento y consumo: hub de bridges estable, TTFT, autocompact y coste**
  (`nc/native-6601369335883396-1797730157180`):
  - **Turn hub por proceso** (`turn_hub.rs`): un único listener loopback y
    credenciales estables por sesión para los bridges de capacidad por turno
    (`browser_bridge` migrado; puerta de turno activo y generación para que el
    drop de un turno viejo no apague el nuevo). El endpoint/token ya no rotan
    cada turno, así el entorno del proveedor no cambia entre turnos de la misma
    sesión (clave del pool parked estable).
  - **Arranque en caliente**: `run_operation` consulta el pool parked antes de
    ensamblar el comando de lanzamiento (cuenta, bridges, system prompt,
    mcp-config se evitan en un acierto caliente); el primer texto del turno se
    emite sin esperar al siguiente tick de recepción (menos latencia de TTFT en
    Windows).
  - **Autocompact** (`context.rs`): `CompactionPolicy` por tipo de proveedor
    (enter/exit de histéresis, turnos mínimos y backoff de fallos) y
    `Autocompact` como máquina de estados persistible (`observe`, decisión
    `Compact` nativa o `Rotate`, `record_attempt`); `estimate_tokens` (≈4
    chars/token) y `format_tokens` como respaldo/representación de uso.
  - **Pruebas de rendimiento** (`provider/perf_probes.rs`): probes de tiempos
    del camino de envío sin red real (no aserciones), fixtures de proveedor
    (`provider/test_support.rs`, `python_fixture`); tests de la máquina de
    autocompact y de compactación nativa end-to-end en `provider/compaction.rs`.
  - Limpiados scripts one-off de migración con rutas locales (no versionados).

- **Memoria de Bots: estructura, índice FTS5, ranking, consolidación y tools**
  (`nc/native-5769236755063674-1797730172396`):
  - `MEMORY.md` sigue siendo Markdown plano con metadatos `@key:value`
    opcionales (compatible con archivos y ediciones manuales): `kind` (fact,
    preference, decision, project, procedure), `scope` (bot, project, topic),
    `source` (user, bot, file, web, email, system), `tags`, `importance` 0–10,
    `pin` y `created`/`until`; ids derivados estables y historial de líneas
    tachadas.
  - Pipeline de escritura: neutraliza tags forjados, rechaza instrucciones
    embebidas de fuentes no confiables, redacta secretos y normaliza espacios;
    detección de duplicados/contradicciones por similitud; `memory.add`/
    `replace` admiten metadatos, `memory.pin` alterna fijado, `memory.remove`
    y `memory.fit` compactan al presupuesto (200 líneas / 24 KiB con archivo
    de consolidación acotado).
  - Índice SQLite FTS5 derivado (no fuente de verdad): búsqueda híbrida
    ordenada por texto + recencia + importancia + tags, límite configurable
    (1–50), `last_used` solo en el índice; borrar el índice no pierde datos.
  - Contexto de prompt estable para caché (sin reloj en `within_budget`),
    diario y memoria revisados; tools/guía de los Bots actualizadas
    (`mono/api.rs`, `mono/bridge.rs`, `tool/presentation.rs`) y host GPUI
    (`monos/host.rs`) con validación estricta de campos; tests nuevos en
    `mono/memory/{meta,index}.rs`, `mono/tests_memory.rs` y `monos/tests.rs`.

- **UI/UX OpenBot/MausBot-grade — fase P0: fundación visual, mascotas plush,
  keycaps y composer con personalidad** (`nc/native-1111977377332999-…`):
  chrome estrictamente monocromo negro/gris/blanco (sin cambios en la
  paleta); el color y la vida se concentran en las mascotas de los Bots.
  - **Tokens de diseño tipados** (`crates/native-code-gpui/src/tokens.rs`):
    escala de espaciado 2–32, radios 4–30 + pill, alturas de control
    24/28/32/36/40, escala tipográfica 12–24 con sus line-heights, duraciones
    120/160/200/240/300 ms, `PRESS_SCALE` 0.97 y las easings estándar
    `cubic-bezier(0.23,1,0.32,1)` / `cubic-bezier(0.77,0,0.175,1)` sobre
    `reveal::bezier`. Tests de orden, rangos, endpoints y monotonicidad.
  - **Primitivas reutilizables** (`primitives.rs`): `keycap` estilo MausBot
    (borde hairline + canto inferior + label semibold), `chip` de rol,
    `skeleton` de carga que respira en el reloj compartido y se quieta con
    reduced-motion, y `working_dots`: tres bolitas plush que saltan en
    secuencia (960 ms, stagger 135 ms) en el color del bot.
  - **Mascotas plush procedural** (`monos/avatar.rs` + core
    `project_appearance.rs`): seis siluetas orgánicas nuevas — `blob`,
    `mochi`, `bean`, `sprout`, `pebble`, `puff` — dibujadas como SVG
    generado en tiempo de ejecución (contorno Catmull-Rom con wobble
    determinista por kind, panza más clara y cara por estado: idle,
    thinking, working, waiting, blocked y done con ojos X, arcos felices,
    ceños y bocas propias). Se animan con el mismo reloj de pulso que los
    avatares SVG (respiración, bounce, tilt, shake, blink) y se quietan con
    reduced-motion. `MASCOTS` pasa de 10 a 16 entradas; `resolve_mascot`
    acepta los nuevos nombres; `BOT_COLORS` + `bot_color(seed)` dan un color
    vivo determinista por bot como fallback. Los pickers de avatar
    (MonoMenu, Settings → Bots y Appearance de proyecto) muestran los 16 en
    filas de 8 y siguen funcionando.
  - **Tarjetas de pregunta con keycaps A/B/C/D** (`questions.rs`): las
    opciones llevan keycap con letra (A–Z) en lugar del cuadrado numérico;
    el teclado acepta letras además de los dígitos 1–9 de antes, y el pie
    dice «Press A–D to choose».
  - **Composer con copy humano**: el chat de un Bot muestra el placeholder
    `Message <Bot>` (p. ej. `Message Brody`); el composer clásico conserva
    «Ask, build, @ for references…» (`input::SESSION_PLACEHOLDER`).
  - **Dots de «working» en el chat del Bot** (`transcript.rs`): la cabecera
    de turno mono muestra las bolitas plush en el color del bot junto al
    ticker de actividad mientras streamea.

### Añadido (anterior)

- **Email: rendimiento, imágenes, avatares y diseño premium** (`nc/email-perf`):
  - **Rendimiento**: pool de conexiones IMAP reutilizable (el primer `fetch_body`
    paga el handshake TCP+TLS+LOGIN; los siguientes reutilizan la sesión viva
    verificada con NOOP, con reap de sesiones idle > 5 min), `account_statuses`
    batched en 3 queries (antes N+1 por cuenta), `get_detail` en una sola query
    JOINada con caché del `RenderDoc` parseado (repeat reads ~3.5× más rápidos),
    prefetch de avatares al cargar la lista, y patch in-place del modelo de
    render tras descargar imágenes (sin re-leer de SQLite). Benchmark en
    `email::store::tests::perf_probe_hot_paths`: `account_statuses` 69 µs,
    `get_detail` cacheado 35 µs, página de 50 mensajes 1.2 ms (8000 filas).
  - **Imágenes**: las `cid:` ahora se resuelven contra los adjuntos inline del
    mensaje (antes fallaban silenciosamente), los data URIs raster seguros
    (png/jpeg/gif/webp; svg y text/html siguen bloqueados) se decodifican a la
    caché, y la preferencia «Mostrar imágenes» se **persiste** por mensaje, por
    remitente de confianza («Always for this sender») y por cuenta, con
    auto-carga al abrir el mensaje cuando el usuario lo permitió. Botón «Hide
    images» para revocar.
  - **Avatares**: módulo `email/avatar.rs` con gravatar (MD5 del email
    normalizado), favicon del dominio como fallback, y avatar generado
    determinista (iniciales sobre gris derivado del hash SHA-256, saturación
    ≤ 4% para mantener el tema monocromo). Caché en disco en
    `<data>/email/avatar-cache/`, prefetch al cargar la lista y descarga en
    background. Solo se piden fotos remotas cuando la cuenta permite imágenes
    remotas (mismo switch de privacidad).
  - **Diseño**: avatares reales en lista y panel de lectura, skeletons de carga
    en la lista de mensajes, empty states con icono + título + pista, badges de
    no leído/adjunto/estrella refinados, y jerarquía tipográfica mejorada —
    todo dentro de la paleta monocroma negro/gris/blanco.

### Rendimiento

- **Email**: ver la entrada «Email: rendimiento, imágenes, avatares y diseño
  premium» en «Añadido» para el detalle completo de las optimizaciones.

### Añadido (anterior)

- **Cliente de correo nativo (sección Email)**: cliente IMAP/SMTP real en Rust
  (crates `imap` + `native-tls` y `lettre`, con TLS implícito y STARTTLS) como
  nueva vista `AppView::Email` en el rail/sidebar junto a Inbox, To-dos,
  Artifacts y Automations, con layout de 3 paneles (carpetas con contadores y
  vistas inteligentes, lista de mensajes, lectura), compose con borradores y
  envío solo tras confirmación explícita, y Settings → Email con tarjetas de
  cuentas, autodetección por dominio (Gmail, Outlook, iCloud, Proton Bridge…),
  test de conexión IMAP+SMTP y gestión de reglas. Las credenciales se guardan
  en el vault cifrado (entradas `Email: <dirección>`), nunca en SQLite ni logs.
  Caché local SQLite propia (`<data dir>/email/email.db`) con sync incremental
  por UID (re-sync al cambiar UIDVALIDITY), descarga de cuerpos bajo demanda,
  flags, contadores de no leídos y threading por References/In-Reply-To con
  fallback de asunto. Lectura HTML sanitizada con html5ever desde allowlist
  (sin scripts/iframes/estilos/handlers; URLs solo http(s)/mailto/tel) e
  imágenes remotas bloqueadas por defecto con toggle «Mostrar imágenes» por
  mensaje; adjuntos descargables. Reglas por remitente/asunto/carpeta con
  acciones de flags, etiquetas y movimiento, aplicadas durante la sync. Tools de
  agente `email_accounts`, `email_list`, `email_read`, `email_search` y
  `email_draft` (capability `Email` opt-in, bridge efímero por turno como el
  vault) que **nunca envían correo**. Motor en
  `crates/native-code-core/src/email/` + `email_bridge.rs`; UI en
  `crates/native-code-gpui/src/email/` y `settings/pages/email.rs`; tests
  unitarios y de integración con servidores mock TCP locales (login, listado,
  lectura MIME, flags, envío, reglas y sanitización). Detalle en
  [`docs/EMAIL.md`](docs/EMAIL.md).
- **Vault cifrado nativo para secretos de usuario y agentes**: nuevo vault por
  usuario en `<data dir>/vault/vault.ncv` con cifrado real en reposo
  (AES-256-GCM con nonce único por escritura y cabecera ligada como AAD), clave
  maestra de 256 bits protegida con DPAPI de Windows (`CryptProtectData`) o con
  passphrase maestra (PBKDF2-HMAC-SHA256, 600 000 iteraciones), escritura
  atómica con permisos restringidos, zeroización de secretos en memoria,
  auto-bloqueo por inactividad (5 min por defecto) y detección de manipulación
  con errores accionables. Las entradas guardan nombre, tipo (`api_key`,
  `password`, `token`, `connection_string`, `custom`), valor, notas, etiquetas,
  ámbito global/proyecto, timestamps y último uso; el listado nunca incluye
  valores. Incluye generador de contraseñas, búsqueda/filtrado, import/export
  cifrado opcional y versionado del formato. Motor en
  `crates/native-code-core/src/vault/`; documento con el modelo de amenaza en
  [`docs/VAULT.md`](docs/VAULT.md).
- **Tools de vault para agentes (hilos y Bots, CLI/MCP por turno)**: nueva
  capacidad `Vault` (opt-in por defecto, override hilo → Bot → global como las
  demás) con bridge efímero por turno (`vault_bridge.rs`, mismo patrón de
  socket loopback y token por sesión que sandbox/browser/computer) y tools
  `vault_docs`, `vault_status`, `vault_list`, `vault_request`, `vault_exec` y
  `vault_forget`. Los agentes **nunca reciben valores**: `vault_request` abre un
  formulario nativo con nombre/tipo/descripción/motivo prellenados, campo
  enmascarado, medidor de fuerza y botones Denegar / Guardar y permitir uso
  (con TTL y opción de recordar), y devuelve solo un handle con caducidad;
  `vault_exec` inyecta el secreto como variable de entorno o fichero temporal
  en un comando y redacta el valor de la salida. CLI `native-code vault …` y
  MCP `native-code vault-mcp`; sin fallback local fuera de un turno.
- **Settings → Vault y formulario de solicitud de secreto**: página nueva en
  Settings con bloqueo/desbloqueo, estado de seguridad, búsqueda, lista de
  entradas con tipo/ámbito/último uso, revelar/copiar con confirmación,
  alta/edición/borrado, generador, auto-bloqueo, cambio de passphrase e
  import/export; y modal nativo a nivel de app (`vault_requests.rs`) que ven
  los hilos y Bots cuando piden un secreto, coherente con el tema monocromo.

- **Lienzo atmosférico del chat**: la conversación se dibuja ahora sobre un
  lienzo cálido oliva-verde con profundidad sutil —gradiente vertical suave,
  luz salvia entrando desde la esquina superior izquierda, profundidad de
  bosque en la inferior derecha y una trama de puntos muy discreta— con su
  versión papel cálido en los temas claros. Vive en `atmosphere::chat_canvas`
  con tokens propios en `theme.rs` (`chat_canvas_*`), se pinta detrás de toda
  la conversación (sesión vacía incluida) y respeta los fondos de proyecto
  personalizados: cuando uno manda, el lienzo pinta solo su aire (brillos y
  trama) sobre la imagen.
- **Settings al pie del sidebar izquierdo**: nuevo botón redondeado con icono,
  etiqueta «Settings» y atajo visible al final del sidebar de sesiones (layout
  moderno y clásico), al estilo del pie del rail de proyectos.

### Cambiado

- **Navegación izquierda en rail de iconos + columna Bots/Hilos** (layout
  Focused, redondeado y boxy): nueva columna primaria de 52 px
  (`shell/icon_rail.rs`) con la marca de Native Code arriba y los destinos
  reales de la app como iconos — Bots/Hilos (alterna la columna secundaria,
  `⌘B`), Search (`⌘K`), Inbox, Email, To-dos, Artifacts, Automations y
  Settings al pie (`⌘,`) — con tooltip, estado activo monocromo (píldora +
  barra), insignias de contador (To-dos, Artifacts) y punto de no leídos
  (Inbox). Los destinos respetan los mismos interruptores del menú Sidebar
  options que antes. La columna secundaria gana cabecera propia: campo de
  búsqueda que filtra Bots, hilos y proyectos (comparte la query que ya
  filtraba la lista), botón **New** (`⌘T`) y pestañas **All / Unread** con
  contador; «Unread» lista solo hilos con turno terminado sin ver y Bots con
  respuestas sin leer, oculta los grupos de proyecto vacíos y persiste en
  `Workspace::sidebar_unread_only`. Las filas de navegación con etiqueta del
  sidebar (New/Inbox/Email/…) se retiran de la lista: sus destinos viven ahora
  en el rail y la cabecera. El layout clásico no cambia (conserva su project
  rail con modo compacto de 48 px); el peek de la columna colapsada, el handle
  de redimensión, `navigation_width` y el auto-hide por ancho (`fit_sidebar`)
  se ajustan para contar los 52 px del rail. Tests nuevos en
  `shell/icon_rail_tests.rs` y expectativas actualizadas en los tests de
  sidebar existentes.
- **Sidebar principal unificado: Bots globales y proyectos con sus hilos**:
  el sidebar izquierdo deja de depender del selector de proyecto de la
  cabecera (desaparecen el botón y el menú `Switch project`, `Switch worktree`,
  `Project settings` y `Open folder on a machine…`). La navegación pasa a ser
  un árbol único con dos secciones: **Bots**, siempre visible y con todos los
  Bots accesibles sin importar el proyecto activo (colapso propio persistido,
  contador y botón New bot), y **Projects**, con un grupo colapsable por
  proyecto (icono, nombre, rama, punto de hilo en marcha y contador) que lista
  debajo sus hilos agrupados (Pinned, Folders y fechas) aunque no sea el
  proyecto activo. Cada cabecera de proyecto ofrece New thread y un menú de
  acciones (New thread, Open project, Switch worktree con flyout propio, Theme
  colors, Background image); abrir un hilo de otro proyecto cambia el proyecto
  activo. La navegación por teclado (`Session: Previous/Next`) recorre todos
  los proyectos en el orden visible y respeta el colapso. El layout clásico
  conserva su sidebar por proyecto.
- **Tema oscuro estrictamente monocromo (negro, gris y blanco)**: el tema
  `default` —oscuro y claro— pasa a una escala neutra real sin ningún acento
  cromático en el chrome: superficies grafito (`#141414`…), tinta `#ebebeb`,
  acento blanco en oscuro y tinta casi negra en claro. La jerarquía ahora
  viene de luminancia, contraste, elevación y tipografía, con estética
  editorial en blanco y negro. Desaparecen de este tema los acentos cian /
  azul de marca (`brand_cyan`, `brand_azure`, `brand_glow`, `edge_sheen`), la
  atmósfera oliva del lienzo de chat (ahora grafito neutro, desaturada in
  place conservando su estructura de luminancia), los tintes del sidebar y
  menús, los degradados de tiles de actividad, el chip badge violeta, los
  efectos «burst» de colores, el prompt de GitHub Star naranja, el resaltado
  de búsqueda color arena y los tintes por color de Bot en dots, anillos,
  textos y carpetas del sidebar. Botones primarios blanco/negro, burbuja de
  usuario blanca con tinta negra en oscuro (invertida en claro), selección y
  foco en blanco/gris, spinner en rampa de grises. Los colores **semánticos**
  se conservan (éxito/aviso/error, diff, sintaxis, links, acciones
  destructivas), igual que las marcas de proveedor, el logo de la app y el
  color de los avatares de Bot (solo el glifo; todo su chrome alrededor es
  idéntico al de un hilo normal). Las paletas de color (`moss`, `ember`,…),
  los selectores de acento y los sliders HSL siguen plenamente funcionales:
  quien elige una paleta conserva su voz cromática, también en oscuro; los
  temas de color se rediseñarán más adelante. Los usuarios existentes con los
  valores legacy intactos (hue 220 / saturación 18) migran automáticamente a
  la escala neutra; los ajustes explícitos se respetan. Tests de presentación
  nuevos: acromaticidad estricta del tema default en oscuro y claro,
  contraste AA, y paridad de chrome Bot vs hilo normal.
- **Settings sale del menú desplegable del proyecto**: el menú de cabecera del
  proyecto (Switch worktree / Switch project / Project settings / Open folder
  on a machine…) ya no incluye «Settings»; el acceso pasa al botón del pie del
  sidebar. Se mantienen intactos Ctrl+, (⌘, en macOS), el botón del rail de
  proyectos, el quick open, el menú nativo de la app y el resto de puntos de
  entrada existentes.
- **Mensajes como tarjetas**: la burbuja del usuario es ahora una superficie
  casi sólida del acento activo (radio 16 px, píldora en línea única) con tinta
  de contraste elegida por luminancia —la misma regla AA del botón enviar— en
  lugar del lavado translúcido; la prosa del asistente se presenta como
  **tarjeta de respuesta**: cada trama contigua de filas Markdown de un mensaje
  del asistente viste una superficie continua con radio 16 px, hairline de
  borde, sangrado de 10 px sobre el padding de la columna (la medida del texto
  no cambia) y respiro inferior al final de la trama. Los chips de archivos dentro de la
  burbuja usan un relleno esmerilado derivado de la tinta de la burbuja.
- **Imágenes como tarjetas multimedia**: las fotos adjuntas salen de la
  burbuja y se muestran enteras encima de ella como tarjetas con marco
  (hairline, fondo y elevación suave) en el layout chat igual que en los chats
  de Bots; clic abre el lightbox como antes.
- **Composer tipo píldora**: la caja del composer sube su radio de 14 a 20 px,
  el botón «+» pasa a círculo con relleno tenue y el botón enviar descansa
  como círculo (sus extremos de píldora expandida quedan totalmente
  redondeados). El placeholder pasa a «Ask, build, @ for references…».
- **Microinteracciones**: la etiqueta de estado en vivo del streaming
  («Streaming…» / «Thinking…» / «Working…») ahora hace shimmer como las
  cabeceras de trabajo, respetando `reduce-motion`; la aparición de mensajes y
  las transiciones existentes se aplican también a las nuevas tarjetas.

- **El menú Thread tools del composer ahora solo controla este hilo**: una fila
  por capacidad (Browser, Computer Use y Cloud Sandboxes) con un interruptor
  On/Off que fija el override del hilo, el estado efectivo y su origen
  (`thread`, `bot` o `global`) en cada fila, y una nota que recuerda que los
  defaults de Bot y globales se editan en Settings. Desaparecen el bloque
  «Bot default» y las opciones «Inherit default» / «Inherit global», que
  duplicaban Settings y hacían que el menú no cupiera en pantalla; para volver
  a heredar un default, Settings → Computer Use sigue ofreciendo Inherit por
  hilo y por Bot. Los menús y popovers altos se limitan ahora a la sala
  disponible junto a su ancla y hacen scroll interno en lugar de salirse de
  la ventana.

### Corregido

- **Settings ya no se duplica (global ni de Bot)**:
  - **Global**: el engranaje del pie del rail de iconos (Focused) y el pie del
    sidebar clásico desaparecen; Settings vive una sola vez, en el pie de la
    columna lateral (`sidebar-settings` en Focused, `rail-settings` en el
    rail del layout clásico).
  - **Bot**: el topbar del chat deja un único botón (perfil del Bot) y el
    perfil concentra las acciones: «Settings» abre el modal con General, Soul
    y Memory; se quitan los accesos duplicados «Memory…», «Soul…» y «Avatar &
    color» del popover. El layout clásico conserva su único engranaje de
    cabecera (`classic-mono-settings`).
- **Chat: marcador de compactación en reposo, ancla del steer y estado de las
  herramientas**:
  - OMP apunta sus compactaciones en reposo como un mensaje `custom` visible
    (`idle-compaction-marker`: «Idle compaction marker · Shaken [cold] · 243K
    → 233K tokens»). Native Code ya no lo convierte en tarjeta `Notice`: se
    filtra en el proveedor, no llega a persistirse y tampoco se pinta si ya
    estaba en transcripts guardados (escritorio y móvil).
  - Un **steer** aceptado durante un turno en marcha ya no sustituye el ancla
    superior de la conversación por el prompt recién enviado: se lee en su
    sitio, debajo de lo ya dicho en el turno, y la vista sigue el final sin
    saltar al prompt como si abriera un turno nuevo.
  - **Estado visible de las herramientas**: cada tool en marcha muestra un
    chip `Running` con spinner; la cabecera de un grupo de pasos muestra
    `hechos/total` mientras trabaja y un chip `Failed` / `N failed` si alguna
    falla; y el indicador de streaming nombra lo que hace la tool en curso
    («Reading file…», «Running a command…», etc.) en vez de un genérico
    «Working…».

- **Email: cuelgue de la app al abrir un mensaje (deadlock del store)**:
  `EmailService::should_auto_show_images` retenía el `Mutex` del store y
  llamaba dentro a `images_allowed_for_message`, `images_allowed_for_account`
  e `images_allowed_for_sender`, que vuelven a bloquear el mismo mutex no
  reentrante; el hilo de UI llamaba a este método al seleccionar un mensaje
  desde la vista Email y la ventana se congelaba (AppHang del sistema). Ahora
  resuelve las tres preferencias bajo el mismo guard sin re-bloquearlo.
  Además, `fetch_remote_images` suelta el guard antes de la descarga IMAP (que
  podía bloquear la UI durante la petición de red) y la vista Email lee la
  preferencia de imágenes y el auto-mostrado en la tarea de fondo, no en el
  hilo de UI. Test de regresión en core
  (`auto_show_images_reads_preferences_without_deadlocking`).

- **Tests preexistentes de GPUI en verde**: se corrigieron las seis pruebas
  que fallaban de forma determinista en `main`: el menú Thread tools ahora
  espera Email desactivado por defecto; el fixture de To-dos espera 7 tarjetas
  y compara el proyecto `orbit-web` con separadores nativos de plataforma;
  `terminal_dock` incluye la pestaña Browser; la burbuja multilínea y su burst
  usan el radio 16 del rediseño (el test buscaba 12 y el burst seguía pintando
  12); la medición de filas retenidas suma el hairline superior de la tarjeta
  de respuesta al desaparecer el primer párrafo; y el test de pestañas del
  panel derecho usa anchos acordes a cuatro pestañas. Además, la pestaña
  **Browser** ahora cuenta para el ancho de la cabecera (`right_tab_count`) y
  se muestra en el layout boxy (`classic_corner`), donde antes no era
  accesible, con su aserción de regresión en ambos frames.

## [0.1.0] - 2026-12-19

Primera release pública de Native Code para Windows 10/11 x64 (portable
`native-code-0.1.0-windows-x64.exe`). Incluye la base F0–F3 y los cambios
siguientes.

### Añadido

- **Servidor MCP externo para clientes de fuera (Claude Desktop, Cursor, T3
  Code, otros agentes)**: nuevo entrada `native-code mcp serve` (JSON-RPC MCP
  sobre stdio, sin GUI) que opera la **instancia en ejecución** de Native Code
  —nunca una copia de los datos— a través de un grant server loopback con token
  aleatorio por arranque escrito en `external-access.json` junto a la base de
  datos (permisos de propietario; `NATIVE_CODE_DISABLE_EXTERNAL_ACCESS=1` lo
  desactiva). Expone 20 tools bien descritas: hilos (`projects_list`,
  `threads_list/read/create/send/stop/archive/delete`, `worktrees_list`, con
  proyecto, título, prompt, harness/model/effort, modo `current|worktree`,
  borradores y `notifyOnComplete` con notificación MCP al settle del turno) y
  Bots (`bots_list/read/create/update/archive/restore/send/chat`,
  `bots_cards_list/dismiss`, `bots_diary_read`). Reutiliza la capa de app
  access existente (mismo protocolo de una línea JSON que `mono::bridge`,
  helpers de `app_access`/`store`, dispatch de Operator y Monos) sin duplicar
  lógica de negocio: las llamadas llegan como sesión 0, los recibos de
  idempotencia por `requestId` son durables y los chats de Bot se gestionan solo
  con las tools `bots_*`. Errores accionables si la app no está abierta, salidas
  compactas y el token nunca se imprime. Guía de configuración de cliente
  (`mcpServers` JSON) en [`docs/MCP.md`](docs/MCP.md).
- **Bots (Monos): gestión completa, diario, tarjetas, límites y orquestación
  programada en paralelo**: `Mono` gana estado `archived` y límite
  `maxActiveSessions` (1–20, por defecto 6); archivar/restaurar detiene turno,
  runs y sub-agentes sin perder archivos, memoria ni historial y se gestiona
  desde el menú del Bot, Settings → Bots → **Archived bots** y `monos.*`.
  La CLI/app de los Bots suma `monos.list/read/create/update/archive/restore`
  (proyectos limitados a los del Bot llamante, id de creación derivado del
  `requestId`, sin autoarchivado ni borrado), `diary.read/add` (nuevo
  `DIARY.md` fechado, redactado y acotado; sus últimas entradas viajan en el
  contexto del turno entre rotaciones de proveedor) y `cards.list/dismiss`
  (catálogo de tarjetas del chat y retirada sin borrar historial; las tarjetas
  descartadas dejan de renderizarse). El ajuste General del Bot estrena
  sección **Tools** con overrides por Bot de Browser/Computer Use/Sandboxes y
  selector de sub-agentes concurrentes. El scheduler de hábitos/heartbeats
  pasa de un único run global a hasta 3 Bots en paralelo (uno por Bot), omite
  Bots archivados y no reclama runs mientras la cuota del proveedor esté
  agotada; `sessions.start` rechaza con error accionable al superar el límite
  de sub-agentes y `habits.run` sobre un run en curso devuelve
  `alreadyRunning` sin duplicar. Guía completa en [`docs/BOTS.md`](docs/BOTS.md).
- **Sandbox Providers: sandboxes en la nube desde el agente**: Native Code se
  conecta directamente a **Instabox** (`api.instabox.sh`, API real asíncrona
  con `Idempotency-Key`, polling de operaciones, templates y snapshots) —clave
  por proveedor, validación de conexión, lista de sandboxes, crear/parar/borrar,
  ejecutar comandos y leer/escribir ficheros—. El registro queda extensible para
  añadir otros proveedores cuando se validen contra su API real. Settings
  estrena **Sandbox Providers** con monograma y estado por proveedor, formulario
  de conexión (API key, base URL, template y región), validación, lista de
  máquinas con acciones y estados vacío/cargando/error en claro y oscuro. Los turnos
  reciben las tools `sandbox_*` por MCP (`native_code_sandbox`) y CLI
  (`native-code sandbox …`), con salidas compactas, errores accionables, claves
  redactadas y borrado marcado como destructivo; el composer añade un selector
  **Environment** que asocia un sandbox al hilo (Local default o una máquina
  concreta) y hace opcional su `id` en las herramientas; la capacidad **Cloud
  sandboxes** se puede desactivar por hilo o Bot como Browser y Computer Use.
  Conexiones en `<datos>/sandbox/providers.json` (`0600` en Unix); guía completa
  en [`docs/SANDBOXES.md`](docs/SANDBOXES.md) y capturas en
  `docs/screenshots/sandbox-dark.png` y `sandbox-light.png`.
- **Dock sin marco, popup de hilo y conversación de Bots**: se elimina el marco
  negro de la ventana transparente del dock (en Windows las ventanas `PopUp`
  usan `WS_POPUP` sin marco no cliente y DWM no dibuja borde ni redondeo; la
  tarjeta ajusta la ventana a su contenido). Cada hilo activo o recién terminado
  gana una acción de **popup/desacoplar** que abre una ventana flotante única
  por hilo —redimensionable, movible y sin robar foco al abrirse
  automáticamente— con la conversación real (streaming, estado, stop, abrir en
  el workspace y cerrar/volver al dock); el workspace muestra un placeholder
  mientras el popup posee la conversación. El composer del dock estrena
  tipografía/placeholder (`Ask <Bot>…`), estados de foco/hover, botón de envío
  con estado vacío/activo, fila `TO` con avatar/estado/no leídos y **Open chat**.
  Hablar con un Bot desde el dock abre su ventana flotante sin foco y muestra
  historial, streaming, estado y composer; los no leídos se limpian al verla.
  Los hilos y los Bots se contabilizan por separado (`1 Bot working` ya no es
  `1 thread working`) y las sesiones propias de un Bot quedan excluidas de
  `live_agents`. Capturas en `docs/screenshots/dock-dark.png`,
  `dock-light.png`, `dock-pill-dark.png`, `dock-composer-dark.png`,
  `thread-popup-dark.png`, `bot-chat-dark.png` y `bot-chat-light.png`; guía en
  [`docs/DOCK_TRAY.md`](docs/DOCK_TRAY.md).
- **Dock superior flotante y bandeja del sistema**: el dock es ahora una
  ventana propia `WindowKind::PopUp` siempre encima y fuera de la ventana de la
  app (`ai.esagra.nativecode.dock`, fondo transparente y arrastrable desde la
  cabecera), con modo expandido y píldora colapsada, pulso de estado, filas de
  hilos con proyecto/actividad/tiempo y acciones de abrir/parar, rail de Bots
  con avatares y estados, y composer rápido para hablar con un Bot. Se activa
  con **Settings → General → Top dock** (y «Hide the dock when idle»), sigue
  visible cuando Native Code se oculta a la bandeja o pierde el foco, y con
  auto-hide permanece siempre vivo como zona invisible en el borde superior
  central: al pasar el ratón se revela para hablar con un Bot o abrir un hilo,
  y vuelve a ocultarse al salir (sin borde DWM alrededor de la ventana
  transparente). La bandeja de Windows gana icono
  propio con menú contextual (mostrar/ocultar, hilos activos, Bots, salir),
  restauración con clic y aviso discreto al terminar un turno mientras está
  oculta; `tray::set_shown` mantiene el menú sincronizado al cerrar/restaurar y
  el icono se carga desde el módulo de la app (id de recurso 1). Captura en
  `docs/screenshots/dock-dark.png` y guía en [`docs/DOCK_TRAY.md`](docs/DOCK_TRAY.md).
- **To-dos nativos con tablero vivo** para sustituir la vista Notes: tabla
  `todos` en SQLite (creada de forma idempotente), modelo con título, detalles,
  estado (`backlog`/`todo`/`in_progress`/`done`), prioridad, proyecto, tags,
  posición, timestamps y vínculo a hilo; tablero nativo GPUI con cuatro
  carriles, drag & drop, quick-add inline, filtros por proyecto y búsqueda,
  contadores en cabecera y sidebar, drawer de detalle con autoguardado,
  animaciones y temas claro/oscuro. La entrada **To-dos** sustituye a Notes en
  el sidebar principal y en el menú; Settings → General estrena la preferencia
  `todos` (lee `notes` como alias). Ver [`docs/TODOS.md`](docs/TODOS.md).
- **Acciones `todos.*`** (`list`, `read`, `create`, `update`, `complete`,
  `delete`) para hilos `/operator` (CLI/MCP) y Bots (`native_code_app`), con
  validación de campos/estados/prioridades, alcance por proyectos, ids
  idempotentes y refresco en vivo del tablero y del contador. Los prompts de
  agentes separan To-dos (trabajo accionable) de Artifacts/visuales
  (documentos) y mantienen `notes.*` como compatibilidad heredada. Las
  respuestas del chat se guardan con `Save as to-do`.
- **Hilo desde un To-do (`Work on this` / `Open thread`)**: crea una sesión
  real en el proyecto del To-do con título derivado, prompt pre-cargado con
  título/cuerpo/checklist, enlace bidireccional (`sessionId`/`sessionProvider`)
  y estado `in_progress`, con opción de worktree Git y botón para abrir el hilo
  vinculado. La migración copia una vez las notas existentes a Backlog
  (`notes-to-todos-v1`) sin tocar la tabla `notes` ni perder `@note`.
  Fixture `--todo-fixture` y capturas en `docs/screenshots/todos-dark.png` y
  `docs/screenshots/todos-light.png`.
- **Mistral Vibe como proveedor nativo ACP**: se añade `mistral-vibe`
  (`Mistral Vibe`) con binario `vibe-acp` sin argumentos, detección en `PATH` y
  rutas de `uv tool` (`~/.local/bin`, `UV_TOOL_BIN_DIR`, `UV_TOOL_DIR`,
  `%APPDATA%`/`%LOCALAPPDATA%\uv\tools\mistral-vibe\Scripts`), override
  `NATIVE_CODE_MISTRAL_VIBE_BINARY`, pista de instalación (`uv tool install
  --python 3.14 mistral-vibe`) y login (`vibe --setup` / `MISTRAL_API_KEY`).
  Integración ACP real: catálogo de modelos con niveles de pensamiento por
  modelo, ajuste de modelo y `effort` vía `configOptions`, políticas de
  aprobación mapeadas desde el modo de acceso (`ask`, `accept-edits`,
  `auto-approve`), permisos, streaming de texto/razonamiento/herramientas,
  preguntas mediante elicitación ACP de formulario, comandos nativos
  (`/compact`, `/help`, …), MCP servers al crear o reanudar sesión, reanudación
  con `session/resume`/`session/load`, errores accionables de autenticación y
  protocolo, icono oficial de Vibe y ajustes con ruta/versión y ayuda. Incluye
  pruebas unitarias de kind/detección/ACP/catálogo/elicitación y humo real en
  Windows con `vibe-acp` 3.2.4 (catálogo + turno local `/help`).
- **Computer Use nativo para Windows con Cua Driver 0.76.3 (MIT)**:
  `Settings → Computer Use` con toggle global real, modo de permisos
  Standard/Bounded, **Background only** (no intrusivo por defecto: sin robar
  foco, sin mover el cursor real, sin cambiar la ventana en primer plano),
  preview en vivo, estado/versión/doctor reales e instalación/actualización
  gestionada del driver con verificación SHA-256 y licencia MIT. Tools
  `computer_*` (snapshot UIA + screenshot con tokens `snapshotId:N`, click,
  type, set_value, press_key, scroll, drag, move_cursor, launch, verify, steps,
  etc.) expuestas por MCP stdio `computer-mcp` y CLI `native-code computer …`
  por turno con capability efímera, capturas adjuntas como imagen MCP y guía
  `computer docs`/`docs/COMPUTER_USE.md`. PiP flotante compartido con el patrón
  del navegador (`floating_pip.rs` + `computer_pip.rs`) con stream adaptativo
  de baja tasa (downscale en el driver, último frame únicamente, parada al
  cerrar o terminar el turno) y cursor overlay del agente.
- **Capacidades unificadas Browser + Computer Use por hilo y por Bot**:
  modelo `capabilities.rs` con override `Inherit/On/Off` persistido por sesión
  (`session-capabilities:<id>`) y por Bot (`Mono.capabilities`), precedencia
  hilo → Bot → global, inyección condicional de bridges MCP/CLI e instrucciones
  en `runtime.rs` para hilos normales y Bots, hub/pestaña `Browser` y botón
  `Open Browser` del panel de Bot gobernados por la capacidad efectiva, menú
  **Tools** en el composer (hilo y Bot) y listas por hilo/Bot en Settings →
  Computer Use. Defaults: Browser activado (comportamiento previo preservado),
  Computer Use desactivado.
- **Navegador integrado en el sidebar derecho** (`Open Browser` en el hub y
  pestaña `Browser`): navegador real con Edge/Chrome/Brave headless y perfil
  aislado propio, renderizado en GPUI mediante screencast CDP. Incluye
  pestañas, barra de navegación (atrás/adelante/recargar/parar/URL), zoom
  reflow 50–250 %, búsqueda en página, historial y marcadores persistentes,
  descargas con progreso/abrir/carpeta/cancelar, subida de archivos mediante
  `<input type=file>` y picker nativo, diálogos JavaScript, inspector de
  elementos y consola. Ver [`docs/BROWSER.md`](docs/BROWSER.md).
- **Vista flotante en vivo del navegador (picture-in-picture)** sobre el chat:
  el botón de la tira de pestañas o `Ctrl+Alt+P` abre una tarjeta redondeada
  con el screencast del mismo navegador compartido, colocada por defecto encima
  del composer activo. Se mueve arrastrando la cabecera, se redimensiona desde
  la esquina (260×170 a 900×700), responde al tamaño de ventana y guarda
  posición/tamaño/estado en el workspace. Incluye botón para abrir el mismo
  navegador en el sidebar, cierre y reapertura, y el motor mantiene el
  screencast mientras cualquiera de las dos superficies esté visible. La
  superficie del sidebar y el flotante comparten pestañas, página, descargas y
  perfil aislado.
- **Anotaciones de página al hilo actual**: el botón de recorte (o
  `Ctrl+Shift+A`) permite arrastrar una región o hacer clic en un elemento;
  el panel de anotación admite una nota y «Send to chat» adjunta el PNG
  recortado y el contexto (título, URL, elemento/selector, texto, nota) al
  composer del hilo activo, sin abrir otro hilo.
- **Tools de navegador para modelos** (`native_code_browser` por MCP stdio
  `browser-mcp` y CLI `native-code browser …`): `browser_docs`,
  `browser_navigate`, `browser_snapshot` (compacto, con refs estables `e1…`),
  `browser_click`, `browser_type`, `browser_press_key`, `browser_scroll`,
  `browser_wait`, `browser_navigation`, `browser_tabs`, `browser_history`,
  `browser_bookmarks`, `browser_extract`, `browser_screenshot`,
  `browser_upload`, `browser_downloads`, `browser_annotate`,
  `browser_dialog`, `browser_eval` (con guarda de cookies/almacenamiento y
  redacción) y `browser_console`. Claude, Codex y ACP reciben el servidor MCP
  por turno; OMP, Pi, OpenCode y ACP reanudados reciben una referencia CLI.
  Capacidad efímera por sesión, sin tocar ajustes persistentes.
- El sidebar derecho de los hilos/workspace se abre en un **hub de
  herramientas** centrado: botones grandes y redondeados con icono, etiqueta en
  negrita, hover/foco con el acento activo y una entrada sutil al aparecer
  (respeta movimiento reducido). Conecta con superficies reales: Archivos,
  Cambios, Historial, Hilos (revela y enfoca la lista de conversaciones),
  Terminal (panel, dock o pestaña según preferencia), **Open Browser**
  (navegador integrado en el sidebar derecho) y Ajustes del agente
  (Settings → Providers). El registro de herramientas vive en `hub.rs`.
  Un botón `Open Hub` en la barra superior devuelve al inicio desde cualquier
  vista; el hub es el estado por defecto al abrir el sidebar en el layout
  Focused (redondeado o boxy), mientras el layout clásico y el sidebar de Bots
  conservan su comportamiento. Capturas en
  `docs/screenshots/hub-dark.png` y `docs/screenshots/hub-light.png`.
- **Artifacts nativos estilo Claude Artifacts**: los hilos (agentes) pueden
  publicar artifacts directamente con las herramientas MCP `artifact_docs`,
  `artifact_publish` y `artifact_update` (servidor `native_code_visual`), el
  comando de respaldo `native-code artifact publish|update|docs` o el comando
  `/artifact` del composer. Tipos soportados: documento Markdown, código
  resaltado, diagrama Mermaid, visual interactivo QuickJS e imagen; cada
  artifact queda asociado a su hilo y proyecto, se guarda en las tablas locales
  `artifacts`/`artifact_versions` (creadas de forma idempotente sobre bases
  existentes) y mantiene historial de versiones con soporte de publicación en
  streaming. En el chat aparece una tarjeta nativa con icono y color por tipo
  (contraste AA claro/oscuro), título, resumen, chips de versión/actualización,
  vista previa real del contenido, animación de entrada y acciones de copiar y
  abrir. El visor de Artifacts (botón en la barra del composer) ofrece galería
  por hilo/proyecto/todos con búsqueda, pestañas de previsualización y fuente,
  selector de versiones, renombrado, copia, exportación nativa a archivo,
  eliminación con confirmación y actualización en vivo. Además, el sidebar
  principal izquierdo incorpora **Artifacts** junto a New, Inbox, Notes y
  Automations (icono, contador de la biblioteca, estado activo y navegación)
  para abrir la biblioteca como destino de la app a pantalla completa en
  cualquier hilo, con botón `Back` y pestaña propia; el visor se ha pulido con
  superficie luminosa por tipo, tarjeta de biblioteca con filas y selección
  semántica, cabecera con título completo y barra de acciones/versiones, y
  escenario de previsualización enmarcado en temas claro y oscuro. Capturas en
  `docs/screenshots/artifacts-dark.png` y `docs/screenshots/artifacts-light.png`.
  Incluye fixture `--artifact-fixture`, guía para agentes y documentación en
  [`docs/ARTIFACTS.md`](docs/ARTIFACTS.md).
- Los avisos inyectados por OMP y proveedores compatibles se presentan como
  tarjetas semánticas en el transcript: el XML `<system-notice>` se interpreta y
  deja de mostrarse literal; `async-result` y `async-notify` se convierten en
  tarjetas de trabajo en segundo plano con chip de estado
  (`Completed`/`Failed`/`Running`), comando multilínea y salida colapsable; y
  `launch-completion` muestra el proceso supervisado con estado, código de
  salida y pista legible (por ejemplo, `exit 255` como proceso con error). Los
  avisos planos y tipos desconocidos conservan su texto íntegro y los
  transcripts existentes se reinterpretan al dibujarse sin migración ni cambios
  en los datos guardados. El fixture `--chat-fixture` incluye casos OMP reales.
- Indicador sutil de estado en streaming (`Thinking…`, `Streaming…`,
  `Working…`) con el spinner de la marca, apertura animada de detalles y
  paneles de error de herramientas con salida acotada y desplazable; las
  tarjetas de aviso y los errores también entran con la transición estándar del
  transcript.
- Evolución visual «Tinta luminosa»: atmósfera cian/azul con reflejo superior en
  la tarjeta del workspace, pantalla vacía con la marca `N_` dentro de un anillo
  orbital con resplandor y el rótulo `LOCAL AGENT WORKSPACE`, y capturas en
  `docs/screenshots/ui-evolution-dark.png` y
  `docs/screenshots/ui-evolution-light.png`.
- El composer gana profundidad y foco visible: sombra de contacto, halo cian
  contenido al enfocar o mientras trabaja, brillo superior y borde luminoso. El
  botón de envío, las burbujas de usuario, los spinners, el campo de tinta de la
  pantalla vacía y los tintes de selección de pestañas, navegación y selector de
  proyecto usan el acento activo con contraste AA.
- Segunda pasada «Tinta serena»: la pantalla vacía estrena un campo de puntos
  difuminado radialmente tras la marca, un único anillo orbital con resplandor
  más amplio y una jerarquía más limpia (rótulo sin guiones y subtítulo de
  ayuda); la atmósfera de la tarjeta suma una veladura vertical y lavados más
  profundos. El composer pasa a radio 14, borde neutro en reposo y borde en el
  acento activo solo al enfocar o trabajar, con halo más contenido; los
  controles de su barra inferior dejan el fondo de píldora y quedan como
  controles fantasma hasta el hover. Los tintes de pestaña y navegación
  seleccionadas se atenúan.

### Corregido

- **Bots (Monos): alcance de sesiones y safety de prompts**: `sessions.read`,
  `sessions.send/draft/stop/archive/delete` y `folders.move` infieren el
  proyecto desde la sesión cuando el Bot tiene varios proyectos (antes
  exigían `project` aunque la sesión lo identificara); `sessions.send` y
  `sessions.draft` rechazan prompts que intenten activar `/operator` en otra
  sesión, igual que `sessions.start`; `workspaceMode` rechaza `checkout` y
  solo admite `current`/`worktree`; la memoria sobredimensionada en contexto
  conserva las líneas más recientes en lugar de las más antiguas.
- **Instabox contra su API real y snapshots propios**: crear, parar y borrar
  envían una `Idempotency-Key` nueva por acción (1–200 ASCII imprimibles) y
  tratan la respuesta `202` como una operación asíncrona, sondeando
  `GET /v1/operations/{id}?wait=25s` hasta `succeeded`/`failed` antes de
  devolver el sandbox correcto (o el error de la operación); el borrado envía
  `X-Confirm-Delete` con el id. El listado sigue `nextCursor` y el adaptador
  interpreta los códigos de error anidados (`error.code`/`error.hint`). Un id
  de snapshot (`sn_…`/`im_…`) guardado como template en Settings se envía como
  `snapshotId` en lugar de `templateId`, así que los snapshots propios del
  usuario crean sandboxes; si una plantilla se rechaza, **Validate** y crear
  muestran un error accionable con las plantillas creables obtenidas de
  `GET /v1/templates` y el enlace a **Settings → Sandbox Providers**. El
  selector **Environment** del composer refleja al instante proveedores
  conectados o desconectados en Settings, y `native-code sandbox …` funciona
  también desde una terminal sin capability de turno leyendo las conexiones
  locales (`<datos>/sandbox/providers.json`). Verificado con un smoke test real
  en Instabox (sandbox creado desde el snapshot propio, exec, upload/download,
  status, stop y delete; sandbox eliminado al terminar).
- **Foco, auto-hide y bandeja del dock superior**: en Windows, redimensionar
  una ventana GPUI (`WindowsWindow::resize`) usa ahora
  `SWP_NOACTIVATE | SWP_NOZORDER`, así que expandir/encoger el dock por hover,
  stream o re-medición de contenido ya no roba el foco ni lo reordena por
  encima de la app activa; `activate()` pide el foreground sin corromper el
  estado activo y solo usa el fallback de Alt si `SetForegroundWindow` falla.
  `WM_MOUSELEAVE` emite `MouseExited` con la posición fuera de la ventana y
  GPUI actualiza `mouse_position`, de modo que `on_hover(false)` llega de
  verdad: el dock idle se revela al entrar en la zona de 12 px (invisible, sin
  marco ni píxeles), permanece durante una gracia de 350 ms al salir, cancela
  el ocultado si el puntero vuelve y se oculta sin parpadear. El dock es
  `WS_EX_NOACTIVATE`: hacer clic en la píldora, filas de hilo, stop o
  colapsar/expandir no lo enfoca; solo el composer y la selección de Bot lo
  activan explícitamente, y al ocultarse estando activo devuelve el foco al
  workspace. La bandeja toma el foreground con `AttachThreadInput`, ignora el
  menú duplicado de `WM_RBUTTONUP`/`WM_CONTEXTMENU`, restaura la ventana previa
  al cerrarse (sin dejar el foco en la ventana oculta) y evita el doble toggle
  del doble clic; el popup de hilo ya no duplica la petición de activación.
  Capturas nuevas en `docs/screenshots/dock-idle-hover-dark.png` y
  `docs/screenshots/dock-focus-dark.png`; detalle en
  [`docs/DOCK_TRAY.md`](docs/DOCK_TRAY.md).
- `browser_click`, `browser_press_key` y `browser_type` con `submit` esperan
  ahora a que arranque la navegación (con un margen breve de gracia) antes de
  devolver la URL; así Enter/clics que navegan ya no devuelven la página
  anterior y no hace falta un `browser_wait` inmediato.
- El PiP de Computer Use ya no se abre en «Paused» al listar ventanas
  (`computer_windows`): espera a tener una ventana/escritorio objetivo, sigue
  emitiendo en vivo mientras el PiP esté visible y la sesión activa (bajando
  FPS en reposo en lugar de pausar a los 12 s) y muestra «waiting for a window
  action» mientras aún no hay captura.
- Se estabilizan los tests preexistentes que fallaban en la suite completa de
  `native-code-core`: el handler de `browser_bridge` formatea la URL como texto
  (no como JSON entrecomillado), los tests de integración del navegador se
  serializan para no competir por las variables de entorno del bridge y esperan
  la llegada asíncrona del aviso de consola, y el test de BD legacy acepta las
  tablas aditivas de Artifacts comprobando que el historial de sesiones queda
  intacto.
- Las notas planas largas (avisos `advisor`/`custom`) muestran un único botón
  `Show more`/`Show less`; antes duplicaban el control con el disclosure de
  tarjetas estructuradas, que además no desplegaba nada en notas planas.

### Cambiado

- **«Monos» queda completamente renombrado a «Bots» de cara al usuario**: la
  app móvil termina el rebranding iniciado en desktop («New bot», «Bots only»,
  «Projects and bots», «Messages from bots», «Delete bot»…), el texto de ayuda
  de `native-code app help` y la descripción de la tool MCP hablan de Bots, y
  la guía pasa de `docs/MONOS.md` a [`docs/BOTS.md`](docs/BOTS.md). Los
  identificadores internos, las acciones `monos.*`, las rutas de
  almacenamiento (`mono-roster`, `<datos>/monos/`) y las migraciones de datos
  existentes se mantienen intactas por compatibilidad; la marca «Monocode» del
  host y de la app móvil pertenece al rebranding F0/F1 (ADR 0005) y no se toca.
- **El prefijo por defecto de ramas automáticas pasa de `mc/…` a `nc/…`**: los
  worktrees que crea un hilo (incluidos los de sub-agentes y app access) usan
  rama `nc/native-<sesión>-<sello>` y directorio `nc-native-…`, y los nombres
  descriptivos generados por el modelo se normalizan a `nc/<fragmento>`. Los
  worktrees existentes con prefijo legado `mc-native-…`/`mc/…` siguen
  reconociéndose y renombrando (`temporary_branch` acepta ambos prefijos y
  `rename` valida los dos), y las ramas ya existentes no se tocan.
- **Settings se simplifica y se pulen dos paneles**: **Computer Use** se
  reorganiza en tarjeta de **Status** (badge de salud del motor + activación),
  **Controls** esenciales, overrides por hilo/Bot compactos y dos secciones
  colapsadas cerradas por defecto (**Engine and diagnostics** con el doctor y
  las acciones de instalación, y **Requirements, limits and provenance**);
  **Providers** convierte la lista de Agent CLIs en **tarjetas por proveedor**
  con tile de icono, badge de estado **Available**/**Not installed**, tipografía
  y espaciado consistentes y los mismos controles de antes. Los colores de
  estado (ok/warn/fail) pasan a tokens semánticos de `theme.rs` con variante
  claro/oscuro y un `status_badge` compartido en `settings/widgets.rs`, que
  también adopta **Sandbox Providers**.

- El hub de herramientas del sidebar derecho se reduce a **Browser** y
  **Terminal** (Archivos, Cambios, Historial, Hilos y Ajustes del agente ya
  están en los botones superiores y el sidebar principal) y estrena tarjetas
  más altas con icono enmarcado, descripción y chevron circular.
- Se pulen filas de razonamiento (icono propio, hover y chevron al abrir), los
  bloques de código (radio 12, cabecera diferenciada y borde más contenido) y
  los botones `Show more`/`Show less` de mensajes largos (píldora con chevron y
  hover), manteniendo el despliegue inmediato de los mensajes virtualizados.
- El botón de envío deja el blanco/negro inverso por defecto y pasa a usar el
  acento activo (azul Native Code o el color personalizado) con tinta negra o
  blanca según su luminancia relativa.
- La función «Monos» pasa a llamarse «Bots» en toda la interfaz, menús,
  ajustes, selector de proyectos, avisos y mensajes de error; los identificadores
  internos y de persistencia se mantienen compatibles. Los nombres por defecto
  pasan de `Mono<Avatar>` a `Bot<Avatar>`.
- Los avatares pixelados heredados de bots y proyectos se sustituyen por los
  de `open-bot-avatar` 0.5.2 (MIT): diez diseños vectoriales de calidad con seis
  estados (`Idle`, `Thinking`, `Working`, `Waiting`, `Blocked` y `Done`), cintas
  y ojos animados con el color propio de cada bot. Los identificadores antiguos
  se migran automáticamente al normalizar.
- El icono de la pantalla vacía y el resto de la marca retiran el borde interior
  claro que se veía como líneas blancas en la parte superior; se regeneran
  `icon.png`, `icon.ico`, `icon.icns`, la plantilla de barra de menú y el icono
  embebido.
- Se retira la barra inferior de proyectos con flechas y avatares: repetía la
  información del selector de proyectos superior y añadía ruido visual. El
  cambio de proyecto sigue disponible desde el selector superior, el menú y los
  atajos `Project: Previous` / `Project: Next`.

### Añadido

- Generador reproducible `scripts/bot-avatars/` (`npm run bots`) con definiciones
  versionadas de `gallery/` y tabla de recursos `monos/bot_assets.rs`; licencia y
  atribución de `open-bot-avatar` en `NOTICE` y
  `docs/licenses/LICENSE-OPEN-BOT-AVATAR-MIT`.
- El `ComposerRunner` usa el avatar vectorial del bot en lugar del sprite
  heredado, y los iconos de proyecto usan el mismo generador de avatares.

### Base inicial (F0–F3, 2026-12-15)

Primera versión propia de Native Code; reinicia la numeración respecto a la
base heredada `0.16.0`.

#### Añadido (F3 — fork GPUI gestionado)

- Instantánea upstream fijada en `scripts/gpui-fork/upstream.lock.json` (crates
  `gpui-pre*` 0.3.9 de crates.io, SHA-256 por `.crate`, snapshot Zed
  `93d7456…`).
- Parches locales completos separados por crate en
  `scripts/gpui-fork/patches/*.patch` (37 archivos) y manifiesto offline
  `local.lock.json`; materializador `sync.mjs` con `extract`, `materialize`,
  `export` y `verify`.
- `npm run gpui:check` integrado en `npm run check`; `docs/GPUI_FORK.md` con
  inventario por archivo, motivos, procedimiento de actualización y checklist
  manual de Windows.
- `node scripts/gpui-fork/sync.mjs verify` validado con la instantánea actual:
  upstream 0.3.9 + 5 parches reproduce los 5 crates de `vendor/`.

#### Añadido (F2 — tooling del editor)

- Proyecto Node separado `scripts/editor-tools/` con versiones fijadas
  (`esbuild` 0.28.2, CodeMirror/Lezer, Prettier 3.9.6) para regenerar
  `native-editor.js`, `native-format.js`, `editor-palettes.json`,
  `settings-arcade.js` y `native-editor.LICENSE.txt` sin React ni la app web.
- Comandos `npm run editor:build` y `npm run editor:check`; el segundo detecta
  deriva de fuentes/artefactos y licencia ausente sin necesitar
  `node_modules`, y se integra en `npm run check`.
- Manifiesto `scripts/editor-tools/sources.lock.json` con hashes SHA-256 de las
  fuentes y artefactos, y comprobaciones de humo en QuickJS para análisis,
  resaltado, autocompletado, búsqueda, formateo y arcade.
- Globals propios `nativeCodeAnalyze`, `nativeCodeComplete`, `nativeCodeSearch`,
  `nativeCodeChunkAction`, `nativeCodeEmmet`, `nativeCodeFormat` y
  `NativeArcade`; `editor_analysis.rs` usa los nuevos nombres.

#### Añadido (F1 — identidad visual)

- Identidad visual propia de Native Code: símbolo `N_` (N geométrica con
  diagonal cian-azul y cursor de terminal), logotipo claro/oscuro y símbolo
  monocromo en SVG bajo `assets/branding/`.
- Iconos generados: `icon.ico` con 9 resoluciones (16–256), `icon.icns` con 7
  (16–1024), `icon.png`, plantilla monocroma para la barra de menú de macOS y
  el icono embebido `crates/native-code-gpui/assets/native-code.png`.
- Generador reproducible `npm run branding` (`scripts/generate-branding.mjs`) y
  documentación de marca, paleta y uso en `docs/BRANDING.md`.
- Logotipo en el README (adaptado a tema claro/oscuro) y marca `N_` en la
  pantalla vacía de una conversación.

#### Cambiado (F1 — identidad visual)

- Tema por defecto azul grafito en oscuro (`hue 220`, saturación 18 %,
  luminosidad 8 %) y papel frío con azul de acción `#0F6FCB` en claro.
- Los SVG, el icono embebido y la documentación sustituyen a los recursos
  heredados; `Assets.car` y `monocode.png` se eliminan del repositorio.

#### Añadido (F0 — rebranding interno)

- ADR 0007 con la nomenclatura definitiva, la estrategia de datos (corte
  limpio con acceso explícito a la base heredada) y la allowlist de
  identificadores heredados.
- Acceso explícito a la base de datos de Monocode mediante `--legacy-data` /
  `--legacy-db RUTA`; la base nueva de escritorio vive en
  `ai.esagra.nativecode/native-code.db` y la de desarrollo en
  `Native Code Development/native-code.db`.
- Pruebas de separación de rutas nativas/heredadas y del corte limpio de
  preferencias web.

#### Añadido

- Base inicial de Native Code: motor `native-code-core`, shell nativo GPUI
  `native-code-gpui`, enlace móvil `mobile-link` y framework GPUI vendorizado.
- `mobile/` (app Expo/React Native) y `host/` (fuente TypeScript del host
  remoto) recuperados del proyecto original como componentes complementarios
  para F4, con su estado real documentado.
- Documentación en español con foco en Windows: arquitectura, desarrollo,
  instalación, roadmap por fases F0–F6, acceso remoto, límites conocidos,
  verificación, atribución y ADRs.
- CI local sin GitHub Actions (`npm run check`, `check:fast`), higiene del
  repositorio (`check:repo`), detección automática de `cargo` en
  `%USERPROFILE%\.cargo\bin`, hook `pre-push` opcional y plantillas de PR e
  issues.

#### Cambiado

- Rebranding interno completo: crates `native-code-core`, `native-code-gpui` y
  `native-code-mobile-link`; binario `native-code`; variables `NATIVE_CODE_*`;
  app id `ai.esagra.nativecode`; bundle `Native Code.app`; instalador y
  artefactos `NativeCode_*`; textos visibles «Native Code» y `--version` con
  `Native Code <versión>`.
- Preferencias nativas y marcadores propios renombrados a `native-code.*` y
  `native-code-*`; scripts de desarrollo, empaquetado y pruebas adaptados a los
  nombres nuevos.

#### Corregido

- Adaptación de la base a Windows: los tests de atajos usan el modificador
  nativo `secondary-` en lugar de `cmd-`; los fixtures de enlaces a archivos y
  worktrees usan separadores y rutas nativas; la terminal obtiene el PID del
  shell en Windows y sus pruebas usan comandos válidos en PowerShell o cmd; el
  cierre de ventanas y la limpieza de temporales en tests toleran bloqueos de
  archivos de Windows.
- Correcciones de formato y de Clippy estricto (`-D warnings`) en
  `native-code-core` y `native-code-gpui` (gates de plataforma, imports y constantes
  no usados en Windows).

#### Eliminado

- Aplicación web/React, shell Tauri, pruebas web, documentación y workflows de
  GitHub Actions heredados del proyecto original. El historial Git upstream no
  se conserva.

## [0.16.0] - 2026-12-15

### Añadido

- Importación limpia del motor nativo Rust + GPUI como punto de partida de
  Native Code (ver `docs/ATTRIBUTION.md`).
