import SwiftUI

/// Knowledge access and the agent's Git key for the connected agent, in the Connect panel.
/// Regenerating keeps the Agent library and the chat connection.
struct AgentKnowledgePanel: View {
    let workspace: Workspace
    let palette: Palette
    let agentName: String
    @State private var confirmingRegenerate = false
    @State private var confirmingRevoke = false
    private var knowledge: KnowledgeBase { workspace.knowledge }

    var body: some View {
        if let agent = knowledge.agent {
            VStack(alignment: .leading, spacing: MeridianSize.space3) {
                InstrumentLabel(text: "Knowledge access", palette: palette).accessibilityAddTraits(.isHeader)
                MeridianSwitch(title: "Agent can read Mimir knowledge", isOn: Binding(get: { agent.access }, set: { enabled in
                    if enabled { Task { await workspace.setAgentKnowledgeAccess(true) } } else { confirmingRevoke = true }
                }), palette: palette)
                .accessibilityIdentifier("agentKnowledgeAccess")
                Text(agent.access
                     ? "The agent and its background tasks can read Global and its Agent library, write its own library and propose changes to Global."
                     : "Knowledge access is off. Chat continues; turning it on again needs your explicit choice.")
                    .font(.caption).foregroundStyle(palette.mutedForeground)
                if let id = agent.library {
                    Text(verbatim: "Agent library: \(knowledge.library(id)?.label ?? agentName)").font(.caption).foregroundStyle(palette.body)
                }
                InstrumentLabel(text: "Agent Git key", palette: palette).accessibilityAddTraits(.isHeader)
                MeridianBadge(text: agent.key.title, emphasized: agent.key == .waiting, palette: palette, success: agent.key == .registered)
                    .accessibilityIdentifier("agentKeyState")
                Text(agent.key.detail + (agent.updatedAt.flatMap(formattedWorkspaceTime).map { " Updated \($0)." } ?? ""))
                    .font(.callout).foregroundStyle(palette.body)
                if agent.key == .registered || agent.key == .failed {
                    Button("Regenerate keypair") { confirmingRegenerate = true }
                        .buttonStyle(ActionStyle(palette: palette))
                        .accessibilityIdentifier("regenerateAgentKey")
                }
                if let notice = knowledge.agentNotice {
                    Text(notice).font(.callout).foregroundStyle(palette.destructive)
                }
            }
            .padding(.vertical, MeridianSize.space3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .bottom) { palette.border.frame(height: 1) }
            .disabled(workspace.agentDisconnecting)
            .confirmationDialog("Regenerate the agent's Git keypair?", isPresented: $confirmingRegenerate, titleVisibility: .visible) {
                Button("Revoke and regenerate", role: .destructive) { Task { await workspace.regenerateAgentKey() } }
            } message: {
                Text("Mimir revokes the current key now. \(agentName) then creates a new keypair on its own machine and registers only the public key. The Agent library and chat connection stay the same. You do not choose a library again.")
            }
            .confirmationDialog("Turn off knowledge access?", isPresented: $confirmingRevoke, titleVisibility: .visible) {
                Button("Turn off access", role: .destructive) { Task { await workspace.setAgentKnowledgeAccess(false) } }
            } message: {
                Text("\(agentName) and all of its background tasks lose access to both libraries at their next request. Chat stays connected.")
            }
        }
    }
}
