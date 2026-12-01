# Official Host runtime — M0–M2 isolated development

This runbook is for an empty, synthetic workspace. It is not production deployment or release approval. Use a dedicated PostgreSQL 17 database, dedicated private data directory and new synthetic account. Never point these steps at an owner's existing workspace or Hermes profile. Hosted mode does not open SQLite or run `/adapter/*`; self-hosting stays separate.

## Local process configuration

| Variable | Meaning |
| --- | --- |
| `ROTHCOLD_AGENT_MODE=hosted` | Explicitly select hosted mode; unset or `selfhost` keeps the original server mode. |
| `ROTHCOLD_HOST_DATA_DIR` | Dedicated 0700 directory owned by the service UID, below a private parent. Contains the Noise identity and private blobs; never serve it as a static root. |
| `ROTHCOLD_HOST_DATABASE_URL` | Dedicated PostgreSQL connection string, injected from protected service configuration, not argv. The runtime uses the local/trusted PostgreSQL transport (`NoTls`); use a private Unix socket, not a plaintext connection across an untrusted network. The database role must own its dedicated schema for migration; the application is not a database administrator. |
| `ROTHCOLD_NOISE_NATIVE_BIND` | Explicit unicast `IP:port`. Use `127.0.0.1:0` in this fixture; the default is `127.0.0.1:8768`. This is a listen address, not the advertised endpoint. |
| `ROTHCOLD_NOISE_WS_BIND`, `ROTHCOLD_NOISE_WS_HOST`, `ROTHCOLD_NOISE_WS_ORIGIN` | Optional browser hop; configure all three or none. The bind is loopback; the Host and HTTPS Origin are exact configured authorities. Use trusted WSS ingress and preserve the exact configured headers. |
| `ROTHCOLD_HOST_INTEGRATION_BIND`, `ROTHCOLD_HOST_INTEGRATION_HOST` | Separate dedicated loopback `IP:port` (not 8766) and exact Host authority forwarded by the trusted HTTPS ingress. Only `/integration/v1/*` belongs here. Do not route `/adapter/*` or Noise here. |

Only the trusted HTTPS ingress talks to the loopback integration listener; it terminates TLS and routes the integration origin using the exact configured Host. Do not expose the local cleartext listener to remote consumers or untrusted users on the same machine. No `X-Forwarded-*` field grants authentication. The Hermes consumer uses ordinary HTTPS certificate/hostname verification at its configurable remote origin; no subnet or source IP authorizes it. See [the outbound integration contract](host-hermes-integration.md).

Native Noise verifies the independently distributed responder pin before account login. Browser ingress verifies exact Host and Origin, and the client also verifies the pinned Noise responder and signs the current handshake with its device key. Advertised client hostnames, port and public pin come from trusted deployment configuration, not the listeners or first-seen keys.

## Initialize a disposable server

From the checked-out repository root, with an isolated loopback network and local socket for the **empty PostgreSQL fixture**:

```sh
cargo build --locked --manifest-path server/Cargo.toml --bin rothcold-agent --example noise-fixture
umask 077
export ROTHCOLD_AGENT_MODE=hosted
export ROTHCOLD_HOST_DATA_DIR="$scratch/workspace"
# Set ROTHCOLD_HOST_DATABASE_URL through protected service settings beforehand.
export ROTHCOLD_NOISE_NATIVE_BIND=127.0.0.1:0
export ROTHCOLD_HOST_INTEGRATION_BIND=127.0.0.1:0
export ROTHCOLD_HOST_INTEGRATION_HOST=hermes.fixture.example:8443
server/target/debug/rothcold-agent noise-pin
server/target/debug/rothcold-agent create-account fixture-owner
server/target/debug/rothcold-agent
```

`noise-pin` prints only the public pin. Save that value independently for each fixture client; the server does not replace a missing identity on startup. `create-account USERNAME` and `reset-password` are local executable commands, not network endpoints. Restrict control of the service UID and database credentials to the administrator. Password is read from stdin (TTY echo disabled; a protected credential pipe also works), not argv, env, URL or a HTTP route. Avoid shell tracing, shell history and terminal/session recording for commands supplying secrets. Password reset invalidates all existing device sessions, including currently open connections on their next operation; it does not revoke the Hermes integration. To rotate or revoke Hermes use an already authenticated device. Integration tokens are presented once and must not be logged.

With a current owner device, use **Settings → Password** on Hosted Web for a self-service change (see the [frozen Noise contract](host-password-change.md)). This never writes a deployment/bootstrap password file. Use local `reset-password` only for administrative recovery, with the intended account's service configuration and protected stdin. No public reset exists.

## Private file recovery scope

Incomplete device uploads use private temporary files. Cancellation/failure removes the pending file, and hosted startup removes abandoned device temporaries while holding the workspace lock. Only committed database metadata can authorize a download or link a blob to a turn. An interrupted database/filesystem commit can leave a private, unreferenced UUID blob; this development slice does not delete a possibly committed UUID path. Scheduled quota, retention and store-aware reclamation of unlinked blobs are M4 work.

## Verify a built candidate

- `script/test-host-runtime` runs the actual server and typed V1 native and browser transports, with a private `--network none` Docker PostgreSQL 17 using an isolated Unix socket, and puts Noise and the integration listener in a second disposable Linux network namespace. The test reserves only that namespace's legacy port to prove hosted startup never needs it. It covers owner password change and local admin recovery, responder and connector scoping, browser proof replay, private file transfers and mid-download revocation, latest history on 1/48/128 turns, a changed older turn, reset and restart, connect/claim/live approval/final/Inbox, and device-side integration revoke against the old connector handle. Calling the local integration leg directly checks the normal router and PostgreSQL mutations, not HTTPS trust or the actual Gateway.
- `script/test-host-m0` checks the same Noise transport at two configured endpoints and asserts a wrong pin does not let the client send account credentials. `script/test-host-store` covers the shared password-attempt budget and concurrent PostgreSQL reset/revocation fences; `script/test-host-bridge` covers the integration transport and grant/claim authorization separately. `SCREENSHOTS=1 ROTHCOLD_HOST_BINARY=<normal-release-binary> script/test-web-hosted` verifies the real browser Settings form, all-browser sign-out and lost-receipt behavior, with empty fields in desktop and mobile screenshots.
- For a synthetic automation client use the existing `noise-fixture` JSON-line example with the native address and hex public pin as its two args. On one pipe send `login_native_password` with the pin byte array, synthetic username/password and device name, then `integration_status` or `issue_integration`. Keep the input and output private. See [the frozen wire test](../server/noise-protocol/tests/host_v1.rs) and [history handoff plan](thread-history-plan.md) for Mac. Neither this fixture nor the shared Rust tests exercise Keychain, iOS ingress, Chromium UI, mobile networking or a live Gateway; validate those on their intended lanes.
