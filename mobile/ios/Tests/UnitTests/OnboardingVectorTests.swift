import Foundation

extension IOSNoiseHarness {
    static func onboardingVectors() throws {
        let url = URL(filePath: "server/noise-protocol/vectors/host-onboarding-v1.json")
        guard let vectors = try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: [[String: Any]]],
              let requests = vectors["requests"], let outcomes = vectors["outcomes"] else { throw CheckFailed(description: "Missing vectors") }
        let pin = Data(1...32), nonce = Array(pin.reversed()), token = String(repeating: "A", count: 43)
        let actual: [NativeRequest] = [.signup(pin: pin, username: "fixture-owner", password: "vector-password", email: "owner@example.test", invite: nil),
            .resend(pin: pin, challenge: token), .verifySignup(pin: pin, challenge: token, code: "01234567"),
            .recovery(pin: pin, email: "owner@example.test"), .resendRecovery(pin: pin, challenge: token),
            .finishRecovery(pin: pin, challenge: token, code: "01234567", newPassword: "vector-new-password"), .accountEmail,
            .bindEmail("other@example.test"), .resend(pin: nil, challenge: token), .verifyBinding(token, code: "01234567"),
            .githubBegin(pin: pin, nonce: nonce), .githubExchange(pin: pin, nonce: nonce, state: token, code: "vector-code"),
            .githubEnroll(pin: pin, nonce: nonce, proof: token, username: "fixture-only", invite: nil, name: "Fixture iPhone"),
            .githubEnroll(pin: pin, nonce: nonce, proof: token, username: nil, invite: nil, name: "Fixture iPhone")]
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
        guard let authorize = outcomes.first(where: { $0["type"] as? String == "github_authorize" }) else {
            throw CheckFailed(description: "Missing GitHub authorize vector")
        }
        let auth = try decoder.decode(GitHubAuthorize.self, from: JSONSerialization.data(withJSONObject: authorize))
        let host = "host.example.test", now = Date(timeIntervalSince1970: 1700000000)
        let intent = try GitHubIntent(auth, callbackHost: host, now: now)
        try verify((try? GitHubIntent(auth, callbackHost: "other.example.test", now: now)) == nil, "reject untrusted redirect")
        let foreign = GitHubAuthorize(url: auth.url.replacingOccurrences(of: "//github.com/", with: "//example.test/"), expiresAt: auth.expiresAt)
        try verify((try? GitHubIntent(foreign, callbackHost: host, now: now)) == nil, "reject non-GitHub authorization origin")
        let dedicatedAuth = GitHubAuthorize(url: auth.url.replacingOccurrences(of: "host.example.test%2F&", with: "host.example.test%2Fauth%2Fcallback&"), expiresAt: auth.expiresAt)
        let dedicated = try GitHubIntent(dedicatedAuth, callbackHost: host, now: now)
        try verify(intent.callbackPath == "/" && dedicated.callbackPath == "/auth/callback", "system callback path follows verified intent")
        let valid = "https://\(host)/?code=test-code&state=\(token)"
        guard let callback = URL(string: valid) else { throw CheckFailed(description: "Fixture callback") }
        try verify(try intent.code(from: callback, now: now) == "test-code", "valid callback")
        guard let issued = URL(string: "https://\(host)/auth/callback?code=test-code&state=\(token)&iss=https%3A%2F%2Fgithub.com%2Flogin%2Foauth") else {
            throw CheckFailed(description: "Fixture callback with issuer")
        }
        try verify(try dedicated.code(from: issued, now: now) == "test-code", "dedicated callback with exact issuer")
        try verify((try? dedicated.code(from: callback, now: now)) == nil && (try? intent.code(from: issued, now: now)) == nil, "callback paths are not interchangeable")
        try verify((try? intent.code(from: callback, now: Date(timeIntervalSince1970: Double(auth.expiresAt)))) == nil, "expired intent")
        for invalid in [valid + "&state=\(token)", valid + "&code=other", valid + "&error=denied", valid + "#fragment",
                        valid + "&iss", valid + "&iss=", valid + "&iss=other", valid + "&iss=https://github.com/login/oauth&iss=https://github.com/login/oauth",
                        valid.replacingOccurrences(of: token, with: "foreign"), valid.replacingOccurrences(of: "/?", with: "/other?"),
                        valid.replacingOccurrences(of: host, with: "user@\(host)"), valid.replacingOccurrences(of: host, with: "\(host):443"),
                        valid.replacingOccurrences(of: host, with: "wrong.test"), valid.replacingOccurrences(of: "https:", with: "http:")] {
            guard let url = URL(string: invalid) else { throw CheckFailed(description: "Invalid fixture URL") }
            try verify((try? intent.code(from: url, now: now)) == nil, "reject foreign or ambiguous callback")
        }
        try accountVectors(encoder: encoder, decoder: decoder)
        try inviteVectors(encoder: encoder, decoder: decoder)
        print("Native M3 wire vectors and callback validation passed")
    }

    private static func accountVectors(encoder: JSONEncoder, decoder: JSONDecoder) throws {
        let url = URL(filePath: "server/noise-protocol/vectors/host-account-v1.json")
        guard let vectors = try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: [[String: Any]]],
              let requests = vectors["requests"], let outcomes = vectors["outcomes"] else { throw CheckFailed(description: "Missing account vectors") }
        let actual: [NativeRequest] = [.setPassword(newPassword: "vector-new-password"), .deleteAccount(password: "vector-password")]
        try verify(actual.count == requests.count, "account request vector count")
        for (index, request) in actual.enumerated() {
            let encoded = try JSONSerialization.jsonObject(with: encoder.encode(request)) as? NSDictionary
            try verify(encoded?.isEqual(to: requests[index]) == true, "account wire vector \(index)")
        }
        guard let status = outcomes.first(where: { $0["type"] as? String == "status" }) else {
            throw CheckFailed(description: "Missing account status vector")
        }
        let decoded = try decoder.decode(ServiceStatus.self, from: JSONSerialization.data(withJSONObject: status))
        try verify(decoded.capabilities.contains(.setPasswordV1) && decoded.capabilities.contains(.deleteAccountV1),
                   "account capabilities decode")
        for kind in ["password_set", "account_deleted"] {
            try verify(outcomes.contains { $0["type"] as? String == kind } && OutcomeKind(rawValue: kind) != nil, "outcome \(kind)")
        }
    }

    private static func inviteVectors(encoder: JSONEncoder, decoder: JSONDecoder) throws {
        let url = URL(filePath: "server/noise-protocol/vectors/host-invites-v1.json")
        guard let vectors = try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: [[String: Any]]],
              let requests = vectors["requests"], let guest = vectors["guest_requests"], let outcomes = vectors["outcomes"]
        else { throw CheckFailed(description: "Missing invite vectors") }
        let pin = Data(1...32), nonce = Array(pin.reversed()), token = String(repeating: "A", count: 43)
        let actual: [NativeRequest] = [.invites, .inviteCreate, .inviteRevoke(id: "00000000-0000-4000-8000-000000000001")]
        let guestActual: [NativeRequest] = [
            .signup(pin: pin, username: "fixture-invitee", password: "vector-password", email: "invitee@example.test", invite: "ABCD-EFGH-JKMN"),
            .githubEnroll(pin: pin, nonce: nonce, proof: token, username: "fixture-invitee", invite: "ABCD-EFGH-JKMN", name: "Fixture iPhone")]
        try verify(actual.count == requests.count && guestActual.count == guest.count, "invite request vector count")
        for (index, request) in (actual + guestActual).enumerated() {
            let encoded = try JSONSerialization.jsonObject(with: encoder.encode(request)) as? NSDictionary
            try verify(encoded?.isEqual(to: (requests + guest)[index]) == true, "invite wire vector \(index)")
        }
        guard let status = outcomes.first(where: { $0["type"] as? String == "status" }),
              let list = outcomes.first(where: { $0["type"] as? String == "invites" }),
              let created = outcomes.first(where: { $0["type"] as? String == "invite_created" })
        else { throw CheckFailed(description: "Missing invite outcome vectors") }
        let decoded = try decoder.decode(ServiceStatus.self, from: JSONSerialization.data(withJSONObject: status))
        try verify(decoded.capabilities.contains(.hostedInvitesV1), "invite capability decode")
        let invites = try decoder.decode(InviteList.self, from: JSONSerialization.data(withJSONObject: list))
        try verify(invites.available == 1 && invites.invites.count == 2 && invites.invites[0].redeemedAt == nil
                   && invites.invites[1].redeemedAt == 1796650000, "invite list decode")
        let receipt = try decoder.decode(CreatedInvite.self, from: JSONSerialization.data(withJSONObject: created))
        try verify(receipt.code == "ABCD-EFGH-JKMN" && receipt.invite.hint == "JKMN", "created invite decode")
        try verify(normalizedInvite(" abcd-efghjkmn ") == "ABCD-EFGHJKMN" && normalizedInvite("ABCD-EFGH") == nil, "invite normalization")
    }
}
