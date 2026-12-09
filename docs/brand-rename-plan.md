# Brand rename plan

This plan replaces the "Rothcold Agent" product name with "Mimir" before v1.0.0. The goal is branding only. The GitHub owner `rothcold` stays. Internal protocol and storage identifiers stay, because users do not see them and a change breaks existing clients.

Names:

| Use           | Value                           |
| ------------- | ------------------------------- |
| Display name  | `Mimir`                         |
| Slug          | `mimir`                         |
| Public domain | not chosen, shown as `<domain>` |

Grafana Labs ships an unrelated metrics database named Grafana Mimir. Do a trademark check before the Tier 2 and Tier 4 work, which is permanent.

## Why now

- No GitHub release is published. The first immutable release (`hermes-connect-v1.0.0` candidate) freezes the repository name, the wheel name and the connector file names.
- The iOS app is not on TestFlight or the App Store. After that, the bundle ID cannot change.
- The only Hermes installs that use the plugin are the owner's own Gateways and the handtest. Each later install stores the platform name in its Hermes profile.

## Decisions before work starts

| Decision                       | Recommendation                                                                                                                                                        |
| ------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Operator in privacy and terms  | The legal pages say "Rothcold operates the hosted service" and give a personal email. Choose the operator name and a service mailbox, for example `support@<domain>`. |
| iOS bundle ID                  | Change to reverse-DNS of `<domain>` now. It is not visible, but it is permanent after the first TestFlight upload.                                                    |
| Public domain                  | Move from `agent.rothcold.me` to `<domain>`. The domain is visible in every link, email and OAuth screen.                                                             |
| GitHub repository name         | Done: renamed `rothcold/rothcold-agent` to `rothcold/mimir` before the first immutable release. GitHub redirects old URLs.                                            |
| `ROTHCOLD_*` environment names | Keep. Only operators see them, and they are shared by the server and the adapter.                                                                                     |

## Tier 1: visible text (PR 1)

Change every human-readable product mention: UI text, email subjects and body, Hermes replies, error and log text, design text, docs prose and SVG titles. Do not change identifiers. The privacy and terms pages keep "Rothcold" as the operator and the contact address, because these name the legal operator, not the product. Change them only when the operator decision is made.

| Area    | Locations                                                                                                                                                                                                                                                            |
| ------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Web     | `web/index.html` title, `web/public/privacy.html`, `web/public/terms.html`, `web/src/components/orbital.tsx:88`, `web/src/features/inbox/hooks/use-browser-alerts.ts:18`, `web/src/features/workspace/components/workspace-command-bar.tsx:32`, `web/server.mjs:332` |
| iPhone  | `mobile/ios/App.xcconfig` (`CFBundleDisplayName`, local network usage text), `mobile/ios/App/WorkspaceView.swift:87,100`, `mobile/ios/Features/Settings/Views/SettingsView.swift:300`                                                                                |
| Hermes  | `label`, `platform_hint`, command and tool descriptions in `hermes-adapter/mimir/__init__.py` and `plugin.yaml`                                                                                                                                             |
| Designs | `designs/web.pen`, `designs/mobile.pen` (edit through the Pencil MCP tools only, the files are encrypted), titles in `assets/brand/icon-{light,dark}.svg`                                                                                                            |
| Docs    | README title and prose, `SECURITY.md`, and about 50 prose lines in 18 Markdown files                                                                                                                                                                                 |

Checks: `SCREENSHOTS=1 script/test`, `script/test-ios`, `python3 -B tests/ios/ios_design.py`. Inspect Web and iPhone screenshots in both color schemes. Regenerate the launcher PNGs only if the mark changes.

## Tier 2: identifiers stored in installs (PR 2 and PR 3)

These are frozen after the first release. Rename them in one PR per component.

PR 2, Hermes plugin:

| Old                                   | New                        | Notes                                                                                                                                |
| ------------------------------------- | -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| Package `rothcold_agent`              | `mimir`                    | `hermes-adapter/mimir/`, imports, tests                                                                                              |
| Wheel `hermes-rothcold-agent`         | `hermes-mimir`             | `pyproject.toml`; regenerate `uv.lock` with `script/uv lock`, do not hand-edit                                                       |
| Platform `rothcold_agent`             | `mimir`                    | `register_platform`, `plugin.yaml`, every `platforms.*` and `platform_toolsets.*` key in scripts, `hermes-compose/config.yaml`, docs |
| Command `/rothcold-connect`           | `/mimir-connect`           | Also in Web pairing UI, `HermesConnectSheet.swift`, `server/src/host_bridge.rs`                                                      |
| Tool and toolset `rothcold_workspace` | `mimir_workspace`          | Keep the Rust and plugin validators aligned with `tests/fixtures/workspace-listing.json`                                             |
| `rothcold-hermes-connect.pyz`         | `mimir-hermes-connect.pyz` | `web/server.mjs` download allowlist, `script/build-hermes-connect`, `script/stage-hermes-connect-web`, connector docs                |
| Repository references                 | `rothcold/mimir`           | `script/hermes_connect_contract.py`, `hermes-adapter/connect.md`, `connector-release.md`, `SECURITY.md`                              |

The plugin version is 1.0.0 and the connector release tag is `hermes-connect-v1.0.0`. All rows above are done. That release kept `$HERMES_HOME/rothcold-connect/`. The next connector uses `$HERMES_HOME/mimir/` without importing the old origins or pairing state.

Checks: `script/test`, `script/test-gateway`, `script/test-hermes-connect --native-package`, `script/test-hermes-connect --handtest-package`, `script/test-host-hermes`, `script/test-host-e2e`, `script/test-host-e2e --web`.

PR 3, Apple identifiers:

| Old                              | New                         |
| -------------------------------- | --------------------------- |
| `org.rothcold.agent.ios`         | reverse-DNS of `<domain>`   |
| `org.rothcold.agent.ios.uitests` | same prefix plus `.uitests` |

Optional in the same PR: rename the Xcode project, target and scheme `Rothcold` to `Mimir`. Users do not see these names. If you rename them, update `project.pbxproj`, the shared scheme, `script/test-ios`, `script/ios-build`, `mobile/ios/AGENTS.md` and `CLAUDE.md`.

Checks: `script/test-ios`, `script/test-ios --onboarding`, `script/ios-build`.

## Tier 3: keep unchanged

| Identifier                                                                                                                                     | Reason                                                 |
| ---------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------ |
| Noise prologue `rothcold-agent/noise/1` and the browser proof domain                                                                           | A change is a protocol break for every pinned client   |
| `status.service == "rothcold-agent"` and the protocol vectors                                                                                  | Wire value. The iPhone client rejects other values     |
| Browser keys `rothcold-theme`, `rothcold.invite`, `rothcold.noise-selection`, `rothcold.github-onboarding`, IndexedDB `rothcold-noise-devices` | A change signs every browser out and loses preferences |
| Keychain service `org.rothcold.agent.noise-v1.device-credential`                                                                               | Not visible                                            |
| `X-Rothcold-*` HTTP headers on the integration and adapter routes                                                                              | Wire names checked by the server and the adapter       |
| PostgreSQL schemas `rothcold_host`, `rothcold_onboarding`                                                                                      | A change needs a migration and has no user value       |
| Rust crates, Swift type names, `ROTHCOLD_*` environment names, Docker labels                                                                   | Internal or operator-only                              |

Add one line to `AGENTS.md`: these identifiers are intentional legacy names, so agents must not rename them.

## Tier 4: external accounts (owner operations, PR 4)

1. Register `<domain>` and issue public TLS certificates for the Web origin and the separate connector origin.
2. Update the GitHub OAuth app name, homepage and callback `https://<domain>/auth/callback`.
3. Update the SMTP sender mailbox and the relay authorization for the new domain.
4. Serve the `webcredentials` association for the new bundle ID on `<domain>`, and set `ROTHCOLD_GITHUB_CALLBACK_HOST`.
5. Update the trusted Web configuration (official origin and pin mapping) and the handtest entry point origins in `hermes-adapter/handtest/entrypoint.py.in`.
6. Done: the repository is `rothcold/mimir`. Point local remotes at `git@github.com:rothcold/mimir.git`.

## Migrate existing installs

- Owner Gateways (self-hosted and handtest): disable and remove the old `rothcold_agent` plugin before you install the new one. Two plugins must not point at one workspace. Run `/mimir-connect` again on Hosted.
- Hermes keys sessions by platform. A new platform name can start new Hermes sessions for existing threads. Rothcold history is not affected. Verify this against the pinned Hermes contract before the migration.
- iPhone development installs with the new bundle ID cannot read the old Keychain entry. Sign in again.
- The handtest Host database does not store the product name. It needs no migration.

## Search procedure for each renamed identifier

For each old identifier, search separately for: direct references, type-level references, string literals, dynamic imports, re-exports and barrel files, test and mock files, generated or lock files, Xcode project files, and `.pen` designs. After each PR, `git grep -i rothcold` must return only Tier 3 identifiers, the git history and this plan.

## Order

1. Decisions table.
2. PR 1 (visible text), target `release/v1.0.0`.
3. PR 2 (Hermes plugin), target `release/v1.0.0`.
4. PR 3 (Apple identifiers), target `release/v1.0.0`.
5. Tier 4 operations, then PR 4 with the domain and repository references.
6. Migrate the owner Gateways and the handtest.
7. Then publish the first immutable connector release.
