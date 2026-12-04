import SwiftUI

struct MeridianIcon: View {
    let systemName: String
    var font: Font = .body.weight(.medium)

    var body: some View {
        Image(systemName: systemName).font(font)
            .frame(minWidth: MeridianSize.touch, minHeight: MeridianSize.touch)
            .contentShape(Rectangle())
            .accessibilityHidden(true)
    }
}
