# Rust mobile core

Read the [repository rules](../../AGENTS.md) first. Run commands from the repository root.

## Ownership

- Keep shared mobile product rules in Rust and expose them to Swift through UniFFI. For example, `active_directory` in `src/lib.rs` preserves server order and omits effectively archived threads. Keep SwiftUI, socket I/O and Keychain access in the [iPhone app](../ios/AGENTS.md).
- Keep the native handshake and record codec in `src/noise.rs`. Reuse the `rothcold-noise-protocol` path dependency from `server/noise-protocol/` for wire types and pin verification. Expose failures through typed UniFFI errors with `thiserror`; do not duplicate the protocol in Swift.
- Keep the binding generator in `src/bin/bindgen.rs` behind the `bindgen` feature. Generate Swift bindings from the crate with `script/ios-core`; do not edit or commit `mobile/ios/Generated/`.

## Dependencies and checks

- This crate has its own [manifest](Cargo.toml) and [lockfile](Cargo.lock), separate from `server/`. Add a dependency with `cargo add --manifest-path mobile/core/Cargo.toml <crate>`; use `--dev` for test-only crates. Choose the latest compatible stable release for new dependencies. Preserve the exact UniFFI pin unless upgrading the bindings and generator together.
- For an existing checkout, use `cargo fetch --locked --manifest-path mobile/core/Cargo.toml`. Run `cargo test --locked --manifest-path mobile/core/Cargo.toml` for Rust checks. If the exported API changes, read the iPhone guide, update the Swift callers, and run `script/test-ios` on Apple silicon to check the generated interface against those callers. Use `script/ios-core` for device and simulator archives.
- Update this guide when ownership, the UniFFI boundary or the build and dependency workflow changes.
