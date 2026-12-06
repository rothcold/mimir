import SwiftUI

struct ServerAccessForm {
    var address = ""
    var pin = ""
    var owner = ""
    var username = ""
    var password = ""
    var deviceName = "iPhone"
    var creatingAccount = false

    mutating func clearSignIn() {
        username = ""
        password = ""
        owner = ""
    }
}

struct ServerAccessView<Feedback: View>: View {
    let workspace: Workspace
    let palette: Palette
    @Binding var form: ServerAccessForm
    @ViewBuilder let feedback: Feedback
    @FocusState private var focus: Field?
    private enum Field: Hashable { case address, pin, owner, username, password, label }

    var body: some View {
        Group {
            if workspace.screen != .reconnect { feedback }
            switch workspace.screen {
            case .connect: connectForm
            case .signIn: signInForm
            case .workspace: EmptyView()
            case .reconnect: reconnectForm
            }
        }
    }

    private var connectForm: some View {
        Group {
            WorkspaceHeading("Connect to a server", palette: palette, section: "Trusted server")
            OrbitalPlate(palette: palette, label: "Meridian / Endpoint", count: 3)
            if workspace.officialSelection != nil {
                Button("Open official workspace") {
                    focus = nil
                    form.clearSignIn()
                    Task { await workspace.connectOfficial() }
                }
                .buttonStyle(ActionStyle(palette: palette, variant: .primary))
            }
            Text("Use a private LAN or VPN address. Get the Noise public pin from your operator through a separate, trusted channel.")
                .foregroundStyle(palette.mutedForeground)
            fieldLabel("Server address")
            TextField("Server address", text: $form.address, prompt: Text("192.168.1.10:8768").foregroundStyle(palette.mutedForeground))
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .focused($focus, equals: .address)
                .modifier(InputStyle(palette: palette, focused: focus == .address))
                .accessibilityIdentifier("serverAddress")
            HStack {
                fieldLabel("Trusted server pin")
                Spacer(minLength: 0)
                if !form.pin.isEmpty {
                    Button("Clear pin") { form.pin = "" }
                        .font(.callout)
                        .frame(minHeight: 44)
                }
            }
            .frame(minHeight: 44)
            TextField("Trusted server pin", text: $form.pin, prompt: Text("64 hexadecimal characters").foregroundStyle(palette.mutedForeground),
                      axis: .vertical)
                .font(.callout.monospaced())
                .lineLimit(2...3)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .focused($focus, equals: .pin)
                .modifier(InputStyle(palette: palette, focused: focus == .pin))
                .accessibilityIdentifier("serverPin")
            Button("Verify and connect", systemImage: "checkmark.shield") {
                focus = nil
                Task { await workspace.connect(address: form.address, pin: form.pin) }
            }
            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
            .disabled(form.address.isEmpty || form.pin.isEmpty)
        }
        .disabled(workspace.busy)
    }

    private var signInForm: some View {
        Group {
            WorkspaceHeading(workspace.onboarding.recovering ? "Reset password" : (form.creatingAccount ? "Create an account" : "Sign in"), palette: palette,
                             section: workspace.isOfficialSession ? "Official account" : "Verified server")
            selectionLabel(verified: true)
            if !workspace.isOfficialSession { selfHostedSignIn }
            else if let expiry = workspace.onboarding.usernameDeadline { GitHubUsernameForm(workspace: workspace, palette: palette, expiresAt: expiry) }
            else if workspace.onboarding.recovering { PasswordRecoveryForm(workspace: workspace, palette: palette) }
            else if form.creatingAccount { HostedSignup(workspace: workspace, palette: palette) { form.creatingAccount = false } }
            else {
                officialSignIn
                if workspace.supports(.hostedRegistrationV1) {
                    if workspace.supports(.passwordRecoveryV1) {
                        Button("Forgot password?") { form.clearSignIn(); workspace.message = nil; workspace.onboarding.recovering = true }.buttonStyle(ActionStyle(palette: palette))
                    }
                    Button("Create an account") { form.clearSignIn(); form.creatingAccount = true }.buttonStyle(ActionStyle(palette: palette))
                    if let host = Bundle.main.object(forInfoDictionaryKey: "RothcoldGitHubCallbackHost") as? String, !host.isEmpty {
                        GitHubSignIn(workspace: workspace, host: host, deviceName: form.deviceName, palette: palette)
                    }
                }
            }
            changeServer
        }
        .disabled(workspace.busy)
    }

    private var officialSignIn: some View {
        Group {
            fieldLabel("Username or verified email")
            TextField("Username or verified email", text: $form.username, prompt: Text("Username or verified email").foregroundStyle(palette.mutedForeground))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .textContentType(.username)
                .focused($focus, equals: .username)
                .modifier(InputStyle(palette: palette, focused: focus == .username))
                .accessibilityIdentifier("accountUsername")
            fieldLabel("Password")
            SecureField("Password", text: $form.password, prompt: Text("Password").foregroundStyle(palette.mutedForeground))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .focused($focus, equals: .password)
                .modifier(InputStyle(palette: palette, focused: focus == .password))
                .accessibilityIdentifier("accountPassword")
            deviceNameField
            Button("Sign in") {
                focus = nil
                let submitted = form.password
                form.password = ""
                Task { await workspace.signInPassword(username: form.username, password: submitted, name: form.deviceName) }
            }
            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
            .disabled(form.username.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || form.password.isEmpty ||
                      form.deviceName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
    }

    private var selfHostedSignIn: some View {
        Group {
            deviceNameField
            fieldLabel("Owner token")
            SecureField("Owner token", text: $form.owner, prompt: Text("Owner token").foregroundStyle(palette.mutedForeground))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .focused($focus, equals: .owner)
                .modifier(InputStyle(palette: palette, focused: focus == .owner))
            Button("Sign in") {
                focus = nil
                let token = form.owner.trimmingCharacters(in: .whitespacesAndNewlines)
                form.owner = ""
                Task { await workspace.signIn(owner: token, name: form.deviceName) }
            }
            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
            .disabled(form.owner.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || form.deviceName.isEmpty)
        }
    }

    private var deviceNameField: some View {
        Group {
            fieldLabel("Device name")
            TextField("Device name", text: $form.deviceName)
                .focused($focus, equals: .label)
                .modifier(InputStyle(palette: palette, focused: focus == .label))
        }
    }

    private var reconnectForm: some View {
        Group {
            WorkspaceHeading("Reconnect", palette: palette, section: "Device / Session")
            feedback
            selectionLabel(verified: false)
            Text("Reconnect with the same trusted pin. An interrupted send is never retried automatically.")
                .foregroundStyle(palette.mutedForeground)
            Button("Verify and reconnect", systemImage: "checkmark.shield") { Task { await workspace.reconnect() } }
                .buttonStyle(ActionStyle(palette: palette, variant: .primary))
            changeServer
        }
        .disabled(workspace.busy)
    }

    private var changeServer: some View {
        ChangeServerButton(workspace: workspace, palette: palette, form: $form) { focus = nil }
    }

    private func fieldLabel(_ value: String) -> some View {
        Text(value).font(.headline).accessibilityHidden(true)
    }

    @ViewBuilder private func selectionLabel(verified: Bool) -> some View {
        if let selection = workspace.selection {
            Label(selection.address, systemImage: verified ? "checkmark.shield" : "network")
                .font(.callout.monospaced()).foregroundStyle(palette.mutedForeground)
        }
        if verified { Text("Noise server identity verified.").foregroundStyle(palette.mutedForeground) }
    }
}
