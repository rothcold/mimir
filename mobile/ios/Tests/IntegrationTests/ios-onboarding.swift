import Foundation

extension IOSNoiseHarness {
    @MainActor static func runOnboarding(root: URL) async throws {
        struct Ready: Decodable { let pin: [UInt8]; let noiseNativeAddr: String }
        struct Mail: Decodable { let recipient: String; let code: String }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let ready = try decoder.decode(Ready.self, from: Data(contentsOf: root.appending(path: "ready.json")))
        try verify(ready.noiseNativeAddr.hasPrefix("127.0.0.1:"), "local M3 fixture only")
        let config = OfficialServerConfig(info: ["RothcoldOfficialEndpoint": ready.noiseNativeAddr,
            "RothcoldOfficialPin": ready.pin.map { String(format: "%02x", $0) }.joined()], environment: [:])
        let suite = "org.rothcold.m3-test-\(UUID().uuidString)"
        guard let prefs = UserDefaults(suiteName: suite) else { throw CheckFailed(description: "Disposable defaults") }
        defer { prefs.removePersistentDomain(forName: suite) }
        let work = Workspace(store: FixtureCredentialStore(), preferences: prefs, officialConfig: config)
        let user = "ios-m3", password = "fixture password only", email = "first@example.test"
        func code(_ address: String, after count: Int = 0) async throws -> String {
            for _ in 0..<100 {
                let lines = try String(contentsOf: root.appending(path: "mail.jsonl"), encoding: .utf8).split(separator: "\n")
                for line in lines.dropFirst(count).reversed() {
                    if let mail = try? JSONDecoder().decode(Mail.self, from: Data(line.utf8)), mail.recipient == address { return mail.code }
                }
                try await Task.sleep(for: .milliseconds(50))
            }
            throw CheckFailed(description: "Disposable mail not delivered")
        }
        await work.restoreSelection()
        try verify(work.screen == .signIn && work.supports(.hostedRegistrationV1), "pinned M3 peer")
        await work.beginSignup(username: user, password: password, email: email, invite: "")
        try verify(work.onboarding.signupChallenge?.deliveryAccepted == true, "signup mail")
        await work.signInPassword(username: user, password: password, name: "Test phone")
        try verify(work.screen == .signIn, "no session before verification")
        guard let recoveryAvailable = work.onboarding.signupChallenge?.resendAt else { throw CheckFailed(description: "Missing mail cooldown") }
        let signupCode = try await code(email)
        await work.resendSignup()
        try verify(work.onboarding.signupChallenge != nil && work.message != nil, "early resend rejected")
        await work.verifySignup(code: signupCode)
        try verify(work.onboarding.signupChallenge == nil && work.screen == .signIn, "verified without minting a device")
        await work.signInPassword(username: email.uppercased(), password: password, name: "Test phone")
        await work.navigate(.settings)
        try verify(work.onboarding.accountEmail?.email == email, "verified signup email")
        await work.signOut(); await work.reconnect()
        let host = "official.example.test"
        func callback(_ intent: GitHubIntent) throws -> URL {
            let items = URLComponents(url: intent.authorizationURL, resolvingAgainstBaseURL: false)?.queryItems ?? []
            guard let state = items.first(where: { $0.name == "state" })?.value,
                  let challenge = items.first(where: { $0.name == "code_challenge" })?.value,
                  let result = URL(string: "https://\(host)\(intent.callbackPath)?state=\(state)&code=fixture-9081-\(challenge)") else {
                throw CheckFailed(description: "Missing fixture OAuth parameters")
            }
            return result
        }
        await work.signInGitHub(host: host, name: "Canceled phone") { _ in throw CancellationError() }
        try verify(work.screen == .signIn && work.onboarding.usernameDeadline == nil, "canceled authentication does not enroll")
        await work.signInGitHub(host: host, name: "Test phone", authorize: callback)
        try verify(work.screen == .signIn && work.onboarding.usernameDeadline != nil, "first GitHub sign-in requires username")
        let deadline = work.onboarding.usernameDeadline
        await work.finishGitHub(username: "shadow@example.test")
        try verify(work.screen == .signIn && work.onboarding.usernameDeadline == deadline && work.message?.contains("cannot contain @") == true,
                   "an invalid new name leaves the original GitHub enrollment available for correction")
        await work.finishGitHub(username: user)
        try verify(work.screen == .signIn && work.onboarding.usernameDeadline != nil, "username conflict stays on same proof")
        await work.finishGitHub(username: "github-ios")
        await work.navigate(.settings)
        try verify(work.screen == .workspace && work.onboarding.accountEmail?.email == nil && work.onboarding.accountEmail?.hasPassword == false,
                   "GitHub-only account has no email or password")
        for (prior, next) in [(nil as String?, "bound@example.test"), ("bound@example.test", "replacement@example.test")] {
            await work.beginBinding(email: next)
            await work.refresh()
            try verify(work.onboarding.bindingChallenge != nil && work.onboarding.accountEmail?.email == prior, "prior binding unchanged")
            let currentCode = try await code(next)
            await work.verifyBinding(code: currentCode == "00000000" ? "11111111" : "00000000")
            await work.refresh()
            try verify(work.onboarding.bindingChallenge != nil && work.onboarding.accountEmail?.email == prior, "wrong code preserves binding")
            await work.verifyBinding(code: currentCode)
            try verify(work.onboarding.accountEmail?.email == next, "verified new binding")
        }
        await work.signOut(); await work.reconnect()
        await work.signInGitHub(host: host, name: "Returning phone", authorize: callback)
        await work.navigate(.settings)
        try verify(work.onboarding.accountEmail?.email == "replacement@example.test", "returning GitHub identity resumes original workspace")
        await work.signOut()
        await work.reconnect()
        try verify(work.supports(.passwordRecoveryV1), "recovery capability on verified connection")
        await work.beginRecovery(email: "unknown@example.test")
        try verify(work.onboarding.recoveryChallenge != nil && work.screen == .signIn, "generic challenge for unknown mailbox")
        work.cancelOnboarding()
        // Use the actual shared signup/recovery address cooldown and only the next delivered letter.
        try await Task.sleep(for: .seconds(max(0, Double(recoveryAvailable) + 1 - Date().timeIntervalSince1970)))
        let mailCount = try String(contentsOf: root.appending(path: "mail.jsonl"), encoding: .utf8).split(separator: "\n").count
        await work.beginRecovery(email: email.uppercased())
        try verify(work.screen == .signIn && work.onboarding.recoveryChallenge != nil, "pinned recovery challenge after mail cooldown")
        let recoveryCode = try await code(email, after: mailCount)
        let replacement = "recovered fixture password"
        await work.finishRecovery(code: recoveryCode, password: replacement)
        try verify(work.screen == .signIn && work.onboarding.recoveryChallenge == nil, "reset without enrollment")
        await work.signInPassword(username: user, password: password, name: "old password")
        try verify(work.screen == .signIn, "old password no longer valid")
        await work.signInPassword(username: user, password: replacement, name: "recovered phone")
        await work.navigate(.settings)
        try verify(work.screen == .workspace && work.onboarding.accountEmail?.email == email, "recovered original workspace")
        await work.signOut()
        print("Joined Swift/Noise M3 signup, GitHub enrollment, email binding and password recovery passed")
    }
}
