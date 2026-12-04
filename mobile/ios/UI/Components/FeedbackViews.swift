import SwiftUI

struct MeridianBadge: View {
    let text: String
    let emphasized: Bool
    let palette: Palette

    var body: some View {
        Text(verbatim: text).font(.caption.weight(.semibold))
            .padding(.horizontal, MeridianSize.space2)
            .padding(.vertical, 2)
            .foregroundStyle(emphasized ? palette.badgeForeground : palette.mutedForeground)
            .background(emphasized ? palette.badge : palette.muted, in: Capsule())
    }
}

struct MeridianAlert: View {
    enum Tone { case warning, error }
    let text: String
    let tone: Tone
    let palette: Palette

    var body: some View {
        Label(text, systemImage: tone == .warning ? "exclamationmark.triangle" : "exclamationmark.circle")
            .font(.callout)
            .foregroundStyle(tone == .warning ? palette.warning : palette.destructive)
            .padding(MeridianSize.space3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(tone == .warning ? palette.warningSurface : palette.destructiveSurface,
                        in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
    }
}
