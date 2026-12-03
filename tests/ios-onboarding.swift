import Foundation

extension IOSNoiseHarness {
    static func onboardingVectors() throws {
        let url = URL(filePath: "server/noise-protocol/vectors/host-onboarding-v1.json")
        guard let vectors = try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: [[String: Any]]],
              let requests = vectors["requests"], let outcomes = vectors["outcomes"] else { throw CheckFailed(description: "Missing vectors") }
        let pin = Data(1...32), nonce = Array(pin.reversed()), token = String(repeating: "A", count: 43)
        let actual: [NativeRequest] = [.signup(pin: pin, username: "fixture-owner", password: "vector-password", email: "owner@example.test"),
            .resend(pin: pin, challenge: token), .verifySignup(pin: pin, challenge: token, code: "01234567"), .accountEmail,
            .bindEmail("other@example.test"), .resend(pin: nil, challenge: token), .verifyBinding(token, code: "01234567"),
            .githubBegin(pin: pin, nonce: nonce), .githubExchange(pin: pin, nonce: nonce, state: token, code: "vector-code"),
            .githubEnroll(pin: pin, nonce: nonce, proof: token, username: "fixture-only", name: "Fixture iPhone"),
            .githubEnroll(pin: pin, nonce: nonce, proof: token, username: nil, name: "Fixture iPhone")]
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        try verify(actual.count == requests.count, "M3 request vector count")
        for (index, request) in actual.enumerated() {
            var expected = requests[index]
            if index == actual.count - 1 { expected["device"] = ["type": "native", "name": "Fixture iPhone"] }
            let encoded = try JSONSerialization.jsonObject(with: encoder.encode(request)) as? NSDictionary
            try verify(encoded?.isEqual(to: expected) == true, "M3 wire vector \(index)")
        }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let auth = try decoder.decode(GitHubAuthorize.self, from: JSONSerialization.data(withJSONObject: outcomes[7]))
        let host = "host.example.test", now = Date(timeIntervalSince1970: 1700000000)
        let intent = try GitHubIntent(auth, callbackHost: host, now: now)
        try verify((try? GitHubIntent(auth, callbackHost: "other.example.test", now: now)) == nil, "reject untrusted redirect")
        let foreign = GitHubAuthorize(url: auth.url.replacingOccurrences(of: "//github.com/", with: "//example.test/"), expiresAt: auth.expiresAt)
        try verify((try? GitHubIntent(foreign, callbackHost: host, now: now)) == nil, "reject non-GitHub authorization origin")
        let valid = "https://\(host)/?code=test-code&state=\(token)"
        guard let callback = URL(string: valid) else { throw CheckFailed(description: "Fixture callback") }
        try verify(try intent.code(from: callback, now: now) == "test-code", "valid callback")
        try verify((try? intent.code(from: callback, now: Date(timeIntervalSince1970: Double(auth.expiresAt)))) == nil, "expired intent")
        for invalid in [valid + "&state=\(token)", valid + "&code=other", valid + "&error=denied", valid + "#fragment",
                        valid.replacingOccurrences(of: token, with: "foreign"), valid.replacingOccurrences(of: "/?", with: "/other?"),
                        valid.replacingOccurrences(of: host, with: "user@\(host)"), valid.replacingOccurrences(of: host, with: "\(host):443"),
                        valid.replacingOccurrences(of: host, with: "wrong.test"), valid.replacingOccurrences(of: "https:", with: "http:")] {
            guard let url = URL(string: invalid) else { throw CheckFailed(description: "Invalid fixture URL") }
            try verify((try? intent.code(from: url, now: now)) == nil, "reject foreign or ambiguous callback")
        }
        print("Native M3 wire vectors and callback validation passed")
    }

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
        func code(_ address: String) async throws -> String {
            for _ in 0..<100 {
                let lines = try String(contentsOf: root.appending(path: "mail.jsonl"), encoding: .utf8).split(separator: "\n")
                for line in lines.reversed() {
                    if let mail = try? JSONDecoder().decode(Mail.self, from: Data(line.utf8)), mail.recipient == address { return mail.code }
                }
                try await Task.sleep(for: .milliseconds(50))
            }
            throw CheckFailed(description: "Disposable mail not delivered")
        }
        await work.restoreSelection()
        try verify(work.screen == .signIn && work.supports(.hostedRegistrationV1), "pinned M3 peer")
        await work.beginSignup(username: user, password: password, email: email)
        try verify(work.onboarding.signupChallenge?.deliveryAccepted == true, "signup mail")
        await work.signInPassword(username: user, password: password, name: "Test phone")
        try verify(work.screen == .signIn, "no session before verification")
        let signupCode = try await code(email)
        await work.resendSignup()
        try verify(work.onboarding.signupChallenge != nil && work.message != nil, "early resend rejected")
        await work.verifySignup(code: signupCode)
        try verify(work.onboarding.signupChallenge == nil && work.screen == .signIn, "verified without minting a device")
        await work.signInPassword(username: user, password: password, name: "Test phone")
        await work.navigate(.settings)
        try verify(work.onboarding.accountEmail?.email == email, "verified signup email")
        await work.signOut(); await work.reconnect()
        let host = "official.example.test"
        func callback(_ url: URL, _: Int64) throws -> URL {
            let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
            guard let state = items.first(where: { $0.name == "state" })?.value,
                  let challenge = items.first(where: { $0.name == "code_challenge" })?.value,
                  let result = URL(string: "https://\(host)/?state=\(state)&code=fixture-9081-\(challenge)") else {
                throw CheckFailed(description: "Missing fixture OAuth parameters")
            }
            return result
        }
        await work.signInGitHub(host: host, name: "Canceled phone") { _, _ in throw CancellationError() }
        try verify(work.screen == .signIn && work.onboarding.usernameDeadline == nil, "canceled authentication does not enroll")
        await work.signInGitHub(host: host, name: "Test phone", authorize: callback)
        try verify(work.screen == .signIn && work.onboarding.usernameDeadline != nil, "first GitHub sign-in requires username")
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
        print("Joined Swift/Noise M3 signup, GitHub first and returning enrollment, conflict, bind and replace passed")
    }
}
