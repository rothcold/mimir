# Isolated Agent Connect acceptance

`script/test-host-agent-connect` is opt-in isolated test infrastructure, not deployment or manual release sign-off. Run it from a checkout containing joined Server, Web and connector changes. Use the normal Rust binary and native Noise fixture from that exact checkout; never substitute a live Host, personal profile, or model service.

```sh
cargo build --locked --manifest-path server/Cargo.toml --release --bin rothcold-agent --example noise-fixture
HERMES_SOURCE=/path/to/verified-pinned-hermes \
PLAYWRIGHT_DIR=/path/to/playwright CHROMIUM=/path/to/chromium \
script/test-host-agent-connect
```

Use pinned Hermes v0.23.3, its existing Python venv, Node 24.13.0, local offline pnpm/uv caches, a local `postgres:17` image, and the same Linux namespace tools as `script/test-host-e2e`. The source must be separate from the owner Hermes tree. The runner uses a private disposable profile, fixture-only TLS trust, local test services, and synthetic credentials. It never publishes or downloads a public package.

## Supported interaction and evidence boundaries

The user-facing flow has three ordered sections: **Install Hermes Plugin** (first-party verified operator guide), **Send this to your Hermes** (clipboard contains only `/rothcold-connect`), and **Hermes connection code**. The command is a native plugin slash command, not a model tool and not a shell execution request. The operator installer only verifies, installs through Hermes' native plugin installer, and provisions the current profile. Start the supported Gateway normally to load the plugin if needed; then send the command in a supported local Hermes session. The command replaces an unfinished PairStore request with a fresh code and tells the user to enter it in their Rothcold Agent workspace. The public code is on the next line. It does not replace or activate a grant. Rothcold still requires explicit Allow/Replace.

The default `script/test-host-agent-connect` starts at the post-install boundary: it stages the verified candidate wheel and provisions its two approved origins in a disposable profile. It does not exercise operator installation or substitute a custom Hermes runtime. The stock CLI opens against a live, same-profile Gateway. The gate checks that an argument-bearing command and a session without host-local provenance produce no pairing request. It feeds the exact browser clipboard command into `hermes chat --cli` through a pseudo-terminal, repeats it, and requires distinct codes and zero command-routed model calls. A plugin handler invoked in isolation or a one-shot `hermes chat -q` is not evidence for this path.

Chromium submits the real code. An independent device verifies that the grant is unchanged before the user selects Allow. The gate then checks the first Gateway final in its original thread and the corresponding Inbox entry, and previews a replacement without approving it. `--typed-code-only` remains a separate synthetic connector control, not an installation or CLI test. Run `script/test-hermes-connect` separately to check native operator installation and denial; if Hermes cannot resolve its build dependencies from the offline fixture cache, report the installation gate as blocked.

Set `SCREENSHOTS=1` to save Settings and code-entry pages at widths 1100, 375 and 390 beneath `.screenshots/host-agent-connect/`; typed-code-only uses its own subdirectory. Screenshots are not traces and contain no private credentials. Verify the initial dialog's numbered sections in desktop and mobile screenshots. The automated CLI session is not a manual run in the user's Docker container. Do not report an unrun installer or container check as passed.

`script/test-host-e2e --web` remains the historical M1 browser delivery/FIFO gate: it bootstraps a legacy grant through an independent native Noise device, not Settings or this pairing flow. `script/test-web-hosted` also uses a native device for its legacy grant. Neither is Hermes pairing or slash-command evidence.
