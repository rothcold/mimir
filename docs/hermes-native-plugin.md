# Install the adapter with `hermes plugins install`

Use this for an operator-controlled local installation on the [qualified Hermes revision](https://github.com/NousResearch/hermes-agent/tree/caafe5389ae585ef77387a962aee05b1bcf17029). Installing the plugin is not the same as configuring a backend or granting workspace access. Run commands in the intended profile's local operator terminal, outside Hermes chat. Stop if Hermes policy refuses the installation.

## Private handtest: install the plugin

From the root of the prepared handtest checkout, install the reviewed handtest build in the intended local Hermes profile and accept Hermes' enable prompt:

```sh
hermes plugins install "file://$PWD/dist/mimir-047d528f6f7cc74a32bbd1f4c379decb8cb19f50-handtest.git" --ref 047d528f6f7cc74a32bbd1f4c379decb8cb19f50
```

Once the Gateway loads the plugin, send `/mimir-connect` in local Hermes chat. On a Host with connector code replacement, sending it again before activation retires the previous request and returns a new code. Use it in the intended account; an already activated connection must be disconnected in its own workspace. Upgrade the Host before the plugin: older Hosts reject the authenticated replacement request. No separate bootstrap, `release.json` edit, or visit to `/connect.md` is needed. The latter is an agent reference, not a human installation step. Installation alone neither starts pairing nor grants access. An existing generic installation is not automatically replaced: do not force an overwrite of a working profile.

The handtest package uses `https://agent-dev.rothcold.me:8765` for the Web site and `https://agent-dev.rothcold.me:8769` for the connector. The two ingress processes load the same public Web certificate and full chain, but retain separate ports and exact Host checks. The client needs LAN reachability and its normal system trust roots, not a handtest CA. Reload both TLS ingress processes after certificate renewal. The package has no credentials or CA. It initializes a fresh profile when loaded and retains matching settings. On upgrade, only the previous handtest IP mapping with no pairing state can move to the domain. A pending request, existing grant, other site or orphaned state is not migrated. For an unpaired test profile still using a previous pin (`1d4eb119` or `6cb86c47`), first check for local plugin edits. If the checkout is disposable, use `hermes plugins remove mimir` before the install command above; this removes the old plugin and its Hermes selection. Do not delete the profile or its pairing state. Reload the Gateway after enabling the replacement. The manual-token mode stays separate. Both variants retain Hermes plugin ID `mimir` and are not side-by-side plugins.

## Install a reviewed generic build

From this project's root, run `script/build`. It checks the adapter-only wheel and emits two native distribution artifacts:

- `dist/mimir-<commit>.git`: a bare Git repository which Hermes can clone directly. Its root tree contains `plugin.yaml`, `__init__.py`, the adapter modules and `LICENSE`. The printed 40-character commit identifies the plugin tree, not a commit of the whole project.
- `dist/mimir.bundle`: a single transport file containing the same Git history. Do not pass the bundle path or a wheel/zipapp URL to Hermes.

Set `revision` to the full plugin commit approved for this build. The value below is for this local build, not the published v1.0.1 plugin (`b9a1b49`). For a download, obtain the expected SHA-256 of the bundle and the approved commit through an independent trusted channel; a digest computed from an untrusted download is not approval.

```sh
<<<<<<< HEAD
revision=212ef493e6ff429ef22a0b5fb823720dcb016688
=======
revision=a9225847d31b7ab4530d6f4abc5fc2a1e6d33641
>>>>>>> 2705050 (fix(hermes): isolate Mimir pairing from legacy profiles)
hermes plugins install "file://$(pwd)/dist/mimir-$revision.git" --ref "$revision"
```

If you received only the verified bundle, put it in a private directory and create a local clone source there first:

```sh
git clone --bare ./mimir.bundle ./mimir.git
hermes plugins install "file://$(pwd)/mimir.git" --ref "$revision"
```

Keep the source directory at a stable path. Use a correctly URL-encoded absolute `file://` URI if the path contains spaces or URL delimiters. Accept the native enable prompt only if authorized. Verify that `hermes plugins list` shows `mimir` enabled. Installing files can succeed while dependency admission refuses to enable the plugin. Do not use `--force`, bypass policy, or install dependencies into a live Hermes venv to resolve that condition.

## After installation

- Self-hosted: configure the existing [owner-only adapter settings](../README.md#run-separately), then start the Gateway in that profile.
- Hosted: the first `/mimir-connect` from the profile's local owner session writes the two packaged official HTTPS origins when the profile has none. It never replaces existing settings or attaches existing pairing state. When started without settings, the adapter waits locally. After the command starts pairing, the same Gateway polls for approval and connects; no restart is needed. The separately [verified operator provisioning](../hermes-adapter/connect.md#operator-installation-for-the-current-profile) writes the same origins ahead of that command. The bootstrap recognizes the enabled native Git package if all installed files match its verified wheel. It does not need to reinstall it. A mismatched or disabled installation is refused. First-party approval is still required to connect. Do not take either origin from chat or an unverified website.

The builds from this revision keep the two origins in `$HERMES_HOME/mimir/release.json` and pairing credentials in the same directory. They neither read nor update `$HERMES_HOME/rothcold-connect/`, even if it contains an active grant. Before switching, disconnect the old grant in its original workspace. Provision the new build with its matching verified release, then pair again. Do not copy the old files. The published `hermes-connect-v1.0.0` still uses the old directory; its installer and wheel do not provision these builds.

The builds from this revision keep the two origins in `$HERMES_HOME/mimir/release.json` and pairing credentials in the same directory. They neither read nor update `$HERMES_HOME/rothcold-connect/`, even if it contains an active grant. Before switching, disconnect the old grant in its original workspace. Provision the new build with its matching verified release, then pair again. Do not copy the old files. The published `hermes-connect-v1.0.0` still uses the old directory; its installer and wheel do not provision these builds.

For maintainers: `script/build --handtest` also produces `dist/mimir-handtest.bundle` and the local `…-handtest.git` source above. The handtest entry point wraps the unchanged wheel modules; the environment mapping is reviewed with the Git pin. Run `script/test-hermes-connect --handtest-package` to install that exact pin and exercise the slash command against a synthetic TLS connector on an isolated loopback interface. A normal `script/build` does not generate the handtest variant.

These local artifacts are not a new public release or a change to the handtest download allowlist. Do not publish them under an existing immutable release identity. No Git repository URL for a hosted binary distribution is assumed.

## Installer contract and verification

The pinned [source parser](https://github.com/NousResearch/hermes-agent/blob/caafe5389ae585ef77387a962aee05b1bcf17029/hermes_cli/plugins_cmd.py) accepts catalog names, Git URLs and `owner/repo` shorthand with an optional subdirectory. A checkout of this monorepo uses `#hermes-adapter/mimir`; its `--ref` would be the monorepo commit, not the native package commit above. That subdirectory install is not the wheel-derived root checkout required for verified Hosted provisioning. The [Git layer](https://github.com/NousResearch/hermes-agent/blob/caafe5389ae585ef77387a962aee05b1bcf17029/hermes_cli/plugins_cmd_git.py) clones, fetches the exact commit, checks it out and verifies HEAD. The [installer](https://github.com/NousResearch/hermes-agent/blob/caafe5389ae585ef77387a962aee05b1bcf17029/hermes_cli/plugins_cmd_install.py) reads the manifest, scans the plugin tree, records the source and pin, and handles enablement and dependency consent. It does not unpack wheel, zipapp or release download URLs.

Run `script/test-hermes-connect --native-package` with the same disposable `HERMES_SOURCE` and `HERMES_CONNECT_PM_CACHE` as `script/test-hermes-connect`. The fixture builds twice, checks that the bundle is reproducible, clones it, rejects a malformed pin and runs the real interactive CLI. It compares the installed files with the wheel, verifies the recorded pin and enabled set, then pairs from an empty profile through an authenticated claim in one Gateway process. A separate check verifies operator provisioning without an install prompt or a grant. If the isolated install can clone but PM cannot resolve Hermes' pinned `setuptools` or `wheel`, refresh the package index metadata in a disposable copy of the fixture seed before rerunning. Use the seed's locked `uv pip compile --refresh --no-build --generate-hashes` with `tests/connect/hermes_connect_pm_build_requirements.txt`; retain the independently verified wheel hashes. Never warm the operator venv, relax the pin or count an installed-but-disabled checkout as a pass.
