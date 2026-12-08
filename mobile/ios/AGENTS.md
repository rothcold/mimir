# iPhone app

Read the [repository rules](../../AGENTS.md) first. Run the commands below from the repository root.

## Structure and libraries

- Use SwiftUI for the iOS 26+ app. Keep lifecycle and root navigation in `App/`; put feature views, view models and domain models under `Features/<Feature>/`. Reuse `UI/Components/` and `UI/Theme/`. Match Xcode groups to the source tree and check target membership when adding a file.
- Use Network.framework in `Core/Networking/` for direct Noise over TCP, Security.framework in `Core/Storage/` for Keychain access, and AuthenticationServices for the system sign-in callback. Keep shared product rules in the [Rust mobile core](../core/Cargo.toml) behind UniFFI rather than duplicating them in Swift.
- Run `script/ios-core` to generate the Swift bindings and build the SDK-specific static libraries. Keep `Generated/` out of Git. Follow the [iPhone runbook](../../docs/noise-ios.md) for endpoint and pin configuration; local Debug settings do not belong in Release.

## Dependencies and checks

- The app is an Xcode project, not a standalone Swift package. Prefer the Apple SDK frameworks already in use. If an external Swift library is needed, add its product to the app target through Xcode's Swift Package Manager. Select the latest compatible stable release, resolve with `xcodebuild -resolvePackageDependencies -project mobile/ios/Rothcold.xcodeproj -scheme Rothcold`, and commit the shared `Package.resolved` with the project change. Do not create a separate `Package.swift` just to install an app dependency.
- For a dependency used by the Rust core, run `cargo add --manifest-path mobile/core/Cargo.toml <crate>` and keep `mobile/core/Cargo.lock` with the manifest. Preserve the UniFFI pin used for binding generation.
- On Apple silicon, run `script/test-ios` and `script/ios-build` for native changes. Use `script/test-ios --onboarding` for account access changes. A simulator or self-hosted build does not establish physical-device or official-build acceptance.
- Update this guide when target layout, framework ownership or the dependency workflow changes.
