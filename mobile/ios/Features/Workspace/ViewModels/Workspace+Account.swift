import Foundation

extension Workspace {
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

    func setPassword(newPassword: String, confirmPassword: String) async {
        guard screen == .workspace, isOfficialSession, supports(.setPasswordV1),
              onboarding.accountEmail?.hasPassword == false, !busy else { return }
        passwordChangeError = nil
        guard newPassword.utf8.elementsEqual(confirmPassword.utf8) else {
            passwordChangeError = "The passwords do not match."
            return
        }
        guard newPassword.utf8.count <= 512 else {
            passwordChangeError = "Passwords must be at most 512 UTF-8 bytes."
            return
        }
        await use { api in
            do {
                try await api.setPassword(newPassword: newPassword)
                onboarding.accountEmail = AccountEmail(email: onboarding.accountEmail?.email, hasPassword: true)
                message = "Password set."
            } catch APIError.rejected(.invalid, let detail) {
                passwordChangeError = detail
            } catch APIError.rejected(.conflict, let detail) {
                passwordChangeError = detail
            } catch APIError.rejected(.unauthorized, _) {
                message = "This device session is no longer valid. Sign in again."
                await clearAuthorization(api, next: .signIn)
            } catch {
                passwordChangeError = error.localizedDescription
            }
        }
    }

    func deleteAccount(password: String) async {
        guard screen == .workspace, isOfficialSession, supports(.deleteAccountV1), !busy else { return }
        accountDeletionError = nil
        guard !password.isEmpty else { accountDeletionError = "Enter your password."; return }
        await use { api in
            do {
                try await api.deleteAccount(password: password)
                message = "Your account was deleted."
                await clearAuthorization(api, next: .signIn)
            } catch APIError.rejected(.invalid, let detail) {
                accountDeletionError = detail
            } catch APIError.rejected(.rateLimited, let detail) {
                accountDeletionError = detail
            } catch APIError.rejected(.conflict, let detail) {
                accountDeletionError = detail
            } catch APIError.rejected(.unauthorized, _) {
                message = "This device session is no longer valid. Sign in again."
                await clearAuthorization(api, next: .signIn)
            } catch {
                if await api.isConnected { accountDeletionError = error.localizedDescription; return }
                message = "The account deletion was not confirmed and was not retried. Try to sign in. If sign-in denies your password, the account was deleted."
                await clearAuthorization(api, next: .signIn)
            }
        }
    }
}
