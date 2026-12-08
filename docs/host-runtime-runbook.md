# Official Host runtime — isolated development

This runbook is for an empty, synthetic workspace. It is not production deployment or release approval. Use a dedicated PostgreSQL 17 database, dedicated private data directory and new synthetic account. Never point these steps at an owner's existing workspace or Hermes profile. Hosted mode does not open SQLite or run `/adapter/*`; self-hosting stays separate.

## Local process configuration

| Variable | Meaning |
| --- | --- |
| `ROTHCOLD_AGENT_MODE=hosted` | Explicitly select hosted mode; unset or `selfhost` keeps the original server mode. |
| `ROTHCOLD_HOST_DATA_DIR` | Dedicated 0700 directory owned by the service UID, below a private parent. Contains the Noise identity and private blobs; never serve it as a static root. |
| `ROTHCOLD_HOST_DATABASE_URL` | Dedicated PostgreSQL connection string, injected from protected service configuration, not argv. The runtime uses the local/trusted PostgreSQL transport (`NoTls`); use a private Unix socket, not a plaintext connection across an untrusted network. Use a service role with `CREATE` on the dedicated database for private schemas and permission to create the fresh `public.host_schema` downgrade guard. It must own the legacy hosted objects for migration and the new control and workspace schemas for runtime use; do not grant other roles access within those schemas. The application does not require superuser access. |
| `ROTHCOLD_HOST_DELETION_LEDGER` | Unset: owners cannot delete their accounts. Set an absolute path to a private `0600` file outside the data directory and outside its backups to enable [account deletion](host-account-deletion.md). The Host records each deletion there and, at startup, deletes again any listed account found in a restored database. A missing file is created with a warning. |
| `ROTHCOLD_HOST_INVITES` | Unset or `0`: anyone can register while registration is enabled. Set `1` to require a single-use [invite](host-onboarding.md#invites) for every new account. Requires `ROTHCOLD_HOST_REGISTRATION`; the Host does not start otherwise. |
| `ROTHCOLD_HOST_HEALTH` | Unset or `0`: disabled. Set `1` on the Hosted service to enable the private local probes below. No TCP port or HTTP route is added. |
| `ROTHCOLD_NOISE_NATIVE_BIND` | Explicit unicast `IP:port`. Use `127.0.0.1:0` in this fixture; the default is `127.0.0.1:8768`. This is a listen address, not the advertised endpoint. |
| `ROTHCOLD_NOISE_WS_BIND`, `ROTHCOLD_NOISE_WS_HOST`, `ROTHCOLD_NOISE_WS_ORIGIN` | Optional browser hop; configure all three or none. The bind is loopback; the Host and HTTPS Origin are exact configured authorities. Use trusted WSS ingress and preserve the exact configured headers. |
| `ROTHCOLD_HOST_INTEGRATION_BIND`, `ROTHCOLD_HOST_INTEGRATION_HOST` | Separate dedicated loopback `IP:port` (not 8766) and exact Host authority forwarded by the trusted HTTPS ingress. Only `/integration/v1/*` belongs here. Do not route `/adapter/*` or Noise here. |

Only the trusted HTTPS ingress talks to the loopback integration listener; it terminates TLS and routes the integration origin using the exact configured Host. Do not expose the local cleartext listener to remote consumers or untrusted users on the same machine. No `X-Forwarded-*` field grants authentication. The Hermes consumer uses ordinary HTTPS certificate/hostname verification at its configurable remote origin; no subnet or source IP authorizes it. See [the outbound integration contract](host-hermes-integration.md).

Native Noise verifies the independently distributed responder pin before account login. Browser ingress verifies exact Host and Origin, and the client also verifies the pinned Noise responder and signs the current handshake with its device key. Advertised client hostnames, port and public pin come from trusted deployment configuration, not the listeners or first-seen keys.

## Local health probes

After startup recovery, a Host started with `ROTHCOLD_HOST_HEALTH=1` answers probes on `.host-health.sock` (mode `0600`) inside its service-owned `0700` data directory. Run the following as the service UID with `ROTHCOLD_AGENT_MODE=hosted` and `ROTHCOLD_HOST_DATA_DIR` set. The probe process needs no database URL, owner password, device or Hermes grant.

```sh
rothcold-agent health live
rothcold-agent health ready
```

Exit 0 and `live` mean the service responds locally. Exit 0 and `ready` additionally mean its workspace executor completed a read of the private schema marker on its own writable PostgreSQL primary connection. A locked database, busy executor, missing socket or timeout returns a nonzero status. A readiness failure alone is not a reason to restart: stop admitting new traffic, then check the database and queue. Allow time for startup migrations before checking liveness. The client deadline is three seconds. Neither probe tests public ingress, SMTP, APNs, disk capacity, recovery freshness or billing.

Never forward this socket through an ingress, copy it into a backup, or assign its reserved filename to another service. A stale socket from this instance is replaced on restart under the workspace lock. A live socket, regular file or symlink at that path stops startup instead. Disabled mode uses no probe listener.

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

`noise-pin` prints only the public pin. Save that value independently for each fixture client; the server does not replace a missing identity on startup. `create-account USERNAME` is local bootstrap for an empty hosted database, not a network endpoint. `reset-password` is local and requires exactly one account; use `reset-password USERNAME` to explicitly choose an account in a multi-account database. Restrict control of the service UID and database credentials to the administrator. Password is read from stdin (TTY echo disabled; a protected credential pipe also works), not argv, env, URL or an HTTP route. Avoid shell tracing, shell history and terminal/session recording for commands supplying secrets. Password reset invalidates every device for that account, including open connections on their next operation; it does not revoke its Hermes grant or another account's devices. To rotate or revoke Hermes, use an already authenticated device for that account. Integration tokens are presented once and must not be logged.

`invite create [DAYS]` prints one operator invite code (default 14 days, at most 90) on stdout, and its ID and expiry on stderr. Share it as `https://<official Web origin>/#invite=CODE`. `invite list` shows the unexpired and used invites of every issuer; `invite revoke ID` deletes an unused invite; `invite allowance USERNAME COUNT` sets how many invites one account can hold (default 3, at most 1000). These commands read only `ROTHCOLD_HOST_DATABASE_URL` and need the onboarding schema that the Host installs when it starts with registration enabled.

With a current owner device, use **Settings → Password** on Hosted Web for a self-service change when the account has a password (see the [frozen Noise contract](host-password-change.md)). This never writes a deployment/bootstrap password file. Use the local reset only for administrative recovery, with the intended database and exact account, and protected stdin. For a forgotten password on an SMTP-enabled Host, use [Forgot password](host-onboarding.md#forgotten-password) from signed-out Web or iPhone. The operator CLI is not exposed to the network.

## Rehearse an M2 upgrade with a synthetic backup

Stop old hosted writers before the rehearsal. If registration is opted in, invalid [onboarding configuration](host-onboarding.md#operator-configuration) fails preflight without opening PostgreSQL or modifying the workspace; this is not a rollback after a successful migration. Use an isolated copy of the dedicated PostgreSQL database and its matching private data directory, including the original responder identity. PG migration 007 moves the legacy `public` workspace into one private schema in a single transaction, regardless of the connection’s ambient search path. An unknown legacy layout halts migration rather than guessing which data to adopt. It preserves the existing owner credentials, devices, grant, cursors and workspace rows. It refuses legacy databases without exactly one owner; do not create a new account to claim an ownerless database. A blank database instead starts with a control directory and no workspaces. Reopen the migrated fixture with its original Noise pin and device or password; verify IDs and bytes before testing additional accounts. If the rehearsal requires reversal, restore **both** the old database and corresponding private directory before starting the earlier binary. An older binary must not point at the migrated database. `public.host_schema` retains the version-7 downgrade guard; it contains no workspace business data. Restoring the prior pair loses post-backup writes.

An authenticated device and a verified Hermes grant route independently to their account's schema. New workspaces get a new `general`, no legacy records and no grant until an authorized device issues one. The original workspace keeps its `attachments/` directory. New workspaces write to `workspaces/<account UUID without dashes>/attachments/` under the same private root. Never expose that root to Web or split a database from its matching directory.

## Private file recovery scope

Incomplete device uploads use private temporary files. Cancellation or failure removes the pending file. Hosted startup recovers interrupted workspaces and removes abandoned device temporaries only from known attachment namespaces while holding the process directory lock. Only committed metadata in the authenticated workspace can authorize a download or link a blob to a turn. An interrupted database/filesystem commit can leave a private, unreferenced UUID blob; this development slice does not delete a possibly committed UUID path. At publication the workspace lock enforces a 1 GiB total across recorded files, including staged uploads and avatars. An over-limit upload is rejected before its private blob is published. Temporary bytes in active transfers are subject to the separate file-size and concurrency limits. Store-aware reclamation of uploads unlinked for 24 hours and physical orphan cleanup remain M4 work.

## Verify a built candidate

- `script/test-host-runtime` runs the actual server and typed V1 native and browser transports, with a private `--network none` Docker PostgreSQL 17 using an isolated Unix socket, and puts Noise and the integration listener in a second disposable Linux network namespace. The test reserves only that namespace's legacy port to prove hosted startup never needs it. It covers owner password change and local admin recovery, responder and connector scoping, browser proof replay, private file transfers and mid-download revocation, latest history on 1/48/128 turns, a changed older turn, reset and restart, connect/claim/live approval/final/Inbox, and device-side integration revoke against the old connector handle. Calling the local integration leg directly checks the normal router and PostgreSQL mutations, not HTTPS trust or the actual Gateway.
- `script/test-host-m0` checks the same Noise transport at two configured endpoints and asserts a wrong pin does not let the client send account credentials. `script/test-host-store` covers the PG migration, transactional enrollment and account-local device, cursor, grant and late-final boundaries; `script/test-host-bridge` exercises account-isolated connector routes, including with colliding workspace IDs, independent private file bytes, profiles, slash catalogs and live decisions. The typed hosted runtime also checks second-account Native and Browser Noise access without running public registration. These are isolation foundation checks, not M3 Web/iPhone onboarding acceptance. `SCREENSHOTS=1 ROTHCOLD_HOST_BINARY=<normal-release-binary> script/test-web-host` verifies the real browser Settings form, all-browser sign-out and lost-receipt behavior, with empty fields in desktop and mobile screenshots.
- For a synthetic automation client use the existing `noise-fixture` JSON-line example with the native address and hex public pin as its two args. On one pipe send `login_native_password` with the pin byte array, synthetic username/password and device name, then `integration_status` or `issue_integration`. Keep the input and output private. See [the frozen wire test](../server/noise-protocol/tests/host_v1.rs) and [history handoff plan](thread-history-plan.md) for Mac. Neither this fixture nor the shared Rust tests exercise Keychain, iOS ingress, Chromium UI, mobile networking or a live Gateway; validate those on their intended lanes.
