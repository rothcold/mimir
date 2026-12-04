import SwiftUI

struct InboxView: View {
    let workspace: Workspace
    let palette: Palette

    var body: some View {
        WorkspaceHeading("Inbox", palette: palette, section: "Workspace / Deliveries")
        Button("Refresh inbox", systemImage: "arrow.clockwise") { Task { await workspace.refresh() } }
            .buttonStyle(ActionStyle(palette: palette)).disabled(workspace.busy)
        if workspace.inbox.isEmpty { Text("No replies yet.").foregroundStyle(palette.mutedForeground) }
        InstrumentLabel(text: "Recent deliveries", palette: palette).accessibilityAddTraits(.isHeader)
        ForEach(workspace.inbox) { entry in
            Button {
                Task { await workspace.navigate(.thread(entry.chat), reply: entry.request) }
            } label: {
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 4) {
                        MeridianBadge(text: entry.unread ? "Unread" : "Read", emphasized: entry.unread, palette: palette)
                        Text(entry.title).font(.headline).foregroundStyle(palette.foreground)
                        if !entry.preview.isEmpty { Text(entry.preview).font(.callout).foregroundStyle(palette.mutedForeground) }
                    }
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right").foregroundStyle(palette.mutedForeground).accessibilityHidden(true)
                }
                .padding(12)
                .frame(minHeight: 44)
                .background(entry.unread ? palette.card : palette.background, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
                .multilineTextAlignment(.leading)
                .overlay(alignment: .leading) { if entry.unread { palette.accentForeground.frame(width: 3).padding(.vertical, 8) } }
                .contentShape(Rectangle())
            }
            .disabled(workspace.busy)
        }
    }
}
