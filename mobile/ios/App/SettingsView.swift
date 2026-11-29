import SwiftUI

struct SettingsView<ChangeServer: View>: View {
    let workspace: Workspace
    let palette: Palette
    let changeServer: ChangeServer
    @AppStorage("appearance") private var appearance = "System"
    @State private var edit: EditName?
    @State private var picking = false
    @State private var avatarRole = Workspace.IdentityRole.owner
    @State private var revoke: Device?
    @State private var signingOut = false

    var body: some View {
        WorkspaceHeading("Settings", palette: palette, section: "Workspace / Configuration")
        if let selection = workspace.selection {
            Label(selection.address, systemImage: "checkmark.shield")
                .font(.callout.monospaced()).foregroundStyle(palette.secondary)
        }
        appearanceMenu
        accountSection
        deviceSection
        changeServer
    }

    private var appearanceMenu: some View {
        Menu {
            Picker("Appearance", selection: $appearance) {
                ForEach(["System", "Light", "Dark"], id: \.self) { Text($0) }
            }
            .pickerStyle(.inline)
        } label: {
            ViewThatFits(in: .horizontal) {
                HStack {
                    appearanceLabel.fixedSize()
                    Spacer(minLength: 8)
                    appearanceSelection.fixedSize()
                }
                VStack(alignment: .leading, spacing: 4) {
                    appearanceLabel
                    appearanceSelection
                }
            }
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .padding(.horizontal, 14)
            .padding(.vertical, 6)
            .background(palette.panel, in: RoundedRectangle(cornerRadius: 12))
            .contentShape(Rectangle())
        }
        .accessibilityLabel("Appearance")
        .accessibilityValue(appearance)
        .accessibilityIdentifier("appearancePicker")
    }

    private var appearanceLabel: some View {
        Text("Appearance").font(.headline).foregroundStyle(palette.title)
    }

    private var appearanceSelection: some View {
        HStack(spacing: 6) {
            Text(appearance)
            Image(systemName: "chevron.up.chevron.down").font(.caption2)
        }
        .font(.callout)
        .foregroundStyle(palette.accent)
    }

    private var accountSection: some View {
        Group {
            if let profile = workspace.profile {
                identityCard(.owner, profile.owner)
                identityCard(.agent, profile.agent)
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
        WorkspaceCard(palette: palette) {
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
                    Text(workspace.identityName(role)).font(.title3.bold()).foregroundStyle(palette.title)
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
            Text("Edit \(role.rawValue) name").fixedSize(horizontal: singleLine, vertical: true)
        }
        Button {
            avatarRole = role
            picking = true
        } label: {
            Text("Choose \(role.rawValue) avatar").fixedSize(horizontal: singleLine, vertical: true)
        }
    }

    private var backendActions: some View {
        WorkspaceCard(palette: palette) {
            Text("Backend profiles").font(.headline).foregroundStyle(palette.title)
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
        WorkspaceCard(palette: palette) {
            Text("Device sessions").font(.headline).foregroundStyle(palette.title)
            ForEach(workspace.devices) { device in
                let current = device.id == workspace.device?.id
                VStack(alignment: .leading, spacing: 4) {
                    Label(device.name + (current ? " (this device)" : ""), systemImage: current ? "iphone" : "display")
                        .font(.callout.bold())
                        .foregroundStyle(palette.title)
                    Text("Expires \(Date(timeIntervalSince1970: Double(device.expiresAt)), format: .dateTime.year().month(.abbreviated).day())")
                        .font(.caption).foregroundStyle(palette.secondary)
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
        .disabled(workspace.busy)
    }
}
