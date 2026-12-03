import Foundation
import Observation

struct EmailChallenge: Decodable, Sendable {
    let challenge: String
    let expiresAt: Int64
    let resendAt: Int64
    let deliveryAccepted: Bool
}

struct AccountEmail: Decodable, Sendable { let email: String?; let hasPassword: Bool }
struct GitHubAuthorize: Decodable, Sendable { let url: String; let expiresAt: Int64 }
struct GitHubVerified: Decodable, Sendable { let proof: String; let needsUsername: Bool; let expiresAt: Int64 }

@MainActor @Observable final class HostedOnboarding {
    var signupChallenge: EmailChallenge?
    var bindingChallenge: EmailChallenge?
    var accountEmail: AccountEmail?
    fileprivate var enrollment: Enrollment?
    var usernameDeadline: Int64? { enrollment?.verified.needsUsername == true ? enrollment?.verified.expiresAt : nil }

    fileprivate struct Enrollment {
        let nonce: [UInt8]
        let verified: GitHubVerified
        let api: NativeAPI
        let name: String
    }

    func reset() {
        signupChallenge = nil
        bindingChallenge = nil
        accountEmail = nil
        enrollment = nil
    }
}

extension Workspace {
    func signInPassword(username: String, password: String, name: String) async {
        guard isOfficialSession else { return }
        await signIn { api in
            try await api.loginPassword(username: username.trimmingCharacters(in: .whitespacesAndNewlines),
                                        password: password, name: name.trimmingCharacters(in: .whitespacesAndNewlines))
        }
    }

    func beginSignup(username: String, password: String, email: String) async {
        await use(on: .signIn) { api in
            onboarding.signupChallenge = try await api.registration(.signup(pin: api.selection.pin, username: username,
                password: password, email: email), .signupChallenge)
        }
    }

    func verifySignup(code: String) async {
        guard let challenge = onboarding.signupChallenge?.challenge else { return }
        await use(on: .signIn) { api in
            let _: EmptyResult = try await api.registration(.verifySignup(pin: api.selection.pin, challenge: challenge, code: code), .signupVerified)
            onboarding.signupChallenge = nil
            message = "Email verified. Sign in with your username and password."
        }
    }

    func resendSignup() async {
        guard let challenge = onboarding.signupChallenge?.challenge else { return }
        await use(on: .signIn) { api in
            onboarding.signupChallenge = try await api.registration(.resend(pin: api.selection.pin, challenge: challenge), .signupChallenge)
        }
    }

    func cancelOnboarding() {
        guard !busy else { return }
        onboarding.signupChallenge = nil
        onboarding.enrollment = nil
        message = nil
    }

    func signInGitHub(host: String, name: String, authorize: (URL, Int64) async throws -> URL) async {
        await use(on: .signIn) { api in
            onboarding.enrollment = nil
            var random = SystemRandomNumberGenerator()
            let nonce = (0..<32).map { _ in UInt8.random(in: .min ... .max, using: &random) }
            let pin = api.selection.pin
            let response: GitHubAuthorize = try await api.registration(.githubBegin(pin: pin, nonce: nonce), .githubAuthorize)
            let intent = try GitHubIntent(response, callbackHost: host)
            let callback: URL
            do { callback = try await authorize(intent.authorizationURL, intent.expiresAt) }
            catch { throw APIError.rejected(.invalid, "GitHub sign-in was canceled or the callback is unavailable. Start again.") }
            let code = try intent.code(from: callback)
            try Task.checkCancellation()
            let result: GitHubVerified = try await api.registration(.githubExchange(pin: pin, nonce: nonce, state: intent.state, code: code), .githubVerified)
            onboarding.enrollment = .init(nonce: nonce, verified: result, api: api, name: name)
        }
        if onboarding.enrollment?.verified.needsUsername == false { await finishGitHub(username: nil) }
    }

    func finishGitHub(username: String?) async {
        guard !busy, let pending = onboarding.enrollment, pending.verified.needsUsername == (username != nil) else { return }
        onboarding.enrollment = nil
        await signIn(passwordLogin: false) { api in
            guard pending.api === api, Date().timeIntervalSince1970 < Double(pending.verified.expiresAt) else {
                throw APIError.rejected(.invalid, "GitHub verification expired. Start again.")
            }
            do {
                return try await api.enrollGitHub(.githubEnroll(pin: api.selection.pin, nonce: pending.nonce,
                    proof: pending.verified.proof, username: username, name: pending.name))
            } catch APIError.rejected(.conflict, "Hosted username already exists") where username != nil {
                onboarding.enrollment = pending
                throw APIError.rejected(.conflict, "That username is unavailable. Choose another.")
            }
        }
    }

    func beginBinding(email: String) async {
        await use { api in onboarding.bindingChallenge = try await api.registration(.bindEmail(email), .emailBindChallenge, signedIn: true) }
    }

    func resendBinding() async {
        guard let challenge = onboarding.bindingChallenge?.challenge else { return }
        await use { api in onboarding.bindingChallenge = try await api.registration(.resend(pin: nil, challenge: challenge), .emailBindChallenge, signedIn: true) }
    }

    func verifyBinding(code: String) async {
        guard let challenge = onboarding.bindingChallenge?.challenge else { return }
        await use { api in
            onboarding.accountEmail = try await api.registration(.verifyBinding(challenge, code: code), .accountEmail, signedIn: true)
            onboarding.bindingChallenge = nil
        }
    }
}

struct GitHubIntent {
    let authorizationURL: URL
    let state: String
    let host: String
    let expiresAt: Int64

    init(_ response: GitHubAuthorize, callbackHost: String, now: Date = Date()) throws {
        guard let url = URL(string: response.url, encodingInvalidCharacters: false),
              let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
              Self.matches(parts, host: "github.com", path: "/login/oauth/authorize"),
              Self.single("redirect_uri", in: parts) == "https://\(callbackHost)/",
              let state = Self.single("state", in: parts), !state.isEmpty,
              now.timeIntervalSince1970 < Double(response.expiresAt) else { throw APIError.incompatible }
        authorizationURL = url
        self.state = state
        host = callbackHost
        expiresAt = response.expiresAt
    }

    func code(from callback: URL, now: Date = Date()) throws -> String {
        guard now.timeIntervalSince1970 < Double(expiresAt),
              let parts = URLComponents(url: callback, resolvingAgainstBaseURL: false),
              Self.matches(parts, host: host, path: "/"),
              !((parts.queryItems ?? []).contains { $0.name == "error" }),
              Self.single("state", in: parts) == state,
              let code = Self.single("code", in: parts), !code.isEmpty, code.utf8.count <= 512 else {
            throw APIError.rejected(.invalid, "GitHub sign-in could not be verified. Start again.")
        }
        return code
    }

    private static func matches(_ parts: URLComponents, host: String, path: String) -> Bool {
        parts.scheme == "https" && parts.percentEncodedHost == host && parts.percentEncodedPath == path &&
            parts.user == nil && parts.password == nil && parts.port == nil && parts.fragment == nil
    }

    private static func single(_ name: String, in parts: URLComponents) -> String? {
        let matches = (parts.queryItems ?? []).filter { $0.name == name }
        return matches.count == 1 ? matches[0].value : nil
    }
}
