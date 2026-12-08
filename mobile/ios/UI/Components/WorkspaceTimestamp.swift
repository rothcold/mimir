import SwiftUI

func formattedWorkspaceTime(_ seconds: Int64?) -> String? {
    seconds.map { Date(timeIntervalSince1970: TimeInterval($0)).formatted(date: .abbreviated, time: .shortened) }
}

struct WorkspaceTimestamp: View {
    let seconds: Int64?
    let palette: Palette
    let id: String

    var body: some View {
        if let time = formattedWorkspaceTime(seconds) {
            Text(time).font(.caption2.monospaced()).foregroundStyle(palette.mutedForeground)
                .accessibilityIdentifier(id)
        }
    }
}
