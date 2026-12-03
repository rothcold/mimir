# Native iPhone Noise v1

This client is built for iPhone (iOS 26.0 minimum). It talks directly to the normal Rust server using `Network.framework` TCP and the repository's shared Noise v1 codec through locked UniFFI. The raw TCP connection disables Nagle (`NWProtocolTCP.Options.noDelay`) for sequential Noise records. It does not use TLS: the Noise handshake authenticates the server against the independently checked pin. There is no client HTTP transport, HTTPS certificate, ATS override, domain requirement, or HTTP media URL. The adapter remains a separate service on `127.0.0.1:8766`. See the [v1 contract](noise-client-contract.md) and [ADR](adr/0002-noise-client-transport.md); the older HTTPS M0 instructions don't apply.

## Connect, restore and revoke

For a self-hosted workspace:

1. Start the normal server with a disposable or otherwise explicitly approved workspace; keep the adapter loopback-only. Run `rothcold-agent noise-pin` in its trusted shell and provide the resulting **public** 64-character hex pin over a separate authenticated channel. Restrict a private-interface bind with a firewall/VPN ACL.
2. In the app enter the assigned private IP address (optional port, default `8768`; use `[address]:port` for IPv6 ULA). Check the complete public pin independently before entering it. Loopback is for local simulation/testing only. Neither an address nor the ability to connect proves identity.
3. Tap **Verify and connect**. Only after a verified Noise handshake and service/version check does the app restore or offer **Sign in**. Use the owner token transiently and pick a recognizable device name. The device credential is the only secret kept in Keychain, keyed by the canonical endpoint and verified pin, non-synchronizing and `WhenUnlockedThisDeviceOnly`. There is no migration of older HTTP sessions. Defaults store only the selected public endpoint/pin and appearance.
4. **Settings → Sign out this device** waits for server-side revocation (or a later authorization rejection) rather than silently treating a failed network request as signed out. Devices can revoke other devices. **Change server** clears workspace state and drafts; it does not revoke the old credential. If another device revokes this one while the app is closed, a denied restore clears the stale credential and shows sign-in. For a lost enrollment receipt, check and revoke any orphan from another signed-in device; don't blindly enroll again. For a changed pin, verify the replacement out of band and select it explicitly. No automatic pin replacement or mutation retry.

### Official Host

`script/ios-build` builds the official app by default. Keep a trusted JSON file **outside the repository**, for example `$HOME/.config/rothcold/ios-official.json`. Copy this template and replace both example values before building:

```json
{
  "endpoint": "host.example:8768",
  "pin": "<independently verified 64-hex Noise responder public pin>"
}
```

The file contains only public trust configuration, not a Noise private key, password, or owner/device token. Use a hostname or IP with an optional port (default `8768`); use `[address]:port` for IPv6 with a port. Use the native Noise endpoint, not an HTTPS URL. Obtain the expected endpoint and responder pin independently as described in the [Host M0 trust and rotation runbook](host-m0-runbook.md).

```sh
ROTHCOLD_IOS_OFFICIAL_CONFIG="$HOME/.config/rothcold/ios-official.json" script/ios-build
```

Missing or malformed config stops the build. For an explicitly self-hosted build, run `script/ios-build --self-hosted`; it ignores the config variable and embeds two empty settings. Both commands build Release apps, check the compiled `Rothcold.app/Info.plist` on both SDKs and print the two exact `.app` paths only on success. Use those paths from the current successful run under `mobile/core/target/ios-build/{official,self-hosted}-…`, not an earlier artifact after a failure. The device app (`iphoneos`) is unsigned. Only the simulator app (`iphonesimulator`) gets a local ad-hoc signature so Keychain works; it uses no Apple account, signing certificate, developer team or provisioning profile. The build command does not install either app, create an IPA or distribute the apps.

For a Debug run from Xcode, set `ROTHCOLD_OFFICIAL_ENDPOINT` and `ROTHCOLD_OFFICIAL_PIN` in `mobile/ios/Local.xcconfig` using one `KEY = value` line per setting. Use the independently verified values. Git ignores this file. If you omit it, both settings default to empty. Release does not read it.

For a separate local signed Xcode build, use the same verified values as Release build settings `ROTHCOLD_OFFICIAL_ENDPOINT` and `ROTHCOLD_OFFICIAL_PIN` under your own signing setup. Check the resulting `RothcoldOfficialEndpoint` and `RothcoldOfficialPin` strings in the final app's `Info.plist` (for example with `plutil -p`). Official Release uses only the bundled settings; no discovery, trust-on-first-use or automatic self-hosted fallback is used.

On a fresh configured install, verify the bundled responder first and sign in with the official username, masked password and device name. The owner token is not used, and password bytes are not trimmed, normalized or stored. Relaunch restores the endpoint-and-pin-scoped device credential from Keychain. Use self-hosted server is an explicit route change. Open official workspace switches back from the Connect screen.

Official Settings shows Hermes integration and Change password only when the verified peer advertises the corresponding capability. Hermes status reports authorization and the last contact, not presence. Copy the one-time grant before leaving the screen; rotation or revocation invalidates the old grant without signing out devices or replaying uncertain turns. Password changes revoke all devices but leave workspace data and Hermes grants alone. An invalid current password leaves the device signed in; a lost change receipt returns to Sign in without retrying. Try the new password first. See the [password contract](host-password-change.md).

## M3 account access on iPhone

On a verified official connection that advertises `hosted_registration_v1`, choose Create an account. Enter a username, password and email. Verify the eight-digit code, then sign in. In Settings, Account email shows the verified binding when `hosted_account_metadata_v1` is available. A change to that address takes effect only after verification. See the [M3 wire contract](host-onboarding.md) for resend, expiry and attempt limits.

To enable Continue with GitHub, add `github_callback_host` to the trusted JSON. Use the lowercase DNS name of the first-party callback, not a URL, IP, port, wildcard or Noise endpoint. Leave the key absent for a build without GitHub. The HTTPS callback must be `https://<github_callback_host>/` both in the dedicated OAuth App and on Host. Do not enable registration on a live service to run a fixture.

For a signed device build, enable Associated Domains for the app ID and provisioning profile. Set `ROTHCOLD_GITHUB_CALLBACK_HOST` and select `GitHub.entitlements` as `CODE_SIGN_ENTITLEMENTS` for the app target. Serve `/.well-known/apple-app-site-association` over trusted HTTPS without redirects on that domain, with `webcredentials.apps` containing the signed app’s exact application identifier. Check the signed app and profile entitlements, not just the source plist. Do not log callback query strings or Referer at ingress. The iPhone starts an ephemeral system authentication session. It checks the HTTPS callback and its live state and submits the code with the original nonce on native pinned Noise. No Web session is imported. A first login requires an available site username, not an email. If enrollment is unconfirmed, start a new login rather than replaying it.

Run `script/test-ios --onboarding` on Apple silicon with PostgreSQL 17 `initdb` and `pg_ctl` on PATH. It starts a private Unix-socket cluster and the test-only loopback Host with synthetic TLS mail and OAuth providers. Set `SCREENSHOTS=1` to also check the Release account screens on a disposable simulator (prepare both SDK libraries with `script/ios-core`). This does not verify the OS domain association, real providers, Keychain on physical hardware, or cellular reachability.

## M3 physical-device acceptance

Use the [release checklist](rothcold-agent-v1.0.0-host-checklist.md), an approved M3 staging Host with a separately verified public pin, two disposable mailboxes and dedicated test GitHub identities. Do not use owner credentials. Record build SHA, signed app identifier, iOS version, network and pass/fail per step. Do not record passwords, codes, URLs with queries, tokens or mailbox contents.

1. On Wi-Fi and cellular, open the signed official app without entering an endpoint or pin. Check the expected verified service. With a separate wrong-pin test build, verify that account operations remain unavailable.
2. Register with a required email. Before verification, try to sign in and confirm there is no workspace. Check early resend, old code after resend, expiry and reuse. Verify the current code, sign in and reopen the app.
3. Start GitHub on the phone with a test identity that has no public email. Cancel once. A foreign or expired callback must not sign in. Complete a fresh attempt, try an occupied username, then choose a unique one. Confirm that no email is requested. Sign out; after a GitHub rename, sign in again and verify the same workspace without a new username prompt. An unrelated Web session or a matching name/email must not link accounts.
4. In Settings, bind the first mailbox. Start a change to the second mailbox. Check the first binding on another authenticated device before and after a wrong or expired code. Verify the current code and confirm that both devices now show the second address.
5. Switch accounts and confirm that workspace data and pending challenges do not follow. Force-quit, restore the scoped native device, revoke it from a second device, and verify that it cannot restore. Keep APNs and the wider release checks separate from M3.

## Interrupted sends

After an interrupted send, reconnect intentionally. The in-memory draft locks its original UUID/text/attachment IDs until the same send is deliberately retried or the owner explicitly unlocks it after checking history. Unlocking does not undo a committed turn. Approval decisions are sent only to a displayed live prompt, never saved or retried. For `unknown`, confirm **Stop waiting** on that exact turn; it does not cancel backend work or move a late final.

## Workspace scope

- Rust projects the active directory from paged categories/threads. The native directory and category plot are decorative; their numbered rows are the accessible navigation index. The category plot gives way to rows when the first-message editor has focus. Back from a thread restores the category’s in-memory reading position and returns accessibility focus to the opening row when it is still present. On iPhone, a committed rightward swipe from the left screen edge uses the same Back action as the button: a conversation returns to its opening panel (including Inbox), and a category returns to the directory. Search matches active category names and thread titles. Category and thread archive flags are independent; archived conversations are still reachable from Inbox or the archived directory and allow live approval/recovery, but not ordinary sends.
- Categories and threads slide in from the right under the fixed workspace bar. Back slides the current pane right, revealing the opening panel. A left-edge drag previews that return without navigating until release; a short or interrupted drag settles back. iOS **Settings → Accessibility → Motion → Reduce Motion** removes horizontal travel without disabling Back. Top-bar section switches and content refreshes do not slide.
- Conversation history shows queue state, progress/commentary, live choices and selectable inline Markdown for finals. The reply composer stays above the keyboard while the timeline scrolls. A thread opens at its newest message unless opened from a specific Inbox reply. The timeline follows new content only when reading at the end; **Latest message** returns to it from earlier history. Foreground Inbox/history refreshes without marking on fetch; a visible final needs a continuous 600 ms interval before sending its own receipt. Whole-thread marking is explicit. Commands and skills can be loaded into the draft from the selected server without sending; `/approve` and `/deny` are bound to a single live choice at draft start or can be selected on the card itself.
- Uploads go through Files, up to eight staged IDs per message. The full authenticated bytes are streamed in sequence and checked against receipts. A transfer can close on cancel; it doesn't finish a partial upload or undo a committed upload. Downloads become private local copies only after the terminal receipt and exact size. Supported raster/audio/video can use local preview; unsupported files, including SVG/HTML, can only be saved using Files. While a preview is up the app rechecks authorization about once a second and rechecks before opening the export picker. A failed check closes the preview and discards the private copy. Copies are also cleared on dismissal, background, or server switch. Revocation is detected by requests, not pushed by the server; already completed user exports are outside that lifetime.
- Conversation messages and activity, and the Settings identity cards, use the workspace owner and agent names and avatars, with role-specific defaults for empty names or unavailable images. The owner avatar is a rounded rectangle and the agent avatar is hexagonal; neither uses the app logo. At most two 128-pixel thumbnails are kept in memory, not in the Files preview cache. Upload and bounded PNG/JPEG/GIF/WebP thumbnail downloads use the authenticated Noise session; avatars are discarded on background, session loss, or server switch. GIF/WebP display a still image. In Settings, tap a custom portrait to open its protected full-size preview. Settings also includes device list/revocation, avatar choose/clear, backend profile sync and appearance. System follows iOS; Light uses Ice Light and Dark uses Night. The system still draws the status bar, keyboard and Files controls.
- With `history_window_v1`, iPhone opens the latest page, prepends older pages on request and returns to the prior visible turn. Completed activity is fetched on disclosure; live progress and approval cards remain live. Inbox reply links can load older pages before positioning; receipt eligibility waits for verified history. A server without the capability keeps legacy paging and activity behavior.
- Native history displays independent server-recorded message, reply and activity times in the viewer’s locale and time zone, for both SQLite v8 and hosted PG 006 projections. Missing times are omitted, not fabricated. Late finals on released turns keep their own reply time. Times do not order history or acknowledge a read. Device expiry is a separate localized date.
- Not implemented: full Web block Markdown rendering, automatic foreground alert banners, durable drafts across termination, APNs or Android. Native playback depends on system codecs.

## Source layout

Start at `mobile/ios/App/RothcoldApp.swift` for app startup and `App/WorkspaceView.swift` for routing. Account entry and onboarding live in `Features/Auth/`; thread history and the composer live in `Features/Conversation/`. Shared Noise transport and Keychain storage are in `Core/Networking/` and `Core/Storage/`. The Xcode navigator follows the same directories as the filesystem. See the [project conventions](../AGENTS.md) when adding a feature or a test.

## Run locally on Apple silicon

Use Xcode 27.2, Python 3, the local `rustup` toolchain, and installed arm64 iOS/simulator Rust targets. `script/test-ios` builds the normal Rust server and runs the production Swift/UniFFI host harness with synthetic credentials, an OS-assigned localhost Noise port, and a disposable data directory. It needs exclusive access to adapter port `8766`. Its mock adapter uses the unchanged loopback HTTP contract; it is not a real Hermes Gateway run.

Run `script/test-ios-packaging` for an independent Release packaging check. It rejects missing and malformed trust files, builds with a disposable localhost hosted Noise peer via `script/ios-build`, and builds `--self-hosted` with the config variable still set. It checks both SDK plists for each variant and checks that the device app is unsigned and the simulator app is locally ad-hoc signed. It creates and deletes its own iPhone 17e on iOS 27.2 and cold-launches the resulting simulator apps unmodified using `simctl`, with no launch overrides. It checks screenshot text for the official account fields without manual address/pin fields and for the explicit self-hosted Connect screen. It prints the `mobile/core/target/ios-packaging-evidence-*` directory containing the build and check logs, screenshots and recognized text. The fixture config is temporary and the fixture-built official artifact is not for distribution.

For the installed iOS 27.2 simulator, create a disposable device instead of using a personal simulator or connected phone:

```sh
udid=$(xcrun simctl create 'Rothcold Noise Disposable 27.2' \
  com.apple.CoreSimulator.SimDeviceType.iPhone-17e \
  com.apple.CoreSimulator.SimRuntime.iOS-27-2)
cleanup() {
  xcrun simctl shutdown "$udid" >/dev/null 2>&1 || true
  xcrun simctl delete "$udid"
}
trap cleanup EXIT
xcrun simctl boot "$udid"
xcrun simctl bootstatus "$udid" -b
script/test-ios "$udid"
```

`script/test-ios "$udid"` additionally runs the XCTest against another isolated normal server. The fixture accepts only the dedicated iOS 27.2 simulator. It uses Xcode's disposable ad-hoc simulator signing for Keychain (the native unsigned checks remain separate), without an Apple account, developer team, provisioning profile, trust change, shared group, or Keychain mock. It exports named screenshots and redacted test logs into the printed `mobile/core/target/ios-evidence-*` directory. The separate reconnect scenario drops a genuine send receipt, verifies there is no automatic replay, checks the same device and exact draft after explicit reconnect, and proves the existing connection and cold start both reject a device revoked by an independent verified device. A different loopback relay address and a replacement pinned server prove Keychain entries cannot cross either boundary. The timeline XCTest uses its own synthetic workspace to check the end of a long final, fixed composer and keyboard geometry, earlier reading across updates, the Inbox reply jump, and per-reply read receipts. Its light and dark thread/keyboard screenshots are under `timeline/screenshots`. The separate Category XCTest checks a long directory with the same compact composer pinned above the keyboard, isolated text/file drafts, archive and restore, and an attachment-only start into the new thread. Its Ice Light and Night Category screenshots, with and without the keyboard, are under `category/screenshots`; it also checks category return scroll and thread move, archive and restore with the reply draft preserved. The main fixture captures the verified sign-in, directory, Inbox, download-only preview, and system Files in `screenshots`. It also verifies two distinct synthetic names and raster avatars in Conversation (`04-conversation`) and Settings (`35-settings`, `36-settings-dark`), then clears the owner image and renames the agent to verify per-role fallback and updates on both screens. Do not run it on a simulator with personal data.

The Category XCTest also checks cancelled and committed edge drags, Back buttons, a stationary workspace bar, and that the underlying pane stays out of accessibility. To review intermediate motion, use `simctl io "$udid" recordVideo` on the disposable simulator after entering the synthetic workspace. Record only the category/thread navigation (no sign-in or grant screens), then repeat with the simulator's system Reduce Motion enabled.

The fifth XCTest uses the separate synthetic, loopback-only hosted Noise fixture, not PostgreSQL or Hermes. It exercises official sign-in, Keychain restore, Hermes grant issuance/last contact/rotation/revocation, 48-turn paging and anchor preservation, lazy timed activity, receipt-backed sends, and rejected, confirmed and unconfirmed password changes. `hosted/screenshots/40-hosted-signin-light.png` through `44-hosted-history-dark.png` are captured without the grant or passwords shown. The normal-server tests cover actual SQLite v8 times. A real hosted PostgreSQL server on Linux or Mac joined to the SwiftUI app, physical iPhone operation (including VoiceOver and Dynamic Type), and APNs are not verified by these tests.

## Cross-client file check

The deterministic synthetic payload `ios-cross-client.bin` is 98,345 bytes (four Noise records), byte `i` = `(73*i + 19) % 256`, SHA-256 `e0a44fb296f2816dfd2699da22f394e5bd1bd5ab9999fe1081e4fe7f4db2b5d2`. The host and simulator fixtures write attachment/thread IDs and digests for their *disposable* servers. IDs from an exited fixture won't exist on the next server.

Run [`script/test-noise-joint`](../script/test-noise-joint) for the [automated Web-to-iPhone round trip](README.md#joint-web-and-iphone-acceptance). Unlike the standalone deterministic fixture, this test generates fresh random bytes in Chromium and checks the file returned by the iPhone UI in the original browser tab. For a separate transport-only check, the independently compiled iOS production transport can verify a peer attachment on a live disposable server: `mobile/core/target/ios-native-tests download <attachment-id>` with fixture-only `IOS_NOISE_TEST_ADDRESS`, `IOS_NOISE_TEST_PIN`, `IOS_NOISE_TEST_OWNER`, and `IOS_NOISE_TEST_ARTIFACTS` in the process environment. It prints `size sha256` and revokes its temporary device. Do not put a token in argv. A transport-only check does not replace the two-product UI test or authorize release.

Before a physical-device release, with explicit owner approval for the installation, verify local/private LAN or VPN permission and address reachability, pin mismatch/rotation, Keychain across true app restart and device lock, revocation while a native connection is open, VoiceOver/Dynamic Type and IME, local Photos/Files providers, export/save and representative raster/audio/video playback, and screenshots on a compact iPhone. Separately run the required Web and isolated Hermes Gateway checks on their supported hosts. No real device installs or trust/account changes are part of this runbook's automated checks.
