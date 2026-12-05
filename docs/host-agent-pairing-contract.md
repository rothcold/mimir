# Hosted agent pairing v1

Pairing is off by default. Enable `ROTHCOLD_HOST_AGENT_PAIRING=1` only on isolated Hosted with a configured, trusted HTTPS browser Origin and a different integration origin. Invalid pairing configuration fails before opening or migrating the workspace database. The verified Noise status advertises `agent_pairing_v1` only when enabled; browser and native account operations never use connector HTTPS. Existing manual grant and self-hosted adapter contracts are unchanged.

## Connector HTTPS (Hermes only)

Use the fixed, trusted integration origin, with the configured exact Host, no Origin, redirects, forwarding discovery or query strings. Both requests are bounded JSON POSTs and replies are `Cache-Control: no-store`.

| Request | Successful response |
| --- | --- |
| `/pair/v1/start` with `{"platform":"hermes","instance_name":"My laptop"}` | `device_code`, `user_code`, `verification_uri_complete`, `expires_in:600`, `interval:5` |
| `/pair/v1/poll` with `{}` and `Authorization: Bearer <device_code>` | `{"status":"pending"}`, `denied`, `expired`, `consumed`, or `{"status":"approved","integration_token":"…"}` |

An explicit repeat of `/rothcold-connect` requests a fresh code. For an unfinished request Hermes sends its private device code as `Authorization: Bearer <previous-device-code>` on `/pair/v1/start`, using the same start quota. Host invalidates the old code, previews and any unactivated candidate in the same transaction as issuing the new pair. It never selects an old request by instance name, IP or public code. An activated request returns `409` without changing its workspace grant. Hermes must not retry unauthenticated on an error. An expired pending request may start anew; a confirmed active connection must first be disconnected explicitly in its own workspace.

Only the `XXXX-XXXX` public code goes in the trusted first-party Web link: `<browser-origin>/connect#pair=<code>`. The label is connector-provided, not an identity. Device and candidate credentials are independent 256-bit secrets kept out of URLs and logs. On HTTP 429, honor `Retry-After`; poll intervals increase after early polls. Public pairing has a separate bounded body reader and PostgreSQL worker, with short lock and statement timeouts; it does not use delivery slots. A request charges its per-source and global quota together or neither. There is also a global live-request cap and an authenticated short-code preview limit. To preserve per-client limits behind HTTPS ingress, only the trusted local proxy may reach this listener: forward `/pair/v1/` there and **overwrite** `X-Rothcold-Pairing-Client-IP` with the verified peer IP (e.g. nginx `$remote_addr`, not a public forwarding header). Without it, the actual TCP peer shares one bucket. The bridge ignores `X-Forwarded-For` and does not honor the pairing-source header from a non-loopback peer. Never proxy these routes on the Web edge or log the request headers or bodies.

Persist an approved token privately before using normal `/integration/v1/connect`. The poll releases the candidate only once. If that response is lost, start a new pairing; the old grant remains active. Pending candidates cannot authenticate other operations or `push_only`. A normal connect activates the candidate atomically if the approval, approving device, lifetime and observed grant generation are still valid. A lost connect response is recovered by reconnecting with that same persisted token (no grant reissue). Existing delivery, original-claim final fencing, and uncertain-turn recovery rules still apply.

## Verified Noise

All operations require a live device. Keys below are JSON fields in v1 typed records, with the operation as `type`:

| Request | Outcome |
| --- | --- |
| `agent_pair_preview {user_code}` | `agent_pair_preview {instance_name,platform,user_code,expires_at,workspace,replacing,generation}` |
| `agent_pair_decide {user_code,generation,decision:"allow"\|"deny"}` | `ok` |
| `agent_pair_progress {user_code}` | `agent_pair_progress {status:"waiting"\|"connecting"\|"connected"\|"denied"\|"expired"\|"superseded"}` |
| `agent_pair_cancel {user_code}` | `ok` |
| `agent_connection {}` | `agent_connection {generation,bound,instance_name,last_seen,presence?,source_ip?}`; the name and contact time may be `null` |
| `agent_disconnect {generation}` | `ok` |

Preview does not approve a request. Use its opaque generation only for that code, on the same account/device; explicitly confirm replacement when `replacing` is true. Conflicts require a fresh preview, never automatic reapproval. A decision binds the request to its approving account. A pending preview or canceled candidate cannot replace a connection. `waiting` is pre-activation and cancellable. `connecting` means the candidate already activated; cancellation cannot restore the prior grant, so use connection management. `connected` means the activated grant's **current normal connection** has successfully called `/integration/v1/claim` (an empty poll is sufficient), not merely connected, updated a profile, or set `last_seen`. Disconnect uses its own opaque account/device-bound generation from `agent_connection`. Manual rotation, revocation or another candidate activation supersedes the prior generation.

Settings polls `agent_connection` over verified Noise. `presence` is `waiting` for a live, approved but unactivated request in an unbound workspace, `connecting` for a recently active new consumer before its first successful claim, `connected` for a successful normal task poll on the current handle within 30 seconds, `offline` for an inactive bound grant, or `disconnected` without a binding or approval. An older Host that returns only `bound` is shown as authorized, not online. Push-only calls never establish presence. The last observed claim IP is private to the current account and grant; it is display metadata, not identity or authorization. On proxy paths without trusted peer reporting the address is unknown. Disconnect clears the binding and its display metadata together.

## Storage and rollback

Pairing installs optional control migration `host-store/pairing/001.sql` plus backward-compatible nullable poll time/IP columns from `002.sql`, under private `rothcold_host`, separately from workspace schema v7 and onboarding. There are no per-workspace DDL changes or pending credentials in grant routes. Disabling pairing stops new routes, Noise operations and candidate activation; previously activated grants remain ordinary manual-compatible grants. For a rollback that must discard unfinished requests, stop Hosted and clear pairing requests and preview/rate state from the optional schema before re-enabling (or drop only the four pairing tables and their separate version marker). Restoring the previous Hosted binary does not need a downgrade of base schema v7; any manual generation change still fences stale activations if pairing is re-enabled. No migration or deployment is implied by this contract.
