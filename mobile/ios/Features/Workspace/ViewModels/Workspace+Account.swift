import Foundation

extension Workspace {
    func hideIntegrationToken() {
        integrationRevealGeneration += 1
        revealedIntegrationToken = nil
    }

    func refreshIntegration() async {
        guard supports(.hermesIntegrationV1) else { return }
        await use { try await loadIntegrationStatus($0) }
    }

    func loadIntegrationStatus(_ api: NativeAPI) async throws {
        let status = try await api.integrationStatus()
        integrationStatus = status
        if !status.bound { hideIntegrationToken() }
    }

    func issueIntegration() async {
        guard supports(.hermesIntegrationV1), panel == .settings, !busy else { return }
        hideIntegrationToken()
        await use { api in
            let generation = integrationRevealGeneration
            guard !historySuspended else { return }
            let token = try await api.issueIntegration()
            integrationStatus = IntegrationStatus(bound: true, lastSeen: nil)
            if generation == integrationRevealGeneration, panel == .settings { revealedIntegrationToken = token }
        }
    }

    func revokeIntegration() async {
        guard supports(.hermesIntegrationV1), !busy else { return }
        hideIntegrationToken()
        await use { api in
            try await api.revokeIntegration()
            integrationStatus = IntegrationStatus(bound: false, lastSeen: nil)
        }
    }

    func changePassword(currentPassword: String, newPassword: String, confirmPassword: String) async {
        guard screen == .workspace, isOfficialSession, supports(.changePasswordV1), !busy else { return }
        passwordChangeError = nil
        guard !currentPassword.isEmpty else { passwordChangeError = "Enter your current password."; return }
        guard newPassword.utf8.elementsEqual(confirmPassword.utf8) else {
            passwordChangeError = "The new passwords do not match."
            return
        }
        guard currentPassword.utf8.count <= 512, newPassword.utf8.count <= 512 else {
            passwordChangeError = "Passwords must be at most 512 UTF-8 bytes."
            return
        }
        await use { api in
            do {
                try await api.changePassword(currentPassword: currentPassword, newPassword: newPassword)
                message = "Password changed. Sign in with your new password."
                await clearAuthorization(api, next: .signIn)
            } catch APIError.rejected(.invalid, let detail) {
                passwordChangeError = detail
            } catch APIError.rejected(.rateLimited, let detail) {
                passwordChangeError = detail
            } catch APIError.rejected(.unauthorized, _) {
                message = "This device session is no longer valid. Sign in again."
                await clearAuthorization(api, next: .signIn)
            } catch {
                if await api.isConnected { passwordChangeError = error.localizedDescription; return }
                message = "The password change was not confirmed and was not retried. Try your new password first. If sign-in denies it, try your previous password."
                await clearAuthorization(api, next: .signIn)
            }
        }
    }
}

