import SwiftUI

/// The explicit Agent library choice on the pairing review. Nothing is inherited by name; a bound
/// library moves only after the new agent connects.
struct PairLibraryChoice: View {
    let pairing: HermesPairing
    let agentName: String
    let palette: Palette

    var body: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space2) {
            InstrumentLabel(text: "Agent library", palette: palette).accessibilityAddTraits(.isHeader)
            option(title: "Create a new empty Agent library",
                   detail: "Starts empty. Global stays readable; changes to it are proposals.",
                   selected: pairing.libraryChoice == .new) { pairing.libraryChoice = .new }
                .accessibilityIdentifier("pairNewLibrary")
            if let libraries = pairing.libraries {
                Text("Link an existing Agent library").font(.callout.weight(.semibold)).foregroundStyle(palette.foreground)
                if libraries.isEmpty {
                    Text("This account has no other Agent library.").font(.caption).foregroundStyle(palette.mutedForeground)
                }
                ForEach(libraries) { library in
                    let selected = selectedID == library.id
                    option(title: library.label,
                           detail: "Last change \(library.updatedAt.flatMap(formattedWorkspaceTime) ?? "none")",
                           badge: library.bound ? "Bound" : "Unbound",
                           selected: selected) { pairing.libraryChoice = .existing(id: library.id, replace: library.bound) }
                    if selected && library.bound {
                        MeridianAlert(text: "This library is bound to the current agent. It moves to \(agentName) only when that agent connects. Cancel, expiry or failure changes nothing.",
                                      tone: .warning, palette: palette)
                    }
                }
            } else if pairing.librariesFailed {
                Text("Existing Agent libraries could not be loaded. You can still create a new one.")
                    .font(.caption).foregroundStyle(palette.mutedForeground)
            }
        }
    }

    private var selectedID: String? {
        if case .existing(let id, _)? = pairing.libraryChoice { id } else { nil }
    }

    private func option(title: String, detail: String, badge: String? = nil, selected: Bool,
                        choose: @escaping () -> Void) -> some View {
        Button(action: choose) {
            HStack(alignment: .top, spacing: MeridianSize.space2) {
                Image(systemName: selected ? "largecircle.fill.circle" : "circle")
                    .foregroundStyle(selected ? palette.accentForeground : palette.mutedForeground).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: title).font(.callout.weight(.semibold)).foregroundStyle(palette.foreground)
                    Text(detail).font(.caption).foregroundStyle(palette.mutedForeground)
                }
                Spacer(minLength: 0)
                if let badge { MeridianBadge(text: badge, emphasized: false, palette: palette) }
            }
            .padding(MeridianSize.space3)
            .frame(maxWidth: .infinity, minHeight: MeridianSize.touch, alignment: .leading)
            .background(selected ? palette.accent : palette.field, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
            .overlay {
                RoundedRectangle(cornerRadius: MeridianSize.radiusControl)
                    .strokeBorder(selected ? palette.accentForeground : palette.border, lineWidth: selected ? 2 : 1)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
