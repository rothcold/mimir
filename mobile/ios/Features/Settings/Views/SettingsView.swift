import SwiftUI
import UniformTypeIdentifiers

struct SettingsView<ChangeServer: View>: View {
    let workspace: Workspace
    let palette: Palette
    let changeServer: ChangeServer
    let scrollTo: (SettingsDestination) -> Void
    @AppStorage("appearance") private var appearance = "System"
    @State private var edit: EditName?
    @State private var picking = false
    @State private var avatarRole = Workspace.IdentityRole.owner
    @State private var revoke: Device?
    @State private var signingOut = false
    @State private var integrationAction: IntegrationAction?
    @Environment(\.scenePhase) private var scenePhase
    @FocusState private var passwordFocus: PasswordField?
    @State private var currentPassword = ""
    @State private var newPassword = ""
    @State private var confirmPassword = ""

    private enum PasswordField: String { case currentPassword, newPassword, confirmPassword }

    private enum IntegrationAction {
        case rotate, revoke
        var title: String { self == .rotate ? "Rotate integration token?" : "Revoke Hermes access?" }
    }

    private var destinations: [SettingsDestination] {
        SettingsDestination.allCases.filter { section in
            switch section {
            case .profile: workspace.profile != nil
            case .pairing: workspace.isOfficialSession && workspace.supports(.hermesIntegrationV1)
            case .email: workspace.isOfficialSession && (workspace.supports(.hostedAccountMetadataV1) || workspace.supports(.hostedRegistrationV1))
            case .password: workspace.isOfficialSession && workspace.supports(.changePasswordV1) &&
                (!workspace.supports(.hostedAccountMetadataV1) || workspace.onboarding.accountEmail?.hasPassword == true)
            case .connection, .appearance, .devices: true
            }
        }
    }

    var body: some View {
        let visibleSections = destinations
        HStack {
            WorkspaceHeading("Settings", palette: palette, section: "Workspace / Configuration")
            Spacer(minLength: 0)
            Menu {
                ForEach(visibleSections) { section in
                    Button(section.rawValue) { scrollTo(section) }
                }
            } label: { MeridianIcon(systemName: "list.bullet") }
            .accessibilityLabel("Settings sections")
        }
        ForEach(visibleSections) { section in
            SettingsSection(destination: section, palette: palette) {
                switch section {
                case .connection:
                    if let selection = workspace.selection {
                        Label(selection.address, systemImage: "checkmark.shield")
                            .font(.callout.monospaced()).foregroundStyle(palette.mutedForeground)
                    }
                    changeServer
                case .appearance:
                    MeridianPicker(title: "Appearance", options: ["System", "Light", "Dark"], selection: $appearance, palette: palette)
                        .accessibilityIdentifier("appearancePicker")
                case .profile: accountSection
                case .pairing: integrationSection
                case .email: AccountEmailForm(workspace: workspace, palette: palette)
                case .password: passwordSection
                case .devices: deviceSection
                }
            }
        }
    }

    private var integrationSection: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            Text(integrationSummary).font(.callout).foregroundStyle(palette.mutedForeground)
                .accessibilityIdentifier("integrationStatus")
            if let token = workspace.revealedIntegrationToken {
                Text("Copy this token to your Hermes configuration. It will not be shown again.")
                    .font(.callout).foregroundStyle(palette.warning)
                    .padding(10)
                    .background(palette.warningSurface, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
                Text(verbatim: token).font(.callout.monospaced())
                    .padding(10).frame(maxWidth: .infinity, alignment: .leading)
                    .background(palette.field, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
                    .accessibilityIdentifier("integrationToken")
                Button("Copy token") {
                    UIPasteboard.general.setItems(
                        [[UTType.plainText.identifier: token]],
                        options: [.localOnly: true, .expirationDate: Date().addingTimeInterval(120)]
                    )
                }
                .buttonStyle(ActionStyle(palette: palette))
                Button("Hide token") { workspace.hideIntegrationToken() }
                    .buttonStyle(ActionStyle(palette: palette))
            }
            if let status = workspace.integrationStatus {
                if status.bound {
                    Button("Reconnect Hermes") { integrationAction = .rotate }
                        .buttonStyle(ActionStyle(palette: palette))
                    Button("Revoke", role: .destructive) { integrationAction = .revoke }
                        .buttonStyle(ActionStyle(palette: palette))
                } else {
                    Button("Connect Hermes") { Task { await workspace.issueIntegration() } }
                        .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                }
            }
        }
        .confirmationDialog(integrationAction?.title ?? "Hermes integration", isPresented: Binding(
            get: { integrationAction != nil }, set: { if !$0 { integrationAction = nil } }
        ), titleVisibility: .visible, presenting: integrationAction) { action in
            switch action {
            case .rotate:
                Button("Rotate integration token", role: .destructive) { Task { await workspace.issueIntegration() } }
            case .revoke:
                Button("Revoke Hermes access", role: .destructive) { Task { await workspace.revokeIntegration() } }
            }
        } message: { _ in
            Text("The old authorization stops working. An uncertain turn is not automatically sent again.")
        }
        .onDisappear { workspace.hideIntegrationToken() }
        .disabled(workspace.busy)
    }

    private var integrationSummary: String {
        guard let status = workspace.integrationStatus else { return "Checking authorization…" }
        guard status.bound else { return "Not authorized." }
        guard let contact = formattedWorkspaceTime(status.lastSeen) else {
            return "Authorized. Hermes has not contacted Host yet."
        }
        return "Authorized. Last contact \(contact)."
    }

    private var passwordSection: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            Text("Changing your password signs out every device. Workspace data and Hermes authorization are unchanged.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
            passwordField("Current password", value: $currentPassword, field: .currentPassword)
            passwordField("New password", value: $newPassword, field: .newPassword)
            passwordField("Confirm new password", value: $confirmPassword, field: .confirmPassword)
            Text("At least 12 characters and at most 512 bytes.").font(.caption).foregroundStyle(palette.mutedForeground)
            if let error = workspace.passwordChangeError {
                MeridianAlert(text: error, tone: .error, palette: palette)
                    .accessibilityIdentifier("passwordChangeError")
            }
            Button("Change password") {
                let current = currentPassword, next = newPassword, confirm = confirmPassword
                clearPasswords()
                passwordFocus = nil
                Task { await workspace.changePassword(currentPassword: current, newPassword: next, confirmPassword: confirm) }
            }
            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
        }
        .disabled(workspace.busy)
        .onDisappear { clearPasswords() }
        .onChange(of: scenePhase) { _, phase in if phase != .active { clearPasswords() } }
    }

    private func passwordField(_ title: String, value: Binding<String>, field: PasswordField) -> some View {
        SecureField(title, text: value, prompt: Text(title).foregroundStyle(palette.mutedForeground))
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .focused($passwordFocus, equals: field)
            .modifier(InputStyle(palette: palette, focused: passwordFocus == field))
            .accessibilityIdentifier(field.rawValue)
    }

    private func clearPasswords() {
        currentPassword = ""
        newPassword = ""
        confirmPassword = ""
    }

    private var accountSection: some View {
        Group {
            if let profile = workspace.profile {
                identityCard(.owner, profile.owner)
                Divider()
                identityCard(.agent, profile.agent)
                Divider()
                backendActions
            }
        }
        .editName($edit)
        .fileImporter(isPresented: $picking, allowedContentTypes: [.image]) { result in
            switch result {
            case .success(let file): Task { await workspace.updateAvatar(avatarRole, url: file) }
            case .failure(let error): workspace.report(error)
            }
        }
        .disabled(workspace.busy)
    }

    private func identityCard(_ role: Workspace.IdentityRole, _ identity: Profile.Identity) -> some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            HStack(spacing: 12) {
                if let avatarID = identity.avatar {
                    Button { Task { await workspace.download(avatarID) } } label: {
                        ProfileAvatarView(role: role, image: workspace.identityAvatar(role), size: 40, palette: palette)
                            .frame(width: 44, height: 44).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("View \(role.rawValue) avatar")
                } else {
                    ProfileAvatarView(role: role, image: nil, size: 40, palette: palette)
                        .frame(width: 44, height: 44)
                }
                VStack(alignment: .leading, spacing: 4) {
                    InstrumentLabel(text: role == .owner ? "Owner profile" : "Agent profile", palette: palette)
                    Text(workspace.identityName(role)).font(.title3.bold()).foregroundStyle(palette.foreground)
                }
            }
            ViewThatFits(in: .horizontal) {
                HStack { identityActions(role, identity, singleLine: true) }
                VStack { identityActions(role, identity, singleLine: false) }
            }
            .buttonStyle(ActionStyle(palette: palette, compact: true))
            if identity.avatar != nil {
                Button("Clear \(role.rawValue) avatar") {
                    Task { await workspace.settingsProfile(role, patch: IdentityPatch(avatar: .clear)) }
                }
                .buttonStyle(ActionStyle(palette: palette))
            }
        }
    }

    @ViewBuilder private func identityActions(_ role: Workspace.IdentityRole, _ identity: Profile.Identity,
                                              singleLine: Bool) -> some View {
        Button {
            edit = EditName(title: "Edit \(role.rawValue) name", value: identity.name) { name in
                await workspace.settingsProfile(role, patch: IdentityPatch(name: name))
            }
        } label: {
            Text("Edit name").fixedSize(horizontal: singleLine, vertical: true)
        }
        .accessibilityLabel("Edit \(role.rawValue) name")
        Button {
            avatarRole = role
            picking = true
        } label: {
            Text("Choose avatar").fixedSize(horizontal: singleLine, vertical: true)
        }
        .accessibilityLabel("Choose \(role.rawValue) avatar")
    }

    private var backendActions: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            Text("Backend profiles").font(.headline).foregroundStyle(palette.foreground)
            Button("Sync agent profile", systemImage: "arrow.clockwise") { Task { await workspace.syncProfile(nil) } }
                .buttonStyle(ActionStyle(palette: palette))
            ForEach(workspace.backends) { backend in
                VStack(alignment: .leading, spacing: 6) {
                    Text(backend.name.isEmpty ? backend.id : backend.name)
                    Button("Sync from \(backend.kind)") { Task { await workspace.syncProfile(backend.id) } }
                        .buttonStyle(ActionStyle(palette: palette))
                    if let avatar = backend.avatar {
                        Button("View backend avatar") { Task { await workspace.download(avatar) } }
                            .buttonStyle(ActionStyle(palette: palette))
                    }
                }
            }
        }
    }

    private var deviceSection: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            ForEach(workspace.devices) { device in
                let current = device.id == workspace.device?.id
                VStack(alignment: .leading, spacing: 4) {
                    Label(device.name + (current ? " (this device)" : ""), systemImage: current ? "iphone" : "display")
                        .font(.callout.bold())
                        .foregroundStyle(palette.foreground)
                    Text("Expires \(Date(timeIntervalSince1970: Double(device.expiresAt)), format: .dateTime.year().month(.abbreviated).day())")
                        .font(.caption).foregroundStyle(palette.mutedForeground)
                    if !current {
                        Button("Revoke \(device.name)", role: .destructive) { revoke = device }
                            .buttonStyle(ActionStyle(palette: palette))
                    }
                }
            }
            Button("Sign out this device", role: .destructive) { signingOut = true }
                .buttonStyle(ActionStyle(palette: palette))
        }
        .confirmationDialog(revoke.map { "Revoke \($0.name)?" } ?? "Revoke device?", isPresented: Binding(
            get: { revoke != nil }, set: { if !$0 { revoke = nil } }
        ), titleVisibility: .visible) {
            if let revoke {
                Button("Revoke device", role: .destructive) { Task { await workspace.revoke(revoke.id) } }
            }
        }
        .confirmationDialog("Sign out and revoke this device?", isPresented: $signingOut, titleVisibility: .visible) {
            Button("Sign out", role: .destructive) { Task { await workspace.signOut() } }
        }
        .onChange(of: scenePhase) { _, phase in if phase != .active { revoke = nil } }
        .disabled(workspace.busy)
    }
}
