import AuthenticationServices
import SwiftUI

struct HostedSignup: View {
    let workspace: Workspace
    let palette: Palette
    let close: () -> Void
    @State private var username = ""
    @State private var password = ""
    @State private var email = ""
    @Environment(\.scenePhase) private var phase

    var body: some View {
        if let challenge = workspace.onboarding.signupChallenge {
            VerificationForm(challenge: challenge, palette: palette, verify: workspace.verifySignup, resend: workspace.resendSignup)
        } else {
            Text("Verify your email before signing in.").foregroundStyle(palette.mutedForeground)
            OnboardingField(label: "Site username", value: $username, palette: palette)
            OnboardingField(label: "Email address", value: $email, palette: palette, email: true)
            SecureField("New password", text: $password, prompt: Text("New password").foregroundStyle(palette.mutedForeground)).textContentType(.newPassword)
                .modifier(InputStyle(palette: palette, focused: false))
            Button("Send verification code") {
                let submitted = password
                password = ""
                Task { await workspace.beginSignup(username: username, password: submitted, email: email) }
            }
            .buttonStyle(ActionStyle(palette: palette, primary: true))
            .disabled(email.isEmpty || username.isEmpty || password.isEmpty)
        }
        Button("Back to sign in") { workspace.cancelOnboarding(); close() }.buttonStyle(ActionStyle(palette: palette))
            .onChange(of: workspace.onboarding.signupChallenge?.challenge) { old, new in if old != nil && new == nil { close() } }
            .onChange(of: phase) { if phase == .background { password = "" } }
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
                await workspace.signInGitHub(host: host, name: deviceName) { url, expiry in
                    let browser = Task {
                        try await session.authenticate(using: url, callback: .https(host: host, path: "/"),
                                                       preferredBrowserSession: .ephemeral, additionalHeaderFields: [:])
                    }
                    let deadline = Task {
                        try await Task.sleep(for: .seconds(max(0, Double(expiry) - Date().timeIntervalSince1970)))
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

    var body: some View {
        Text("Choose a site username").font(.title3.weight(.semibold)).accessibilityAddTraits(.isHeader)
        Text("Your workspace uses this name. No email address is required.").foregroundStyle(palette.mutedForeground)
        OnboardingField(label: "Site username", value: $username, palette: palette)
        Button("Create workspace") { Task { await workspace.finishGitHub(username: username) } }
            .buttonStyle(ActionStyle(palette: palette, primary: true)).disabled(username.isEmpty)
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
        WorkspaceCard(palette: palette) {
            InstrumentLabel(text: "Account email", palette: palette)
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
            .buttonStyle(ActionStyle(palette: palette, primary: true))
            .disabled(now >= challenge.expiresAt || code.utf8.count != 8 || !code.utf8.allSatisfy { (48...57).contains($0) })
            Button(now < challenge.resendAt ? "Resend in \(challenge.resendAt - now)s" : "Resend code") {
                code = ""
                Task { await resend() }
            }
            .buttonStyle(ActionStyle(palette: palette)).disabled(now < challenge.resendAt || now >= challenge.expiresAt)
        }
    }
}
