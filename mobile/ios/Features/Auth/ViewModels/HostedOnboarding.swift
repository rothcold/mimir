import Foundation
import Observation

@MainActor @Observable final class HostedOnboarding {
    var signupChallenge: EmailChallenge?
    var recovering = false
    var recoveryChallenge: RecoveryChallenge?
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
        recovering = false
        recoveryChallenge = nil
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

    func beginRecovery(email: String) async {
        await use(on: .signIn) { api in
            onboarding.recoveryChallenge = try await api.registration(.recovery(pin: api.selection.pin, email: email), .recoveryChallenge)
        }
    }

    func resendRecovery() async {
        guard let id = onboarding.recoveryChallenge?.challenge else { return }
        await use(on: .signIn) { api in
            onboarding.recoveryChallenge = try await api.registration(.resendRecovery(pin: api.selection.pin, challenge: id), .recoveryChallenge)
        }
    }

    func finishRecovery(code: String, password: String) async {
        guard let id = onboarding.recoveryChallenge?.challenge else { return }
        var unconfirmed = false
        await use(on: .signIn) { api in
            do {
                let _: EmptyResult = try await api.registration(.finishRecovery(pin: api.selection.pin, challenge: id, code: code, newPassword: password), .passwordRecovered)
                onboarding.recoveryChallenge = nil
                onboarding.recovering = false
                message = "Password reset. Sign in again on each device. Your connected agent was not changed."
            } catch APIError.rejected(let reason, let detail) where reason != .storage {
                throw APIError.rejected(reason, detail)
            } catch { unconfirmed = true; throw error }
        }
        if unconfirmed {
            onboarding.recoveryChallenge = nil
            onboarding.recovering = false
            message = "Reset not confirmed. Try signing in with the new password before requesting another reset."
        }
    }

    func cancelOnboarding() {
        guard !busy else { return }
        onboarding.signupChallenge = nil
        onboarding.recoveryChallenge = nil
        onboarding.recovering = false
        onboarding.enrollment = nil
        message = nil
    }

    func signInGitHub(host: String, name: String, authorize: (GitHubIntent) async throws -> URL) async {
        await use(on: .signIn) { api in
            onboarding.enrollment = nil
            var random = SystemRandomNumberGenerator()
            let nonce = (0..<32).map { _ in UInt8.random(in: .min ... .max, using: &random) }
            let pin = api.selection.pin
            let response: GitHubAuthorize = try await api.registration(.githubBegin(pin: pin, nonce: nonce), .githubAuthorize)
            let intent = try GitHubIntent(response, callbackHost: host)
            let callback: URL
            do { callback = try await authorize(intent) }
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
            } catch APIError.rejected(.invalid, "Usernames cannot contain @") where username != nil {
                onboarding.enrollment = pending
                throw APIError.rejected(.invalid, "Usernames cannot contain @. Choose another.")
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
