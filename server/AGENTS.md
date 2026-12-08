# Rust server

Read the [repository rules](../AGENTS.md) first. Run the commands below from the repository root.

## Crate boundaries

- Keep the API binary and runtime in `src/`. Use Tokio for asynchronous work, Axum for HTTP and WebSocket listeners, Serde for wire types, and `rusqlite` for the local SQLite store. The server owns workspace storage and the loopback adapter listener; it does not serve the Web build.
- Keep shared Noise wire types, the `snow` protocol implementation and test vectors in `noise-protocol/`. Keep listener configuration, device admission and store dispatch on the server side. Follow the [client contract](../docs/noise-client-contract.md) when changing a message used by Web or iOS.
- Keep Hosted PostgreSQL access in `host-store/` with the `postgres` crate; schema changes belong with the corresponding migrations there. Preserve account routing and isolation through the server bridge. Do not treat the Hosted store as a replacement for the local SQLite store.

## Dependencies and checks

- Add crates with `cargo add --manifest-path server/Cargo.toml -p <package> <crate>`. Select `rothcold-agent`, `rothcold-host-store` or `rothcold-noise-protocol` according to which crate uses the dependency. Use `--dev` for test-only dependencies and enable only the features needed by that crate. Keep the owning manifest and the workspace's `server/Cargo.lock` together.
- For an existing checkout, fetch with `cargo fetch --locked --manifest-path server/Cargo.toml`. Build with `script/build`, which uses the locked dependency graph. Do not use `cargo install` to add a library to a crate.
- Run `script/test-noise` for client contract changes. For Hosted persistence or routing, run `script/test-host-store`, `script/test-host-bridge` and `script/test-host-runtime`. Use the root guide for the joined Gateway and onboarding checks.
- Update this guide when crate ownership, storage or transport libraries, or the Cargo workflow changes.
