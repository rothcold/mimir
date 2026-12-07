import Foundation
import Observation

@MainActor @Observable final class HostedOnboarding {
    var signupChallenge: EmailChallenge?
    var recovering = false
    var recoveryChallenge: RecoveryChallenge?
    var bindingChallenge: EmailChallenge?
    var accountEmail: AccountEmail?
    var invites: InviteList?
    /// Shown once after creation; the server keeps only a hash.
    var createdInvite: String?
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
        invites = nil
        createdInvite = nil
        enrollment = nil
    }
}

/// Typed invite: 12 characters, optional dashes after each group of four. `nil` if malformed.
func normalizedInvite(_ value: String) -> String? {
    let code = value.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
    return code.range(of: "^[0-9A-Z]{4}-?[0-9A-Z]{4}-?[0-9A-Z]{4}$", options: .regularExpression) == nil ? nil : code
}

extension Workspace {
    func signInPassword(username: String, password: String, name: String) async {
        guard isOfficialSession else { return }
        await signIn { api in
            try await api.loginPassword(username: username.trimmingCharacters(in: .whitespacesAndNewlines),
                                        password: password, name: name.trimmingCharacters(in: .whitespacesAndNewlines))
        }
    }

    /// New accounts need an invite on this server.
    var invitesRequired: Bool { isOfficialSession && supports(.hostedRegistrationV1) && supports(.hostedInvitesV1) }

    func beginSignup(username: String, password: String, email: String, invite: String) async {
        let required = invitesRequired
        await use(on: .signIn) { api in
            let code = try Self.invite(invite, required: required)
            onboarding.signupChallenge = try await api.registration(.signup(pin: api.selection.pin, username: username,
                password: password, email: email, invite: code), .signupChallenge)
        }
    }

    private static func invite(_ value: String, required: Bool) throws -> String? {
        guard required else { return nil }
        guard let code = normalizedInvite(value) else { throw APIError.rejected(.invalid, "Enter the 12-character invite code.") }
        return code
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

    func finishGitHub(username: String?, invite: String = "") async {
        guard !busy, let pending = onboarding.enrollment, pending.verified.needsUsername == (username != nil) else { return }
        onboarding.enrollment = nil
        let required = invitesRequired
        await signIn(passwordLogin: false) { api in
            guard pending.api === api, Date().timeIntervalSince1970 < Double(pending.verified.expiresAt) else {
                throw APIError.rejected(.invalid, "GitHub verification expired. Start again.")
            }
            let code: String?
            do { code = username == nil ? nil : try Self.invite(invite, required: required) }
            catch { onboarding.enrollment = pending; throw error }
            do {
                return try await api.enrollGitHub(.githubEnroll(pin: api.selection.pin, nonce: pending.nonce,
                    proof: pending.verified.proof, username: username, invite: code, name: pending.name))
            } catch APIError.rejected(.invalid, "Invalid or expired invite") where username != nil {
                onboarding.enrollment = pending
                throw APIError.rejected(.invalid, "This invite is not valid or has expired. Ask for a new one.")
            } catch APIError.rejected(.conflict, "Hosted username already exists") where username != nil {
                onboarding.enrollment = pending
                throw APIError.rejected(.conflict, "That username is unavailable. Choose another.")
            } catch APIError.rejected(.invalid, "Usernames cannot contain @") where username != nil {
                onboarding.enrollment = pending
                throw APIError.rejected(.invalid, "Usernames cannot contain @. Choose another.")
            }
        }
    }

    func loadInvites() async {
        await use { api in onboarding.invites = try await api.invites() }
    }

    func createInvite() async {
        await use { api in
            let created = try await api.createInvite()
            onboarding.createdInvite = created.code
            onboarding.invites = try await api.invites()
        }
    }

    func revokeInvite(id: String) async {
        await use { api in onboarding.invites = try await api.revokeInvite(id: id) }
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
