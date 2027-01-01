# Native Code account (optional, local-first)

Native Code works completely without an account. The optional Native Code
account identifies you to a self-hosted OIDC identity provider so the app can
later connect your machines through the Native Code relay and manage your
account. Nothing about your chats, files, providers, usage or local settings is
sent by signing in, and every local feature keeps working when you choose
**Continue in local** or sign out.

## Local-first guarantees

- **No account is required.** First-run onboarding offers the choice before
  Provider & model; **Continue in local** advances immediately and never
  blocks. Existing users who already completed `onboarding-v1` are not
  interrupted.
- **No background sign-in traffic.** When signed out, startup only reads the
  local Vault; it never contacts the identity provider or the relay. When
  signed in, the only background request is a token refresh when the access
  token is close to expiry.
- **Sign out is local and complete.** It removes the account entry from the
  Vault; the local app keeps working as before.
- **The relay is separate.** This module only handles identity and UI. The
  relay service and machine tunneling are tracked separately; the optional
  `/v1/me` call validates a session when asked, and is not required to sign in
  or to keep using the app.

## What is stored and where

Everything durable lives in the existing encrypted **Vault**
(`crates/native-code-core/src/vault/`), never in plaintext files, logs,
transcripts or crash reports:

| Data | Where | Notes |
| --- | --- | --- |
| Access token, refresh token | Vault entry `Native Code account` (kind `Token`, tag `native-code-account`) | Encrypted by the Vault master key: DPAPI on Windows, keyring on Linux/macOS, or the Vault's master passphrase. Serialized as one JSON value inside the encrypted entry. |
| Expiry | Inside the same Vault entry | Used to refresh only when near expiry. |
| Profile (`sub`, email, name / `preferred_username`, picture) | Inside the same Vault entry | Comes from the ID token claims and/or the IdP userinfo endpoint; the UI only reads the non-secret profile fields. |
| Account status | Memory only | Signed out, signing in, signed in, or an inline error. |

If the Vault is locked or not ready, the service reports a clear inline error
and retries when you unlock it or open Settings → Account. It never falls back
to plaintext storage. Tokens are zeroized in memory when dropped, redacted from
`Debug`, and never logged.

## OIDC flow

The app is a **public desktop client** using **Authorization Code + PKCE
(S256)** with no client secret:

1. Fetch `{issuer}/.well-known/openid-configuration` for the authorization,
   token and (optional) userinfo endpoints.
2. Bind the loopback callback listener on `127.0.0.1:17843` **before** opening
   the system browser, so the callback cannot race the bind.
3. Open `{authorization_endpoint}` in the user's browser with `response_type=code`,
   `client_id`, `redirect_uri=http://127.0.0.1:17843/callback`, `scope=openid
   profile email offline_access`, `ui_locales` (default `en`, so the hosted
   Zitadel login page renders in English), `state`, `nonce`, `code_challenge`
   and `code_challenge_method=S256`.
4. The browser returns to the loopback listener. The app replies with a styled
   card page ("You can close this tab" / return to Native Code, with a distinct
   error card for failed callbacks), validates the `state`, handles `error` /
   `error_description`, and times out after about five minutes. Sign-in can be
   cancelled at any time; retrying starts a fresh discovery, listener and
   PKCE/state/nonce pair.
5. Exchange the code at the token endpoint with `grant_type=authorization_code`,
   `client_id`, `code`, `code_verifier` and `redirect_uri`.
6. Validate the ID token (`iss`, `aud`, `exp`, `nonce`) and build the profile;
   if the ID token lacks email/name/picture (or there is no ID token), the
   userinfo endpoint is used when available.
7. Store the session in the Vault and update the shared status.

Refresh uses `grant_type=refresh_token` with the stored refresh token and the
public `client_id`. Rotation is honored when the IdP returns a new refresh
token. `invalid_grant` removes the session and reports
`Session expired — sign in again`; transient network or server errors keep the
session signed in and show the error.

The hosted login page (`https://auth.nativecode.zeryn.pro`) offers Google and
GitHub through Zitadel. The app only needs the OIDC endpoints; any
provider-agnostic self-hosted OIDC provider (Keycloak, Authentik, Zitadel, …)
that supports public clients with PKCE S256 and a loopback redirect works by
pointing the environment variables below at it.

## Configuration

Defaults and environment overrides (`CloudConfig::from_env`):

| Setting | Default | Environment variable |
| --- | --- | --- |
| Issuer | `https://auth.nativecode.zeryn.pro` | `NATIVE_CODE_AUTH_ISSUER` |
| OIDC client ID | `DEFAULT_CLIENT_ID` compile-time constant (hosted desktop public client `406546000908388355`) | `NATIVE_CODE_AUTH_CLIENT_ID` |
| Relay API base | `https://relay.nativecode.zeryn.pro` | `NATIVE_CODE_RELAY_URL` |
| Loopback redirect | `http://127.0.0.1:17843/callback` | `NATIVE_CODE_AUTH_REDIRECT_PORT` (test/staging override) |
| Scopes | `openid profile email offline_access` | — (constant) |
| Login UI locales (`ui_locales`) | `en` | `NATIVE_CODE_AUTH_UI_LOCALES` (BCP 47 tags, space separated) |
| Post-logout redirect | `http://127.0.0.1:17843/` | — (derived) |

If the client ID is empty, **Sign in** fails inline with a clear configuration
message while **Continue in local** stays available. Trailing slashes on the
issuer and API base are normalized. The redirect URI and port are fixed for
the public client (the port override exists for tests).

## Privacy

- **What leaves the app when you sign in:** the OIDC authorization code
  exchange with the configured identity provider (client ID, redirect URI,
  PKCE verifier, code) and, only if the profile needs enriching, a userinfo
  request with the new access token. The identity itself (email, name, picture,
  subject) comes from the IdP.
- **What never leaves the app:** chats, transcripts, files, project data,
  usage/cost ledgers, installed providers, settings, Vault secrets and crash
  logs. Signing in does not upload any of them; Native Code still has no
  automatic telemetry.
- **Optional relay validation:** `CloudAccounts::me()` calls
  `{api_base}/v1/me` with the bearer access token only when explicitly invoked
  (it is not part of the default startup path).
- **Browser session:** the hosted login runs in your normal browser at the
  IdP; Native Code never sees your provider password.

See [`PRIVACY.md`](PRIVACY.md) for the full privacy model and
[`VAULT.md`](VAULT.md) for the Vault's encryption details.

## Code map

- `crates/native-code-core/src/cloud/` — `config.rs` (issuer/client/relay and
  env overrides), `pkce.rs` (verifier, S256 challenge, state, nonce),
  `oidc.rs` (discovery, loopback listener, browser opener, token exchange,
  profile/ID-token parsing, refresh, `/v1/me`), `session.rs` (Vault entry),
  `service.rs` (`CloudAccounts`: status, subscribe, background sign-in,
  cancel, reload, `refresh_if_needed`, sign-out) and `tests.rs` (mock OIDC
  provider on ephemeral loopback ports; no internet).
- `crates/native-code-gpui/src/cloud_ui.rs` — `CloudClient` abstraction,
  shared `CloudState` entity, premium account helpers (brand emblem, tiled
  spinner, hero buttons, header/feature rows, inline error, ringed avatar),
  sidebar account row and `sidebar_account_label`; the `FakeCloud` test double
  drives UI tests deterministically.
- `crates/native-code-gpui/src/onboarding.rs` — first-run **Account** step
  (premium card with Sign in / Continue in local / spinning progress / error +
  Retry / signed-in profile with Manage account and Sign out).
- `crates/native-code-gpui/src/settings/pages/account.rs` — Settings → Account
  page (premium signed-out, progress, error, and signed-in cards with privacy
  links, profile, Manage account and Sign out).
- `crates/native-code-gpui/src/shell/account.rs` — sidebar/rail account row
  and the shell wiring of the shared state.

## Limits

- The hosted Zitadel desktop client ID (`406546000908388355`) is compiled into
  `DEFAULT_CLIENT_ID`; a different deployment overrides it with
  `NATIVE_CODE_AUTH_CLIENT_ID`.
- Real browser sign-in against the production Zitadel is not exercised by the
  automated tests; they use an in-process mock OIDC provider that validates
  PKCE, state, nonce and the token exchange.
- Relay calls beyond the optional `/v1/me` validation and machine tunneling
  belong to the separate relay thread.
