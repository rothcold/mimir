import SwiftUI

struct WorkspaceHeading: View {
    let title: String
    let palette: Palette
    let section: String?
    init(_ title: String, palette: Palette, section: String? = nil) {
        self.title = title; self.palette = palette; self.section = section
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let section { InstrumentLabel(text: section, palette: palette) }
            Text(title).font(.title.weight(.semibold)).foregroundStyle(palette.foreground)
                .accessibilityAddTraits(.isHeader).accessibilityIdentifier("workspaceHeading")
        }
    }
}
