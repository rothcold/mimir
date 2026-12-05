# Web Noise v1

The standalone Web process serves trusted static assets and an exact same-origin WSS upgrade. It does not access SQLite, perform owner authentication, proxy HTTP business calls or serve attachment URLs. It requires the [normal Noise v1 server](noise-client-contract.md), not a dev listener. This is an operator wiring guide, not authorization to deploy.

## Build and stage

Use Node 24.13.0, pnpm 10.33.0 through `script/pnpm`, and Rust with the `wasm32-unknown-unknown` target installed. From the repository root:

```sh
script/pnpm install --frozen-lockfile --ignore-scripts
script/pnpm build
```

`web/noise-codec` is a thin browser ABI over the same locked Rust/Snow v1 codec as the server. The pinned Binaryen `wasm2js` build translates it to ordinary static JavaScript: there is no browser WASM compilation, code generation, remote loader, or CSP exception. Web Crypto supplies secure Noise randomness (no fallback) and signs fresh P-256 device proofs. Stage `web/server.mjs`, `web/deployment.mjs`, `web/default-web-config.json` and `web/dist/` including the combined notices; no Cargo/pnpm/Node modules are used at runtime.

Use the [Meridian component and theme mapping](../COLORS.md) when changing controls. Settings numbers are stable across server capabilities. Check both widths and schemes with `SCREENSHOTS=1 script/test`; the Chromium checks exercise the real selectors, dialog focus, keyboard navigation and IME behavior under the production CSP.

Browser source lives in `web/src/`; in particular, `web/src/app/main.tsx` is the Vite entry and `web/src/assets/app.css` is the stylesheet source. The built URL paths `/app.js`, `/app.css`, `/theme.js` and `/brand/icon-{light,dark}.svg` do not change. Stage only the built assets, not `web/src/` or generated codec sources.

The Rust browser listener enables `TCP_NODELAY` on its accepted loopback sockets. Each Noise result can contain several small records; do not let TCP hold later records while the browser waits for the reply. This changes neither the wire format nor the responder pin. [Newest-first history and caching](thread-history-plan.md) are a separate proposal, not part of this socket change.

## Configure a trusted origin

1. Use an operator-controlled, cookie-free private HTTPS site with a browser-trusted matching certificate and private ingress controls. Route the static site, and **only** exact configured WS upgrade paths, to the loopback Web process. Preserve the public Host and the browser's unmodified Origin. Do not route `/adapter/*` or any other internal listener. Do not issue cookies; a pre-cutover session is neither accepted nor transferred. On a dedicated previously used origin remove the old Web cookies before connecting or use a new dedicated origin.
2. Configure the normal Rust process with `ROTHCOLD_NOISE_WS_BIND=127.0.0.1:8767`, `ROTHCOLD_NOISE_WS_HOST=127.0.0.1:8767` and `ROTHCOLD_NOISE_WS_ORIGIN=https://workspace.private.example`. The exact Origin must match the Web site's configuration. Keep `/adapter/*` independently authenticated and loopback-only on `127.0.0.1:8766`.
3. Start the Web process with `ROTHCOLD_WEB_ORIGIN=https://workspace.private.example`, optional `ROTHCOLD_WEB_PORT` (default 8765), and optional `ROTHCOLD_WEB_CONFIG=/path/to/web.json`. `script/pnpm start` binds only `127.0.0.1`. `ROTHCOLD_WEB_ORIGIN` is the **public HTTPS** origin, even though the ingress forwards to Node over private loopback HTTP. The Web edge does not terminate TLS. Set ingress time, header and connection bounds and permit only the intended private clients.

Self-hosted operator configuration contains public labels and fixed loopback destinations, not pins or secrets:

```json
{
  "defaultBackend": "local",
  "backends": {
    "local": { "label": "Local workspace", "port": 8767 },
    "secondary": { "label": "Secondary workspace", "port": 8867, "host": "127.0.0.1:8867" }
  }
}
```

Each public `/noise/<configured-id>` is upgrade-only; it maps to the operator's fixed loopback port and configured Host, with literal upstream `GET /noise`. Changing a mapping invalidates that selection's browser key scope even if the display label is unchanged. The edge does not accept a destination URL, a query, an authentication header, cookie, subprotocol or app bytes in the upgrade, and does not negotiate extensions. The Rust connector validates canonical framing, Origin and Host and limits lifetime and packet sizes. Public GETs outside the explicit static asset inventory return 404; `/backends.json` is public deployment configuration only (no server status, identity discovery, pins or authorization).

### Official workspace

For hosted account mode, add an `official` configuration to the same Web stage. For example (replace the example public pin with the verified deployment pin):

```json
{
  "defaultBackend": "official",
  "backends": {
    "official": { "label": "Rothcold Host", "upstream": "https://host.example.net:9443/noise" }
  },
  "official": { "version": 1, "backend": "official", "pin": "<64 lowercase hexadecimal characters>" }
}
```

`/backends.json` is trusted public deployment configuration delivered from the established HTTPS site, not discovery from a peer or the Hermes connector. The browser opens the same-origin `/noise/official` socket and verifies the configured pin and `hosted_account_v1` capability before offering username/password sign-in. It never tries owner-token enrollment on that route. Additional manual backends, if configured, retain the independent pin and owner-token flow. Official and manual browser device keys have separate scopes.

The Web stage allows an exact `https://host[:port]/noise` upstream only on the official backend; configure a valid certificate for that name (or IP SAN for an IP literal), and keep the browser's exact `Origin` allowed at Host ingress. Remote mode uses normal TLS verification and does not follow redirects. For a local official Host use `port` and optional `host` instead of `upstream`. The published configuration exposes the same-origin path, not the private upstream. Moving the configured upstream or rotating the pin changes the browser device scope and requires signing in again. Deploy the new pin through the trusted site, never through the socket being verified. Never place passwords, adapter tokens, or integration credentials in the Web stage config or static directory.

### Official agent pairing

Pairing is off by default. On an isolated Hosted deployment staged for pairing, build the official public guide from the connector’s release instructions and verified artifact metadata. Stage the finished Markdown as `connect.md` **beside** `server.mjs`, not inside `dist/`. Provision the guide and its expected SHA-256 as trusted release configuration. The guide may contain public installation and connector endpoint information only, never credentials, account details, or live codes. Do not stage the unrendered template or advertise an unavailable release.

Add `"pairing": {"version": 1, "origin": "https://workspace.example", "guideSha256": "<64 lowercase hexadecimal characters>"}` inside the existing `official` object. `origin` must exactly equal `ROTHCOLD_WEB_ORIGIN` and the Host's trusted verification origin. Node refuses startup if configured guide bytes are missing or fail the digest check. Exact `GET /connect` serves the static Web shell and exact `GET /connect.md` serves the verified bytes. The edge never fetches the guide or proxies connector traffic. Omitting `official.pairing` disables both paths; a negotiated `agent_pairing_v1` on the verified official Noise backend is also required to expose any pairing UI.

When unbound, Settings and the empty workspace offer a `Connect Hermes` button. The dialog asks the user to install the plugin for their environment, identifies `/connect.md` as a reference for their agent, copies `/rothcold-connect` for the installed plugin, and accepts the public code returned in local Hermes chat. Compare the code and self-reported instance name and verify the signed-in workspace before **Allow connection** or **Replace and connect**. Plain `/connect` also accepts the code; older first-party fragment links still open the preview. Sign in with a different account if needed. Neither opening the link, signing in nor previewing connects the agent. After explicit approval, the request can be cancelled while it is still waiting for activation. Once the grant activates, the page shows **Hermes is connecting…** until Host confirms the Gateway has successfully polled. Only then does it offer **Send your first task**. Failed, expired or cancelled requests before activation do not replace an existing agent. After activation, use **Manage agent connection** or plain `/connect` to confirm a disconnection; this does not restore a previous agent. A lost mutation receipt is not retried. When bound, Settings → 04 / Connect agent replaces setup with the Hermes instance, connection status, reported hostname (when available), last observed source IP and local last-contact time. A successful recent normal poll is required for `Connected`. `Disconnect` requires confirmation for the displayed instance and authorizes no replacement. Settings never displays tokens. Existing separately provisioned grants are not changed by removing the manual Web card.

The browser scrubs the pairing fragment before rendering and keeps the request in the current document across password sign-in and reconnect. For an explicit GitHub sign-in, the short-lived intent crosses only the same tab’s correlated OAuth navigation, tied to the verified official backend mapping and pin. Reloading a scrubbed page does not replay the intent; reopen the original short-lived link if needed. There is no browser HTTP approval API. Until native confirmation is implemented, iPhone users can open the exact trusted Web origin in a browser and verify the pairing there; this does not constitute native-device acceptance.

### Hosted registration and email

An official backend advertising `hosted_registration_v1` adds **Create account**; it also adds **Continue with GitHub** unless `hosted_email_only_v1` is present. Email signup activates the account only after the code is accepted; the browser then asks the user to sign in with that password to enroll the device. With `hosted_account_metadata_v1`, Settings reads the verified email and password presence after device enrollment or restoration, even if public onboarding is disabled. It shows the current verified email while a replacement is pending, makes email read-only when registration is disabled, and exposes password change only if the account has a password and the server advertises `change_password_v1`. A Host advertising registration but not the separate metadata capability still supplies that metadata. A truly older Host keeps its existing password sign-in and password settings, and manual backends do not offer public signup.

For signup and email changes, mail relay acceptance is not a delivery guarantee. If delivery is unconfirmed, enter the eight-digit code if it arrives or explicitly resend after the cooldown. An expired challenge cannot be reused or resent; **Start again** returns to the form for a new challenge.

Configure the GitHub OAuth App and Host with the exact official HTTPS origin and literal `/auth/callback`, as described in [Hosted onboarding](host-onboarding.md#operator-configuration). The official edge serves the static shell on the dedicated path; existing root callbacks are accepted only for legacy intents during cutover. There is no callback API or new asset URL. Do not log callback queries or Referer. The browser validates the GitHub destination and saves the expected return path with a scoped nonce and state in the current tab. It consumes the record and replaces the callback URL with `/` before rendering; the code and enrollment proof exist only in memory and go only to the verified Host over Noise. The browser does not exchange provider tokens. First GitHub sign-in needs a unique workspace username; cancel before enrollment to leave without a device or workspace. GitHub email is not required and never links an existing account by itself. A callback visit verifies the official responder without restoring a saved device. It must complete an explicit sign-in even if it reconnects or selects another backend; it does not delete another tab's saved key. Normal visits without a callback still restore the saved device.

Only a verified `conflict` (`Hosted username already exists`) or `invalid` (`A valid username is required`) reply to first-login enrollment lets the browser reuse the live proof for a corrected username. Any other failure, including an already-linked identity, a lost receipt, or an unsaved device key, ends that attempt. Start again with **Continue with GitHub**; the browser does not retry enrollment.

## Connect, lose a link, and restore

Run `rothcold-agent noise-pin` only in the intended server's trusted local environment and convey that exact public pin independently of the connector. At **Connect to a server**, choose the administrator-configured backend and enter the independently verified pin. Noise verification precedes service status, any device proof, and owner token input. A changed pin is not adopted automatically. The owner token is discarded after enrollment; it is never a cookie, persisted preference, URL, or bearer. The origin's IndexedDB stores only a structured-cloned non-extractable device signing key, public key and device ID under the backend mapping and verified pin. Incognito or clearing storage can lose the key without revoking the device; revoke old entries from another enrolled device.

After a live connection is lost, polling stops and that connection's pending requests, approval controls, active transfers and preview URLs expire. **Reconnect** explicitly re-verifies the same pin, generates a fresh proof, and reads workspace state again. Unsent ordinary drafts stay in memory only when the same scoped device is restored. A submitted change without a receipt may have committed: check history after reconnecting. A deliberate unchanged enqueue retry keeps its prior turn UUID and input; approvals cannot be replayed. Changing backend or pin drops the previous selection's draft, route and media state. A revoked device returns to sign-in rather than retrying a proof forever. Logout revokes the current device server-side. A fresh official sign-in starts without the previous device's drafts, route, media URLs, search or notification preferences; browser history entries from another device are not applied. An already-open foreground conversation refreshes even after its history settles, so a queued turn from another device is visible before Hermes sends a final or Inbox event.

All workspace calls and all file bytes (including avatars) use typed Noise. File transfers are serialized on the authorized link; an upload is invisible to messages until its complete receipt. Cancelling between transfer steps sends the typed cancel or closes a lost link. The UI exposes a download only after verifying its exact size, ordered chunks and terminal receipt. Active previews are leased local Blob URLs, never HTTP/Range. `kind=file` is downloaded as opaque data; HTML and SVG do not render inline.

Settings → Profile changes the display names and portraits used in conversations. A visible thread refreshes both identities over Noise, including changes from another device. The owner uses a rounded rectangle; the agent uses a hexagon, including on commentary updates. The Meridian header mark identifies the app and does not change with either profile.

## Windowed thread history

When the verified `Status` advertises `history_window_v1`, opening a thread asks for `latest_history` once and displays the newest page of up to 20 turns immediately. A previous page is read only when scrolling to the top or choosing **Load earlier messages**, and the first visible turn keeps its viewport offset. **Jump to latest** resumes following the newest reply. History polling merges `history_changes` using immutable decimal insertion positions; an unloaded old final does not appear as a new message at the bottom. A reset discards the stale window and obtains a new latest page. Only actual foreground-visible replies qualify for automatic read receipts.

Each authorized connection caches at most six recent latest pages (2 MiB) keyed by thread; a displayed window keeps at most 160 rows and 4 MiB of encoded projections. Extremely long or large histories slide toward the requested older rows, with an explicit jump back to the latest page. Activity is read only on demand or for the current visible live turn when advertised by a projection, never taken from cache for an approval. It is not needed to show a page. Device expiry, logout, disconnection and switching clear the authorized cache. A successful send draws the owner's row by receipt UUID without rereading the window first. Following a lost receipt, a matching UUID discovered in an authorized page clears the pending draft; there is no offline replay or exhaustive backscan. Reopening an older chat or loading earlier pages can be necessary to verify an old receipt. Backends omitting the capability still use the original v1 ascending History and TurnUpdates.

On Mac, preserve these Web behaviors when running the joint fixture; compare Web and iPhone against the frozen [host-v1 vectors](../server/noise-protocol/vectors/host-v1.json), not against the Web implementation. Verify a cold 48/128-turn thread renders the latest page first, a warm switch revalidates, earlier pages do not shift the visual anchor or mark off-screen replies read, a late final updates its original UUID, and a revoked device shows no cached thread. Treat any local timing as environment-specific. This Web implementation does not validate SwiftUI, Keychain or a physical device.

## Hosted Chromium checkpoint (Linux)

On an integrated checkout with the matching hosted protocol and a verified normal server binary, run `SCREENSHOTS=1 script/test-web-host` with `ROTHCOLD_HOST_BINARY` (absolute binary path), `PLAYWRIGHT_DIR` and `CHROMIUM` set. The script starts only a uniquely named disposable PostgreSQL container with no network and an isolated Unix socket, then creates an account and Noise identity in a disposable loopback-only test namespace. Screenshots omit token/password values. The browser test itself can also use an independently provisioned disposable fixture via `HOSTED_WEB_ORIGIN` (loopback HTTPS), `HOSTED_WEB_CERT`, `HOSTED_WEB_USERNAME`/`HOSTED_WEB_PASSWORD`, and the separate loopback `HOSTED_WEB_INTEGRATION_ORIGIN` (full mode) using `node tests/browser/browser-host.cjs`; never point it at a personal or deployed workspace.

The Hosted suite covers positive login/proof restore, device revocation, 48/128-turn cold/warm reads, earlier-page anchor, and a second device's append. A disposable connector makes an authenticated claim and sends a final while the reader is disconnected; the browser restores the reply to its original turn and only marks it read after it is visible. This uses the real endpoint with synthetic inputs; it is not a real Hermes task or a physical-device acceptance test. The cold record count includes incidental workspace requests and is not a network latency target.

After `script/pnpm build`, `PLAYWRIGHT_DIR=/path/to/playwright CHROMIUM=/path/to/chromium node --test tests/browser/browser-agent-pair.cjs` exercises Chromium rendering, keyboard activation, narrow consent, copying the native plugin command, code entry, expiry, lost receipts and generation-scoped disconnection with synthetic UI receipts. Set `SHOTS` to a disposable directory for light and dark screenshots. Run the separate joined Hosted pairing gate to validate the real grant and claim lifecycle.

For the M3 account-switch regression, first provision two synthetic users through signup and verification on **one** disposable official Host, then start at the signed-out root within that same origin and pin. Run `node tests/browser/browser-host-account-switch.cjs` with the same `PLAYWRIGHT_DIR`, `CHROMIUM`, origin, certificate and first-user variables above, plus `HOSTED_WEB_SECOND_USERNAME` and `HOSTED_WEB_SECOND_PASSWORD`. Optionally set `SHOTS` to a disposable screenshots directory. This uses one Chromium context to check that logout removes the old device proof, draft, Blob URLs, route, search, notification preference and workspace visibility before restoring only the second device. The standalone scenario does not by itself validate email or GitHub providers. For release, exercise email invalid/expired/replayed codes and resend limits, bind/change without replacing the verified address early, GitHub denied/first-time/username conflict/cancel/repeat login without email, and a manual desktop and narrow-browser pass through the real approved providers. The joined fixture can call `checkAccountSettings` from `tests/browser/browser-host-onboarding-helpers.cjs` to compare a legacy Host, a Host with registration enabled, and a restored password or passwordless account on a Host with providers disabled.

## Disposable browser checks

```sh
# Point to local Playwright and, if needed, a matching local Chromium binary.
PLAYWRIGHT_DIR=/path/to/playwright CHROMIUM=/path/to/chromium \
  SCREENSHOTS=1 script/test-web
```

The fixture builds and runs the normal Rust binary and an independent native observation driver. Use a disposable machine/namespace with adapter port 8766 free. Other ports are local and chosen by the fixture. It generates a temporary loopback certificate, gives Chromium trust for that ephemeral SPKI only, and starts an isolated HTTPS ingress over the loopback Node edge. It does not read an operator profile or touch system trust. Screenshots are under `.screenshots/web-noise/`. These Web tests do not run the real Hermes Gateway or substitute for joint device acceptance.

`script/test-web` also runs the ported archive/Inbox, focus and mobile navigation, IME and touch command menu, profile sync, and real media regressions. The switch test always starts distinct disposable A and B workspace directories and pins, with different owner tokens, enrolled keys and contents. On macOS it runs the two normal binaries serially under the same Web origin. On Linux it additionally requires `bwrap`, starts B in an independent network namespace and exposes only B's Noise WebSocket port to the loopback Web edge via a disposable Unix-socket relay. Both adapter listeners retain literal loopback port 8766 in their respective namespaces. The Linux case also commits an A change while withholding its reply, then switches to B and verifies the delayed receipt and data do not cross workspace boundaries. No external traffic or real Gateway is used by these Web regressions.

Run `script/test-web` both with and without `SCREENSHOTS=1`. The Meridian checks compare rendered Light and Dark roles and contrast against the [shared tokens](../COLORS.md), not committed snapshots. See the [runtime gallery](../designs/runtime/README.md) for representative captures and limits. Compare the `theme-*-orbital-*.png` captures to `S.00` / `S.00L` and the navigation previews: desktop directory with numbered links to actual threads, narrow conversation and composer, search and drawer, thread controls, and Inbox. The gate and Settings captures also cover both schemes. Check first paint with the app bundle held back on connection, login, and workspace; test the native Appearance radios with keyboard and pointer. Check the dock and scrollable conversation at short landscape sizes, and use Back from a plotted thread to confirm focus returns to its waypoint.

The composer regression drives Chromium's real composition input path through DevTools and separately simulates Safari's `compositionend`-before-`keydown` order. The composer consumes one immediate, unmodified Enter before the pending state clears on a timer or an intervening input boundary. It cannot tell unrelated Enter events with the same observable sequence apart. Chromium's simulation does not cover native Safari event scheduling or candidate selection. Verify on macOS and iOS Safari that confirming a candidate by key or pointer does not send, and that the next intentional Enter still works.

Composer readiness does not depend on image capture. For the lost-receipt test, let earlier reads finish on the shared link. The native observer confirms the turn is stored before the fixture drops its reply. Reconnecting must show exactly one copy of the turn.

The Inbox privacy assertion records the browser notification API at the OS boundary instead of relying on a headless macOS notification daemon. It checks that the UI does not replay the initial Inbox and later sends only a generic title/body for a real queued notification. The native observer also checks that opening Inbox doesn't mark replies read, that a reply arriving behind the thread controls stays unread, and that only the explicit **Mark thread read** action marks the whole thread read.
