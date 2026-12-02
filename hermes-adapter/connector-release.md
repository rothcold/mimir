# Hermes pairing distribution (maintainers)

The Web edge serves `hermes-adapter/connect.md` byte-for-byte at `/connect.md` on the configured official site only. It does not distribute executable assets or generate release metadata. A development build does not make this guide live and must not be advertised as a published installer.

Build the adapter-only wheel with the repository's pinned `script/uv lock --check --offline --no-build` and `script/uv build --offline --wheel --no-sources --out-dir <absolute-output-dir>`. Use the native Hermes checkout qualified against the repository's pinned Hermes contract. Stage a candidate:

```text
script/build-hermes-connect --wheel <absolute-output-dir>/hermes_rothcold_agent-0.3.0-py3-none-any.whl --hermes-source <pinned-hermes-checkout> --site-origin <official-web-https-origin> --integration-origin <separate-hermes-https-origin> --out <new-candidate-directory>
```

Review `manifest.json`, which is embedded in `rothcold-hermes-connect.pyz`. Check that the two exact origins match the approved deployment configuration, that the connector certificate chains to the intended clients' existing trust store, that the Hermes contract fingerprints match the reviewed install, and that the selected wheel's identity and SHA-256 match. Verify the wheel allowlist/RECORD and rehearse installation in a disposable profile. Do not derive these inputs from the site, a user's message, an existing owner profile, a browser callback, or a Host response.

Production trust is **GitHub's immutable Release** authority, not the site serving the guide. The publisher must independently approve the reviewed bytes, enable immutable releases for `github.com/rothcold/rothcold-agent`, and attach the exact zipapp, wheel, and review manifest to the draft `hermes-connect-v0.3.0` release before immutably publishing it. A distinct verification run must pass `gh release verify` and `gh release verify-asset` for the zipapp and wheel against that exact tag/repository before advertising setup. Immutable releases cannot be overwritten: corrections or a different deployment mapping require a new reviewed release identity. This code does not create keys, publish, or change GitHub settings.

For isolation testing, independently copy and pin the candidate's exact file hashes in the disposable test harness, separate from the simulated guide and connector. Test setup runs the same verified-release zipapp and does not bypass its wheel, Hermes, or HTTPS checks. A fixture CA is trust for that disposable profile only. This simulates promotion, not discovery from a real GitHub release, and does not make the `gh` verification steps pass against a fake publisher.

The bootstrap supports only the currently authorized local Linux profile in the qualified Hermes venv. Ordinary Hermes managed-profile and execution restrictions still apply; do not set profile paths based on request text. `reload-plugins` does not add a new Gateway platform. The pinned Gateway needs a same-profile idle restart after link delivery; the first pending poll resumes without a model call. A native authorization-preserving restart that is automatic in arbitrary Hermes installations is not provided. Do not substitute unrelated service or system restarts.
