import SwiftUI

struct InboxView: View {
    let workspace: Workspace
    let palette: Palette

    var body: some View {
        WorkspaceHeading("Inbox", palette: palette, section: "Workspace / Deliveries")
        Button("Refresh inbox", systemImage: "arrow.clockwise") { Task { await workspace.refresh() } }
            .buttonStyle(ActionStyle(palette: palette)).disabled(workspace.busy)
        if workspace.inbox.isEmpty { Text("No replies yet.").foregroundStyle(palette.secondary) }
        InstrumentLabel(text: "Recent deliveries", palette: palette).accessibilityAddTraits(.isHeader)
        ForEach(workspace.inbox) { entry in
            Button {
                Task { await workspace.navigate(.thread(entry.chat), reply: entry.request) }
            } label: {
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 4) {
                        InstrumentLabel(text: entry.unread ? "Unread" : "Read", palette: palette)
                        Text(entry.title).font(.headline).foregroundStyle(palette.title)
                        if !entry.preview.isEmpty { Text(entry.preview).font(.callout).foregroundStyle(palette.secondary) }
                    }
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right").foregroundStyle(palette.secondary).accessibilityHidden(true)
                }
                .padding(12)
                .frame(minHeight: 44)
                .background(entry.unread ? palette.panel : palette.canvas, in: RoundedRectangle(cornerRadius: 8))
                .multilineTextAlignment(.leading)
                .overlay(alignment: .leading) { if entry.unread { palette.accent.frame(width: 3).padding(.vertical, 8) } }
                .contentShape(Rectangle())
            }
            .disabled(workspace.busy)
        }
    }
}
