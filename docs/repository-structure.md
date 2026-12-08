# Repository structure

This guide maps the repository for people who read or change the code. It explains where each part lives and what it owns. Protocol details, runbooks and acceptance rules stay in the linked documents.

## Top level

| Path | Owns |
| --- | --- |
| `server/` | Standalone Rust server. It owns the SQLite workspace, private attachments, the Noise responder and the loopback adapter endpoint on `127.0.0.1:8766`. |
| `web/` | React and TypeScript browser client, its Node edge (`server.mjs`), build scripts and the Noise codec. |
| `mobile/ios/` | SwiftUI iPhone app for iOS 26 and later. |
| `mobile/core/` | Shared Rust product rules, exposed to Swift through UniFFI. |
| `hermes-adapter/` | Python Hermes platform adapter. Only `mimir/` is the package. Connector guides for agents and operators also live here. |
| `hermes-compose/` | Docker Compose setup for hand tests against a Hermes Gateway. |
| `host-podman/` | Hosted deployment on one Debian server: rootless Podman units, Caddy and backups. `script/host-release` builds its release and `script/test-host-podman` tests it. |
| `script/` | Entry points for build, test, staging and iOS work. |
| `tests/` | Cross-platform test drivers, fixtures and Rust integration tests. |
| `docs/` | Protocol contracts, runbooks, architecture decisions and release plans. |
| `designs/` | Pencil design sources (`web.pen`, `mobile.pen`), `theme.json`, runtime captures and reference images. |
| `assets/brand/` | Meridian mark source files (SVG and PNG). |

Local tool and build output such as `.build/`, `.tools/`, `.screenshots/` and `.ruff_cache/` is not versioned.

## Data paths

There are three client paths. They do not share a transport.

1. Browser and iPhone clients connect to `server/` over Noise. No business HTTP route exists.
2. The Hermes adapter connects to `server/` over authenticated loopback HTTP on `/adapter/*`. Clients must never reach this listener.
3. The official Host mode uses `server/host-store/` (PostgreSQL) through the `host_*` modules and the `/integration/v1/*` routes.

## server/

| Path | Owns |
| --- | --- |
| `src/main.rs`, `src/lib.rs` | Process startup and crate wiring. |
| `src/store.rs`, `src/store/` | SQLite storage, archive flags and inbox queries. |
| `src/noise.rs`, `src/noise/` | Noise responder, transfers, authentication and identity. |
| `src/attachments.rs`, `src/attachments/` | Private file storage and transfer bounds. |
| `src/approvals.rs`, `src/sessions.rs`, `src/profiles.rs` | Live approvals, device sessions and profile sync. |
| `src/thread_titles.rs`, `src/slash_catalog.rs` | Automatic titles and the slash command directory. |
| `src/workspace_management.rs` | Metadata operations exposed to Hermes through `mimir_workspace`. |
| `src/host_*.rs`, `src/host_*/`, `src/host_state*` | Official Host bridge, onboarding, runtime and state. |
| `host-store/` | PostgreSQL store crate. Migrations 001 to 007 sit in `migrations/`. Pairing and onboarding SQL sit in their own folders. |
| `noise-protocol/` | Noise v1 protocol crate. Test vectors sit in `vectors/`. |

`server/Cargo.toml` declares the `host-store` and `noise-protocol` workspace members.

## web/

Browser code follows the layer rules in [AGENTS.md](../AGENTS.md).

| Path | Owns |
| --- | --- |
| `src/app/` | Bootstrap and routing. |
| `src/pages/` | Route composition only. |
| `src/features/<name>/` | Domain UI and behavior. Each feature has a public `index.ts`. The features are `agent-pairing`, `auth`, `composer`, `conversations`, `inbox`, `media`, `profile`, `settings` and `workspace`. |
| `src/components/` | Shared UI. `ui/` holds the shadcn controls. |
| `src/hooks/`, `src/utils/` | Shared React logic and small helpers. |
| `src/lib/noise/`, `src/lib/workspace/` | Shared transport and workspace contracts. |
| `src/assets/` | Bundled styles and the theme. |
| `public/` | Stable URL assets, including `theme.js` and brand icons. |
| `noise-codec/` | Rust codec compiled for the browser. |
| `script/` | Build helpers and tests for the Noise client. |
| `server.mjs`, `deployment.mjs`, `default-web-config.json` | Standalone edge runtime. They stay outside `src/`. |

## mobile/ios/

| Path | Owns |
| --- | --- |
| `App/` | Entry point, lifecycle and root navigation. |
| `Core/Networking/` | Noise socket, message and file transport, and onboarding responses. |
| `Core/Storage/` | Device-only Keychain storage. |
| `Features/<Feature>/{Views,ViewModels,Models}/` | Feature screens and state. Features are AgentPairing, Attachments, Auth, Conversation, Directory, Inbox, Profile, Settings and Workspace. The workspace view model is split into `Workspace.swift` (state and connection) and `Workspace+<Area>.swift` extensions for session, requests, history, account, agent connection, files, composer and profile. |
| `UI/Components/` | Reusable views and control styles. |
| `UI/Theme/` | Palette and theme roles. |
| `Resources/Assets.xcassets/` | Bundled artwork, linked to `assets/brand/`. |
| `Tests/UnitTests/`, `Tests/IntegrationTests/`, `Tests/UITests/`, `Tests/Support/` | Native checks and packaging helpers. |

Generated UniFFI output is not committed. `mobile/ios/Local.xcconfig` holds local endpoint settings and is not versioned.

## hermes-adapter/

| Path | Owns |
| --- | --- |
| `mimir/adapter.py` | Adapter lifecycle and the loopback HTTP contract. |
| `mimir/integration.py`, `pairing.py`, `connect_command.py` | Official Host connector, pairing and the `/mimir-connect` command. |
| `mimir/thread_titles.py`, `slash_catalog.py`, `workspace_management.py` | Title jobs, command discovery and workspace tools. |
| `mimir/plugin.yaml` | Plugin manifest. |
| `connect*.md`, `connector-release.md` | Operator and agent guides for the connector. |

## script/ and tests/

Scripts are the supported entry points. Run them instead of calling tools directly. Examples are `script/build`, `script/pnpm`, `script/uv`, `script/test`, `script/test-gateway`, `script/test-noise` and `script/ios-build`.

`tests/` holds the drivers that the scripts call, grouped by domain:

| Directory | Owns |
| --- | --- |
| `tests/browser/` | Chromium and Web drivers (`*.cjs`, `web-remote.mjs`), including the Host browser flows. |
| `tests/connect/` | Hermes connector packaging, install and the `/mimir-connect` gate. |
| `tests/host/` | Official Host gates: bridge, store, runtime, e2e, onboarding, M0 and handtest. Rust roots are here with their modules. |
| `tests/noise/` | Noise client and fixture drivers. |
| `tests/hermes/` | Real Gateway and adapter test drivers and the fixture model. |
| `tests/ios/` | iPhone design, ingress, onboarding and packaging drivers. |
| `tests/fixtures/` | Static media and SQL fixtures. |

Drivers in a group find the repository root with `parents[2]`. Cross-group imports insert the other group into `sys.path` at the top of the file. Old names `host_agent_connect*` are now `host_connect*`, and `*hosted*` file names are now `host*`. Python drivers use `test_*.py` or descriptive names. Rust integration tests are `*.rs`.

## Where the rules live

| Document | Use it for |
| --- | --- |
| [README.md](../README.md) | Product behavior, quickstart and operator setup. |
| [AGENTS.md](../AGENTS.md) | Instructions for agents working in the tree. |
| [docs/README.md](README.md) | Index of the protocol and acceptance guides. |
| [COLORS.md](../COLORS.md) | Design tokens and component mapping for Web and iPhone. |
