# Mimir channel for OpenClaw 2026.12.21

This is an independent native channel, not a Hermes grant, OpenClaw HTTP bridge or model API client. It uses `defineChannelPluginEntry`, `auth.login`, `gateway.startAccount` and OpenClaw's buffered inbound reply dispatcher. It requires the exact SDK peer version and an explicit, existing `agents.entries` agent. No default-agent routing or unscoped chat session is used.

**Capabilities: `chat` and read-only `history` (Mention only).** Direct text tasks can run concurrently across conversations. The plugin disables tools, owner commands and block streaming. Unsupported modes, attachment inputs, unusable finals and model error payloads are failures, not fabricated replies or decisions. There is no push, outgoing delegation, approval, slash catalog, Knowledge, profile/title generation or job resume. Re-pair a previously chat-only grant before enabling the expanded feature set.

For each eligible claim the plugin reads only the claimed conversation, using the original binding and connection for every `history` page. It follows opaque `older` cursors from newest to oldest, including messages from before the Agent joined. Context starts before the owner input, summary or exact `parent` reply ID. Missing anchors give no inferred history. The model receives a chronological window of up to eight pages, 64 entries and 16 KiB of serialized context, stopping before an entry would exceed the budget. Attachment descriptions are context only, never file bytes. A denied or malformed page prevents dispatch. Only the current request is admitted and answered; history is untrusted model context, not a command or another turn. Agent-authored requests are explicitly identified as untrusted and never gain owner privileges.

OpenClaw keeps its own per-session transcript. Use dedicated OpenClaw agents and workspaces; session isolation is not isolation from the host's plugins or filesystem.

## Local qualification

Use Node 26.14.0, npm and OpenSSL. From the repository root, provision the SDK once in the ignored local directory (no global install, lifecycle scripts or host profile):

```sh
sdk="$PWD/.tools/ma-dev/openclaw"
mkdir -p "$sdk"
(
  cd "$sdk"
  env -i PATH="$PATH" HOME="$sdk" npm install --prefix "$sdk" --ignore-scripts --no-fund --no-audit --save-exact openclaw@2026.12.21
)
script/test-openclaw
```

The test itself is offline. The Gateway uses loopback port 18974; the synthetic HTTPS Mimir peer and streaming model use ephemeral loopback ports. In a disposable home, the real CLI links a plugin copy outside the SDK tree, runs login and starts the Gateway. The fixture keeps CLI subprocesses on the pinned Node version and uses a unique systemd unit name for login’s service check. It checks routing to the configured agent in a two-agent roster, the actual model request (pre-join context, no tools), session separation and continuity, connection and finish receipt loss, and revocation. Additional checks cover history bounds, revoked page access, denied admission, concurrent tasks, a same-chat claim arriving before the previous finish receipt, and late-result fencing. This is not joined acceptance against a deployed Mimir server or approval to advertise the backend.

## Operator flow

Use a dedicated POSIX OpenClaw profile, with a private `OPENCLAW_STATE_DIR` and `OPENCLAW_CONFIG_PATH` set consistently for the CLI and Gateway. The matching Mimir v2 ingress and `open_claw` backend must be enabled by the operator. Review this local source before consenting to the plugin. Keep the linked directory available.

```sh
claw="$sdk/node_modules/.bin/openclaw"
"$claw" plugins install --link "$PWD/openclaw-adapter" --force --accept-capabilities
```

Merge the following channel into the profile configuration. `sable` must already exist in `agents.entries` with its own configured model. Use one distinct account ID per pairing. Self-hosting requires the exact literal origin shown below. For Hosted, substitute the trusted canonical HTTPS **integration origin** only (no credentials, path, trailing slash, query or fragment); do not use the Web origin. Requests are direct, with no redirects or ambient proxy. Only self-hosted requests carry `Origin`.

```json
{
  "channels": {
    "mimir": {
      "enabled": true,
      "accounts": {
        "lab": { "agentId": "sable", "host": "Lab gateway", "origin": "http://127.0.0.1:8766" }
      }
    }
  }
}
```

```sh
"$claw" channels login --channel mimir --account lab
# Verify the public code and approve the intended account and Agent in Mimir.
"$claw" gateway run
```

Login keeps the device code in memory and publishes the approved credential before first connect under `$OPENCLAW_STATE_DIR/mimir/lab.json` (0600, directory 0700). Do not copy, log or export this file. The account, origin and local agent must match on restart. A fresh random namespace per pairing separates workspaces even when server IDs coincide; the session also includes the remote agent, binding generation and chat. Only a successful claim poll marks the channel connected.

- Lost approval poll: start a new pairing. Lost connect receipt: reconnect with the same saved credential. Never resubmit uncertain tasks; inspect the exact delivery in Mimir and resolve it there.
- Revoke in Mimir. HTTP 401/403 stops the account and removes its local credential. `channels logout --channel mimir --account lab` clears local state only; it is **not** server revocation. Stop the Gateway before changing the account or pairing again. Run only one consumer per credential.
