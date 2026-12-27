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
    @State private var connectingAgent = false
    @Environment(\.scenePhase) private var scenePhase
    @FocusState private var passwordFocus: PasswordField?
    @State private var currentPassword = ""
    @State private var newPassword = ""
    @State private var confirmPassword = ""
    @State private var deletionPassword = ""
    @State private var confirmingDeletion = false

    private enum PasswordField: String { case currentPassword, newPassword, confirmPassword, deletionPassword }

    private var hasPassword: Bool {
        !workspace.supports(.hostedAccountMetadataV1) || workspace.onboarding.accountEmail?.hasPassword == true
    }

    private var destinations: [SettingsDestination] {
        SettingsDestination.allCases.filter { section in
            switch section {
            case .profile: workspace.profile != nil
            case .pairing: workspace.multiAgent || workspace.agentPairingAvailable
            case .email: workspace.isOfficialSession && (workspace.supports(.hostedAccountMetadataV1) || workspace.supports(.hostedRegistrationV1))
            case .password: workspace.isOfficialSession && (hasPassword
                ? workspace.supports(.changePasswordV1)
                : workspace.onboarding.accountEmail != nil && workspace.supports(.setPasswordV1))
            case .deletion: workspace.isOfficialSession && workspace.supports(.hostedAccountMetadataV1) &&
                workspace.onboarding.accountEmail != nil && workspace.supports(.deleteAccountV1)
            case .invites: workspace.invitesRequired
            case .gitKeys: workspace.knowledgeAvailable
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
        // Present from the stable header so connection updates in section 04 do not dismiss the sheet.
        .sheet(isPresented: $connectingAgent) {
            HermesConnectSheet(workspace: workspace, palette: palette) { connectingAgent = false }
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
                case .pairing:
                    if workspace.multiAgent {
                        VStack(alignment: .leading, spacing: MeridianSize.space2) {
                            Menu {
                                Button("No default") { Task { await workspace.agentMutation(.defaultAgent(nil, revision: workspace.agents.revision)) } }
                                ForEach(workspace.agents.roster.filter(\.routable)) { agent in
                                    Button(agent.label) { Task { await workspace.agentMutation(.defaultAgent(agent.id, revision: workspace.agents.revision)) } }
                                }
                            } label: {
                                Text("New thread default: \(workspace.agents.agent(workspace.agents.defaultAgent)?.label ?? "None")")
                            }.buttonStyle(ActionStyle(palette: palette))
                            Text("Preselects a participant for new threads only.")
                                .font(.caption).foregroundStyle(palette.mutedForeground)
                        }
                    }
                    else { pairingSection }
                case .email: AccountEmailForm(workspace: workspace, palette: palette)
                case .password: if hasPassword { passwordSection } else { setPasswordSection }
                case .devices: deviceSection
                case .deletion: deletionSection
                case .invites: inviteSection
                case .gitKeys: GitKeysSection(workspace: workspace, palette: palette)
                }
            }
        }
        if workspace.isOfficialSession { HostedLegalLinks() }
    }

    private var pairingSection: some View {
        AgentConnectionPanel(workspace: workspace, palette: palette) { connection, _ in
            if let connection, !connection.bound {
                Button("Connect Hermes") { connectingAgent = true }
                    .buttonStyle(ActionStyle(palette: palette))
            }
        }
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

    private var setPasswordSection: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            Text("This account signs in with GitHub and has no password. Set one to sign in with your username or email, or to confirm account deletion. Your devices stay signed in.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
            passwordField("New password", value: $newPassword, field: .newPassword)
            passwordField("Confirm password", value: $confirmPassword, field: .confirmPassword)
            Text("At least 12 characters and at most 512 bytes.").font(.caption).foregroundStyle(palette.mutedForeground)
            if let error = workspace.passwordChangeError {
                MeridianAlert(text: error, tone: .error, palette: palette)
                    .accessibilityIdentifier("passwordChangeError")
            }
            Button("Set password") {
                let next = newPassword, confirm = confirmPassword
                clearPasswords()
                passwordFocus = nil
                Task { await workspace.setPassword(newPassword: next, confirmPassword: confirm) }
            }
            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
        }
        .disabled(workspace.busy)
        .onDisappear { clearPasswords() }
        .onChange(of: scenePhase) { _, phase in if phase != .active { clearPasswords() } }
    }

    private var deletionSection: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            Text("Deleting your account removes your workspace at once: categories, threads, messages, attachments, signed-in devices and the Hermes authorization. Connected devices and Hermes lose access immediately. You cannot undo this.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
            Text("Encrypted backups can keep a copy for up to 30 days. Then it is removed. A restored backup does not bring the account back.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
            if hasPassword {
                passwordField("Password", value: $deletionPassword, field: .deletionPassword)
                if let error = workspace.accountDeletionError {
                    MeridianAlert(text: error, tone: .error, palette: palette)
                        .accessibilityIdentifier("accountDeletionError")
                }
                Button("Delete account permanently", role: .destructive) {
                    passwordFocus = nil
                    confirmingDeletion = true
                }
                .buttonStyle(ActionStyle(palette: palette))
                .accessibilityIdentifier("deleteAccount")
            } else {
                Text("Set a password in 06 / Password first. You use it to confirm.")
                    .font(.callout).foregroundStyle(palette.mutedForeground)
            }
        }
        .confirmationDialog("Delete your account permanently?", isPresented: $confirmingDeletion, titleVisibility: .visible) {
            Button("Delete account", role: .destructive) {
                let password = deletionPassword
                deletionPassword = ""
                Task { await workspace.deleteAccount(password: password) }
            }
        } message: {
            Text("Your workspace and all of its data are deleted at once.")
        }
        .disabled(workspace.busy)
        .onDisappear { deletionPassword = ""; confirmingDeletion = false }
        .onChange(of: scenePhase) { _, phase in if phase != .active { deletionPassword = ""; confirmingDeletion = false } }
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
                if !workspace.multiAgent {
                    Divider()
                    identityCard(.agent, profile.agent)
                    Divider()
                    backendActions
                }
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

    private var inviteSection: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            Text("Each invite lets one person create an account. It works once and expires after 14 days. Unused invites you revoke, or that expire, can be replaced.")
                .font(.callout).foregroundStyle(palette.mutedForeground)
            if let list = workspace.onboarding.invites {
                Text("\(list.available) of \(list.allowance) invites available.").font(.callout)
            }
            if let code = workspace.onboarding.createdInvite {
                Text(verbatim: code).font(.body.monospaced().weight(.semibold)).textSelection(.enabled)
                    .accessibilityIdentifier("createdInvite")
                Text("Copy or share it now: it is shown only once.").font(.caption).foregroundStyle(palette.mutedForeground)
                ShareLink("Share invite", item: "Create your Mimir account with invite code \(code)")
                    .buttonStyle(ActionStyle(palette: palette))
            }
            Button("Create invite") { Task { await workspace.createInvite() } }
                .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                .disabled((workspace.onboarding.invites?.available ?? 0) < 1)
            ForEach(workspace.onboarding.invites?.invites ?? []) { invite in
                VStack(alignment: .leading, spacing: 4) {
                    Text(verbatim: "Invite …\(invite.hint)").font(.callout.bold()).foregroundStyle(palette.foreground)
                    if let used = invite.redeemedAt {
                        Text("Used \(Date(timeIntervalSince1970: Double(used)), format: .dateTime.month().day().hour().minute())").font(.caption)
                    } else {
                        Text("Unused · Expires \(Date(timeIntervalSince1970: Double(invite.expiresAt)), format: .dateTime.year().month(.abbreviated).day())")
                            .font(.caption).foregroundStyle(palette.mutedForeground)
                        Button("Revoke invite ending \(invite.hint)", role: .destructive) {
                            Task { await workspace.revokeInvite(id: invite.id) }
                        }
                        .buttonStyle(ActionStyle(palette: palette))
                    }
                }
            }
        }
        .disabled(workspace.busy)
    }

    private var deviceSection: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            ForEach(workspace.devices) { device in
                let current = device.id == workspace.device?.id
                VStack(alignment: .leading, spacing: 4) {
                    Label(device.name + (current ? " (this device)" : ""), systemImage: device.kind == "native" || current ? "iphone" : "display")
                        .font(.callout.bold())
                        .foregroundStyle(palette.foreground)
                    if let kind = device.kind {
                        Text(verbatim: kind == "browser" ? "Web browser" : "Native app").font(.caption)
                        if let time = device.lastActiveAt {
                            Text("Last active \(Date(timeIntervalSince1970: Double(time)), format: .dateTime.month().day().hour().minute())").font(.caption)
                        } else { Text("Last active unknown").font(.caption) }
                    }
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
