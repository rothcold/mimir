import SwiftUI

struct AgentTimelineView: View {
    let workspace: Workspace
    let palette: Palette
    let chat: String
    let foreground: Bool
    @State private var atBottom = true
    @State private var positioned = false
    private var timeline: AgentTimeline { workspace.agents.timeline }
    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 12) {
                    if timeline.older != nil {
                        Button("Load earlier messages") {
                            let anchor = timeline.entries.first?.key
                            Task {
                                await workspace.earlierAgentHistory()
                                if let anchor { proxy.scrollTo(anchor, anchor: .top) }
                            }
                        }.buttonStyle(ActionStyle(palette: palette)).disabled(workspace.busy)
                    }
                    if timeline.entries.isEmpty { Text("No messages yet.").foregroundStyle(palette.mutedForeground) }
                    ForEach(timeline.entries, id: \.key) { entry in
                        AgentMessage(workspace: workspace, palette: palette, chat: chat, entry: entry,
                                     foreground: foreground && positioned && workspace.historyVerified)
                            .id(entry.key)
                    }
                    ForEach(timeline.handoffs) { proposal in
                        HandoffCard(workspace: workspace, palette: palette, proposal: proposal)
                            .id("handoff:\(proposal.id):\(proposal.revision)")
                    }
                    Color.clear.frame(height: 1).id("latest").onScrollVisibilityChange { atBottom = $0 }
                }
                .padding(12)
            }
            .scrollDismissesKeyboard(.interactively)
            .defaultScrollAnchor(.bottom, for: .initialOffset)
            .defaultScrollAnchor(.top, for: .alignment)
            .onChange(of: workspace.replyTarget, initial: true) {
                if let target = workspace.replyTarget {
                    if let row = timeline.entries.first(where: { $0.notifiable && $0.id == target.id }) {
                        proxy.scrollTo(row.key, anchor: .center)
                    }
                    workspace.consumeReplyTarget()
                }
                positioned = true
            }
            .onChange(of: timeline.entries.last?.key) { if atBottom { proxy.scrollTo("latest", anchor: .bottom) } }
            .onChange(of: timeline.handoffs.last?.revision) { if atBottom { proxy.scrollTo("latest", anchor: .bottom) } }
            .overlay(alignment: .bottomTrailing) {
                if !atBottom && !timeline.handoffs.contains(where: { $0.state == .pending }) {
                    Button("Latest", systemImage: "arrow.down") { proxy.scrollTo("latest", anchor: .bottom) }
                        .buttonStyle(ActionStyle(palette: palette, compact: true, fillsWidth: false)).padding(8)
                }
            }
        }
        .accessibilityIdentifier("threadTimeline")
    }
}

private struct AgentMessage: View {
    let workspace: Workspace
    let palette: Palette
    let chat: String
    let entry: AgentEntry
    let foreground: Bool
    @State private var visible = false
    @State private var expanded = false
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if entry.notifiable && workspace.entryUnread?.contains(entry.id) == true {
                MeridianBadge(text: "Unread", emphasized: true, palette: palette)
            }
            if let author = workspace.agents.agent(entry.author) {
                AgentLabel(workspace: workspace, palette: palette, agent: author, compact: true)
            } else if entry.origin == .owner || entry.origin == .handoffSummary {
                Text(workspace.identityName(.owner)).font(.headline)
            }
            if entry.origin == .handoffSummary { MeridianBadge(text: "Confirmed summary", emphasized: false, palette: palette) }
            if entry.origin == .silence { Text("No agents responded").font(.callout).foregroundStyle(palette.mutedForeground) }
            else if !entry.text.isEmpty { Text(entry.text).textSelection(.enabled) }
            ForEach(entry.attachments) { attachment in
                Button(attachment.filename, systemImage: "paperclip") { Task { await workspace.download(attachment.id) } }
                    .buttonStyle(ActionStyle(palette: palette))
            }
            WorkspaceTimestamp(seconds: entry.at, palette: palette, id: "agentTime-\(entry.key)")
            if entry.hasActivity {
                DisclosureGroup("Activity", isExpanded: $expanded) {
                    ForEach(workspace.agents.timeline.activity[entry.id] ?? []) { step in
                        Text(step.text).font(.callout).frame(maxWidth: .infinity, alignment: .leading)
                        WorkspaceTimestamp(seconds: step.at, palette: palette, id: "step-\(step.id)")
                    }
                }.onChange(of: expanded) {
                    if expanded { Task { await workspace.showAgentActivity(entry.id) } }
                }
            }
            Divider()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onScrollVisibilityChange(threshold: 0.01) { visible = $0 }
        .onChange(of: visible && foreground, initial: true) { _, seen in
            if entry.notifiable { workspace.markVisible(chat: chat, turn: entry.id, visible: seen) }
        }
        .onDisappear { if entry.notifiable { workspace.markVisible(chat: chat, turn: entry.id, visible: false) } }
    }
}

struct AgentMembership: View {
    let workspace: Workspace
    let palette: Palette
    let chat: AgentConversation
    let done: () -> Void
    @State private var search = ""
    @State private var removing: WorkspaceAgent?
    @State private var confirming = false
    var body: some View {
        Text("Members stay in this thread until removed. New members can read its earlier messages.").font(.callout)
        TextField("Search members", text: $search).modifier(InputStyle(palette: palette, focused: false))
        ForEach(workspace.agents.roster.filter {
            ($0.routable || chat.members.contains($0.id)) && (search.isEmpty || $0.label.localizedCaseInsensitiveContains(search))
        }) { agent in
            let member = chat.members.contains(agent.id)
            Button {
                if member { removing = agent }
                else {
                    done()
                    Task { await workspace.agentMutation(.members(chat, chat.members + [agent.id])) }
                }
            } label: {
                HStack {
                    AgentLabel(workspace: workspace, palette: palette, agent: agent)
                    Spacer()
                    Text(member ? "Remove" : "Invite")
                }
            }.disabled(agent.status == .deleted || (!member && chat.members.count >= 16))
        }
        .sheet(item: $removing) { agent in
            let remaining = chat.members.filter { $0 != agent.id }
            WorkspaceSheet(title: "Remove @\(agent.username)", section: "Members / This thread", palette: palette, done: { removing = nil }) {
                Text("History and attribution stay. The DM and other threads do not change. Rejoining does not replay tasks.")
                if workspace.agents.active(remaining).isEmpty { Text("Removing the last active agent makes this thread read-only until you add someone.").bold() }
                AgentTaskList(workspace: workspace, palette: palette, agent: agent.id, chat: chat.id)
                Button("Remove from thread", role: .destructive) { confirming = true }
                    .disabled(workspace.agents.checkedTasks != .init(agent: agent.id, chat: chat.id) || !workspace.agents.tasks.isEmpty)
                    .confirmationDialog("Remove @\(agent.username) from this thread?", isPresented: $confirming, titleVisibility: .visible) {
                        Button("Remove", role: .destructive) {
                            removing = nil
                            done()
                            Task { await workspace.agentMutation(.members(chat, remaining)) }
                        }
                    }
            }.buttonStyle(ActionStyle(palette: palette))
        }
    }
}
