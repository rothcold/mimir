import SwiftUI
import UniformTypeIdentifiers

struct AgentLabel: View {
    let workspace: Workspace
    let palette: Palette
    let agent: WorkspaceAgent
    var compact = false
    var avatarOnly = false
    private var image: CGImage? {
        if let id = agent.avatar, case .image(let image) = workspace.profileAvatars[id] { return image }
        return nil
    }
    var body: some View {
        HStack {
            ProfileAvatarView(role: .agent, image: image, size: compact ? 26 : 36, palette: palette)
            if !avatarOnly {
                VStack(alignment: .leading, spacing: 2) {
                    Text(agent.label).font(.subheadline.weight(.semibold)).foregroundStyle(palette.foreground)
                    if !compact || !agent.active {
                        Text(agent.availability).font(.caption).foregroundStyle(palette.mutedForeground)
                    }
                }
            }
        }
        .accessibilityElement(children: .combine)
    }
}

struct DirectMessages: View {
    let workspace: Workspace
    let palette: Palette
    @State private var expanded = true
    var body: some View {
        AgentDirectoryButton(workspace: workspace, palette: palette)
        DisclosureGroup(isExpanded: $expanded) {
            let chats = workspace.agents.visible.filter { $0.dm != nil }
            if chats.isEmpty { Text("Open Agents to start a direct message.").font(.callout) }
            ForEach(chats) { chat in
                HStack {
                    Button {
                        Task { await workspace.navigate(.thread(chat.id)) }
                    } label: {
                        if let agent = workspace.agents.agent(chat.dm) {
                            AgentLabel(workspace: workspace, palette: palette, agent: agent)
                        } else { Text(chat.title) }
                    }
                    .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
                    Menu {
                        DMOptions(workspace: workspace, chat: chat)
                    } label: { MeridianIcon(systemName: chat.pinned ? "pin.fill" : "ellipsis") }
                    .accessibilityLabel(chat.pinned ? "Pinned • Direct message options" : "Direct message options")
                }
            }
        } label: { Text("Direct Messages").font(.headline).frame(minHeight: 44) }
    }
}

struct DMOptions: View {
    let workspace: Workspace
    let chat: AgentConversation
    var done: () -> Void = {}
    var body: some View {
        Button(chat.pinned ? "Unpin" : "Pin", systemImage: "pin") {
            done()
            Task { await workspace.agentMutation(.dmPreferences(chat: chat.id, pinned: !chat.pinned, hidden: chat.hidden)) }
        }
        Button(chat.hidden ? "Show in directory" : "Hide from directory", systemImage: "eye.slash") {
            done()
            Task { await workspace.agentMutation(.dmPreferences(chat: chat.id, pinned: chat.pinned, hidden: !chat.hidden)) }
        }
    }
}

struct AgentDirectoryButton: View {
    let workspace: Workspace
    let palette: Palette
    @State private var showing = false
    @State private var selected: WorkspaceAgent?
    @State private var pairing = false
    @State private var archived = false
    @State private var search = ""
    var iconOnly = false
    var body: some View {
        Group {
            if iconOnly {
                Button { showing = true } label: { MeridianIcon(systemName: "person.2", font: .title3) }
                    .accessibilityLabel("Agents").foregroundStyle(palette.foreground)
            } else {
                Button("Agents", systemImage: "person.2") { showing = true }.buttonStyle(ActionStyle(palette: palette))
            }
        }
            .sheet(isPresented: $showing) {
                WorkspaceSheet(title: "Agents", section: "Workspace / Members", palette: palette, done: { showing = false }) {
                    if !workspace.agents.supported.isEmpty {
                        Button("Add agent", systemImage: "plus") { pairing = true }.buttonStyle(ActionStyle(palette: palette, variant: .primary))
                    }
                    if let code = workspace.agents.pairCode {
                        PairingProgress(workspace: workspace, code: code)
                    }
                    TextField("Search name or username", text: $search).modifier(InputStyle(palette: palette, focused: false))
                    Toggle("Show archived", isOn: $archived)
                    ForEach(workspace.agents.roster.filter {
                        ($0.active || (archived && $0.status == .archived)) && (search.isEmpty || $0.label.localizedCaseInsensitiveContains(search))
                    }) { agent in
                        Button { selected = agent } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: 4) {
                                    AgentLabel(workspace: workspace, palette: palette, agent: agent)
                                    Text([agent.backend?.title, agent.host].compactMap { $0 }.joined(separator: " · ")).font(.caption)
                                    if !agent.about.isEmpty { Text(agent.about).font(.callout).lineLimit(2) }
                                }
                                Spacer()
                                if workspace.agents.defaultAgent == agent.id { Text("Default").font(.caption) }
                                Image(systemName: "chevron.right")
                            }
                        }.buttonStyle(SheetRowStyle(palette: palette))
                    }
                }
                .sheet(item: $selected) { agent in
                    AgentDetail(workspace: workspace, palette: palette, id: agent.id, done: { selected = nil })
                }
                .sheet(isPresented: $pairing) {
                    AgentPairingSheet(workspace: workspace, palette: palette, target: nil, done: { pairing = false })
                }
                .onChange(of: workspace.panel) { showing = false }
            }
    }
}

private struct AgentDetail: View {
    let workspace: Workspace
    let palette: Palette
    let id: String
    let done: () -> Void
    @State private var editing: WorkspaceAgent?
    @State private var replacing: WorkspaceAgent?
    @State private var action: AgentLifecycle?
    @State private var confirmedAgent: WorkspaceAgent?
    private var agent: WorkspaceAgent? { workspace.agents.agent(id) }
    private var checked: Bool { workspace.agents.checkedTasks == .init(agent: id, chat: nil) && workspace.agents.tasks.isEmpty }
    var body: some View {
        WorkspaceSheet(title: agent?.displayName ?? "Agent", section: "Agents / Profile", palette: palette, done: done) {
            if let message = workspace.message { MeridianAlert(text: message, tone: .error, palette: palette) }
            if let agent {
                AgentLabel(workspace: workspace, palette: palette, agent: agent)
                Text([agent.backend?.title, agent.host].compactMap { $0 }.joined(separator: " · ")).font(.callout)
                Text(agent.about)
                if agent.active { activeActions(agent) }
                if agent.status != .deleted {
                    let threads = workspace.agents.visible.filter { $0.dm == nil && $0.members.contains(agent.id) }
                    if !threads.isEmpty {
                        DisclosureGroup("Threads (\(threads.count))") {
                            ForEach(threads) { chat in
                                Button(chat.title) { Task { await workspace.navigate(.thread(chat.id)) } }
                            }
                        }
                    }
                    if workspace.knowledgeAvailable, let library = agent.library {
                        Button("Open library", systemImage: "books.vertical") {
                            Task {
                                await workspace.openKnowledgeHome()
                                if workspace.panel == .knowledge { await workspace.browse(library: library) }
                            }
                        }
                    }
                    AgentTaskList(workspace: workspace, palette: palette, agent: id, chat: nil)
                    lifecycleActions(agent)
                }
            }
        }
        .buttonStyle(ActionStyle(palette: palette))
        .sheet(item: $editing) { original in
            AgentEditor(workspace: workspace, palette: palette, original: original, done: { editing = nil })
        }
        .sheet(item: $replacing) { target in
            AgentPairingSheet(workspace: workspace, palette: palette, target: target, done: { replacing = nil })
        }
        .confirmationDialog(actionTitle, isPresented: Binding(get: { action != nil }, set: { if !$0 { action = nil } }), titleVisibility: .visible) {
            if let action, let confirmedAgent {
                Button(actionTitle, role: .destructive) {
                    Task { await workspace.agentMutation(.manage(confirmedAgent, action)) }
                }
            }
        } message: {
            switch action {
            case .delete: Text("This cannot be undone. The DM becomes read-only. History keeps its author. The agent’s library is unbound, not deleted. Unfinished tasks: 0.")
            case .revoke: Text("Immediately invalidate this connection and credentials, even offline. Queued and unknown tasks still need resolution. Reconnecting requires new authorization.")
            case .archive: Text("Hide this agent and stop new work. History, membership and the library are retained.")
            default: Text("Revoke this connection. History, membership and the library are retained.")
            }
        }
    }
    private var actionTitle: String {
        switch action {
        case .delete: "Delete agent permanently"
        case .archive: "Archive agent"
        case .revoke: "Revoke credentials now"
        default: "Disconnect agent"
        }
    }
    @ViewBuilder private func activeActions(_ agent: WorkspaceAgent) -> some View {
        Button("Message") { Task { await workspace.openDM(id) } }.buttonStyle(ActionStyle(palette: palette, variant: .primary))
        Button("Edit profile") { editing = agent }
        let isDefault = workspace.agents.defaultAgent == id
        Button(isDefault ? "Clear default" : "Make default for new threads") {
            Task { await workspace.agentMutation(.defaultAgent(isDefault ? nil : id, revision: workspace.agents.revision)) }
        }
        if agent.features.contains("bio") {
            Text("Bio refreshes every 7 days. Manual edits are protected.").font(.footnote)
            Button("Refresh bio") { Task { await workspace.agentMutation(.refreshBio(agent)) } }
        }
        if agent.suggestion != nil { Button("Review suggested bio") { editing = agent } }
        if workspace.knowledgeAvailable, let access = agent.knowledgeAccess {
            if let library = agent.library { Text("Library: \(library)").font(.footnote) }
            Button(access ? "Revoke library access" : "Grant library access") {
                Task { await workspace.agentMutation(.knowledgeAccess(agent, !access)) }
            }
        }
    }
    @ViewBuilder private func lifecycleActions(_ agent: WorkspaceAgent) -> some View {
        if agent.active {
            if !workspace.agents.supported.isEmpty {
                Button(agent.backend == nil ? "Reconnect agent" : "Replace backend") { replacing = agent }.disabled(!checked)
            }
            Button("Disconnect") { confirmedAgent = agent; action = .disconnect }.disabled(!checked)
            Button("Archive") { confirmedAgent = agent; action = .archive }.disabled(!checked)
        } else { Button("Restore agent") { Task { await workspace.agentMutation(.manage(agent, .restore)) } } }
        Button("Emergency revocation", role: .destructive) { confirmedAgent = agent; action = .revoke }
        Button("Delete permanently", role: .destructive) { confirmedAgent = agent; action = .delete }.disabled(!checked)
    }
}

private struct AgentEditor: View {
    let workspace: Workspace
    let palette: Palette
    let original: WorkspaceAgent
    let done: () -> Void
    @State private var profile = AgentProfile()
    @State private var initialized = false
    @State private var suggestion: String?
    @State private var picking = false
    var body: some View {
        WorkspaceSheet(title: "Edit profile", section: "Agents / @\(original.username)", palette: palette, done: done) {
            AgentProfileFields(profile: $profile, palette: palette)
            Button("Choose avatar") { picking = true }
            if profile.avatar != nil { Button("Remove avatar") { profile.avatar = nil } }
            if let candidate = original.suggestion {
                WorkspaceCard(palette: palette) {
                    Text("Suggested bio · Private until saved").font(.headline)
                    Text(candidate.about)
                    Button("Use suggestion") { profile.about = candidate.about; suggestion = candidate.id }
                    Button("Keep current bio") {
                        Task {
                            await workspace.agentMutation(.dismissBio(original, candidate.id))
                            if workspace.message == nil && !workspace.offline { done() }
                        }
                    }
                }
            }
            if let message = workspace.message { Text(message) }
            Button("Save profile") {
                Task {
                    await workspace.agentMutation(.edit(original, profile, suggestion: suggestion))
                    if workspace.message == nil && !workspace.offline { done() }
                }
            }.disabled(!profile.valid || workspace.busy)
        }
        .buttonStyle(ActionStyle(palette: palette))
        .onAppear {
            if !initialized {
                initialized = true
                profile = AgentProfile(username: original.username, displayName: original.displayName, avatar: original.avatar, about: original.about)
            }
        }
        .fileImporter(isPresented: $picking, allowedContentTypes: [.image]) { result in
            Task { await workspace.use(transfer: true) { api in profile.avatar = try await api.upload(result.get(), purpose: .avatar, mime: nil).id } }
        }
    }
}

struct AgentProfileFields: View {
    @Binding var profile: AgentProfile
    let palette: Palette
    var body: some View {
        Group {
            TextField("Username", text: $profile.username).textInputAutocapitalization(.never).autocorrectionDisabled()
            TextField("Display name", text: $profile.displayName)
            TextField("Bio", text: $profile.about, axis: .vertical).lineLimit(3...8)
        }.modifier(InputStyle(palette: palette, focused: false))
    }
}
