# Linux manual handtest: isolated official Host (M0–M2)

This is an operator-started handoff, not a deployment or the automatic, throwaway `script/test-host-e2e` gate. **Do not start a leave-running instance until the integration owner approves the exact tested commit and provides its staged artifacts.** Do not reuse the v0.4.0 workspace, credentials, port, ingress, TLS keys, or Hermes profile. Do not buy a domain, edit the firewall or existing ingress, install a system CA, or use actual customer data, model credentials, or hosted devices.

## Stage only the gate's artifacts

Dependencies: non-root Linux operator allowed to use the local default Docker Unix socket, cached `postgres:17`, `psql` and `pg_dump` 17 or newer, Python 3.11+, OpenSSL with strict verification, and the tested Node **26.14.0** executable. Commands use only the local default Docker Unix socket; the database has no TCP or publishing and the harness never pulls images. Choose a short, new absolute directory under an operator-owned private parent (not inside the live workspace). Keep private state on a local disk.

The gate owner provides a complete source commit SHA, a bundle and its manifest. The bundle is not another checkout, is not built by the operator harness, and has this layout:

```text
rothcold-agent                 # tested integrated server binary
LICENSE                       # server license
web/server.mjs                 # from the same tested Web stage
web/deployment.mjs
web/default-web-config.json
web/dist/                     # built assets, LICENSE/notices as produced by the Web build
adapter/hermes_mimir-….whl
adapter/stage_wheel.py         # verified wheel stager from that same integrated commit
```

Only the gate owner should run `script/host-handtest manifest "$APPROVED_SHA" "$BUNDLE" "$MANIFEST"` **after** verifying the provenance and testing the binary, Web stage and wheel. The manifest is a digest record, not a signature or test. Obtain it and the commit from the owner over a trusted channel. Do not overwrite it to make a mismatched bundle pass. The harness checks every file before copying and checks the staged copies again before start; it rejects missing files, symlinks and other bundle layouts. Set `APPROVED_SHA`, `BUNDLE`, `MANIFEST`, `NODE` (absolute path) and `WORKSPACE` from those approved paths; they contain no credentials.

```sh
script/host-handtest init "$WORKSPACE" --approved-commit "$APPROVED_SHA" \
    --bundle "$BUNDLE" --manifest "$MANIFEST" --node "$NODE"
script/host-handtest start "$WORKSPACE" --approved-commit "$APPROVED_SHA"
script/host-handtest status "$WORKSPACE"
script/host-handtest probe "$WORKSPACE"
```

`init` creates private files and reserves **numbers** for seven distinct high ports, not long-lived sockets. If an unrelated process takes one between `init` and `start`, startup must fail; **do not** stop the other process. Prepare a new slot if needed. `start` creates a PostgreSQL 17 container and volume named after a random workspace ID, both verified by their handtest label. PostgreSQL uses a private `0700` Unix socket only, SCRAM, a new unrelated generated DB password, and no host network. PID 1 must be the final PostgreSQL process. Do not put the DB password or DSN in an export, command line, history, or transcript. The harness injects the DSN into a minimal child environment and supplies passwords via private files/stdin. Private logs are for local troubleshooting only, not handoff artifacts. The server is started in hosted mode and never opens SQLite. The harness does not start Hermes and does not create an integration grant.

## Verify the client boundaries before using passwords

`probe` is a separate client process: it validates TLS and checks the public pin in `/backends.json` against the local pin file, checks the correct same-origin WSS upgrade and wrong Origin rejection, checks exact Host and missing integration authority rejection, and checks that the hosted integration doesn't serve `/adapter/connect`. It checks native TCP reachability, not native application authorization. On loopback it verifies all three forwarders reject source `127.0.0.2`. This does not replace the typed Noise Status/wrong-pin or E2E tests. `status` reports the HTTPS Web origin, native `IP:port`, and a **separate** HTTPS integration origin. Native forwards raw Noise TCP, never TLS. Backend Web, WSS and integration listeners bind loopback; the fixed private forwarding routes do not accept targets selected by requests.

- **Browser TLS, loopback:** Generated per-workspace TLS identity (valid at most 14 days, SAN `127.0.0.1`). The generated root's private key is deleted after signing. Use a disposable browser home and that browser's private trust store. For Chromium on Linux, initialize an NSS DB and add only the generated CA there; use the disposable home and user-data directory for this one launch. Do not bypass certificate errors or import the CA into your normal profile. If your browser build uses a different trust mechanism, use an operator-provided already-trusted test certificate or stop.

  ```sh
  umask 077
  mkdir -m 700 "$WORKSPACE/browser" "$WORKSPACE/browser/.pki" "$WORKSPACE/browser/.pki/nssdb"
  certutil -N --empty-password -d "sql:$WORKSPACE/browser/.pki/nssdb"
  certutil -A -d "sql:$WORKSPACE/browser/.pki/nssdb" -n 'Rothcold handtest' -t 'C,,' \
      -i "$WORKSPACE/tls/ca.pem"
  HOME="$WORKSPACE/browser" chromium --user-data-dir="$WORKSPACE/browser/user-data" "$WEB_ORIGIN"
  ```

  Do not sign into this Chromium profile's cloud sync. Use only the fresh account and test data. For the narrow native manual path, compare the full 64-character public pin in `$WORKSPACE/public-pin` from the operator's local console against the trusted client configuration; do not obtain the expected pin from the connection being verified. Compare the same pin with the verified Web configuration. A wrong pin must fail before password bytes. The native client must actually support the hosted v1 capability; an older client that prompts for a self-host token is not a successful test.
- **Optional LAN / phone:** Only with explicit operator approval during `init`, set `--lan-bind` to a locally assigned RFC1918 IPv4 and `--lan-peer` to the exact distinct approved RFC1918 client address. Supply `--tls-cert`, `--tls-key`, `--tls-ca` for this intended test purpose, with matching IP SAN, matching unencrypted operator-readable `0600` key, and chain the intended clients already trust. The harness references these files without copying the key, checking strict TLS for the IP before it starts. Do not reuse a production CA private key. No wildcards, public addresses, broad subnets, or firewall edits. The forwarder allows only the bind address (local probe) and the chosen peer, and checks source before accepting TLS or forwarding native bytes. From **the allowed peer**, verify TLS endpoint identity (normal browser indicators, no bypass), the public config pin, and native Noise identity; from **a different LAN source** confirm all three connections fail before TLS/application bytes. IP ACL is additional network restriction, not proof of user or device identity. Stop if addressing, local trust, or the independent denied-source check is unavailable. No claim of physical iOS acceptance from the harness.

The account name and the path to its protected password file are printed (not the password). Read only that file locally in a private, nonshared session or use the local clipboard on an isolated desktop, then enter it directly into the verified sign-in form. For example, an operator with Wayland can use `wl-copy < "$WORKSPACE/private/account"` and clear it immediately with `wl-copy --clear`; do not use clipboard history/sync or capture the login field. Never `cat` credentials into shared terminals, logs, or assistant transcripts. `script/host-handtest rotate-account "$WORKSPACE"` is a deliberate operator action, passes a newly generated password via stdin, and replaces the protected account file only on success. Confirm existing devices must sign in again while integration authorization remains separate. If a crash leaves `private/account-next`, do not guess which credential committed or blindly rotate again: treat the slot as requiring local recovery (or stop, back up, and explicitly recreate a disposable workspace).

On a candidate with the hosted password-change capability, **Settings → Password** changes the password in PostgreSQL via verified Noise. It does **not** update the handtest `private/account` file created at initialization; that file may now contain the old password. Do not edit it to match Web or use it as proof of the current password. The user signs in with their chosen password. If it is forgotten, the operator can still use the deliberate `rotate-account` command above in the intended slot (local admin reset). A successful change signs out all devices without changing stored workspace data or a current Hermes grant. If the Web receipt is lost, try the new password first at normal sign-in; never blindly resubmit the change.

## Use an isolated Hermes profile, only with owner consent

Use the independently verified Hermes source and its existing venv; do not inspect the live profile or install to the venv. Create `hermes/home`, `hermes/profile`, `hermes/profile/plugins`, `hermes/run`, and `hermes/tmp` under the private workspace with mode `0700`. Stage the single approved wheel with the staged verifier:

```sh
"$HERMES_SOURCE/venv/bin/python" -B -I -S "$WORKSPACE/stage/adapter/stage_wheel.py" \
    "$WORKSPACE"/stage/adapter/hermes_mimir-*.whl "$WORKSPACE/hermes/profile/plugins"
```

In that new `HERMES_HOME`, enable only the `mimir` platform and plugin in its `config.yaml` (`plugins.isolation: in_process`, `plugins.enabled: [mimir]`, `gateway.multiplex_profiles: false`, `platforms.mimir.enabled: true`, `platforms.api_server.enabled: false`, `platform_toolsets.mimir: [mimir_workspace]`). Use only the approved disposable test-model endpoint/configuration from the integration gate; do not start Gateway on a profile that has any provider egress or any real credentials. In a clean environment use the private `HOME`, `HERMES_HOME`, `TMPDIR`, `HERMES_GATEWAY_LOCK_DIR`, no source-checkout `.env`, and the verified CA path in `SSL_CERT_FILE` (private-process trust only). Run Gateway in the foreground in a separate operator session, and stop it before stopping the Host. The synthetic automatic Gateway gate remains separate; the manual harness deliberately does not launch, rebind, or revoke Hermes on behalf of the owner.

Only after verifying endpoints, sign in and explicitly use **Settings → Integration → Connect Hermes**. In the disposable profile's `0600` `.env`, enter `ROTHCOLD_AGENT_MODE=hosted`, `ROTHCOLD_AGENT_INTEGRATION_ENDPOINT` as the exact HTTPS **origin** reported by `status` (no `/integration/v1` suffix), and `ROTHCOLD_AGENT_INTEGRATION_TOKEN` directly via a private non-logging editor, without argv, history, export lines in your main shell, or screenshots. The token is shown once; hide it after copying and clear any private clipboard. Do not copy it to Web config or the handoff. Explicit rotate/revoke is independent of device logout. Verify offline FIFO, reconnect, late final appearing on the same turn, attachments via Noise, live approval and revoke fencing, then newest-page and older-page history, read receipts, and device revocation. Never silently replay ambiguous claims.

## Historical upgrade and rollback for message times (006)

- Stop/park all writers first. Keep a verified pre-upgrade PostgreSQL backup and the matching workspace files (including the Noise identity and attachments) and deployment configuration. For this isolated handtest, `script/host-handtest stop` captures the private database and workspace backup; do not use `reset` to upgrade. Validate restore into a separate disposable workspace before replacing a service.
- The M2 normal binary applies Hosted migration 006 automatically and transactionally under the schema lock. Confirm `max(version)` in `host_schema` is 6. It adds nullable columns and sets enqueue/first-activity defaults for future inserts; existing rows remain unknown. Historical imports must write the timestamp columns explicitly (`NULL` where not known), not rely on insert defaults. No backfill job is needed. Deploy the Web independently if needed: older Web may ignore the new fields, and newer Web shows times as unrecorded when talking to an older supported binary.
- The earlier normal binary **cannot** open a schema-6 database. Prefer fixing forward when there are new writes. To roll the binary back, first stop writers and preserve a separate backup of the upgraded state; restore the verified pre-006 database and matching workspace together, then start the matching older binary. A snapshot restore does not include post-upgrade writes. Do not delete the schema marker or point an older binary at the upgraded database. If reverting only Web, leave the upgraded database and server in place.
- Separately, a self-hosted server opening a SQLite workspace applies v8 automatically, including v0.4.0 upgrades. Back up that workspace with writers stopped before its separate upgrade; v7-only binaries require the matching pre-upgrade snapshot if rolled back. Hosted mode does not open that SQLite workspace.

## Upgrade and rollback for M3 personal workspaces (007)

- Rehearse only on a matched synthetic M2 database and private directory. Stop Hosted and the connector first, then verify the pre-upgrade backup pair, including the public pin's original Noise identity and attachment bytes. Never run this rehearsal against a personal database, files or credentials.
- The M3 normal binary applies 007 transactionally. The existing legacy owner, devices and Hermes grant keep their workspace and IDs; its existing attachments stay in place. Migration 008 adds nullable `last_active_at` to routed devices. Migrations 009 and 010 add Knowledge tables and Git aliases. Migration 011 sets [thread activity order](noise-client-contract.md#directory-and-inbox-order) in each workspace. Check `max(version)` is 11 in `rothcold_host.schema_version` and 7 in `public.host_schema`; the latter is a compatibility marker, not a second workspace. Do not backfill old activity from device creation or expiry. For a database rollback use a consistent backup, not the previous binary on the upgraded directory. Missing or ambiguous owners stop the upgrade. Validate the old device, pin and grant, then the empty independent workspace, before running any onboarding gate.
- Do not start M2 against v7. On the historical `public` path, the version-7 marker makes M2 refuse before creating legacy tables. Do not remove it or change `search_path` to try an old binary. If downgrade is required, stop all writers, keep a separate backup of the upgraded pair, and restore the verified pre-upgrade PostgreSQL **and matching private files** before starting the M2 binary. Restoring loses every write after that backup. Simply reverting the Web does not require a database downgrade.

## Stop, resume, destructive reset

```sh
script/host-handtest stop "$WORKSPACE"
script/host-handtest start "$WORKSPACE" --approved-commit "$APPROVED_SHA"
```

`stop` first closes ingress and stops only the tracked process groups (PID plus start-time check). Then, with app writers stopped, it stores a private PostgreSQL custom dump plus identity/attachment archive under `backups/` and marks the pair complete before stopping PostgreSQL. Artifacts, volume, backup and credentials stay in place. A backup failure leaves PostgreSQL up and ingress closed; investigate locally and rerun `stop` to finish its backup. Backups include private data and Noise identity, must not be copied to shared storage, and are not an M4 restore rehearsal. Resume reuses the same DB, identity, port choices and stages; no reset occurs. An interrupted first install may have created the account before its local marker was saved; recover only in the intended slot or deliberately prepare a new one.

**Destructive only after `stop`:** `script/host-handtest reset "$WORKSPACE" --confirm "$WORKSPACE_ID"` uses the exact random ID printed by `status`, verifies the owned Docker labels, image/network/binds, and refuses a running instance. It deletes that slot including its local backups, container and named volume. Copy any deliberately retained private backups elsewhere before this command. Never add `--force`, delete pools by name prefix, or prune Docker. No service is configured to auto-start with the machine; the authorized handoff owner alone decides when to leave it running.
