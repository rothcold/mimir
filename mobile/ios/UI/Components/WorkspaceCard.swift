import SwiftUI

struct WorkspaceCard<Content: View>: View {
    let palette: Palette
    @ViewBuilder let content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: MeridianSize.space3) { content }
            .padding(MeridianSize.space4)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(palette.card, in: RoundedRectangle(cornerRadius: MeridianSize.radiusPanel))
            .overlay { RoundedRectangle(cornerRadius: MeridianSize.radiusPanel).strokeBorder(palette.border, lineWidth: 1).allowsHitTesting(false) }
    }
}
