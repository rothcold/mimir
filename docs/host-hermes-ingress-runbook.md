# Official Host: private Hermes ingress (M0–M2)

This is a disposable Linux fixture and configuration guide, not deployment approval. Use the [Hermes v1 contract](host-hermes-integration.md) for connector settings and wire semantics. Do not use the owner's Hermes home, private key, test history or live services.

## Listener and trust boundary

- Run one hosted Rust workspace process with `ROTHCOLD_AGENT_MODE=hosted`, a dedicated PostgreSQL 17 database (`ROTHCOLD_HOST_DATABASE_URL`), and a service-user-owned mode-0700 `ROTHCOLD_HOST_DATA_DIR`. Use a private PostgreSQL Unix socket with a restricted database role; the current executable does not negotiate PostgreSQL TLS. Keep credentials in a restricted service environment, not shell history, command arguments or logs. Backups and availability are outside this runbook.
- Set `ROTHCOLD_HOST_INTEGRATION_BIND`, for example `127.0.0.1:18766`, and `ROTHCOLD_HOST_INTEGRATION_HOST`, for example `integration.example.test:18443`. Only the HTTPS reverse proxy on the Host side may reach this dedicated backend. Do not expose it directly; do not bind or forward `127.0.0.1:8766` in hosted mode. Never route `/integration/v1/` on the browser's business endpoint. The integration router does not expose assets, `/adapter/*`, WSS, or any client business HTTP.
- Configure the browser WSS authorities and exact HTTPS Origin separately, and publish the native Noise endpoint and verified responder pin via the client configuration. Do not reuse either endpoint as the Hermes origin, and do not put a Noise/device credential in Hermes configuration.
- As the local service administrator, attach a private TTY and run `rothcold-agent create-account USERNAME` (or `rothcold-agent reset-password`) with the hosted service environment. Enter the password at the non-echo prompt, not as an argument, inline environment variable, or logged pipe. A noninteractive administrator may supply the one line on stdin from a mode-0600 file accessible only to the administrator; never persist that input in the fixture. This command does not start the listeners. Password reset revokes devices, not the Hermes grant.
- Use a separate Linux network namespace or isolated machine for the synthetic Hermes Gateway. Allow outbound access to the HTTPS proxy on its declared port and to the synthetic model fixture only. A host name such as `integration.example.test` can resolve to an address from TEST-NET in an isolated veth fixture. Do not depend on a shared subnet, an RFC1918 check, or source addresses as authentication. Configure a test leaf certificate with a SAN for that hostname, and trust its disposable CA only in the Hermes fixture (e.g. its `SSL_CERT_FILE`). Never disable TLS verification or change the system trust store. The proxy must preserve `Authorization`, `Host`, `X-Rothcold-Connection`, `X-Rothcold-Turn`, `X-Rothcold-Filename` and `Content-Type`, and must not supply or strip an incoming `Origin` to make a request pass. The backend requires an exact `Host`, rejects `Origin`, and ignores `Forwarded` and `X-Forwarded-*` for authentication.

## Private handtest: same certificate, separate listeners

The handtest Web origin is `https://agent-dev.rothcold.me:8765`; the connector origin is `https://agent-dev.rothcold.me:8769`. The ports are part of the authority. Set `ROTHCOLD_HOST_INTEGRATION_HOST=agent-dev.rothcold.me:8769` and pass the original Host through to Rust. Keep the Web process, connector ingress, route allowlists and LAN ACL independent. Do not route connector calls through the Web listener. The two TLS ingress services reference the same certificate lineage; do not copy its private key to clients, images or plugins. On renewal reload both TLS listeners.

Check the issued leaf fingerprint on both ports with SNI, hostname and chain verification. An unauthenticated `POST /integration/v1/connect` on `:8769` should return `401`, while `GET /connect.md` there returns `404`. The old IP Host must not authorize connector requests. Keep the old launcher and ingress configuration together for rollback. Legacy IP-pinned handtest installers do not gain domain support by changing DNS; use the current private native package instead.

## Reverse proxy example

Run the proxy in the Host namespace. Bind only an interface reachable from the isolated fixture. Replace the example bind address, authority and certificate paths together; the backend `Host` must match the external authority exactly (including a non-default port). This example is NGINX 1.19.4+ configuration, not a repository startup command. Keep any front proxy's body/output buffering, request logging and header tracing disabled for this dedicated origin.

```nginx
server {
    listen 192.0.2.10:18443 ssl default_server;
    ssl_protocols TLSv1.2 TLSv1.3;
    ssl_reject_handshake on;
}

server {
    listen 192.0.2.10:18443 ssl;
    server_name integration.example.test;
    ssl_certificate     /private/test/leaf-and-chain.pem;
    ssl_certificate_key /private/test/leaf.key;

    access_log off;
    client_max_body_size 5m;
    client_header_timeout 15s;
    client_body_timeout 15s;
    send_timeout 15s;

    if ($ssl_server_name != "integration.example.test") { return 421; }
    if ($http_host != "integration.example.test:18443") { return 421; }

    location /integration/v1/ {
        proxy_pass http://127.0.0.1:18766;
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header Connection "";
        proxy_set_header Forwarded "";
        proxy_set_header X-Forwarded-Host "";
        proxy_set_header X-Forwarded-For "";
        proxy_set_header X-Forwarded-Proto "";
        proxy_set_header X-Rothcold-Connector-IP $remote_addr;
        proxy_request_buffering off;
        proxy_buffering off;
        proxy_max_temp_file_size 0;
        proxy_connect_timeout 5s;
        proxy_send_timeout 15s;
        proxy_read_timeout 15s;
    }
    location / { return 404; }
}
```

For the Web Settings source-IP field, configure the **connector** proxy to overwrite `X-Rothcold-Connector-IP` on `/integration/v1/claim` with its actual TCP peer IP (Caddy: `header_up X-Rothcold-Connector-IP {http.request.remote.host}`). Only after verifying the overwrite and restricting backend access to that trusted loopback proxy, set `ROTHCOLD_HOST_TRUST_CONNECTOR_IP=1` on Host. The default is off. Do not copy a client-provided header or infer the IP from `X-Forwarded-For`. Behind NAT this field is the address the ingress observed, not the agent's local interface address. No browser, plugin, or certificate change is required.

Unbuffered downloads matter: each at-most-64 KiB step is rechecked against the current grant and the exact original live claim. Revocation cannot recall bytes already sent. A partial response is a failed transfer. An avatar upload is capped at 5 MiB and rechecked at publication; claimed files are capped at 25 MiB. Both live under private UUID-derived paths; never use these as a static directory. Use only synthetic assets, and do not retain proxy captures of bearer headers, workspace text, or attachment bytes.

The example above is delivery-only. For an opted-in [pairing deployment](host-agent-pairing-contract.md), allow only the two additional `POST` paths `/pair/v1/start` and `/pair/v1/poll` on the connector HTTPS ingress. Preserve the same exact Host and verified TLS. Overwrite `X-Rothcold-Pairing-Client-IP` with the trusted proxy's observed peer IP; never forward a client-provided value. Do not enable header/body access logs. On the separate official Web ingress, allow the exact static `GET` paths `/connect` and `/connect.md`. Neither ingress should expose the other's routes. Do not enable or advertise pairing until the [connector release](../hermes-adapter/connector-release.md) can be independently verified by a fresh, supported Hermes profile.

## Verify the layers and the joined fixture separately

From the integrated source tree, with cached dependencies and PostgreSQL 17 available:

| Command | Expected boundary |
| --- | --- |
| `script/test-host-store` | PostgreSQL transactions and invariants with disposable storage and no container networking. |
| `script/test-host-bridge` | Production Rust ingress router and shared hosted state against isolated PG17, with no TCP or TLS listener. Validates exact authority, old/wrong credentials, FIFO, original finals, per-chunk claimed files, title/profile/catalog, and live decisions. |
| `script/test-host-runtime` | Normal Rust binary against disposable PG17 with private Noise and integration listeners; does not run a Gateway or an HTTPS reverse proxy. |
| `script/test-host-hermes` | Pinned real Gateway and synthetic model talking to an isolated HTTPS contract fixture. This is not the normal Rust binary. |
| `script/test-host-m0` | Configurable service address and Noise/Web identity behavior in the M0 fixture. This does not integrate the real outbound Hermes consumer. |

For a joined run with the normal binary, keep the proxy, Rust process, test workspace, model fixture and Gateway disposable. Confirm the CA and hostname with the test CA before granting credentials. For legacy delivery tests, the independent native owner fixture issues the grant through verified Noise and supplies it to the synthetic connector's secret environment. For the new user flow, use the [one-prompt test](host-agent-connect-test.md); Settings must never reveal a grant. Confirm a title, update and final land in the original thread while the Gateway has only outbound access to the configured integration origin. Verify separately that:

1. Changing only the fixture address/hostname, certificate and configuration works with the same builds. Wrong CA, hostname or Host is rejected; there is no `/adapter` or client HTTP fallback.
2. Two queued turns in one thread stay FIFO across Gateway/consumer reconnect. The replacement cannot fetch or final an old claim. The still-authorized original handle may send a correlated late final, once in Inbox. Reissuing/revoking the grant makes even that original handle fail while devices still read their workspace. For an unresolved `unknown` turn, wait or explicitly release by that turn ID; do not retry automatically.
3. A private claimed file can be fetched only with its original current consumer and turn; interruption before the last byte must not be treated as delivery. A bare integration bearer cannot use the owner workspace tool. Gateway admission, bound owner actor and event provenance are checked on the adapter, and Rust verifies the exact live accepted claim plus its capability for every workspace call. Metadata-only changes must not enqueue a turn. A decision applies only to the current card and offered choices and never replays after lost contact.

Record only versions/commits, namespace topology, statuses and synthetic IDs. Tear down namespaces, disposable PostgreSQL/volume, test trust and fixture files after the run. None of these checks authorize production deployment or replace native-device acceptance.
