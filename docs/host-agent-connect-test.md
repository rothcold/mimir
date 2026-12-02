# Isolated Agent Connect acceptance

`script/test-host-agent-connect` is opt-in test infrastructure, not deployment or manual release sign-off. Run it from a checkout containing the joined Server, Web and connector changes. Use a normal Rust binary and native Noise fixture from that exact checkout; do not substitute a live Host, personal profile, or model service.

```sh
cargo build --locked --manifest-path server/Cargo.toml --release --bin rothcold-agent --example noise-fixture
HERMES_SOURCE=/path/to/verified-pinned-hermes \
PLAYWRIGHT_DIR=/path/to/playwright CHROMIUM=/path/to/chromium \
script/test-host-agent-connect
```

Use the pinned Hermes revision and existing Python venv from the README, Node 24.13.0, local offline pnpm/uv caches, a local `postgres:17` image, and the same Linux namespace tools as `script/test-host-e2e`. The source must be separate from the owner Hermes tree. The runner installs the supplied normal binary and assembles the standalone site in a private, disposable test directory. The connector candidate is built with the real release/verified-wheel tools and staged read-only as if already independently promoted; nothing is published or downloaded from a public package registry. On the Agent side only the fixture HTTPS site and integration ports are reachable, and a disposable CA supplies trust. PostgreSQL is on a private Unix socket with no TCP listener.

The gate checks the following in order:

1. Default-off Host: no pairing connector route or Noise capability, and no Settings setup control even with trusted Web configuration staged.
2. Opt-in Host: the exact first-party Settings sentence is copied; token, status and grant-management controls are absent. Chromium uses HTTP only for same-origin static GETs. The staged official guide is fetched over HTTPS; it says OpenClaw is unsupported, and an OpenClaw pairing start is rejected by the real connector route.
3. The Settings sentence is the only setup prompt sent to an actual `hermes chat` session in a fresh, install-capable profile. A loopback deterministic model exercises Hermes' real terminal tool to fetch that guide and invoke the trusted local release artifact; tool output yields only a public link/code to the conversation. The model's choice is scripted: this does **not** prove that an arbitrary model independently discovers or selects the release, or that a public install channel exists.
4. Opening the link renders the exact pairing code and intended instance/workspace without granting anything. Chromium clicks the one first-party approval and waits for the connection result. The fixture launcher supervises only its disposable Gateway; this does not assess reload/activation in an already-running personal Gateway. The first workspace task is sent through the Web editor; browser and independent Noise observer must agree on the original final and Inbox entry.
5. A second applicant previews replacement, without another approval; the existing grant is unchanged. Stopping and restarting the disposable Gateway on the same profile delivers another turn in the same thread with the same grant and no replay. No connector credentials are exchanged through the browser or test coordination files.

`python -B tests/test_host_agent_connect_model.py` checks only the deterministic test model protocol. `script/test-host-e2e --web` remains the historical M1 browser delivery/FIFO gate: it bootstraps the legacy grant through an **independent native Noise device**, not Settings. `script/test-web-hosted` likewise uses a native device for the full checkpoint's legacy grant and still exercises browser history, notifications and password changes. Neither historic gate is pairing evidence. Record any fixture failure or missing integrated component as such; do not substitute a scripted installer command for a product natural-language sign-off.
