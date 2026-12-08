import AuthenticationServices
import SwiftUI

struct HostedLegalLinks: View {
    var body: some View {
        HStack {
            if let privacy = URL(string: "https://agent.rothcold.me/privacy"), let terms = URL(string: "https://agent.rothcold.me/terms") {
                Link("Privacy policy", destination: privacy)
                Link("Terms of service", destination: terms)
            }
        }.font(.callout)
    }
}

struct HostedSignup: View {
    let workspace: Workspace
    let palette: Palette
    let close: () -> Void
    @State private var username = ""
    @State private var password = ""
    @State private var email = ""
    @State private var invite = ""
    @Environment(\.scenePhase) private var phase

    var body: some View {
        if let challenge = workspace.onboarding.signupChallenge {
            VerificationForm(challenge: challenge, palette: palette, verify: workspace.verifySignup, resend: workspace.resendSignup)
        } else {
            Text("Choose a username without @ and verify your email before signing in.").foregroundStyle(palette.mutedForeground)
            HostedLegalLinks()
            OnboardingField(label: "Site username", value: $username, palette: palette)
            OnboardingField(label: "Email address", value: $email, palette: palette, email: true)
            SecureField("New password", text: $password, prompt: Text("New password").foregroundStyle(palette.mutedForeground)).textContentType(.newPassword)
                .modifier(InputStyle(palette: palette, focused: false))
            if workspace.invitesRequired {
                Text(invitesOnly).foregroundStyle(palette.mutedForeground)
                InviteField(value: $invite, palette: palette)
            }
            Button("Send verification code") {
                let submitted = password
                password = ""
                Task { await workspace.beginSignup(username: username, password: submitted, email: email, invite: invite) }
            }
            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
            .disabled(email.isEmpty || username.isEmpty || password.isEmpty || (workspace.invitesRequired && invite.isEmpty))
        }
        Button("Back to sign in") { workspace.cancelOnboarding(); close() }.buttonStyle(ActionStyle(palette: palette))
            .onChange(of: workspace.onboarding.signupChallenge?.challenge) { old, new in if old != nil && new == nil { close() } }
            .onChange(of: phase) { if phase == .background { password = "" } }
    }
}

struct PasswordRecoveryForm: View {
    let workspace: Workspace
    let palette: Palette
    @State private var email = ""
    @State private var code = ""
    @State private var password = ""
    @FocusState private var field: Field?
    private enum Field { case code, password }
    @Environment(\.scenePhase) private var phase

    var body: some View {
        if let pending = workspace.onboarding.recoveryChallenge {
            Text("If this address belongs to an account with a password, check its inbox. If you use GitHub only, sign in with GitHub instead.")
            TextField("Recovery code", text: $code, prompt: Text("Recovery code").foregroundStyle(palette.mutedForeground))
                .keyboardType(.numberPad).textContentType(.oneTimeCode).focused($field, equals: .code)
                .modifier(InputStyle(palette: palette, focused: field == .code))
            SecureField("New password", text: $password, prompt: Text("New password").foregroundStyle(palette.mutedForeground))
                .textContentType(.newPassword).focused($field, equals: .password)
                .modifier(InputStyle(palette: palette, focused: field == .password))
            Text("Resetting signs out every device. Your agent stays connected.")
            TimelineView(.periodic(from: .now, by: 1)) { timeline in
                let now = Int64(timeline.date.timeIntervalSince1970)
                if now >= pending.expiresAt { Text("Code expired. Go back and request a new code.") }
                Button("Reset password") {
                    let submitted = (code, password)
                    code = ""; password = ""
                    Task { await workspace.finishRecovery(code: submitted.0, password: submitted.1) }
                }.buttonStyle(ActionStyle(palette: palette, variant: .primary))
                .disabled(now >= pending.expiresAt || password.unicodeScalars.count < 12 || password.utf8.count > 512 || code.utf8.count != 8 || !code.utf8.allSatisfy { (48...57).contains($0) })
                Button(now < pending.resendAt ? "Resend in \(pending.resendAt - now)s" : "Resend code") {
                    code = ""; Task { await workspace.resendRecovery() }
                }.buttonStyle(ActionStyle(palette: palette)).disabled(now < pending.resendAt || now >= pending.expiresAt)
            }
        } else {
            OnboardingField(label: "Verified email address", value: $email, palette: palette, email: true)
            Button("Request recovery code") { Task { await workspace.beginRecovery(email: email) } }
                .buttonStyle(ActionStyle(palette: palette, variant: .primary)).disabled(email.isEmpty)
        }
        Button("Back to sign in") { workspace.cancelOnboarding() }.buttonStyle(ActionStyle(palette: palette))
            .onChange(of: phase) { if phase == .background { code = ""; password = "" } }
    }
}

struct GitHubSignIn: View {
    let workspace: Workspace
    let host: String
    let deviceName: String
    let palette: Palette
    @Environment(\.webAuthenticationSession) private var session

    var body: some View {
        Button("Continue with GitHub") {
            Task {
                await workspace.signInGitHub(host: host, name: deviceName) { intent in
                    let browser = Task {
                        try await session.authenticate(using: intent.authorizationURL, callback: .https(host: intent.host, path: intent.callbackPath),
                                                       preferredBrowserSession: .ephemeral, additionalHeaderFields: [:])
                    }
                    let deadline = Task {
                        try await Task.sleep(for: .seconds(max(0, Double(intent.expiresAt) - Date().timeIntervalSince1970)))
                        browser.cancel()
                    }
                    defer { deadline.cancel() }
                    return try await withTaskCancellationHandler { try await browser.value } onCancel: { browser.cancel() }
                }
            }
        }
        .buttonStyle(ActionStyle(palette: palette)).disabled(deviceName.isEmpty)
    }
}

struct GitHubUsernameForm: View {
    let workspace: Workspace
    let palette: Palette
    let expiresAt: Int64
    @State private var username = ""
    @State private var invite = ""

    var body: some View {
        Text("Choose a site username").font(.title3.weight(.semibold)).accessibilityAddTraits(.isHeader)
        Text("Choose a unique username without @. No email address is required.").foregroundStyle(palette.mutedForeground)
        HostedLegalLinks()
        OnboardingField(label: "Site username", value: $username, palette: palette)
        if workspace.invitesRequired {
            Text(invitesOnly).foregroundStyle(palette.mutedForeground)
            InviteField(value: $invite, palette: palette)
        }
        Button("Create workspace") { Task { await workspace.finishGitHub(username: username, invite: invite) } }
            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
            .disabled(username.isEmpty || (workspace.invitesRequired && invite.isEmpty))
        Button("Cancel") { workspace.cancelOnboarding() }.buttonStyle(ActionStyle(palette: palette))
            .task(id: expiresAt) {
                do { try await Task.sleep(for: .seconds(max(0, Double(expiresAt) - Date().timeIntervalSince1970))) }
                catch { return }
                workspace.cancelOnboarding()
            }
    }
}

struct AccountEmailForm: View {
    let workspace: Workspace
    let palette: Palette
    @State private var email = ""

    var body: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            if let account = workspace.onboarding.accountEmail {
                Text(verbatim: account.email ?? "No verified email").foregroundStyle(palette.body)
            }
            if workspace.supports(.hostedRegistrationV1) {
                if let challenge = workspace.onboarding.bindingChallenge {
                    VerificationForm(challenge: challenge, palette: palette, verify: workspace.verifyBinding, resend: workspace.resendBinding)
                    Button("Cancel email change") { workspace.onboarding.bindingChallenge = nil }.buttonStyle(ActionStyle(palette: palette))
                } else {
                    Text("Your current email stays in use until you verify the new address.").foregroundStyle(palette.mutedForeground)
                    OnboardingField(label: "New email address", value: $email, palette: palette, email: true)
                    Button("Verify new email") {
                        let submitted = email
                        email = ""
                        Task { await workspace.beginBinding(email: submitted) }
                    }
                    .buttonStyle(ActionStyle(palette: palette)).disabled(email.isEmpty)
                }
            }
        }.disabled(workspace.busy)
    }
}

private let invitesOnly = "Registration is by invitation. Enter the invite code you received."

private struct InviteField: View {
    @Binding var value: String
    let palette: Palette
    @FocusState private var focused: Bool

    var body: some View {
        TextField("Invite code", text: $value, prompt: Text("XXXX-XXXX-XXXX").foregroundStyle(palette.mutedForeground))
            .textInputAutocapitalization(.characters).autocorrectionDisabled().textContentType(.oneTimeCode)
            .accessibilityLabel("Invite code")
            .focused($focused).modifier(InputStyle(palette: palette, focused: focused))
    }
}

private struct OnboardingField: View {
    let label: String
    @Binding var value: String
    let palette: Palette
    var email = false
    @FocusState private var focused: Bool

    var body: some View {
        TextField(label, text: $value, prompt: Text(label).foregroundStyle(palette.mutedForeground)).textInputAutocapitalization(.never).autocorrectionDisabled()
            .textContentType(email ? .emailAddress : .username).keyboardType(email ? .emailAddress : .default)
            .focused($focused).modifier(InputStyle(palette: palette, focused: focused))
    }
}

private struct VerificationForm: View {
    let challenge: EmailChallenge
    let palette: Palette
    let verify: (String) async -> Void
    let resend: () async -> Void
    @State private var code = ""
    @FocusState private var focused: Bool
    @Environment(\.scenePhase) private var phase

    var body: some View {
        Text(challenge.deliveryAccepted ? "Enter the eight-digit code from your email." : "Delivery was not confirmed. Enter a code if it arrives, or request another.")
        TextField("Verification code", text: $code, prompt: Text("Verification code").foregroundStyle(palette.mutedForeground))
            .keyboardType(.numberPad).textContentType(.oneTimeCode)
            .focused($focused).modifier(InputStyle(palette: palette, focused: focused))
            .onChange(of: phase) { if phase == .background { code = "" } }
        TimelineView(.periodic(from: .now, by: 1)) { timeline in
            let now = Int64(timeline.date.timeIntervalSince1970)
            if now >= challenge.expiresAt { Text("Code expired. Start again.").foregroundStyle(palette.warning) }
            Button("Verify email") {
                let submitted = code
                code = ""
                Task { await verify(submitted) }
            }
            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
            .disabled(now >= challenge.expiresAt || code.utf8.count != 8 || !code.utf8.allSatisfy { (48...57).contains($0) })
            Button(now < challenge.resendAt ? "Resend in \(challenge.resendAt - now)s" : "Resend code") {
                code = ""
                Task { await resend() }
            }
            .buttonStyle(ActionStyle(palette: palette)).disabled(now < challenge.resendAt || now >= challenge.expiresAt)
        }
    }
}
