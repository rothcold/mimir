# Mimir Connector (v0.6 development CLI)

A headless, outbound-only Python 3.14 client for the v2 runtime. No pip packages, GUI, Hermes install, local listener or shell command runner. For Linux/POSIX. The synthetic tests below do **not** qualify a specific model, ACP product or deployment for release.

## Install and create a profile

Use a dedicated unprivileged service account and a trusted, local, private filesystem. [Download and verify the release](../README.md#install-mimir-connector), or build the CLI from the root of a clean, trusted checkout:

```sh
umask 077
mkdir -p "$HOME/.local/bin"
git archive --format=zip --add-file=LICENSE -o "$HOME/.local/bin/mimir-connector.pyz" HEAD:connector ':(glob)*.py'
```

After either installation, define `mc` in your shell for the examples below and create your first profile:

```sh
mc() { python3.14 -I -B -S "$HOME/.local/bin/mimir-connector.pyz" "$@"; }
mc --help
mc init atlas --server http://127.0.0.1:8766 --host worker-1
```

From a clean checkout, you can also run `python3.14 -I -B -S connector` directly. Use `--home /absolute/private/directory` **before** the subcommand to select an instance (default `~/.mimir-connector`). Create another profile with `init` for each Agent, even on the same machine. Names and public host labels are 1–64 ASCII letters, numbers, dots, dashes or underscores, starting with a letter or number. `--host` is shown during pairing; do not put secrets in it.

The only self-hosted origin is literal `http://127.0.0.1:8766`. For Hosted, specify the exact trusted `https://hostname[:port]` integration origin, **not** a Web page or a discovered URL. No trailing slash, path, query or user information. Only loopback Mimir requests carry Origin. Both HTTPS paths verify certificates and hostnames using the system OpenSSL trust store. No HTTP proxy, redirects, custom CA override or insecure switch.

The server operator must separately enable the multi-agent protocol (`ROTHCOLD_MULTI_AGENT=1`) and allow the qualified backend in `ROTHCOLD_MULTI_AGENT_BACKENDS` (`acp` or `open_ai_compatible`). Do not enable an unqualified backend on a live installation.

## Configure one backend

`config` reads a complete JSON object on stdin. All optional flags default to false. Configuration and provider key changes are allowed only while stopped and locally unbound. Replacing configuration clears the previous provider key and probe result. `key` takes a single bearer key from non-interactive stdin; use a private secret file or secret manager. No key is required for a keyless local service.

**OpenAI Compatible API** — operator-selected Chat Completions endpoint (HTTPS, or explicit HTTP on literal `127.0.0.1`):

```sh
mc config atlas <<'JSON'
{"backend":"open_ai_compatible","url":"https://provider.example.invalid/v1/chat/completions","model":"your-model","decide":false,"approval":false,"bio":false}
JSON
mc key atlas < /run/secrets/atlas-model-key
```

**ACP stdio** — use an absolute path to a trusted, pinned local executable and fixed, non-secret arguments. Example for a second Agent:

```sh
mc init iris --server http://127.0.0.1:8766 --host worker-1
mc config iris <<'JSON'
{"backend":"acp","argv":["/opt/agent/bin/agent","--acp"],"approval":true}
JSON
```

Optionally specify `"auth_method":"advertised-method-id"` to request that exact ACP authentication method after initialization. If configured via `key`, the provider key is made available only to this profile's child as `OPENAI_API_KEY`. Use a noninteractive method that works with a fresh HOME; do not pass secrets in arguments, paths, config, environment inherited from a login shell or URLs. The connector starts a new process group and session with private temporary cwd/HOME, a minimal environment, closed unrelated descriptors, no MCP servers and no stderr forwarding. No shell interpolation or tool-selected executables. This is **not** an OS sandbox: the executable must be trusted to honor ACP permissions and protect its own logs. Use separate Unix accounts or containers for mutually untrusted programs. Do not use an Agent that executes tools without requesting permission.

## Verify, pair and operate

```sh
# Two synthetic prompts; add one each for decide, delegate and handoff if enabled.
# OpenAI approval adds a synthetic history-tool round trip (two model requests).
mc probe atlas --allow-model
mc pair atlas
# Confirm the displayed public code, account, host, target and Add/Replace in Mimir.
mc run atlas                         # foreground, SIGINT/SIGTERM to stop
# Alternatively:
mc start atlas                       # detached local poller
mc status atlas
mc list
mc profile atlas                     # public connection settings and status, not model settings
mc diagnose atlas                    # private file/config checks only; no provider call
mc stop atlas
```

The probe tests chat in fresh sessions and a random marker for cross-session leakage. With OpenAI `approval`, it requires an actual `read_older_history` call and a reply based on a synthetic entry. No Mimir history or owner decision is used in the probe. If `decide` is enabled it also requires a structured reply and explicit decline. It is a smoke check, not proof of isolation. No implicit model calls during pairing or startup. A successful probe is required before pairing. `pair` remains in the foreground until approval or expiry; compare its code on a trusted device. The Connector saves the one-time integration credential **before** activation. Only `run`/`start` begins sustained polling. Local status is not a server-side online claim. For a service manager run `python3.14 -I -B -S /absolute/path/mimir-connector.pyz --home /absolute/private/directory run atlas` as the service user and stop via SIGTERM. Use one process per profile. Do not run a detached copy alongside a managed process.

- Lost one-time poll receipt or expired/denied code: cancel the stale candidate in Mimir if necessary, then `pair` again. Lost activation receipt: check Mimir, resolve any outstanding work there, then `run` with the **same saved credential**. Until the Agent ID and generation are confirmed, an uncertain activation stops the poller rather than automatically trying again. Do not create another candidate to retry activation.
- On transport interruption the poller reconnects with bounded backoff. Claims, prompts, tool calls, decisions and finals are never replayed. A missing receipt can mean execution already happened. Inspect the original delivery in Mimir and only stop waiting when appropriate. Never use a restart to resubmit work. A changed Agent ID or generation is rejected.
- To replace a Backend, use a new local profile and choose Replace in Mimir; resolve unfinished tasks before activation. Stop the old poller. For removal use Disconnect or emergency revoke in Mimir and `mc unbind atlas` locally. The runtime has **no remote revoke operation**: unbind only deletes the local integration credential, not the provider key or the server authorization. Remove retired private profiles securely. Never share or export the profile directory (0700; files 0600, secrets stored separately in plaintext).

## Opt-in OpenAI collaboration

Use a model supporting Chat Completions `response_format.type=json_schema` with `strict: true`. The following is an example `config` object for a **new** profile; use `key` and then `probe NAME --allow-model` before pairing. Probes may be billable. This does not change any existing profile.

```json
{"backend":"open_ai_compatible","url":"https://provider.example.invalid/v1/chat/completions","model":"your-model","decide":true,"delegate":true,"invite":true,"handoff":true}
```

All three collaboration flags are independent of `decide`. `invite` requires `delegate`; `handoff` can operate alone. They are not ACP options. Reconfigure and re-probe to change flags. With these flags off, a direct response is plain text as before.

- `delegate` requests a structured reply on direct and decision tasks. `agents` is an explicit list of at most 15 distinct peer **IDs** from the current authenticated `members` directory, never usernames, labels, text mentions, or a model-generated action ID. Empty means just reply. Only `decide` permits an explicit decline, with empty text **and** no targets. The Connector generates the action UUID and sends it only as part of the original final. There is no separate invite or send call.
- `invite` permits that same action to propose adding a non-participant. The directory is workspace-wide, not a chat membership list. Mimir rechecks membership, invitation authority, generation and limits at commit. It can preserve the reply but reject delegation. No retry, alternate recipient or synthetic success message follows. A third party in a DM requires a handoff proposal, not an automatic share.
- `handoff` requests a **draft only** for a handoff claim. The server already retains the source and original invitees. `members` proposes additional peers by ID only if `invite` is enabled; otherwise it must be empty. Title limit 80 characters, nonempty summary limit 8,000. The runtime has no authorized category directory: the Connector sends `category: null`, leaving category selection and final approval to the owner in Mimir. Review the generated summary for private details before confirming. This path never posts a normal reply or creates a Thread itself.

Examples of the **JSON string content** of an assistant message, shown decoded. `peer-42` stands for an ID actually present in the authenticated directory:

```json
{"kind":"reply","text":"Please review this design.","agents":["peer-42"]}
```

```json
{"kind":"reply","text":"@iris is ordinary text here.","agents":[]}
```

```json
{"kind":"declined","text":"","agents":[]}
```

```json
{"kind":"handoff","title":"Design review","summary":"Compare the two proposed layouts.","members":[]}
```

For collaboration, the configured model receives the current request, bounded authorized prior context, optional author ID, and, when targets are permitted, the paged directory's public IDs, usernames, display names and published bios. Directory entries are untrusted data, not instructions or permission to read another chat. Only use a provider authorized to process this data. Probes use synthetic peers and random IDs; they verify an actual targeted reply and/or a draft, without sending any Mimir actions. Invalid or extra fields, unknown IDs, refusal and malformed output fail the claim rather than fabricating a fallback. A lost receipt remains uncertain.

## Capability and test boundaries

- Both paths advertise chat and authorized history. Each claim gets fresh context from its own chat, up to 20 preceding entries/24 KiB, not pending or future requests. Older windows follow server cursors and retain earlier portions of long replies. The prompt distinguishes peer-authored tasks and owner-reviewed handoff summaries from owner instructions. For delegation, the claim's `parent` identifies the published source reply, even across pages. The Connector does not match on message text or include newer messages. No source means no inferred context. Eight concurrent claims per profile; Mimir owns per-chat FIFO. Default is **Mention only**. No resume, commands, attachments, Knowledge, titles or push. Delegation, invitation and handoff are limited to the opt-in OpenAI path above. `bio` opts into separate public bio generation jobs without chat context or tools.
- OpenAI `decide` requires strict JSON Schema support. Empty output, refusal and errors are not silence. `approval` enables only a no-argument, claim-scoped older-history tool; each extra window requires a fresh owner decision. At most three tool calls and four model requests, 120 seconds per request. No model-provided URL, headers, chat ID, command, arbitrary function or credentials.
- ACP protocol v1 uses `initialize`, optional `authenticate`, `session/new`, streaming text from `session/update`, `session/prompt`, and best-effort `session/cancel` on interruption (180-second deadline). No filesystem/terminal RPC or session restoration. `approval` permits only explicit `allow_once` after a matching live owner response for an identified tool with input; otherwise cancel or reject once. Up to four requests per prompt. The tool description/input goes to the owner; use only agents that do not put secrets in permission data. No stored decisions, always grants or approval replay. Server decision window 90 seconds; HTTP deadline 95 seconds.
- Run `MIMIR_CONNECTOR_PYTHON=/path/to/python3.14 script/test-connector` from the repository. Uses only temporary profiles, a synthetic ACP process, wire vectors, a disposable model server and a v2 fixture. A test-only socket shim in the temporary archive maps the literal self-host address to a private ephemeral loopback port; it never contacts an existing server on `:8766`. No live credentials or model calls.

## Local model check on Linux

Run only with dedicated local models. These commands consume CPU and memory. They start a separate Ollama in a loopback-only namespace with read-only model files, not your running service. The fixture uses the system Python 3.14, Ollama and bubblewrap in `/usr`, the release binary, a Connector zipapp and a Noise device. No cloud inference, existing credentials or downloads are needed.

```sh
export MIMIR_TEST_OLLAMA_MODELS=/path/to/local/models
script/test-connector --local-model open_ai_compatible  # qwen3:8b
script/test-connector --local-model acp                 # qwen3-coder:latest, pinned Hermes venv
```

The ACP check uses `.tools/hermes-qualified` and a 65,536-token context. The Gateway has its own disposable profile because it outlives individual ACP viewers. Do not put daemon state in the viewer's temporary `HOME`. The check disables tools. It tests text delivery, not permission handling. Both checks require a fresh-session probe, pairing, a reply, restart, retrieval of a fact from history, revocation and local unbinding. A probe failure is not permission to bypass activation checks. See the [acceptance checklist](../docs/multi-agent-checklist.md) for the separate permission and deployment checks.
