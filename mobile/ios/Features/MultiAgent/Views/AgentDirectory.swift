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
    private func unreadCount(for chatID: String) -> Int {
        workspace.inbox.reduce(into: 0) { count, entry in
            if entry.chat == chatID && entry.unread { count += 1 }
        }
    }
    var body: some View {
        AgentDirectoryButton(workspace: workspace, palette: palette)
        DisclosureGroup(isExpanded: $expanded) {
            let chats = workspace.agents.visible.filter { $0.dm != nil }
            if chats.isEmpty { Text("Open Agents to start a direct message.").font(.callout).foregroundStyle(palette.mutedForeground) }
            ForEach(chats) { chat in
                let unread = unreadCount(for: chat.id)
                HStack {
                    Button {
                        Task { await workspace.navigate(.thread(chat.id)) }
                    } label: {
                        HStack(spacing: 8) {
                            if let agent = workspace.agents.agent(chat.dm) {
                                AgentLabel(workspace: workspace, palette: palette, agent: agent)
                            } else { Text(chat.title).foregroundStyle(palette.foreground) }
                            Spacer(minLength: 0)
                            if chat.pinned {
                                Text("Pinned").font(.caption).foregroundStyle(palette.mutedForeground)
                            }
                            if unread > 0 {
                                MeridianBadge(text: "\(unread)", emphasized: true, palette: palette)
                            }
                        }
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

    private var activeCount: Int { workspace.agents.roster.filter(\.active).count }
    private var onlineCount: Int { workspace.agents.roster.filter { $0.active && $0.online }.count }

    var body: some View {
        Group {
            if iconOnly {
                Button { showing = true } label: { MeridianIcon(systemName: "person.2", font: .title3) }
                    .accessibilityLabel("Agents").foregroundStyle(palette.foreground)
                    .disabled(workspace.busy)
            } else {
                Button("Agents", systemImage: "person.2") { showing = true }
                    .buttonStyle(ActionStyle(palette: palette))
                    .disabled(workspace.busy)
            }
        }
        .sheet(isPresented: $showing) {
            WorkspaceSheet(title: "Agents", section: "Members / \(activeCount) · \(onlineCount) online", palette: palette, done: { showing = false }) {
                if !workspace.agents.supported.isEmpty {
                    Button("Add agent", systemImage: "plus") { pairing = true }
                        .buttonStyle(ActionStyle(palette: palette, variant: .primary))
                }
                if let code = workspace.agents.pairCode {
                    PairingProgress(workspace: workspace, palette: palette, code: code)
                }
                TextField("Search name or username", text: $search)
                    .textInputAutocapitalization(.never)
                    .modifier(InputStyle(palette: palette, focused: false))
                Toggle("Show archived", isOn: $archived)
                let visibleAgents = workspace.agents.roster.filter {
                    ($0.active || (archived && $0.status == .archived)) &&
                    (search.isEmpty || $0.label.localizedCaseInsensitiveContains(search))
                }
                if visibleAgents.isEmpty {
                    Text(search.isEmpty ? "No agents yet. Add an agent to start collaborating." : "No matching agents.")
                        .font(.callout).foregroundStyle(palette.mutedForeground)
                }
                ForEach(visibleAgents) { agent in
                    Button { selected = agent } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 4) {
                                AgentLabel(workspace: workspace, palette: palette, agent: agent)
                                let origin = [agent.backend?.title, agent.host].compactMap { $0 }.joined(separator: " · ")
                                if !origin.isEmpty { Text(origin).font(.caption).foregroundStyle(palette.mutedForeground) }
                                Text(agent.about.isEmpty ? "No bio yet." : agent.about)
                                    .font(.callout)
                                    .foregroundStyle(agent.about.isEmpty ? palette.mutedForeground : palette.body)
                                    .lineLimit(2)
                            }
                            Spacer()
                            if workspace.agents.defaultAgent == agent.id {
                                MeridianBadge(text: "Default", emphasized: false, palette: palette)
                            }
                            Image(systemName: "chevron.right").foregroundStyle(palette.mutedForeground)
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
    @State private var confirmingKeyRotation = false

    private var agent: WorkspaceAgent? { workspace.agents.agent(id) }
    private var checked: Bool { workspace.agents.checkedTasks == .init(agent: id, chat: nil) && workspace.agents.tasks.isEmpty }
    private var checkedCount: Int? { workspace.agents.checkedTasks == .init(agent: id, chat: nil) ? workspace.agents.tasks.count : nil }

    var body: some View {
        WorkspaceSheet(title: agent?.displayName ?? "Agent", section: "Agents / Profile", palette: palette, done: done) {
            if let message = workspace.message { MeridianAlert(text: message, tone: .error, palette: palette) }
            if let agent {
                AgentLabel(workspace: workspace, palette: palette, agent: agent)
                let origin = [agent.backend?.title, agent.host].compactMap { $0 }.joined(separator: " · ")
                if !origin.isEmpty { Text(origin).font(.callout).foregroundStyle(palette.mutedForeground) }
                bioSection(agent)
                if !agent.features.isEmpty {
                    WorkspaceCard(palette: palette) {
                        InstrumentLabel(text: "Capabilities", palette: palette)
                        Text(agent.features.joined(separator: " · ")).font(.callout)
                    }
                }
                if agent.status != .deleted {
                    primaryActions(agent)
                    let threads = workspace.agents.visible.filter { $0.dm == nil && $0.members.contains(agent.id) }
                    if !threads.isEmpty {
                        DisclosureGroup("Threads (\(threads.count))") {
                            ForEach(threads) { chat in
                                Button {
                                    Task { await workspace.navigate(.thread(chat.id)) }
                                } label: {
                                    HStack {
                                        Text(chat.title)
                                        Spacer()
                                        if chat.archived { MeridianBadge(text: "Archived", emphasized: false, palette: palette) }
                                    }
                                }
                            }
                        }
                    }
                    knowledgeSection(agent)
                    AgentTaskList(workspace: workspace, palette: palette, agent: id, chat: nil)
                    lifecycleActions(agent)
                }
            }
        }
        .buttonStyle(ActionStyle(palette: palette))
        .onAppear {
            workspace.agents.bioNotice = nil
            workspace.agents.knowledgeNotice = nil
        }
        .onChange(of: agent?.status) { _, status in
            if status == .deleted { done() }
        }
        .sheet(item: $editing) { original in
            AgentEditor(workspace: workspace, palette: palette, original: original, done: { editing = nil })
        }
        .sheet(item: $replacing) { target in
            AgentPairingSheet(workspace: workspace, palette: palette, target: target, done: { replacing = nil })
        }
        .confirmationDialog("Regenerate Git keypair?", isPresented: $confirmingKeyRotation, titleVisibility: .visible) {
            if let agent {
                Button("Regenerate keypair", role: .destructive) {
                    Task { await workspace.regenerateMultiAgentKey(agent) }
                }
            }
        } message: {
            Text("The current Git key is revoked immediately. Existing SSH sessions and cursors stop working until the agent registers a new key.")
        }
        .confirmationDialog(actionTitle, isPresented: Binding(get: { action != nil }, set: { if !$0 { action = nil } }), titleVisibility: .visible) {
            if let action, let confirmedAgent {
                Button(actionTitle, role: .destructive) {
                    Task {
                        await workspace.agentMutation(.manage(confirmedAgent, action))
                        if action == .delete, workspace.agents.agent(id)?.status == .deleted { done() }
                    }
                }
            }
        } message: {
            switch action {
            case .delete:
                Text("This cannot be undone. The DM becomes read-only. History keeps its author. The agent’s library is unbound, not deleted. Unfinished tasks: \(checkedCount ?? 0).")
            case .revoke:
                let origin = [confirmedAgent?.backend?.title, confirmedAgent?.host].compactMap { $0 }.joined(separator: " · ")
                let tasksNote = checkedCount.map { " Unfinished tasks remaining: \($0)." } ?? ""
                Text("Immediately invalidate \(origin.isEmpty ? "this connection" : origin) and credentials, even offline. Queued and unknown tasks still need resolution.\(tasksNote) Reconnecting requires new authorization.")
            case .archive:
                Text("Hide this agent and stop new work. History, membership and the library are retained.")
            default:
                Text("Revoke this connection. History, membership and the library are retained.")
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

    @ViewBuilder private func bioSection(_ agent: WorkspaceAgent) -> some View {
        WorkspaceCard(palette: palette) {
            InstrumentLabel(text: agent.manual ? "Bio / Edited by you" : "Bio / Agent bio", palette: palette)
            Text(agent.about.isEmpty ? "No bio yet." : agent.about)
                .foregroundStyle(agent.about.isEmpty ? palette.mutedForeground : palette.body)
            if agent.active && agent.features.contains("bio") {
                Text("Bio refreshes every 7 days. Manual edits are protected.").font(.footnote).foregroundStyle(palette.mutedForeground)
                Button("Refresh bio") { Task { await workspace.requestBioRefresh(agent) } }
            }
            if let notice = workspace.agents.bioNotice {
                Text(notice).font(.footnote).foregroundStyle(palette.mutedForeground)
            }
            if agent.suggestion != nil {
                MeridianBadge(text: "New bio suggestion", emphasized: true, palette: palette)
                Button("Review suggested bio") { editing = agent }
            }
        }
    }

    @ViewBuilder private func primaryActions(_ agent: WorkspaceAgent) -> some View {
        Button("Message") { Task { await workspace.openDM(id) } }
            .buttonStyle(ActionStyle(palette: palette, variant: .primary))
        Button("Edit profile") { editing = agent }
        if agent.active {
            let isDefault = workspace.agents.defaultAgent == id
            Button(isDefault ? "Clear default" : "Make default for new threads") {
                Task { await workspace.agentMutation(.defaultAgent(isDefault ? nil : id, revision: workspace.agents.revision)) }
            }
        }
    }

    @ViewBuilder private func knowledgeSection(_ agent: WorkspaceAgent) -> some View {
        if workspace.knowledgeAvailable {
            WorkspaceCard(palette: palette) {
                InstrumentLabel(text: "Agent library", palette: palette)
                if let library = agent.library {
                    Button("Open library", systemImage: "books.vertical") {
                        Task {
                            await workspace.openKnowledgeHome()
                            if workspace.panel == .knowledge { await workspace.browse(library: library) }
                        }
                    }
                }
                if agent.backend != nil && !agent.features.contains("knowledge") {
                    Text("This backend has no knowledge access.").font(.footnote).foregroundStyle(palette.mutedForeground)
                } else if agent.active, let access = agent.knowledgeAccess {
                    Button(access ? "Revoke library access" : "Grant library access") {
                        Task { await workspace.agentMutation(.knowledgeAccess(agent, !access)) }
                    }
                    if access && agent.backend != nil {
                        Button("Regenerate keypair") { confirmingKeyRotation = true }
                    }
                }
                if let notice = workspace.agents.knowledgeNotice {
                    Text(notice).font(.footnote).foregroundStyle(palette.mutedForeground)
                }
            }
        }
    }

    @ViewBuilder private func lifecycleActions(_ agent: WorkspaceAgent) -> some View {
        if agent.active {
            if !workspace.agents.supported.isEmpty {
                Button(agent.backend == nil ? "Reconnect agent" : "Replace backend") { replacing = agent }
            }
            if agent.backend != nil {
                Button("Disconnect") { confirmedAgent = agent; action = .disconnect }.disabled(!checked)
            }
            HStack {
                Button("Archive") { confirmedAgent = agent; action = .archive }.disabled(!checked)
                MeridianBadge(text: "Recommended", emphasized: false, palette: palette)
            }
        } else {
            Button("Restore agent") { Task { await workspace.agentMutation(.manage(agent, .restore)) } }
        }
        if agent.backend != nil {
            Button("Emergency revocation", role: .destructive) { confirmedAgent = agent; action = .revoke }
        }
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
                    InstrumentLabel(text: "Current bio", palette: palette)
                    Text(original.about.isEmpty ? "No bio yet." : original.about)
                        .font(.callout).foregroundStyle(palette.mutedForeground)
                    Divider()
                    InstrumentLabel(text: "Suggested by \(original.displayName) · Private until saved", palette: palette)
                    Text(candidate.about).font(.callout)
                    Button("Use suggestion") {
                        profile.about = candidate.about
                        suggestion = candidate.id
                    }
                    Button("Keep current bio") {
                        Task {
                            await workspace.agentMutation(.dismissBio(original, candidate.id))
                            if workspace.message == nil && !workspace.offline { done() }
                        }
                    }
                }
            }
            if let message = workspace.message { MeridianAlert(text: message, tone: .error, palette: palette) }
            Button("Save profile") {
                let submitted = profile.trimmed
                Task {
                    await workspace.agentMutation(.edit(original, submitted, suggestion: suggestion))
                    if workspace.message == nil && !workspace.offline { done() }
                }
            }.buttonStyle(ActionStyle(palette: palette, variant: .primary)).disabled(!profile.valid || workspace.busy)
            Button("Cancel") { done() }
        }
        .buttonStyle(ActionStyle(palette: palette))
        .onAppear {
            if !initialized {
                initialized = true
                profile = AgentProfile(username: original.username, displayName: original.displayName, avatar: original.avatar, about: original.about)
            }
        }
        .onChange(of: profile.about) { _, updated in
            if let candidate = original.suggestion, suggestion == candidate.id, updated != candidate.about {
                suggestion = nil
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
    var includeBio = true
    var body: some View {
        Group {
            TextField("Username", text: $profile.username).textInputAutocapitalization(.never).autocorrectionDisabled()
            TextField("Display name", text: $profile.displayName)
            if includeBio {
                TextField("Bio", text: $profile.about, axis: .vertical).lineLimit(3...8)
            }
        }.modifier(InputStyle(palette: palette, focused: false))
    }
}
