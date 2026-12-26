import SwiftUI

struct InboxView: View {
    let workspace: Workspace
    let palette: Palette

    var body: some View {
        WorkspaceHeading("Inbox", palette: palette, section: "Workspace / Deliveries")
        Button("Refresh inbox", systemImage: "arrow.clockwise") { Task { await workspace.refresh() } }
            .buttonStyle(ActionStyle(palette: palette)).disabled(workspace.busy)
        if workspace.inbox.isEmpty { Text("No replies yet.").foregroundStyle(palette.mutedForeground) }
        let totalUnread = workspace.inbox.reduce(into: 0) { sum, entry in if entry.unread { sum += 1 } }
        let sectionLabel = workspace.multiAgent
            ? (totalUnread > 0 ? "Latest by conversation · \(totalUnread) unread" : "Latest by conversation")
            : "Latest by thread"
        InstrumentLabel(text: sectionLabel, palette: palette).accessibilityAddTraits(.isHeader)
        ForEach(workspace.inboxThreads) { thread in
            let entry = thread.latest
            let unread = thread.unreadCount > 0
            Button {
                Task { await workspace.navigate(.thread(entry.chat), reply: entry.request) }
            } label: {
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: 10) {
                            MeridianBadge(text: unread ? "\(thread.unreadCount) unread" : "Read", emphasized: unread, palette: palette)
                                .fixedSize(horizontal: true, vertical: false)
                            Text(thread.category).font(.caption.monospaced().weight(.medium))
                                .foregroundStyle(palette.mutedForeground).lineLimit(1)
                        }
                        Text(thread.title).font(.headline).foregroundStyle(palette.foreground)
                        if !entry.preview.isEmpty { Text(entry.preview).font(.subheadline).foregroundStyle(palette.mutedForeground).lineLimit(1) }
                    }
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right").foregroundStyle(palette.mutedForeground).accessibilityHidden(true)
                }
                .padding(12)
                .frame(minHeight: 44)
                .background(unread ? palette.card : palette.background, in: RoundedRectangle(cornerRadius: MeridianSize.radiusControl))
                .multilineTextAlignment(.leading)
                .overlay(alignment: .leading) { if unread { palette.accentForeground.frame(width: 3).padding(.vertical, 8) } }
                .contentShape(Rectangle())
            }
            .disabled(workspace.busy)
        }
    }
}
