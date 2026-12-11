# Hosted account deletion and first password: Noise v1 contract

An owner deletes their own Hosted account from Settings on Web or iPhone. The request goes over verified Noise only, after native sign-in/resume or browser registration/resume. There is no HTTP route, operator CLI or cooling-off period. This meets App Store Review Guideline 5.1.1(v).

## Capabilities

| Capability | Advertised when |
| --- | --- |
| `set_password_v1` | Always on Hosted. |
| `delete_account_v1` | Only when the operator sets `ROTHCOLD_HOST_DELETION_LEDGER`. Without the ledger a restored backup could bring a deleted account back, so the Host refuses `delete_account` with `invalid`. |

Self-hosted servers advertise neither and reject both requests.

## Requests

```json
{"type":"set_password","new_password":"<new>"}
{"type":"delete_account","password":"<current>"}
```

The authenticated device identifies the account. Do not send a username, pin, device ID, credential or token. Use the same password rules as [password change](host-password-change.md): at least 12 Unicode scalar values and at most 512 UTF-8 bytes for a new password, nonempty and at most 512 bytes for the current one. Do not trim or store either value.

### `set_password`

Only for an account without a password, such as one created with GitHub. Existing devices stay signed in and the account epoch does not change. The result is `{"type":"password_set"}`. An account that already has a password gets `conflict`; use `change_password`.

### `delete_account`

The account must have a password. A GitHub-only account sets one first with `set_password`; until then the Host returns `conflict`. Password checks share the account-wide limit of eight attempts per 60 seconds with sign-in and password change.

| Result | Client behavior |
| --- | --- |
| `{"type":"account_deleted"}` | Commit succeeded. Discard the device credential and all cached workspace data. Return to sign-in. |
| `invalid` | Wrong password or input outside the rules. The device stays signed in. |
| `rate_limited` | Wait before trying again. The device stays signed in. |
| `conflict` | The account has no password. Show the set-password step. |
| `unauthorized` | No live device, or a concurrent password reset or change. End the local session. Do not retry. |
| Receipt lost, or `storage` after submission | Outcome unknown. Never retry automatically. Discard the local session and tell the owner to sign in: if sign-in denies the password, the account was deleted. |

## What the Host deletes

In one PostgreSQL transaction, the Host deletes the account row, its device and Hermes grant routes, its workspace schema (threads, turns, Inbox, devices, grant, profiles, attachment records, push handles and the knowledge base records: libraries, proposals, conflicts, attachment links and push records), its onboarding identities (email and GitHub ID), its agent pairing state and all its knowledge Git keys (user keys, Agent keys and revoked Agent keys). The transaction rechecks the device and the account epoch after the password check. Every connected device, the Hermes connector and every Git session fail their next operation, because each operation first resolves the account or the key.

After the commit, the Host removes the account's private file directory `workspaces/<account>/`, which also holds its knowledge repositories. For the owner migrated from a single-account Host, it also removes `attachments/`. If that fails, it logs the account ID and removes the directories again at the next start.

## Deletion ledger

`ROTHCOLD_HOST_DELETION_LEDGER` is the absolute path of a private (`0600`, service-owned) file outside `ROTHCOLD_HOST_DATA_DIR`. Keep it out of the database and data-directory backups, on storage that survives a restore.

- The Host appends the account ID (32 hex digits and a newline) and calls `fsync` inside the delete transaction, before the commit. If the write fails, the deletion rolls back and the owner gets `storage`.
- At startup the Host reads the ledger and deletes again every listed account that exists, for example after a restore from an older backup. It also removes their file directories.
- If the commit fails after the write, the next start deletes the account. The owner asked for deletion with the correct password, so this is intended.
- If the file does not exist at startup, the Host creates it empty and prints a warning. Deletions recorded in a lost ledger cannot be enforced. Do not count such a start as restore acceptance.
- A last line without a newline or a line that is not an account ID stops startup. Inspect the file; do not delete it.

Encrypted backups can still contain a deleted account for up to 30 days, until backup rotation removes it. Settings tells the owner this before deletion.

## Tests

`script/test-host-store` covers the store transaction, password and rollback rules, and ledger purge. `script/test-host-runtime` runs the normal binary over Noise: no ledger, a ledger inside the data directory, deletion, other devices signed out, file removal, and a database restored from before the deletion. `SCREENSHOTS=1 script/test-web-host` covers the Web Settings section. The Swift client and its [shared vectors](../server/noise-protocol/vectors/host-account-v1.json) need `script/test-ios` on a Mac; no native device acceptance is part of this change.
