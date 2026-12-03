# Hermes pairing distribution (maintainers)

For the formal release, the Web edge serves `hermes-adapter/connect.md` byte-for-byte at `/connect.md` on the configured official site only. Binary downloads are off by default. A development build does not make the guide live and must not be advertised as a published installer.

Build the adapter-only wheel with the repository's pinned `script/uv lock --check --offline --no-build` and `script/uv build --offline --wheel --no-sources --out-dir <absolute-output-dir>`. Use the native Hermes checkout qualified against the repository's pinned Hermes contract. Stage a candidate:

```text
script/build-hermes-connect --wheel <absolute-output-dir>/hermes_rothcold_agent-0.3.1-py3-none-any.whl --hermes-source <pinned-hermes-checkout> --site-origin <official-web-https-origin> --integration-origin <separate-hermes-https-origin> --out <new-candidate-directory>
```

Review `manifest.json`, which is embedded in `rothcold-hermes-connect.pyz`. Check that the two exact origins match the approved deployment configuration, that the connector certificate chains to the intended clients' existing trust store, that the Hermes contract fingerprints match the reviewed install, and that the selected wheel's identity and SHA-256 match. Verify the wheel allowlist/RECORD and rehearse installation in a disposable profile. Do not derive these inputs from the site, a user's message, an existing owner profile, a browser callback, or a Host response.

Production trust is **GitHub's immutable Release** authority, not the site serving the guide. The publisher must independently approve the reviewed bytes, enable immutable releases for `github.com/rothcold/rothcold-agent`, and attach the exact zipapp, wheel, and review manifest to the draft `hermes-connect-v0.3.1` release before immutably publishing it. A distinct verification run must pass `gh release verify` and `gh release verify-asset` for the zipapp and wheel against that exact tag/repository before advertising setup. This is a candidate identity only; do not claim v0.3.1 exists or link it until independently published and verified. The existing v0.3.0 does not contain `/rothcold-connect` and must not be represented as supporting this flow. Immutable releases cannot be overwritten: corrections or a different deployment mapping require a new reviewed release identity. This code does not create keys, publish, or change GitHub settings.

## Private pre-v1 Web handtest only

After independently approving the candidate and both HTTPS origins, the operator may prepare a **separate, private** standalone Web stage. Build the Web as usual and copy `web/server.mjs`, `web/deployment.mjs`, `web/default-web-config.json` and `web/dist/` to the disposable stage. Do not run this command against any active stage, the source `web/` directory, or an existing `connect.md` or `downloads/` stage. Use the same reviewed source revision as the candidate build:

```sh
script/stage-hermes-connect-web --candidate <reviewed-candidate-directory> --web-stage <disposable-web-stage> --site-origin <approved-web-https-origin> --integration-origin <approved-connector-https-origin>
```

The command reads but never executes the candidate. It verifies the fixed archive names, reviewed sources, embedded manifest, Hermes contract, both origins and the wheel digest and `RECORD`. It generates the exact-origin handtest guide at `connect.md` and stages only the zipapp, wheel, manifest and deterministic `SHA256SUMS` in `downloads/hermes-connect-v0.3.1/` beside `server.mjs` (not in `dist/`). It refuses to replace a previous stage. If staging fails, do not publish the partial stage; discard it and start again from a fresh copy.

The operator independently checks the staged bytes and copies the command's stdout JSON object into `official.pairing` of the **trusted operator Web config**. The object contains `version: 1`, `origin`, `guideSha256` and the opt-in `handtestDownloads: {version: 1, sumsSha256: <sha256-of-SHA256SUMS>}`. Use the same Web origin in `ROTHCOLD_WEB_ORIGIN`; do not derive or update trusted pins from the served site. Send the approved `sumsSha256` to the handtester through a separate trusted operator channel. The tester verifies the list against that digest before verifying the three files in the list. The Web edge verifies the guide, list and all three file digests before listening, and serves the downloads as attachments only on exact GET/HEAD routes on the configured Host. Keep access private at ingress; this opt-in is not an authentication mechanism. Do not publish or use it as a substitute for the immutable GitHub attestation.

To retire the handtest or convert to the formal distribution, use a clean Web stage with no `downloads/` and remove `handtestDownloads` from trusted config. Disable pairing entirely until production is approved, or stage the unmodified `hermes-adapter/connect.md` and pin its own `guideSha256` when the formal GitHub release has verified. Never reuse the handtest guide digest or handtest distribution at formal release.

For isolation testing, independently copy and pin the candidate's exact file hashes in the disposable test harness, separate from the simulated guide and connector. Test setup runs the same zipapp and does not bypass its wheel, Hermes, or HTTPS checks. A fixture CA is trust for that disposable profile only. This simulates promotion, not discovery from a real GitHub release, and does not make the `gh` verification steps pass against a fake publisher.

## Operator authorization and Gateway lifecycle

The bootstrap supports only the currently authorized local Linux profile in the qualified Hermes venv. Its profile must not be symlinked or writable by other users; the pairing directory/file modes are stricter (`0700` / `0600`). Ordinary Hermes managed-profile and execution restrictions still apply. A remote chat's allowed-user identity cannot authorize an installation. Never select a profile path from request text.

In the v0.3.1 candidate, the operator installs and provisions the current profile, then starts its Gateway with the plugin enabled. The installer does not request a code, wait for approval, or restart the Gateway. `/rothcold-connect` is a plugin command for the owner's local chat, not a shell command or a model tool. It returns only a public code or a status message. The running adapter polls for the decision and keeps its private receipt in that profile. Use `script/test-hermes-connect` for operator installation and the [joined post-install gate](../docs/host-agent-connect-test.md) for command dispatch, consent and delivery.
