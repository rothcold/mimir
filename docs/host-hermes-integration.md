# Official Host: outbound Hermes integration v1

For a new Hosted connection, see the [pairing contract](host-agent-pairing-contract.md), [release prerequisites](../hermes-adapter/connector-release.md) and [isolated acceptance test](host-connect-test.md). The following environment settings are for existing manual installations; the new Web Settings panel does not display credentials.

The `mimir` Gateway plugin runs in one of two modes. Unset `ROTHCOLD_AGENT_MODE`, or set it to `selfhost`, to keep the literal `http://127.0.0.1:8766/adapter/*` listener, exact Origin/Host, and `ROTHCOLD_AGENT_ADAPTER_TOKEN`. To select the official Host explicitly, use these settings in the intended Hermes Gateway's scoped configuration:

| Setting | Hosted value |
| --- | --- |
| `ROTHCOLD_AGENT_MODE` | `hosted` |
| `ROTHCOLD_AGENT_INTEGRATION_ENDPOINT` | The HTTPS origin (scheme, hostname and optional port; e.g. `https://hermes.example.com:8443`). No path other than `/`, username, password, query or fragment. |
| `ROTHCOLD_AGENT_INTEGRATION_TOKEN` | The one-time-displayed integration bearer issued by the Host workspace owner. Protect it in the intended Hermes secret scope; never put it in a URL, logs, model input or a command argument. |
| `ROTHCOLD_AGENT_ALLOWED_USERS` | `owner` |

Enable `mimir` as usual. Do not supply a Host account password, owner token or a client device credential to Hermes. The official connector uses ordinary HTTPS hostname and CA validation (the process trust store), no redirects, and no proxy environment discovery. Host may listen on a different host or network; there is no source IP or subnet proof. No inbound port is needed on Hermes. Configuring hosted settings without hosted mode fails closed, as do invalid or missing hosted settings. No failure switches to `/adapter`.

## Wire

All routes below are under `/integration/v1/`, never `/adapter/`. Every request uses `Authorization: Bearer <integration token>`, and the consumer sends no `Origin`. JSON requests and responses use `application/json` unless noted. A non-2xx response does not confirm a mutation. The server binds the bearer to its active grant generation, verifies the connection on every post-handshake request and also verifies the exact claim on claim-scoped calls, including files. An otherwise valid old grant must fail after revoke or reissue. Never infer authorization from headers alone; check the stored grant, connection and claim against them at the operation boundary.

| Method and route | Request and result |
| --- | --- |
| `POST connect` | `{}` → `{"connection":"opaque-handle"}`. Starts the consumer, does not requeue or reassign any unconfirmed claim. All subsequent requests send that opaque value in `X-Rothcold-Connection`. |
| `POST connect` (standalone push) | `{"push_only":true}` → same result shape. Issues a bounded, short-lived handle for `push` only, without changing the main consumer or claim ownership. The full bearer still grants normal consumer connect; the extra handle scopes a connection, not the bearer itself. |
| `POST claim` | `{backend:"hermes", approvals?:[{id,chat,choices}]}` → `null`, `{id,chat,text,title,attachments,workspace_capability?}`, `{approval,choice,chat}`, or `{sync_profile:true,sync_id}`. With the [knowledge base](#knowledge-base), a turn may also carry `knowledge:true`, and a declared connection may receive `{knowledge_key:true,request_id,reason}`. `id` of a turn is its stable claim UUID. File descriptors reuse legacy `{id,filename,mime,kind,size}`. Choices are drawn from `once`,`session`,`deny` and still tied to one live card. |
| `POST admission` | `{id,accepted}` → JSON acknowledgment. `id` is the claimed turn. |
| `POST update` | `{chat,turn,id,kind,text}` → JSON acknowledgment. Explicit claim `turn` required. `id` identifies the update/card, not the turn. |
| `POST final` | `{chat,id,text}` → JSON acknowledgment. `id` is the claimed turn. Correlated late finals use the original captured connection and original claim; only still-authorized claims can settle. |
| `POST push` | `{chat,id,text}` → JSON acknowledgment. Explicit unsolicited delivery; `id` is the push UUID and identical ID/input is idempotent. Accepts a consumer or valid push-only connection. |
| `POST workspace` | `{chat,turn,capability,action}` → legacy workspace JSON result. The transient accepted-turn capability is still required. A push-only connection never authorizes workspace, delivery, profile or file reads. |
| `POST title-claim`, `POST title-result` | `{}` → `null` or `{claim,text}`; `{claim,title}` → JSON acknowledgment (`title` may be `null`). Use the same consumer connection for both calls; no replay of a title attempt. |
| `POST profile` | `{backend:"hermes",kind:"hermes",name,avatar,sync_id?}` → JSON acknowledgment (`avatar` is a file ID or `null`). |
| `POST avatar` | Raw bounded bytes with `Content-Type` and URL-quoted `X-Rothcold-Filename` → JSON attachment descriptor containing `id`. |
| `POST slash-catalog` | `{catalog}` → JSON acknowledgment; reuses the bounded legacy catalog shape, and publication is independent of delivery. |
| `GET attachments/{id}` | For each claimed `attachments` entry, requires `X-Rothcold-Turn: <turn UUID>` in addition to bearer and original consumer connection. Response is raw bytes (max 25 MiB). The ID must belong to that exact claim; a bearer alone does not grant arbitrary file reads. |

For `workspace`, keep the same authenticated live-owner claim envelope on every page. `action: {"operation":"list_categories"}` returns `{categories:[{id,name}],next_cursor}`. `action: {"operation":"list_threads","category_id":"general"}` returns `{threads:[{id,title,category_id}],next_cursor}`. Omit `cursor` initially; if `next_cursor` is non-null, pass it back as a string with the same operation and category. A cursor is a decimal string from `"1"` through `"9223372036854775807"`, without leading zeros. `category_id` accepts 1 to 36 ASCII letters, digits, hyphens or underscores, including legacy IDs. Pages are limited to 32, ordered by creation sequence, and reflect the current directory rather than a snapshot. The category filter applies before the limit. Missing or archived categories are refused; archived threads are excluded. An active category with no matching threads returns an empty terminal page. These actions expose no history, previews or attachments. The existing `list` action and its response remain unchanged.

Hosted unsolicited delivery must be explicitly marked as a notification by the Gateway or use the standalone sender. Hosted mode rejects an unmarked, uncorrelated send: the pinned Gateway can emit those while recovering a deferred final, and the adapter cannot safely relabel such a final as a new push. Selfhost keeps the legacy bare home-channel behavior.

A consumer receiving `{"connection":"c1"}` sends `X-Rothcold-Connection: c1` with its claim poll. If the poll reserves turn `t1`, the attachment GET uses both `X-Rothcold-Connection: c1` and `X-Rothcold-Turn: t1`; admission, progress and final refer to `t1`, again using `c1`. After a connection failure the adapter clears approval cards and reconnects to poll for new work. It does not resend an unconfirmed claim, admission, title result, workspace action, push, or final. On a reconnect in the same active grant a correlated late final may settle the original turn via `c1`, not the new connection's handle. After the grant is revoked that final is no longer authorized. If an `unknown` turn is blocking later messages, the owner can wait for a still-authorized final or explicitly choose **Stop waiting and continue in this thread** for that turn. This is not a retry, cancellation, or approval. Check workspace state before manually repeating an unconfirmed mutation.

## Knowledge base

For the [knowledge base](knowledge-base-prd.md). Implemented behind `ROTHCOLD_HOST_KNOWLEDGE=1`; see the [checklist](knowledge-base-checklist.md) for what is verified. Decisions are in [ADR 0003](adr/0003-knowledge-git-entry.md) and the [knowledge base contract](knowledge-base-contract.md) (D6, D7, D9 and D10). Hosted only and off by default: the server advertises `knowledge_base_v1` on verified Noise only when the operator enables it on isolated Hosted. When it is off, these routes return `{"status":"disabled"}`, claims carry no knowledge fields and no Git listener runs. Selfhost and `/adapter/*` are unchanged.

Authentication differs from the routes above. Knowledge routes use `Authorization: Bearer <integration token>` and check the current grant generation and the owner's knowledge access for the Agent. They require no `X-Rothcold-Connection` and no claim, so a Hermes background job in a separate worker process can read with the token from the paired store without opening a connection. Never open a normal or push-only connection for these routes. Rotation or disconnect invalidates the token; revoking knowledge access returns `disabled`. Requests are bounded JSON POSTs (64 KiB); JSON responses are bounded at 2 MiB and sent with `Cache-Control: no-store`.

Every JSON response has `status`. Branch on it, not on text:

| `status`         | Meaning                                                                                   |
| ---------------- | ----------------------------------------------------------------------------------------- |
| `ok`             | Success. An empty `results` or `entries` list means there is no match.                    |
| `forbidden`      | The library, path, commit or attachment is not readable by this Agent, or does not exist. |
| `disabled`       | The feature is off or the owner revoked the Agent's knowledge access.                     |
| `not_ready`      | Attachment links are being rebuilt; retry later.                                          |
| `cursor_expired` | The cursor belongs to an older grant, library state or query. Start again.                |
| `stale`          | A key report or conflict registration no longer matches the current request or grant.     |
| `limit`          | A D12 limit applies; the response names the rule and path, not the content.               |

| Request (`POST knowledge`)                                                                        | Result when `ok`                                                                                                                                                                                                                                     |
| ------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `{op:"hello", features:["knowledge_v1"]}`, optionally with the consumer's `X-Rothcold-Connection` | `{enabled, access, key:"none"\|"waiting"\|"registered"\|"failed", git:{known_hosts:[…], identity, proposal_prefix, work_prefix}}`. With the current consumer connection, the server records that this connection accepts `knowledge_key` claim rows. |
| `{op:"libraries"}`                                                                                | `{libraries:[{id, kind:"global"\|"agent", name, commit, clone_url, access:"read_propose"\|"read_write"}]}`. Only the global library and the bound Agent library. `commit` is `null` for an empty library.                                            |
| `{op:"list", library, path, commit?, cursor?}`                                                    | `{library, commit, entries:[{path, kind:"file"\|"directory", size}], next_cursor}`                                                                                                                                                                   |
| `{op:"search", query, library?, cursor?}`                                                         | `{results:[{library, path, commit, line, snippet}], next_cursor}`. `line` and `snippet` are `null` for a path match.                                                                                                                                 |
| `{op:"read", library, path, commit?}`                                                             | `{library, path, commit, size, text, references:[{id, attachment}]}`. `attachment` is `{id,filename,mime,kind,size}` only when the reference is a valid link in the current formal commit, otherwise `null`.                                         |
| `{op:"register_key", request_id, public_key}`                                                     | `{fingerprint}`. Only for the current pending key request of the current grant; `ssh-ed25519` only. A retry of the same request returns the same result.                                                                                             |
| `{op:"stage_conflict", request_id, library, ref, base}`                                           | `{pending}`. `ref` must be the Agent's own `work/` or `proposals/` branch. The server copies the commit to a private ref before it answers; only then may the Agent tell the user.                                                                   |

`POST knowledge/attachment` takes `{library, path, id}` and returns raw bytes (max 25 MiB) with `Content-Type` and URL-quoted `X-Rothcold-Filename`, or a JSON `status` with a 4xx code. The server checks, at the time of the request, that the current formal commit links that attachment from that path and that the Agent can read the library. An attachment ID alone, an old commit, a proposal or a work branch never grants a read.

Claims: a turn row carries `knowledge:true` only when the feature is on and the Agent has access; the adapter then sets one fixed usage hint as the event's `channel_prompt` (D7). A connection declared by `hello` may receive `{knowledge_key:true, request_id, reason:"initial"|"regenerate"}`; an undeclared connection never does, because older adapters treat unknown rows as turns. The row repeats after 60 seconds until `register_key` succeeds. Generate the key once per `request_id` and report the same public key on a repeat. The private key stays on the Agent host (D8).

## Test seam

On Linux run `script/test-host-hermes` with the pinned Hermes source and venv (`HERMES_SOURCE`), uv 0.13.9, Bubblewrap and OpenSSL. The script stages the allowlisted wheel and creates a disposable profile, model, CA and synthetic HTTPS endpoint in its own loopback-only network namespace. The Gateway exercise checks untrusted CA and wrong-host rejection, redirects, bounded chunked JSON, offline FIFO, media, title generation, profile, catalog, workspace tool and progress, standalone push, a same-grant reconnect with a lost final receipt, and revocation. Use `script/test-gateway` separately for the unchanged selfhost listener. Neither of these tests checks PostgreSQL persistence.

### Automated PostgreSQL acceptance

Build the normal release binary and typed `noise-fixture` example from **the same integrated revision** as the hosted Noise codec and bridge. With the required pinned tools on `PATH`, use:

```sh
HOST_BINARY=/path/to/rothcold-agent \
HOST_NOISE_FIXTURE=/path/to/noise-fixture \
HERMES_SOURCE=/path/to/pinned-hermes \
script/test-host-e2e
```

The executable defaults are `server/target/release/rothcold-agent` and `server/target/release/examples/noise-fixture`. The script requires the cached `postgres:17` Docker image and Linux with unprivileged user/network namespaces, veth, nftables, Bubblewrap and OpenSSL. It attaches no test process to a live listener. PostgreSQL has no TCP listener, stores data on disposable tmpfs, and exposes its Unix socket only in a mode-0700 temporary workspace. Inside two Linux network namespaces, Hermes can reach only its local fixture model and the Host’s private HTTPS ingress. Ingress terminates TLS and passes bytes unchanged to the normal Host’s integration listener. The adapter uses the disposable CA and verifies `integration.rothcold.test`; no system trust store is changed.

For the M1 Web gate, set `PLAYWRIGHT_DIR` to the installed Playwright package directory, `CHROMIUM` to the local Chromium executable, add Node 26.14.0 to `PATH`, and append `--web` to the command. This variant builds and stages the standalone Node Web app with frozen offline dependencies and requires NSS `certutil` to trust the disposable CA in a fresh Chromium home. In the *same empty PostgreSQL workspace*, Chromium signs in with the synthetic username/password over pinned Noise. The native fixture issues the legacy grant without exposing it in the browser. The Gateway connects, Chromium submits the first prompt and verifies the final in the original thread, and the pinned native observer checks the same turn and continues the FIFO/revocation cases. This legacy test does not exercise one-prompt installation. The fixture does not take screenshots or save browser traces; the grant and password only cross processes through private files/stdin.

Without `--web`, the native observer verifies the responder pin before sending a synthetic password, issues and revokes the one-time grant, and reads the exact original thread. The checks cover first delivery, offline FIFO, same-grant reconnect with a correlated late final, revocation on an already-connected TLS socket, rebind with no recovered-final push or duplicate Inbox entry, explicit release of the still-unknown turn, and an explicit standalone push. The script tears down its Gateway, namespaces and database; it must not leave a workspace for manual testing. The native-only pass is not a Web sign-in result. Neither automated mode is manual Web or iPhone acceptance.

### Manual Web handoff

Use a **separately staged** empty disposable PostgreSQL workspace, not the automated fixture’s data or the v0.4 workspace. The operator should record the integrated binary/Web revision and provide a private HTTPS browser entry and its exact WSS origin, the independently supplied responder pin, and private access to the temporary account password. Prepare the empty workspace with `rothcold-agent create-account USERNAME` (password via stdin) and obtain its public pin with `rothcold-agent noise-pin` under the same hosted settings. The manual harness must have the smoke fixture’s transport boundaries: HTTPS with hostname-checked private CA, the configured exact browser Host/Origin, and isolated outbound Hermes ingress.

For a pairing-enabled release with verified distribution, sign in and copy the single sentence from Settings → Connect agent into the intended Hermes. Open its first-party link, compare the code and workspace, and explicitly approve. Wait for the first normal Gateway poll before sending a test task; record its result in the original thread. For a legacy-protocol test, use a disposable native owner device and keep its integration token in the connector's protected environment, not in the Web UI or test evidence. Then stop only this test Gateway, send two messages to one thread, start it again, and check their order. Revoke while a turn is in progress, check that the browser session stays active and that the thread shows the unresolved turn, then rebind and verify the queue remains blocked until the exact turn is explicitly released. Record the observed outcome, not credentials or private logs. Stop all disposable services at the end. The automated binary/observer evidence and manual browser evidence should be reported separately.
