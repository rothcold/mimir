import SwiftUI

enum SettingsDestination: String, CaseIterable, Identifiable {
    case connection = "01 / Connection"
    case appearance = "02 / Appearance"
    case profile = "03 / Profile"
    case pairing = "04 / Connect agent"
    case email = "05 / Email address"
    case password = "06 / Password"
    case devices = "07 / Device sessions"
    case deletion = "08 / Delete account"
    case invites = "09 / Invites"
    case gitKeys = "10 / Git keys"

    var id: Self { self }
}

struct SettingsSection<Content: View>: View {
    let destination: SettingsDestination
    let palette: Palette
    @ViewBuilder let content: Content

    var body: some View {
        WorkspaceCard(palette: palette) {
            Text(destination.rawValue)
                .font(.subheadline.monospaced().weight(.semibold))
                .foregroundStyle(palette.foreground)
                .accessibilityAddTraits(.isHeader)
            content
        }
        .id(destination)
    }
}
