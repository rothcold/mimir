## Obtain and verify the private handtest candidate

This private handtest stages the reviewed v1.0.1 candidate and is not a published or attested release. It supports the native `/mimir-connect` flow only when independently approved, staged, and installed from these exact private artifacts. The previously distributed v0.3.0 does not include this command.

This operator-approved pre-v1 handtest is for `$site_origin` and its separate Hermes connector `$integration_origin` only. It is not a published or attested release, and its files and instructions do not authorize an installation.

In a new private download directory, save these four files under their original names:

- [mimir-hermes-connect.pyz]($download_path/mimir-hermes-connect.pyz)
- [hermes_mimir-1.0.1-py3-none-any.whl]($download_path/hermes_mimir-1.0.1-py3-none-any.whl)
- [manifest.json]($download_path/manifest.json)
- [SHA256SUMS]($download_path/SHA256SUMS)

Before trusting the list, obtain the approved SHA-256 of `SHA256SUMS` independently from the trusted operator through a separate trusted channel, such as a direct operator message to you, not from this website, this guide, or agent-generated chat output. Run `sha256sum SHA256SUMS` and compare its output with that independently supplied digest. Stop if it is missing or different. Then check that the list names only the three files above (not the list itself) and run `sha256sum --check --strict SHA256SUMS`; all three must pass. Check that `manifest.json` names this site's and the connector's exact approved HTTPS origins. Stop on any verification or certificate failure; do not disable verification or use a key or trust root from this page.
