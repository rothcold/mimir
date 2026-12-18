import SwiftUI

/// The current Hermes connection for this workspace, with a confirmed disconnect. Mirrors the Web panel.
struct AgentConnectionPanel<Content: View>: View {
    let workspace: Workspace
    let palette: Palette
    var showEmpty = false
    @ViewBuilder let content: (AgentConnection?, Bool) -> Content
    @State private var confirmGeneration: String?
    @AccessibilityFocusState private var keepAgentFocused: Bool

    private var confirming: Bool {
        guard let connection = workspace.agentConnection, connection.bound else { return false }
        return confirmGeneration == connection.generation
    }

    var body: some View {
        let connection = workspace.agentConnection
        VStack(alignment: .leading, spacing: MeridianSize.space3) {
            if connection == nil && !workspace.agentConnectionFailed {
                Text("Checking this workspace…").font(.callout).foregroundStyle(palette.mutedForeground)
            }
            if let connection, connection.bound {
                summary(connection)
            } else if let connection {
                if connection.presence == .waiting {
                    Text("Waiting for Hermes").font(.callout).foregroundStyle(palette.mutedForeground)
                } else if showEmpty {
                    Text("No agent is authorized for this workspace.").font(.callout).foregroundStyle(palette.mutedForeground)
                }
            }
            content(connection, workspace.agentDisconnecting || connection == nil)
            if let notice = workspace.agentNotice {
                Text(notice).font(.callout).foregroundStyle(palette.body).accessibilityIdentifier("agentConnectionNotice")
            }
            if workspace.agentConnectionFailed {
                Button("Check connection") { Task { await workspace.recheckAgentConnection() } }
                    .buttonStyle(ActionStyle(palette: palette))
            }
        }
        .onChange(of: connection?.generation) { _, generation in
            if confirmGeneration != generation { confirmGeneration = nil }
        }
        .onChange(of: confirming) { _, active in if active { keepAgentFocused = true } }
    }

    private func summary(_ connection: AgentConnection) -> some View {
        let name = connection.instanceName ?? "Hermes"
        return VStack(alignment: .leading, spacing: MeridianSize.space3) {
            HStack(spacing: MeridianSize.space2) {
                Text(verbatim: name).font(.headline).foregroundStyle(palette.foreground)
                    .accessibilityAddTraits(.isHeader)
                MeridianBadge(text: connection.presence?.label ?? "Authorized", emphasized: false, palette: palette,
                              success: connection.presence == .connected)
                    .accessibilityIdentifier("agentPresence")
            }
            VStack(alignment: .leading, spacing: MeridianSize.space3) {
                fact("Hostname (reported)", connection.reportedHostname ?? "Not reported")
                fact("Last observed source IP", connection.sourceIp ?? "Not reported")
                fact("Last contact", formattedWorkspaceTime(connection.lastSeen) ?? "Not yet recorded")
            }
            .padding(.vertical, MeridianSize.space3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .top) { palette.border.frame(height: 1) }
            .overlay(alignment: .bottom) { palette.border.frame(height: 1) }
            if workspace.knowledgeAvailable {
                AgentKnowledgePanel(workspace: workspace, palette: palette, agentName: name)
            }
            if confirming {
                VStack(alignment: .leading, spacing: MeridianSize.space2) {
                    Text("Disconnect \(Text(verbatim: name).bold()) from this workspace? It will no longer receive tasks or return results.")
                        .font(.callout).foregroundStyle(palette.body)
                    Button("Confirm disconnect", role: .destructive) {
                        Task { await workspace.disconnectAgent(generation: connection.generation) }
                    }
                    .buttonStyle(ActionStyle(palette: palette))
                    Button("Keep agent") { confirmGeneration = nil }
                        .buttonStyle(ActionStyle(palette: palette, variant: .ghost))
                        .accessibilityFocused($keepAgentFocused)
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel("Confirm agent disconnection")
            } else {
                Button("Disconnect") { confirmGeneration = connection.generation }
                    .buttonStyle(ActionStyle(palette: palette))
                    .disabled(workspace.agentDisconnecting)
            }
        }
    }

    private func fact(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: MeridianSize.space1) {
            Text(title).font(.caption).foregroundStyle(palette.mutedForeground)
            Text(verbatim: value).font(.callout).foregroundStyle(palette.body).textSelection(.enabled)
        }
        .accessibilityElement(children: .combine)
    }
}
